//! The single `ClipboardRepository` implementation for `Database`.
//!
//! The trait itself is declared in `traits.rs`; Rust allows exactly one impl
//! block per trait/type pair, so the whole contract lives here. The bulk
//! restore/import funnels are in `transactions.rs`, and the shared free helpers
//! (`history_predicates`, `rewrite_item_tags`, `is_valid_tag_color`) are in
//! `helpers.rs`.

use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, TransactionBehavior, params, params_from_iter};

use super::{
    ClipboardRepository, HistoryFilter, ITEM_COLUMNS, ITEM_LOOKUP_CHUNK_SIZE, KindDeleteResult,
    KindDeleteScope, KindStorageStats, StorageFileReferences, StoredClipboardItem, TagInfo,
    TextItemMerge, TextItemUpdate, content_exists_on_connection, current_time_ms,
    delete_kind_records, history_predicates, is_valid_tag_color, kind_to_storage,
    metadata_with_added_tags, query_content_hashes, query_kind_storage_stats, rewrite_item_tags,
    sync_item_tags_from_metadata, unique_ids,
};
use crate::domain::{ClipboardItem, ClipboardKind};
use crate::storage::{Database, StorageError};

/// The moment a record was last seen, used by every lifecycle decision that
/// ages a record out (retention expiry, capacity eviction).
///
/// `created_at_ms` is the *original* capture time: the content-dedup upsert
/// keeps it frozen on purpose, because it doubles as the replication version
/// baseline, and only refreshes `last_used_at_ms` when the same content is
/// captured again. Judging age by `created_at_ms` alone therefore expired a
/// record the user had just copied again — it sat at the top of the history
/// and was hard-deleted by the next cleanup run, and it was the first
/// candidate evicted when the library exceeded its cap. `restore_deleted`
/// already refreshes `created_at_ms` for exactly this reason; the retention
/// and eviction queries now use the same "last activity" notion instead.
const LAST_ACTIVITY_SQL: &str = "MAX(created_at_ms, COALESCE(last_used_at_ms, created_at_ms))";

impl ClipboardRepository for Database {
    fn save_item(&self, item: &ClipboardItem) -> Result<String, StorageError> {
        self.save_item_with_result(item, |_, id| Ok(id))
    }

