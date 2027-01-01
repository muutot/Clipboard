use std::collections::HashSet;

use rusqlite::{OptionalExtension, Params, Row, TransactionBehavior, params};

use crate::domain::{ClipboardItem, ClipboardKind};
use crate::storage::StorageError;

use super::{HistoryFilter, KindDeleteResult, KindDeleteScope, KindStorageStats};

pub(super) fn current_time_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

pub(super) fn unique_ids(ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::with_capacity(ids.len());
    ids.iter()
        .filter(|id| seen.insert(id.as_str()))
        .cloned()
        .collect()
}

/// Inserts or upserts one clipboard item row. Shared by the single-item
/// [`ClipboardRepository::save_item`] and the bulk transactional import so
/// both paths keep identical conflict semantics.
pub(super) fn insert_item_row(
    connection: &rusqlite::Connection,
    item: &ClipboardItem,
    size_bytes: i64,
) -> Result<String, StorageError> {
    let id: String = connection.query_row(
        "INSERT INTO clipboard_items (
            id,
            kind,
            title,
            text_content,
            html_content,
            rtf_content,
            resource_path,
            preview_path,
            content_hash,
            source_app,
            size_bytes,
            created_at_ms,
            last_used_at_ms,
            is_favorite,
            icon_path,
            metadata_json
         ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16
         )
         -- Limit the upsert to the content-dedup key. A bare `ON CONFLICT`
         -- would also match an `id` primary-key collision and silently
         -- overwrite (and un-delete) an unrelated row when an import supplies
         -- a forged/reused id, because the SET list deliberately omits
         -- `kind`/`content_hash`. With an explicit target, an `id` collision
         -- surfaces as an error instead of corrupting the victim row.
         ON CONFLICT (kind, content_hash) DO UPDATE SET
            -- A user-authored title must survive a re-capture of the same
            -- content: the capture would otherwise overwrite it with the
            -- first characters of the text, while the `customTitle` metadata
            -- flag (merged below) still claims the title is custom.
            title = CASE
                WHEN json_valid(clipboard_items.metadata_json)
                     AND json_extract(clipboard_items.metadata_json, '$.customTitle') = 1
                THEN clipboard_items.title
                ELSE excluded.title
            END,
            text_content = excluded.text_content,
            html_content = COALESCE(
                excluded.html_content,
                clipboard_items.html_content
            ),
            rtf_content = COALESCE(
                excluded.rtf_content,
                clipboard_items.rtf_content
            ),
            resource_path = excluded.resource_path,
            preview_path = excluded.preview_path,
            source_app = excluded.source_app,
            size_bytes = excluded.size_bytes,
            -- A strictly newer capture time means an external re-copy of
            -- existing content: the original capture time is frozen and the
            -- reuse is recorded as usage instead. Saves that echo the stored
            -- timestamp (rename, rollback, imports of older backups) keep
            -- both fields untouched.
            created_at_ms = clipboard_items.created_at_ms,
            last_used_at_ms = CASE
                WHEN excluded.created_at_ms > clipboard_items.created_at_ms THEN MAX(
                    COALESCE(
                        clipboard_items.last_used_at_ms,
                        excluded.created_at_ms
                    ),
                    excluded.created_at_ms
                )
                ELSE COALESCE(
                    clipboard_items.last_used_at_ms,
                    excluded.last_used_at_ms
                )
            END,
            is_favorite = MAX(
                clipboard_items.is_favorite,
                excluded.is_favorite
            ),
            icon_path = COALESCE(
                excluded.icon_path,
                clipboard_items.icon_path
            ),
            -- Merge metadata instead of replacing it: a re-captured image/file
            -- carries its own dimensions/paths but no user tags, and a plain
            -- COALESCE would wipe the existing `tags` while `item_tags` keeps
            -- them. json_patch lets the new metadata overwrite its own keys
            -- while preserving keys it does not mention. Web attribution is
            -- owned by the latest text/link capture, so replace it as a whole
            -- (or remove it when absent), independently of user metadata.
            metadata_json = CASE
                WHEN excluded.metadata_json IS NULL
                     AND excluded.kind IN ('text', 'link')
                     AND json_valid(clipboard_items.metadata_json)
                    THEN json_remove(clipboard_items.metadata_json, '$.web')
                WHEN excluded.metadata_json IS NULL THEN clipboard_items.metadata_json
                WHEN clipboard_items.metadata_json IS NULL THEN excluded.metadata_json
                WHEN json_valid(clipboard_items.metadata_json)
                     AND json_valid(excluded.metadata_json)
                    THEN json_patch(
                        CASE
                            WHEN excluded.kind IN ('text', 'link')
                                THEN json_remove(clipboard_items.metadata_json, '$.web')
                            ELSE clipboard_items.metadata_json
                        END,
                        excluded.metadata_json
                    )
                ELSE excluded.metadata_json
            END,
            deleted = 0,
            deleted_at_ms = NULL
         RETURNING id",
        params![
            item.id,
            kind_to_storage(item.kind),
            item.title,
            item.text_content,
            item.html_content,
            item.rtf_content,
            item.resource_path,
            item.preview_path,
            item.content_hash,
            item.source_app,
            size_bytes,
            item.created_at_ms,
            item.last_used_at_ms.unwrap_or(item.created_at_ms),
            item.is_favorite,
            item.icon_path,
            item.metadata_json,
        ],
        |row| row.get(0),
    )?;
    // Keep the derived `item_tags` index aligned with the metadata the upsert
    // actually stored (a conflict may have merged old tags via json_patch).
    // Without this, a duplicate or imported record carried tags in
    // `metadata_json` that `list_all_tags`/tag filtering never saw.
    sync_item_tags_from_metadata(connection, &id)?;
    Ok(id)
}