    fn content_exists(
        &self,
        kind: ClipboardKind,
        content_hash: &str,
    ) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            content_exists_on_connection(connection, kind, content_hash)
        })
    }

    fn find_id_by_content(
        &self,
        kind: ClipboardKind,
        content_hash: &str,
    ) -> Result<Option<String>, StorageError> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT id FROM clipboard_items WHERE kind = ?1 AND content_hash = ?2",
                    params![kind_to_storage(kind), content_hash],
                    |row| row.get::<_, String>(0),
                )
                .optional()?)
        })
    }

    fn content_is_deleted(
        &self,
        kind: ClipboardKind,
        content_hash: &str,
    ) -> Result<Option<bool>, StorageError> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT deleted FROM clipboard_items WHERE kind = ?1 AND content_hash = ?2",
                    params![kind_to_storage(kind), content_hash],
                    |row| row.get::<_, bool>(0),
                )
                .optional()?)
        })
    }

    fn update_text_item(&self, update: &TextItemUpdate<'_>) -> Result<bool, StorageError> {
        super::validate_clipboard_text(
            update.title,
            Some(update.text_content),
            update.html_content,
            update.rtf_content,
        )?;
        let size_bytes =
            i64::try_from(update.size_bytes).map_err(|_| StorageError::ValueOutOfRange {
                field: "size_bytes",
            })?;

        self.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE clipboard_items
                 SET kind = ?2,
                     title = ?3,
                     text_content = ?4,
                     content_hash = ?5,
                     size_bytes = ?6,
                     metadata_json = CASE WHEN ?7 IS NULL THEN metadata_json
                         ELSE json_set(
                             CASE WHEN json_valid(metadata_json) THEN
                                 CASE WHEN json_type(metadata_json) = 'object'
                                     THEN metadata_json ELSE '{}' END
                                 ELSE '{}' END,
                             '$.customTitle', json(?7)
                         ) END,
                     html_content = COALESCE(?8, html_content),
                     rtf_content = COALESCE(?9, rtf_content)
                 WHERE id = ?1
                   AND deleted = 0
                   AND kind IN ('text', 'link')",
                params![
                    update.id,
                    kind_to_storage(update.kind),
                    update.title,
                    update.text_content,
                    update.content_hash,
                    size_bytes,
                    // JSON booleans must remain booleans, not SQLite 0/1.
                    update
                        .custom_title
                        .map(|value| if value { "true" } else { "false" }),
                    update.html_content,
                    update.rtf_content,
                ],
            )?;
            Ok(changed == 1)
        })
    }

    fn merge_text_item(&self, merge: &TextItemMerge) -> Result<bool, StorageError> {
        if merge.survivor_id == merge.merged_id {
            return Err(StorageError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "text merge needs two different record ids",
            )));
        }

        self.with_connection(|connection| {
            // One immediate transaction for both steps: a concurrent capture
            // must never observe the edited row deleted while the survivor's
            // usage bump is still missing, and partial application on failure
            // must not leave the history without either row.
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;

            // The edited row must be active to merge. Its favorite flag (if
            // any) transfers to the survivor below — merging must not strand
            // favorite protection on the recycled row or drop it silently.
            let merged_state: Option<bool> = transaction
                .query_row(
                    "SELECT is_favorite FROM clipboard_items
                     WHERE id = ?1 AND deleted = 0",
                    [&merge.merged_id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(edited_is_favorite) = merged_state else {
                return Err(StorageError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "merged record is missing or already deleted",
                )));
            };

            // The unique key covers soft-deleted rows, so the collision
            // target may sit in the recycle bin; merging restores it first,
            // matching the capture-dedup resurrection rule.
            let survivor_exists: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM clipboard_items WHERE id = ?1)",
                [&merge.survivor_id],
                |row| row.get(0),
            )?;
            if !survivor_exists {
                return Err(StorageError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "surviving record is missing",
                )));
            }

            let now = current_time_ms();
            // Restore first so the recycle-bin view never shows a stale row
            // while its content has already merged elsewhere. The
            // `deleted = 1` guard makes this a no-op for an active survivor.
            transaction.execute(
                "UPDATE clipboard_items
                 SET deleted = 0, deleted_at_ms = NULL
                 WHERE id = ?1 AND deleted = 1",
                [&merge.survivor_id],
            )?;
            // Favorite transfer mirrors the capture upsert's
            // `is_favorite = MAX(old, new)`: the edited record disappears,
            // but its favorite protection moves onto the surviving content.
            let refreshed = transaction.execute(
                "UPDATE clipboard_items
                 SET last_used_at_ms = ?2,
                     is_favorite = CASE WHEN ?3 THEN 1 ELSE is_favorite END
                 WHERE id = ?1",
                params![&merge.survivor_id, now, edited_is_favorite],
            )? > 0;
            let merged = transaction.execute(
                "UPDATE clipboard_items
                 SET deleted = 1, deleted_at_ms = ?2
                 WHERE id = ?1 AND deleted = 0",
                params![&merge.merged_id, now],
            )? > 0;
            if !merged || !refreshed {
                return Err(StorageError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "text merge applied no rows",
                )));
            }
            transaction.commit()?;
            Ok(true)
        })
    }

    fn get_item(&self, id: &str) -> Result<Option<ClipboardItem>, StorageError> {
        self.with_connection(|connection| {
            let sql = format!("SELECT {ITEM_COLUMNS} FROM clipboard_items WHERE id = ?1");
            let stored_item = connection
                .query_row(&sql, [id], StoredClipboardItem::from_row)
                .optional()?;

            stored_item.map(TryInto::try_into).transpose()
        })
    }

    fn get_items_by_ids(&self, ids: &[String]) -> Result<Vec<ClipboardItem>, StorageError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }

        self.with_connection(|connection| {
            let mut items_by_id = HashMap::with_capacity(ids.len());
            for chunk in ids.chunks(ITEM_LOOKUP_CHUNK_SIZE) {
                let placeholders = (1..=chunk.len())
                    .map(|position| format!("?{position}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!(
                    "SELECT {ITEM_COLUMNS}
                     FROM clipboard_items
                     WHERE deleted = 0
                       AND id IN ({placeholders})"
                );
                let mut statement = connection.prepare(&sql)?;
                let stored_items = statement
                    .query_map(
                        params_from_iter(chunk.iter()),
                        StoredClipboardItem::from_row,
                    )?
                    .collect::<Result<Vec<_>, _>>()?;
                for stored_item in stored_items {
                    let item = ClipboardItem::try_from(stored_item)?;
                    items_by_id.insert(item.id.clone(), item);
                }
            }

            Ok(ids.iter().filter_map(|id| items_by_id.remove(id)).collect())
        })
    }

    fn list_recent(
        &self,
        limit: u32,
        offset: u32,
        filter: &HistoryFilter,
    ) -> Result<Vec<ClipboardItem>, StorageError> {
        self.with_connection(|connection| {
            let (mut conditions, mut args) = history_predicates(filter);
            // Both keys match the index: SQLite can seek straight to the
            // cursor instead of scanning the prefix or sorting the active set.
            // ID only breaks equal usage timestamps; creation is not a sort key.
            let mut limit_clause = "LIMIT ? OFFSET ?".to_owned();
            if let Some(cursor) = &filter.cursor {
                conditions.push("(last_used_at_ms, id) < (?, ?)".to_owned());
                args.push(Box::new(cursor.last_used_at_ms));
                args.push(Box::new(cursor.id.clone()));
                limit_clause = "LIMIT ?".to_owned();
            }
            args.push(Box::new(i64::from(limit)));
            if filter.cursor.is_none() {
                args.push(Box::new(i64::from(offset)));
            }

            let sql = format!(
                "SELECT {ITEM_COLUMNS}
                 FROM clipboard_items
                 WHERE {}
                 ORDER BY last_used_at_ms DESC, id DESC
                 {limit_clause}",
                conditions.join(" AND ")
            );
            let mut statement = connection.prepare_cached(&sql)?;
            let stored_items = statement
                .query_map(params_from_iter(args), StoredClipboardItem::from_row)?
                .collect::<Result<Vec<_>, _>>()?;

            stored_items.into_iter().map(TryInto::try_into).collect()
        })
    }

    fn list_deleted(&self, limit: u32, offset: u32) -> Result<Vec<ClipboardItem>, StorageError> {
        self.with_connection(|connection| {
            let sql = format!(
                "SELECT {ITEM_COLUMNS}
                 FROM clipboard_items
                 WHERE deleted = 1
                 ORDER BY COALESCE(deleted_at_ms, created_at_ms) DESC, created_at_ms DESC, id DESC
                 LIMIT ?1 OFFSET ?2"
            );
            let mut statement = connection.prepare_cached(&sql)?;
            let stored_items = statement
                .query_map(
                    params![i64::from(limit), i64::from(offset)],
                    StoredClipboardItem::from_row,
                )?
                .collect::<Result<Vec<_>, _>>()?;

            stored_items.into_iter().map(TryInto::try_into).collect()
        })
    }

    fn list_source_applications(&self) -> Result<Vec<String>, StorageError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare_cached(
                "SELECT MIN(TRIM(source_app))
                 FROM clipboard_items
                 WHERE source_app IS NOT NULL
                   AND TRIM(source_app) <> ''
                   AND deleted = 0
                 GROUP BY LOWER(TRIM(source_app))
                 ORDER BY LOWER(TRIM(source_app)) ASC",
            )?;

            let applications = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;

            Ok(applications)
        })
    }

    fn list_source_applications_with_icons(
        &self,
    ) -> Result<Vec<(String, Option<String>)>, StorageError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare_cached(
                "WITH ranked AS (
                    SELECT
                        TRIM(source_app) AS app,
                        LOWER(TRIM(source_app)) AS app_key,
                        icon_path,
                        ROW_NUMBER() OVER (
                            PARTITION BY LOWER(TRIM(source_app))
                            ORDER BY (icon_path IS NULL) ASC, created_at_ms DESC
                        ) AS rn
                    FROM clipboard_items
                    WHERE source_app IS NOT NULL
                      AND TRIM(source_app) <> ''
                      AND deleted = 0
                 )
                 SELECT MIN(app) AS app, MAX(CASE WHEN rn = 1 THEN icon_path END) AS icon
                 FROM ranked
                 GROUP BY app_key
                 ORDER BY LOWER(MIN(app)) ASC",
            )?;
            let apps = statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(apps)
        })
    }

    fn set_favorite(&self, id: &str, is_favorite: bool) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            // Favorites protect recycle-bin rows from expiry cleanup, so a
            // deleted row must not become favorited: it would pin invisible
            // data that cleanup can never remove.
            Ok(connection.execute(
                "UPDATE clipboard_items SET is_favorite = ?2 WHERE id = ?1 AND deleted = 0",
                params![id, is_favorite],
            )? > 0)
        })
    }

    fn set_last_used(&self, id: &str) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE clipboard_items SET last_used_at_ms = ?2 WHERE id = ?1",
                params![id, current_time_ms()],
            )? > 0)
        })
    }

    fn set_tags(&self, id: &str, tags: &[String]) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            // Read and write the same row inside one transaction so a
            // concurrent capture upsert (which owns a different connection)
            // cannot slip between the snapshot and the update and be lost.
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing: Option<Option<String>> = transaction
                .query_row(
                    "SELECT metadata_json FROM clipboard_items WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(metadata_json) = existing else {
                return Ok(false);
            };

            let mut object: serde_json::Value = metadata_json
                .as_deref()
                .and_then(|json| serde_json::from_str(json).ok())
                .filter(serde_json::Value::is_object)
                .unwrap_or_else(|| serde_json::Value::Object(Default::default()));

            let mut seen = std::collections::HashSet::new();
            let dedup: Vec<String> = tags
                .iter()
                .map(|tag| tag.trim().to_owned())
                .filter(|tag| !tag.is_empty() && seen.insert(tag.clone()))
                .collect();

            if let serde_json::Value::Object(map) = &mut object {
                if dedup.is_empty() {
                    map.remove("tags");
                } else {
                    map.insert(
                        "tags".to_owned(),
                        serde_json::Value::Array(
                            dedup
                                .iter()
                                .cloned()
                                .map(serde_json::Value::String)
                                .collect(),
                        ),
                    );
                }
            }
            let updated = object.to_string();

            let changed = transaction.execute(
                "UPDATE clipboard_items SET metadata_json = ?2 WHERE id = ?1 AND deleted = 0",
                params![id, updated],
            )? > 0;
            if changed {
                transaction.execute("DELETE FROM item_tags WHERE item_id = ?1", [id])?;
                for tag in &dedup {
                    transaction.execute(
                        "INSERT OR IGNORE INTO item_tags (item_id, tag) VALUES (?1, ?2)",
                        params![id, tag],
                    )?;
                }
            }
            transaction.commit()?;
            Ok(changed)
        })
    }

    fn add_tags_batch(&self, ids: &[String], tags: &[String]) -> Result<bool, StorageError> {
        let ids = unique_ids(ids);
        let mut seen = HashSet::new();
        let tags: Vec<String> = tags
            .iter()
            .map(|tag| tag.trim().to_owned())
            .filter(|tag| !tag.is_empty() && seen.insert(tag.clone()))
            .collect();
        if ids.is_empty() || tags.is_empty() {
            return Ok(false);
        }

        self.with_connection(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let placeholders: Vec<String> = ids
                .iter()
                .enumerate()
                .map(|(index, _)| format!("?{}", index + 1))
                .collect();
            let where_clause = format!("id IN ({})", placeholders.join(", "));
            let count: i64 = transaction.query_row(
                &format!(
                    "SELECT COUNT(*) FROM clipboard_items WHERE {where_clause} AND deleted = 0"
                ),
                params_from_iter(ids.iter().map(|id| id.as_str())),
                |row| row.get(0),
            )?;
            if (count as usize) < ids.len() {
                return Ok(false);
            }

            for id in &ids {
                let metadata: Option<Option<String>> = transaction
                    .query_row(
                        "SELECT metadata_json FROM clipboard_items WHERE id = ?1 AND deleted = 0",
                        [id],
                        |row| row.get(0),
                    )
                    .optional()?;
                let Some(metadata_json) = metadata else {
                    return Ok(false);
                };
                let Some(updated) = metadata_with_added_tags(metadata_json.as_deref(), &tags)
                else {
                    continue;
                };
                transaction.execute(
                    "UPDATE clipboard_items SET metadata_json = ?2 WHERE id = ?1 AND deleted = 0",
                    params![id, updated.to_string()],
                )?;
                sync_item_tags_from_metadata(&transaction, id)?;
            }
            transaction.commit()?;
            Ok(true)
        })
    }

    fn set_code_language(&self, id: &str, language: Option<&str>) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            // Same read-modify-write transaction discipline as `set_tags`: a
            // concurrent capture upsert owns a different connection and must
            // not slip between the metadata snapshot and the update.
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing: Option<Option<String>> = transaction
                .query_row(
                    "SELECT metadata_json FROM clipboard_items WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(metadata_json) = existing else {
                return Ok(false);
            };

            let mut object: serde_json::Value = metadata_json
                .as_deref()
                .and_then(|json| serde_json::from_str(json).ok())
                .filter(serde_json::Value::is_object)
                .unwrap_or_else(|| serde_json::Value::Object(Default::default()));

            if let serde_json::Value::Object(map) = &mut object {
                match language.map(str::trim).filter(|value| !value.is_empty()) {
                    None => {
                        map.remove("codeLanguage");
                    }
                    Some(validated) => {
                        map.insert(
                            "codeLanguage".to_owned(),
                            serde_json::Value::String(validated.to_owned()),
                        );
                    }
                }
            }
            let updated = object.to_string();

            let changed = transaction.execute(
                "UPDATE clipboard_items SET metadata_json = ?2 WHERE id = ?1 AND deleted = 0",
                params![id, updated],
            )? > 0;
            transaction.commit()?;
            Ok(changed)
        })
    }

    fn list_all_tags(&self) -> Result<Vec<TagInfo>, StorageError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT it.tag, COUNT(*)
                 FROM item_tags it
                 JOIN clipboard_items ci ON ci.id = it.item_id
                 WHERE ci.deleted = 0
                 GROUP BY it.tag",
            )?;
            let mut counts: std::collections::BTreeMap<String, u64> =
                std::collections::BTreeMap::new();
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (tag, count) = row?;
                counts.insert(tag, count as u64);
            }

            let mut colors: HashMap<String, String> = HashMap::new();
            let mut color_statement = connection.prepare("SELECT name, color FROM tags")?;
            let color_rows = color_statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for (name, color) in color_rows.flatten() {
                colors.insert(name, color);
            }

            Ok(counts
                .into_iter()
                .map(|(name, count)| TagInfo {
                    name: name.clone(),
                    count,
                    color: colors.get(&name).cloned().unwrap_or_default(),
                })
                .collect())
        })
    }

    fn list_active_tag_colors(&self) -> Result<Vec<(String, String)>, StorageError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT tags.name, tags.color
                 FROM tags
                 WHERE tags.color != ''
                   AND EXISTS (
                       SELECT 1
                       FROM item_tags
                       JOIN clipboard_items ON clipboard_items.id = item_tags.item_id
                       WHERE item_tags.tag = tags.name
                         AND clipboard_items.deleted = 0
                   )
                 ORDER BY tags.name",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut colors = Vec::new();
            for row in rows {
                colors.push(row?);
            }
            Ok(colors)
        })
    }

    fn rename_tag(&self, old: &str, new: &str) -> Result<u64, StorageError> {
        let old = old.trim();
        let new = new.trim();
        if old.is_empty() || new.is_empty() || old == new {
            return Ok(0);
        }
        self.with_connection(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let updated = rewrite_item_tags(&transaction, old, Some(new))?;

            // Migrate the registry color, preferring an explicit new-name row.
            let old_color: Option<String> = transaction
                .query_row("SELECT color FROM tags WHERE name = ?1", [old], |row| {
                    row.get(0)
                })
                .optional()?;
            if let Some(color) = old_color {
                // Prefer an explicit new-name registry row: only carry the old
                // tag's color when `new` has none. `DO UPDATE SET color =
                // excluded.color` would overwrite the destination's own color.
                transaction.execute(
                    "INSERT INTO tags (name, color) VALUES (?1, ?2)
                     ON CONFLICT(name) DO NOTHING",
                    params![new, color],
                )?;
                transaction.execute("DELETE FROM tags WHERE name = ?1", [old])?;
            }

            // Sync the derived index. Restrict to active items so deleted rows
            // keep the old tag in both `metadata_json` and `item_tags`,
            // mirroring `rewrite_item_tags`, which never rewrites deleted rows.
            // Drop colliding rows first so an item already carrying `new` cannot
            // break the (item_id, tag) primary key during the rename.
            transaction.execute(
                "DELETE FROM item_tags
                 WHERE tag = ?1
                   AND item_id IN (
                       SELECT item_id FROM item_tags
                       WHERE tag = ?2
                         AND item_id IN (SELECT id FROM clipboard_items WHERE deleted = 0)
                   )",
                params![old, new],
            )?;
            transaction.execute(
                "UPDATE item_tags SET tag = ?2
                 WHERE tag = ?1
                   AND item_id IN (SELECT id FROM clipboard_items WHERE deleted = 0)",
                params![old, new],
            )?;

            transaction.commit()?;
            Ok(updated)
        })
    }

    fn delete_tag(&self, name: &str) -> Result<u64, StorageError> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(0);
        }
        self.with_connection(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let updated = rewrite_item_tags(&transaction, name, None)?;
            transaction.execute("DELETE FROM tags WHERE name = ?1", [name])?;
            transaction.execute(
                "DELETE FROM item_tags
                 WHERE tag = ?1
                   AND item_id IN (SELECT id FROM clipboard_items WHERE deleted = 0)",
                [name],
            )?;
            transaction.commit()?;
            Ok(updated)
        })
    }

    fn set_tag_color(&self, name: &str, color: &str) -> Result<bool, StorageError> {
        let name = name.trim();
        let color = color.trim();
        if name.is_empty() {
            return Ok(false);
        }
        if !color.is_empty() && !is_valid_tag_color(color) {
            return Ok(false);
        }
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO tags (name, color) VALUES (?1, ?2)
                 ON CONFLICT(name) DO UPDATE SET color = excluded.color",
                params![name, color],
            )?;
            Ok(true)
        })
    }

    fn set_favorite_batch(&self, ids: &[String], is_favorite: bool) -> Result<bool, StorageError> {
        let ids = unique_ids(ids);
        if ids.is_empty() {
            return Ok(false);
        }

        self.with_connection(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;

            let placeholders: Vec<String> = ids
                .iter()
                .enumerate()
                .map(|(i, _)| format!("?{}", i + 1))
                .collect();
            let where_clause = format!("id IN ({})", placeholders.join(", "));
            let count: i64 = transaction.query_row(
                &format!(
                    "SELECT COUNT(*) FROM clipboard_items WHERE {where_clause} AND deleted = 0"
                ),
                params_from_iter(ids.iter().map(|id| id.as_str())),
                |row| row.get(0),
            )?;
            if (count as usize) < ids.len() {
                return Ok(false);
            }

            let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = ids
                .iter()
                .map(|id| Box::new(id.clone()) as Box<dyn rusqlite::types::ToSql>)
                .collect();
            params.push(Box::new(is_favorite));
            let fav_pos = ids.len() + 1;
            let set_clause = format!("is_favorite = ?{fav_pos}");
            transaction.execute(
                &format!(
                    "UPDATE clipboard_items SET {set_clause} WHERE {where_clause} AND deleted = 0"
                ),
                params_from_iter(params.iter().map(|p| p.as_ref())),
            )?;

            transaction.commit()?;
            Ok(true)
        })
    }

    fn delete_item(&self, id: &str) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            // Guard and delete must share one Immediate transaction: other
            // workers hold their own connections, so two separate autocommit
            // statements would let a concurrent `set_favorite` slip in
            // between the check and the delete and hard-delete a favorite.
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let is_favorite = transaction
                .query_row(
                    "SELECT is_favorite FROM clipboard_items WHERE id = ?1",
                    [id],
                    |row| row.get::<_, bool>(0),
                )
                .optional()?;

            if is_favorite == Some(true) {
                return Err(StorageError::FavoriteMustBeRemoved(id.to_owned()));
            }

            let deleted =
                transaction.execute("DELETE FROM clipboard_items WHERE id = ?1", [id])? > 0;
            transaction.commit()?;
            Ok(deleted)
        })
    }

    fn item_count(&self) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM clipboard_items WHERE deleted = 0",
                [],
                |row| row.get(0),
            )?;

            u64::try_from(count).map_err(|_| StorageError::InvalidStoredValue {
                field: "clipboard_items.count",
                value: count,
            })
        })
    }

    fn evictable_item_count(&self) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM clipboard_items WHERE deleted = 0 AND is_favorite = 0",
                [],
                |row| row.get(0),
            )?;

            u64::try_from(count).map_err(|_| StorageError::InvalidStoredValue {
                field: "clipboard_items.count",
                value: count,
            })
        })
    }

    fn delete_older_than(&self, days: u32) -> Result<Vec<String>, StorageError> {
        if days == 0 {
            return Ok(Vec::new());
        }
        self.with_connection(|connection| {
            let cutoff_ms = current_time_ms() - i64::from(days) * 86_400_000;
            let mut statement = connection.prepare(&format!(
                "DELETE FROM clipboard_items
                 WHERE is_favorite = 0
                   AND deleted = 0
                   AND {LAST_ACTIVITY_SQL} < ?1
                 RETURNING id"
            ))?;
            let rows = statement.query_map([cutoff_ms], |row| row.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<String>, _>>()?)
        })
    }

    fn enforce_capacity_limit(&self, max_items: u64) -> Result<Vec<String>, StorageError> {
        if max_items == 0 {
            return Ok(Vec::new());
        }
        self.with_connection(|connection| {
            // The COUNT and the DELETE must share one Immediate transaction. The
            // scheduled cleanup worker and the manual command run on separate
            // `Database` instances with their own connections, so two autocommit
            // statements let both read the same pre-trim count and each delete
            // the full excess — twice the configured eviction.
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Count only evictable rows: favorites are protected from the
            // DELETE below, so counting them would report a phantom excess
            // (and spin every cleanup tick) when the library is all-favorite.
            let count: i64 = transaction.query_row(
                "SELECT COUNT(*) FROM clipboard_items WHERE deleted = 0 AND is_favorite = 0",
                [],
                |row| row.get(0),
            )?;
            if count <= max_items as i64 {
                return Ok(Vec::new());
            }
            let excess = count - max_items as i64;
            let ids = {
                let mut statement = transaction.prepare(&format!(
                    "DELETE FROM clipboard_items WHERE id IN (
                     SELECT id FROM clipboard_items
                     WHERE is_favorite = 0 AND deleted = 0
                     ORDER BY {LAST_ACTIVITY_SQL} ASC
                     LIMIT ?1
                 ) RETURNING id"
                ))?;
                let rows = statement.query_map([excess], |row| row.get::<_, String>(0))?;
                rows.collect::<Result<Vec<String>, _>>()?
            };
            transaction.commit()?;
            Ok(ids)
        })
    }

    fn soft_delete(&self, id: &str) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            // Same Immediate-transaction guard as `delete_item` and
            // `soft_delete_batch`: the favorite check and the UPDATE must
            // observe one consistent snapshot.
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let is_favorite = transaction
                .query_row(
                    "SELECT is_favorite FROM clipboard_items WHERE id = ?1 AND deleted = 0",
                    [id],
                    |row| row.get::<_, bool>(0),
                )
                .optional()?;

            if is_favorite == Some(true) {
                return Err(StorageError::FavoriteMustBeRemoved(id.to_owned()));
            }

            let now = current_time_ms();
            let deleted = transaction.execute(
                "UPDATE clipboard_items SET deleted = 1, deleted_at_ms = ?2 WHERE id = ?1 AND deleted = 0",
                params![id, now],
            )? > 0;
            transaction.commit()?;
            Ok(deleted)
        })
    }

    fn soft_delete_batch(&self, ids: &[String]) -> Result<bool, StorageError> {
        let ids = unique_ids(ids);
        if ids.is_empty() {
            return Ok(false);
        }

        self.with_connection(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut active_ids = Vec::with_capacity(ids.len());

            // Validate first so a favorite never causes a partially deleted
            // batch. Missing ids are reported as a normal false result, just
            // like the single-record command reports `false` for a miss.
            for id in &ids {
                let state = transaction
                    .query_row(
                        "SELECT is_favorite, deleted
                         FROM clipboard_items
                         WHERE id = ?1",
                        [id],
                        |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?)),
                    )
                    .optional()?;

                let Some((is_favorite, deleted)) = state else {
                    return Ok(false);
                };

                if !deleted {
                    if is_favorite {
                        return Err(StorageError::FavoriteMustBeRemoved(id.clone()));
                    }
                    active_ids.push(id);
                }
            }

            if active_ids.is_empty() {
                return Ok(false);
            }

            let now = current_time_ms();
            for id in active_ids {
                transaction.execute(
                    "UPDATE clipboard_items
                     SET deleted = 1, deleted_at_ms = ?2
                     WHERE id = ?1 AND deleted = 0",
                    params![id, now],
                )?;
            }

            transaction.commit()?;
            Ok(true)
        })
    }

    fn restore_deleted(&self, id: &str) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            // The `clipboard_items_search_update` trigger already enqueues the
            // upsert event for the restored row, so no explicit outbox insert
            // is needed here.
            // Refreshing `created_at_ms` on restore is deliberate: the
            // retention cleanup hard-deletes non-favorite active rows whose
            // `created_at_ms` is older than the retention window, so a
            // restored old record would be silently purged within the hour.
            // The restore moment becomes the new retention baseline (and the
            // row resurfaces at the top of history, matching user intent).
            let affected = connection.execute(
                "UPDATE clipboard_items
                 SET deleted = 0, deleted_at_ms = NULL, created_at_ms = ?2, last_used_at_ms = ?2
                 WHERE id = ?1 AND deleted = 1",
                params![id, current_time_ms()],
            )?;
            Ok(affected > 0)
        })
    }

    fn restore_deleted_batch(&self, ids: &[String]) -> Result<bool, StorageError> {
        let ids = unique_ids(ids);
        if ids.is_empty() {
            return Ok(false);
        }

        self.with_connection(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for id in &ids {
                let exists = transaction
                    .query_row(
                        "SELECT 1 FROM clipboard_items WHERE id = ?1 AND deleted = 1",
                        [id],
                        |row| row.get::<_, i64>(0),
                    )
                    .optional()?;
                if exists.is_none() {
                    return Ok(false);
                }
            }

            // Same retention-baseline refresh as `restore_deleted`: without it
            // the scheduled cleanup would hard-delete restored old records.
            let restored_at = current_time_ms();
            for id in &ids {
                transaction.execute(
                    "UPDATE clipboard_items
                     SET deleted = 0, deleted_at_ms = NULL, created_at_ms = ?2, last_used_at_ms = ?2
                     WHERE id = ?1 AND deleted = 1",
                    params![id, restored_at],
                )?;
            }
            transaction.commit()?;
            Ok(true)
        })
    }

    fn permanently_delete(&self, id: &str) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            Ok(connection.execute(
                "DELETE FROM clipboard_items WHERE id = ?1 AND deleted = 1",
                [id],
            )? > 0)
        })
    }

    fn permanently_delete_batch(&self, ids: &[String]) -> Result<bool, StorageError> {
        let ids = unique_ids(ids);
        if ids.is_empty() {
            return Ok(false);
        }

        self.with_connection(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for id in &ids {
                let exists = transaction
                    .query_row(
                        "SELECT 1 FROM clipboard_items WHERE id = ?1 AND deleted = 1",
                        [id],
                        |row| row.get::<_, i64>(0),
                    )
                    .optional()?;
                if exists.is_none() {
                    return Ok(false);
                }
            }

            for id in &ids {
                transaction.execute(
                    "DELETE FROM clipboard_items WHERE id = ?1 AND deleted = 1",
                    [id],
                )?;
            }
            transaction.commit()?;
            Ok(true)
        })
    }

    fn permanently_delete_expired(&self, days: u32) -> Result<Vec<String>, StorageError> {
        if days == 0 {
            return Ok(Vec::new());
        }
        self.with_connection(|connection| {
            let cutoff_ms = current_time_ms() - i64::from(days) * 86_400_000;
            // Legacy rows can carry deleted = 1 with a NULL timestamp; treat
            // them as expired rather than letting them live forever.
            // Favorites stay protected like every other cleanup path: a record
            // the user explicitly favorited inside the recycle bin must not be
            // hard-deleted by expiry.
            let mut statement = connection.prepare(
                "DELETE FROM clipboard_items
                 WHERE deleted = 1
                   AND is_favorite = 0
                   AND (deleted_at_ms IS NULL OR deleted_at_ms < ?1)
                 RETURNING id",
            )?;
            let rows = statement.query_map([cutoff_ms], |row| row.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<String>, _>>()?)
        })
    }

    fn clear_all_non_favorite_items(&self) -> Result<Vec<String>, StorageError> {
        self.with_connection(|connection| {
            let tx = connection.transaction()?;
            let ids = {
                let mut statement = tx.prepare(
                    "UPDATE clipboard_items
                     SET deleted = 1, deleted_at_ms = ?1
                     WHERE is_favorite = 0 AND deleted = 0 RETURNING id",
                )?;
                let rows = statement.query_map([current_time_ms()], |row| row.get(0))?;
                rows.collect::<Result<Vec<String>, _>>()?
            };
            tx.commit()?;
            Ok(ids)
        })
    }

    fn delete_all_non_favorite_items(&self) -> Result<Vec<String>, StorageError> {
        self.with_connection(|connection| {
            let tx = connection.transaction()?;
            // The delete trigger queues the search-index removal and the OCR
            // foreign-key cascade for every row, exactly like a single
            // permanent delete; favorites stay in the history.
            let ids = {
                let mut statement = tx.prepare(
                    "DELETE FROM clipboard_items
                     WHERE is_favorite = 0 AND deleted = 0 RETURNING id",
                )?;
                let rows = statement.query_map([], |row| row.get(0))?;
                rows.collect::<Result<Vec<String>, _>>()?
            };
            tx.commit()?;
            Ok(ids)
        })
    }

    fn empty_recycle_bin(&self) -> Result<Vec<String>, StorageError> {
        self.with_connection(|connection| {
            let tx = connection.transaction()?;
            // Recycled favorites are removed too: the recycle bin is an
            // explicit permanent-deletion surface, and manual permanent
            // delete of a recycled favorite is already allowed.
            let ids = {
                let mut statement =
                    tx.prepare("DELETE FROM clipboard_items WHERE deleted = 1 RETURNING id")?;
                let rows = statement.query_map([], |row| row.get(0))?;
                rows.collect::<Result<Vec<String>, _>>()?
            };
            tx.commit()?;
            Ok(ids)
        })
    }

    fn active_non_favorite_content_hashes(&self) -> Result<Vec<String>, StorageError> {
        self.with_connection(|connection| {
            query_content_hashes(
                connection,
                "SELECT content_hash FROM clipboard_items WHERE is_favorite = 0 AND deleted = 0",
                [],
            )
        })
    }

    fn deleted_content_hashes(&self) -> Result<Vec<String>, StorageError> {
        self.with_connection(|connection| {
            query_content_hashes(
                connection,
                "SELECT content_hash FROM clipboard_items WHERE deleted = 1",
                [],
            )
        })
    }

    fn kind_content_hashes(
        &self,
        kind: ClipboardKind,
        scope: KindDeleteScope,
    ) -> Result<Vec<String>, StorageError> {
        self.with_connection(|connection| {
            query_content_hashes(
                connection,
                "SELECT content_hash FROM clipboard_items
                 WHERE kind = ?1
                   AND (?2 OR is_favorite = 0)
                   AND (?3 OR deleted = 0)",
                params![
                    kind_to_storage(kind),
                    scope.include_favorites,
                    scope.include_deleted,
                ],
            )
        })
    }

    fn count_by_kind(&self, kind: &str) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM clipboard_items WHERE kind = ?1 AND deleted = 0",
                [kind],
                |row| row.get(0),
            )?;
            u64::try_from(count).map_err(|_| StorageError::InvalidStoredValue {
                field: "clipboard_items.count",
                value: count,
            })
        })
    }

    fn size_by_kind(&self, kind: &str) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let total: i64 = connection.query_row(
                "SELECT COALESCE(SUM(size_bytes), 0) FROM clipboard_items WHERE kind = ?1 AND deleted = 0",
                [kind],
                |row| row.get(0),
            )?;
            u64::try_from(total).map_err(|_| StorageError::InvalidStoredValue {
                field: "clipboard_items.size",
                value: total,
            })
        })
    }

    fn kind_storage_stats(
        &self,
        kind: ClipboardKind,
        scope: KindDeleteScope,
    ) -> Result<KindStorageStats, StorageError> {
        self.with_connection(|connection| query_kind_storage_stats(connection, kind, scope))
    }

    fn permanently_delete_by_kind(
        &self,
        kind: ClipboardKind,
        scope: KindDeleteScope,
    ) -> Result<KindDeleteResult, StorageError> {
        self.with_connection(|connection| delete_kind_records(connection, kind, scope, None))
    }

    fn permanently_delete_by_kind_if_stats_match(
        &self,
        kind: ClipboardKind,
        scope: KindDeleteScope,
        expected: KindStorageStats,
    ) -> Result<KindDeleteResult, StorageError> {
        self.with_connection(|connection| {
            delete_kind_records(connection, kind, scope, Some(expected))
        })
    }

    fn list_storage_file_references(&self) -> Result<StorageFileReferences, StorageError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT 'resource', resource_path
                 FROM clipboard_items
                 WHERE resource_path IS NOT NULL
                 UNION ALL
                 SELECT 'preview', preview_path
                 FROM clipboard_items
                 WHERE preview_path IS NOT NULL
                 UNION ALL
                 SELECT 'icon', icon_path
                 FROM clipboard_items
                 WHERE icon_path IS NOT NULL",
            )?;
            let references = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut paths = StorageFileReferences::default();
            for reference in references {
                let (kind, path) = reference?;
                match kind.as_str() {
                    "resource" => paths.resource_paths.push(path),
                    "preview" => paths.preview_paths.push(path),
                    "icon" => paths.icon_paths.push(path),
                    // The discriminator is a SQL literal, so this is only
                    // reachable if the query changes; skip instead of panicking.
                    _ => continue,
                }
            }

            let mut file_paths = connection.prepare(
                "SELECT text_content
                 FROM clipboard_items
                 WHERE kind = 'file'
                   AND text_content IS NOT NULL",
            )?;
            let file_paths = file_paths.query_map([], |row| row.get::<_, String>(0))?;
            for stored_paths in file_paths {
                if let Ok(stored_paths) = serde_json::from_str::<Vec<String>>(&stored_paths?) {
                    paths.resource_paths.extend(
                        stored_paths
                            .into_iter()
                            .filter(|path| !path.trim().is_empty()),
                    );
                }
            }

            let mut metadata = connection.prepare(
                "SELECT metadata_json FROM clipboard_items WHERE metadata_json IS NOT NULL",
            )?;
            for stored in metadata.query_map([], |row| row.get::<_, String>(0))? {
                paths.resource_paths.extend(
                    crate::content::resource_metadata::metadata_resource_references(&stored?)?,
                );
            }
            Ok(paths)
        })
    }

    fn resource_reference_count(&self, path: &str, exclude_id: &str) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT kind, resource_path, preview_path, text_content, metadata_json FROM clipboard_items WHERE id <> ?1"
            )?;
            let mut rows = statement.query([exclude_id])?;
            let mut count = 0;
            while let Some(row) = rows.next()? {
                let kind: String = row.get(0)?;
                let resource: Option<String> = row.get(1)?;
                let preview: Option<String> = row.get(2)?;
                let text: Option<String> = row.get(3)?;
                let metadata: Option<String> = row.get(4)?;
                let file_paths = if kind == "file" {
                    text.as_deref().and_then(|text| serde_json::from_str::<Vec<String>>(text).ok()).unwrap_or_default()
                } else { Vec::new() };
                let metadata_paths = metadata.as_deref()
                    .map(crate::content::resource_metadata::metadata_resource_references)
                    .transpose()?.unwrap_or_default();
                if resource.as_deref() == Some(path) || preview.as_deref() == Some(path)
                    || file_paths.iter().any(|p| p == path) || metadata_paths.iter().any(|p| p == path) {
                    count += 1;
                }
            }
            Ok(count)
        })
    }

    fn latest_file_record_referencing_storage(
        &self,
        storage_path: &str,
        exclude_id: &str,
    ) -> Result<Option<ClipboardItem>, StorageError> {
        self.with_connection(|connection| {
            let sql = format!(
                "SELECT {ITEM_COLUMNS}
                 FROM clipboard_items
                 WHERE kind = 'file'
                   AND deleted = 0
                   AND id <> ?1
                   AND EXISTS (
                       SELECT 1
                       FROM json_each(CASE WHEN json_valid(clipboard_items.metadata_json) THEN clipboard_items.metadata_json ELSE '{{}}' END, '$.files') AS f
                       WHERE json_extract(CASE WHEN f.type = 'object' THEN f.value ELSE '{{}}' END, '$.storagePath') = ?2
                   )
                 ORDER BY created_at_ms DESC
                 LIMIT 1"
            );
            let stored_item = connection
                .query_row(
                    &sql,
                    params![exclude_id, storage_path],
                    StoredClipboardItem::from_row,
                )
                .optional()?;

            stored_item.map(TryInto::try_into).transpose()
        })
    }
}

impl Database {
    /// Reads only IDs for combined search filters, before Tantivy top-k selection.
    pub fn search_filter_ids(&self, filter: &HistoryFilter) -> Result<Vec<String>, StorageError> {
        self.with_connection(|connection| {
            let (conditions, args) = history_predicates(filter);
            let sql = format!(
                "SELECT id FROM clipboard_items WHERE {}",
                conditions.join(" AND ")
            );
            let mut statement = connection.prepare_cached(&sql)?;
            let ids = statement
                .query_map(params_from_iter(args), |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            Ok(ids)
        })
    }
}