/// Adds non-empty tags to an object metadata snapshot without discarding other
/// metadata keys. Returns `None` when no tag is new.
pub(super) fn metadata_with_added_tags(
    metadata: Option<&str>,
    tags: &[String],
) -> Option<serde_json::Value> {
    let mut value = metadata
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    let mut existing: Vec<String> = value["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tag| tag.as_str().map(str::to_owned))
        .collect();
    let mut changed = false;
    for tag in tags {
        let tag = tag.trim();
        if !tag.is_empty() && !existing.iter().any(|old| old == tag) {
            existing.push(tag.to_owned());
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    value["tags"] = serde_json::json!(existing);
    Some(value)
}

/// Mirrors `metadata_json.tags` into the derived `item_tags` index for one row.
pub(super) fn sync_item_tags_from_metadata(
    connection: &rusqlite::Connection,
    id: &str,
) -> Result<(), StorageError> {
    let metadata: Option<Option<String>> = connection
        .query_row(
            "SELECT metadata_json FROM clipboard_items WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let tags = metadata
        .flatten()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
        .and_then(|value| value.get("tags").and_then(|tags| tags.as_array()).cloned())
        .unwrap_or_default();

    connection.execute("DELETE FROM item_tags WHERE item_id = ?1", [id])?;
    for tag in tags {
        let Some(tag) = tag.as_str().map(str::trim).filter(|tag| !tag.is_empty()) else {
            continue;
        };
        connection.execute(
            "INSERT OR IGNORE INTO item_tags (item_id, tag) VALUES (?1, ?2)",
            params![id, tag],
        )?;
    }
    Ok(())
}

/// Reports whether an item with the same `(kind, content_hash)` already
/// exists. Shared by the dedup checks of single and transactional saves.
pub(super) fn content_exists_on_connection(
    connection: &rusqlite::Connection,
    kind: ClipboardKind,
    content_hash: &str,
) -> Result<bool, StorageError> {
    Ok(connection.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM clipboard_items
            WHERE kind = ?1 AND content_hash = ?2
         )",
        params![kind_to_storage(kind), content_hash],
        |row| row.get::<_, bool>(0),
    )?)
}

/// Collects the `content_hash` column of one query. Used by the clipboard
/// clearing helpers that read the hashes a bulk delete is about to remove.
pub(super) fn query_content_hashes(
    connection: &rusqlite::Connection,
    sql: &str,
    params: impl Params,
) -> Result<Vec<String>, StorageError> {
    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map(params, |row| row.get(0))?;
    rows.collect::<Result<Vec<String>, _>>()
        .map_err(StorageError::from)
}

pub(super) fn query_kind_storage_stats(
    connection: &rusqlite::Connection,
    kind: ClipboardKind,
    scope: KindDeleteScope,
) -> Result<KindStorageStats, StorageError> {
    let (item_count, size_bytes): (i64, i64) = connection.query_row(
        "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0)
         FROM clipboard_items
         WHERE kind = ?1
           AND (?2 OR is_favorite = 0)
           AND (?3 OR deleted = 0)",
        params![
            kind_to_storage(kind),
            scope.include_favorites,
            scope.include_deleted,
        ],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;

    Ok(KindStorageStats {
        item_count: u64::try_from(item_count).map_err(|_| StorageError::InvalidStoredValue {
            field: "clipboard_items.count",
            value: item_count,
        })?,
        size_bytes: u64::try_from(size_bytes).map_err(|_| StorageError::InvalidStoredValue {
            field: "clipboard_items.size",
            value: size_bytes,
        })?,
    })
}

pub(super) fn delete_kind_records(
    connection: &mut rusqlite::Connection,
    kind: ClipboardKind,
    scope: KindDeleteScope,
    expected: Option<KindStorageStats>,
) -> Result<KindDeleteResult, StorageError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(expected) = expected {
        let current = query_kind_storage_stats(&transaction, kind, scope)?;
        if current != expected {
            return Err(StorageError::KindDeleteStatsChanged {
                expected_count: expected.item_count,
                expected_size: expected.size_bytes,
                actual_count: current.item_count,
                actual_size: current.size_bytes,
            });
        }
    }

    let mut statement = transaction.prepare(
        "DELETE FROM clipboard_items
         WHERE kind = ?1
           AND (?2 OR is_favorite = 0)
           AND (?3 OR deleted = 0)
         RETURNING id, size_bytes",
    )?;
    let deleted_rows = statement.query_map(
        params![
            kind_to_storage(kind),
            scope.include_favorites,
            scope.include_deleted,
        ],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
    )?;
    let mut stats = KindStorageStats::default();
    let mut deleted_ids = Vec::new();
    for deleted_row in deleted_rows {
        let (id, size_bytes) = deleted_row?;
        let size_bytes =
            u64::try_from(size_bytes).map_err(|_| StorageError::InvalidStoredValue {
                field: "clipboard_items.size",
                value: size_bytes,
            })?;
        stats.item_count =
            stats
                .item_count
                .checked_add(1)
                .ok_or(StorageError::ValueOutOfRange {
                    field: "clipboard_items.count",
                })?;
        stats.size_bytes =
            stats
                .size_bytes
                .checked_add(size_bytes)
                .ok_or(StorageError::ValueOutOfRange {
                    field: "clipboard_items.size",
                })?;
        deleted_ids.push(id);
    }
    drop(statement);
    transaction.commit()?;
    deleted_ids.sort_unstable();
    Ok(KindDeleteResult { stats, deleted_ids })
}

pub(super) struct StoredClipboardItem {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) title: String,
    pub(super) text_content: Option<String>,
    pub(super) html_content: Option<String>,
    pub(super) rtf_content: Option<String>,
    pub(super) resource_path: Option<String>,
    pub(super) preview_path: Option<String>,
    pub(super) content_hash: String,
    pub(super) source_app: Option<String>,
    pub(super) size_bytes: i64,
    pub(super) created_at_ms: i64,
    pub(super) last_used_at_ms: Option<i64>,
    pub(super) is_favorite: bool,
    pub(super) icon_path: Option<String>,
    pub(super) metadata_json: Option<String>,
}

impl StoredClipboardItem {
    pub(super) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            kind: row.get(1)?,
            title: row.get(2)?,
            text_content: row.get(3)?,
            html_content: row.get(4)?,
            rtf_content: row.get(5)?,
            resource_path: row.get(6)?,
            preview_path: row.get(7)?,
            content_hash: row.get(8)?,
            source_app: row.get(9)?,
            size_bytes: row.get(10)?,
            created_at_ms: row.get(11)?,
            last_used_at_ms: row.get(12)?,
            is_favorite: row.get(13)?,
            icon_path: row.get(14)?,
            metadata_json: row.get(15)?,
        })
    }
}

impl TryFrom<StoredClipboardItem> for ClipboardItem {
    type Error = StorageError;

    fn try_from(item: StoredClipboardItem) -> Result<Self, Self::Error> {
        Ok(Self {
            id: item.id,
            kind: kind_from_storage(&item.kind)?,
            title: item.title,
            text_content: item.text_content,
            html_content: item.html_content,
            rtf_content: item.rtf_content,
            resource_path: item.resource_path,
            preview_path: item.preview_path,
            content_hash: item.content_hash,
            source_app: item.source_app,
            size_bytes: u64::try_from(item.size_bytes).map_err(|_| {
                StorageError::InvalidStoredValue {
                    field: "size_bytes",
                    value: item.size_bytes,
                }
            })?,
            created_at_ms: item.created_at_ms,
            last_used_at_ms: item.last_used_at_ms,
            is_favorite: item.is_favorite,
            icon_path: item.icon_path,
            metadata_json: item.metadata_json,
        })
    }
}

pub(super) fn kind_to_storage(kind: ClipboardKind) -> &'static str {
    match kind {
        ClipboardKind::Text => "text",
        ClipboardKind::Link => "link",
        ClipboardKind::Image => "image",
        ClipboardKind::File => "file",
    }
}

pub(super) fn kind_from_storage(kind: &str) -> Result<ClipboardKind, StorageError> {
    match kind {
        "text" => Ok(ClipboardKind::Text),
        "link" => Ok(ClipboardKind::Link),
        "image" => Ok(ClipboardKind::Image),
        "file" => Ok(ClipboardKind::File),
        _ => Err(StorageError::InvalidClipboardKind(kind.to_owned())),
    }
}

/// Rewrites `metadata_json.tags` on every active record, replacing `target`
/// with `replacement` (or removing it when `replacement` is `None`), preserving
/// order and de-duplicating. Returns the number of records whose tags changed.
///
/// Runs in two passes on purpose: SQLite leaves the behaviour of updating a
/// table while a `SELECT` cursor over it is still stepping undefined, so all
/// rewrites are collected first and only applied after the read cursor is
/// closed.
pub(super) fn rewrite_item_tags(
    connection: &rusqlite::Connection,
    target: &str,
    replacement: Option<&str>,
) -> Result<u64, StorageError> {
    let mut pending: Vec<(String, String)> = Vec::new();
    {
        let mut statement = connection
            .prepare("SELECT id, metadata_json FROM clipboard_items WHERE deleted = 0")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;

        for row in rows {
            let (id, json) = row?;
            let Some(json) = json else { continue };
            let Ok(serde_json::Value::Object(object)) =
                serde_json::from_str::<serde_json::Value>(&json)
            else {
                continue;
            };
            let Some(serde_json::Value::Array(tags)) = object.get("tags") else {
                continue;
            };
            let contains = tags
                .iter()
                .filter_map(serde_json::Value::as_str)
                .any(|tag| tag.trim() == target);
            if !contains {
                continue;
            }

            let mut seen = std::collections::HashSet::new();
            let mut rewritten: Vec<serde_json::Value> = Vec::new();
            for tag in tags.iter().filter_map(serde_json::Value::as_str) {
                let trimmed = tag.trim();
                if trimmed == target {
                    if let Some(next) = replacement {
                        if next.is_empty() || !seen.insert(next.to_owned()) {
                            continue;
                        }
                        rewritten.push(serde_json::Value::String(next.to_owned()));
                    }
                    continue;
                }
                if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
                    rewritten.push(serde_json::Value::String(trimmed.to_owned()));
                }
            }

            let mut updated_object = object.clone();
            if rewritten.is_empty() {
                updated_object.remove("tags");
            } else {
                updated_object.insert("tags".to_owned(), serde_json::Value::Array(rewritten));
            }
            let updated_json =
                serde_json::to_string(&updated_object).map_err(StorageError::Json)?;
            pending.push((id, updated_json));
        }
    }

    let mut updated = 0u64;
    for (id, updated_json) in pending {
        connection.execute(
            "UPDATE clipboard_items SET metadata_json = ?2 WHERE id = ?1 AND deleted = 0",
            params![id, updated_json],
        )?;
        updated += 1;
    }
    Ok(updated)
}

pub(super) fn is_valid_tag_color(color: &str) -> bool {
    let bytes = color.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

pub(super) fn history_predicates(
    filter: &HistoryFilter,
) -> (Vec<String>, Vec<Box<dyn rusqlite::types::ToSql>>) {
    let mut conditions: Vec<String> = vec!["deleted = 0".to_owned()];
    let mut args: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    if let Some(kind) = filter.kind {
        conditions.push("kind = ?".to_owned());
        args.push(Box::new(kind_to_storage(kind)));
    }
    if filter.favorite_only {
        conditions.push("is_favorite = 1".to_owned());
    }
    if let Some(tag) = &filter.tag {
        conditions.push(
            "EXISTS (SELECT 1 FROM item_tags WHERE item_id = clipboard_items.id AND tag = ?)"
                .to_owned(),
        );
        args.push(Box::new(tag.clone()));
    }
    if let Some(app) = &filter.source_app {
        conditions.push("LOWER(TRIM(source_app)) = LOWER(TRIM(?))".to_owned());
        args.push(Box::new(app.clone()));
    }
    if let Some(from) = filter.date_from_ms {
        conditions.push("created_at_ms >= ?".to_owned());
        args.push(Box::new(from));
    }
    if let Some(to) = filter.date_to_ms {
        conditions.push("created_at_ms <= ?".to_owned());
        args.push(Box::new(to));
    }
    (conditions, args)
}
