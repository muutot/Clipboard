//! Write path for the preview build's **own** clipboard database.
//!
//! ADR-06: the preview never writes the released app's database. This store lives under the
//! preview data root and is created on demand. Its semantics mirror the essential parts of the
//! released repository (`src-tauri/src/storage/repository/helpers.rs` and `delete.rs`) so M2's
//! behavior comparison is meaningful:
//!
//! - text/link captures dedup on `(kind, content_hash)`; a re-capture revives a soft-deleted row,
//!   freezes `created_at_ms` and records the reuse as `last_used_at_ms`, and keeps a custom title;
//! - deletion is soft (`deleted = 1`), restoration clears it, and neither destroys content;
//!   [`WriteStore::delete_permanently`] and [`WriteStore::empty_recycle_bin`] are the explicit
//!   hard-delete escapes (发布版"直接删除"/"彻底删除"/"清空回收站"), cascading `item_tags`;
//! - favorites are monotonic on dedup (`MAX`), and explicit un-favorite still works;
//! - tags live in `item_tags` and in `metadata_json`, kept in sync;
//! - retention/capacity cleanup mirrors the release and **hard-deletes** active non-favorite
//!   rows by last activity; favorites and the recycle bin are never touched.

use std::path::Path;

use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// Format version of the `export_all` JSON document. Bump when the top-level shape changes.
pub const EXPORT_SCHEMA_VERSION: u32 = 1;

/// Human-readable product marker stored in the export document.
const EXPORT_FORMAT: &str = "clipboard-rune-preview";

/// Last-activity timestamp used by retention cleanup. Mirrors `LAST_ACTIVITY_SQL` in
/// `src-tauri/src/storage/repository/impls.rs`: `created_at_ms` is frozen on dedup, so age must be
/// judged from the more recent of creation and last use, or a re-captured row ages out prematurely.
const LAST_ACTIVITY_SQL: &str = "MAX(created_at_ms, COALESCE(last_used_at_ms, created_at_ms))";

/// Read-only snapshot counts for the preview database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StoreStats {
    /// All rows, including soft-deleted ones.
    pub total_items: i64,
    /// Rows with `deleted = 1` (recycle bin).
    pub deleted_items: i64,
    /// Live rows flagged as favorite.
    pub favorite_items: i64,
    /// Sum of `size_bytes` over all rows.
    pub total_bytes: i64,
}

/// Database path under the preview data root.
const DATABASE_RELATIVE_PATH: &str = "storage/database/clipboard.sqlite3";

/// One row's lifecycle summary, returned by write operations so the UI can refresh by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOutcome {
    pub id: String,
    pub inserted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    Open(String, String),
    Schema(String),
    Invalid(String),
    Query(String),
    Missing(String),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open(path, reason) => write!(f, "cannot open {path}: {reason}"),
            Self::Schema(reason) => write!(f, "schema setup failed: {reason}"),
            Self::Invalid(reason) => write!(f, "invalid input: {reason}"),
            Self::Query(reason) => write!(f, "write failed: {reason}"),
            Self::Missing(id) => write!(f, "no live item {id}"),
        }
    }
}

impl std::error::Error for WriteError {}

/// A writable handle to the preview's own database. Keeps one connection for the session; the
/// released app's files are never opened here.
#[derive(Debug)]
pub struct WriteStore {
    connection: Mutex<Connection>,
}

impl WriteStore {
    /// Opens (or creates) the preview database under `data_root`.
    pub fn open(data_root: &Path) -> Result<Self, WriteError> {
        let path = data_root.join(DATABASE_RELATIVE_PATH);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                WriteError::Open(parent.display().to_string(), error.to_string())
            })?;
        }
        let connection = Connection::open(&path)
            .map_err(|error| WriteError::Open(path.display().to_string(), error.to_string()))?;
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(|error| WriteError::Schema(error.to_string()))?;
        connection
            .execute_batch(SCHEMA)
            .map_err(|error| WriteError::Schema(error.to_string()))?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Stores text (or a link, when `is_link`) and returns the surviving row id.
    pub fn capture(
        &self,
        text: &str,
        source_app: &str,
        is_link: bool,
    ) -> Result<WriteOutcome, WriteError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(WriteError::Invalid("empty text".into()));
        }
        let kind = if is_link { "link" } else { "text" };
        let hash = content_hash(text);
        let now = now_ms();
        let id = format!("{kind}-{hash}");
        let title = text.chars().take(80).collect::<String>();

        let mut connection = self.conn();
        let transaction = connection
            .transaction()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let previous: Option<(i64, i64)> = transaction
            .query_row(
                "SELECT created_at_ms, COALESCE(last_used_at_ms, created_at_ms)
                 FROM clipboard_items WHERE kind = ?1 AND content_hash = ?2",
                params![kind, hash],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let inserted = previous.is_none();

        // The released merge keeps a custom title, freezes creation, and treats a newer capture
        // as reuse (`last_used_at_ms`). Custom titles are carried in metadata_json.customTitle.
        transaction
            .execute(
                "INSERT INTO clipboard_items
                    (id, kind, title, text_content, content_hash, source_app, size_bytes,
                     created_at_ms, last_used_at_ms, is_favorite, deleted, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, '{}')
                 ON CONFLICT(kind, content_hash) DO UPDATE SET
                    title = CASE
                        WHEN json_valid(clipboard_items.metadata_json)
                             AND json_extract(clipboard_items.metadata_json, '$.customTitle') = 1
                        THEN clipboard_items.title ELSE excluded.title END,
                    text_content = excluded.text_content,
                    source_app = excluded.source_app,
                    size_bytes = excluded.size_bytes,
                    created_at_ms = clipboard_items.created_at_ms,
                    last_used_at_ms = MAX(
                        COALESCE(clipboard_items.last_used_at_ms, excluded.created_at_ms),
                        excluded.created_at_ms
                    ),
                    is_favorite = MAX(clipboard_items.is_favorite, excluded.is_favorite),
                    deleted = 0,
                    deleted_at_ms = NULL",
                params![
                    id,
                    kind,
                    title,
                    text,
                    hash,
                    source_app,
                    text.len() as i64,
                    now,
                    now
                ],
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;

        debug_assert!(previous.is_none_or(|(created, _)| created <= now));
        Ok(WriteOutcome { id, inserted })
    }

    pub fn set_favorite(&self, id: &str, favorite: bool) -> Result<(), WriteError> {
        self.exists(id)?;
        self.conn()
            .execute(
                "UPDATE clipboard_items SET is_favorite = ?2 WHERE id = ?1 AND deleted = 0",
                params![id, i32::from(favorite)],
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(())
    }

    pub fn soft_delete(&self, id: &str) -> Result<(), WriteError> {
        self.exists(id)?;
        self.conn()
            .execute(
                "UPDATE clipboard_items SET deleted = 1, deleted_at_ms = ?2 WHERE id = ?1",
                params![id, now_ms()],
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(())
    }

    pub fn restore(&self, id: &str) -> Result<(), WriteError> {
        let deleted: Option<i32> = self
            .conn()
            .query_row(
                "SELECT deleted FROM clipboard_items WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        match deleted {
            None => return Err(WriteError::Missing(id.into())),
            Some(0) => return Ok(()), // already live: restore is idempotent
            Some(_) => {}
        }
        self.conn()
            .execute(
                "UPDATE clipboard_items SET deleted = 0, deleted_at_ms = NULL WHERE id = ?1",
                [id],
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(())
    }

    /// Hard-deletes a row by id, cascading its `item_tags` (the schema declares
    /// `ON DELETE CASCADE` and [`Self::open`] enables `foreign_keys`). This is the explicit
    /// destructive escape that mirrors the release's two hard-delete paths: "直接删除"
    /// (`delete_item`, skips the recycle bin) and 回收站"彻底删除" (`permanently_delete`,
    /// restricted there to `deleted = 1`). Here the id is enough: both a live row and a
    /// soft-deleted row are accepted, so one method serves either UI action. Unlike
    /// [`Self::soft_delete`] and [`Self::restore`] this destroys the content permanently.
    pub fn delete_permanently(&self, id: &str) -> Result<(), WriteError> {
        // `exists()` is intentionally not used: it rejects soft-deleted rows, which are exactly
        // what the recycle-bin "彻底删除" action targets. Accept any row, reject only a missing id.
        let present: Option<i32> = self
            .conn()
            .query_row(
                "SELECT deleted FROM clipboard_items WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        if present.is_none() {
            return Err(WriteError::Missing(id.into()));
        }
        self.conn()
            .execute("DELETE FROM clipboard_items WHERE id = ?1", [id])
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(())
    }

    /// Hard-deletes every soft-deleted (`deleted = 1`) row and returns the number removed.
    /// Mirrors the release's "清空回收站": the recycled rows are gone for good and their
    /// `item_tags` cascade away with them (no orphan tags). Live rows — favorites included —
    /// are never touched; only recycle-bin rows are eligible. An empty bin is a successful
    /// no-op returning `0`.
    pub fn empty_recycle_bin(&self) -> Result<u32, WriteError> {
        let deleted = self
            .conn()
            .execute("DELETE FROM clipboard_items WHERE deleted = 1", [])
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(u32::try_from(deleted).unwrap_or(u32::MAX))
    }

    /// Replaces the text of a live item. The released build treats this as a rename of fields;
    /// content identity (`content_hash`) is intentionally unchanged here, matching its rename
    /// write set where only title/text/metadata are updated.
    pub fn edit_text(&self, id: &str, text: &str) -> Result<(), WriteError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(WriteError::Invalid("empty text".into()));
        }
        self.exists(id)?;
        let title: String = text.chars().take(80).collect();
        self.conn()
            .execute(
                "UPDATE clipboard_items
                    SET title = ?2, text_content = ?3, size_bytes = ?4
                  WHERE id = ?1 AND deleted = 0",
                params![id, title, text, text.len() as i64],
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(())
    }

    /// Renames only the title of a live item and marks it as user-defined. The custom-title flag
    /// makes [`Self::capture`] keep this title on a later re-capture; the body, its hash and every
    /// other field stay untouched, unlike [`Self::edit_text`]. Existing metadata keys are
    /// preserved so tags captured by the released app are not lost.
    pub fn rename_title(&self, id: &str, title: &str) -> Result<(), WriteError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(WriteError::Invalid("empty title".into()));
        }
        self.exists(id)?;
        self.conn()
            .execute(
                "UPDATE clipboard_items
                    SET title = ?2,
                        metadata_json = json_set(
                            CASE WHEN json_valid(metadata_json) THEN
                                CASE WHEN json_type(metadata_json) = 'object'
                                    THEN metadata_json ELSE '{}' END
                                ELSE '{}' END,
                            '$.customTitle', json(1)
                        )
                  WHERE id = ?1 AND deleted = 0",
                params![id, title],
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(())
    }

    pub fn add_tag(&self, id: &str, tag: &str) -> Result<(), WriteError> {
        let tag = tag.trim();
        if tag.is_empty() {
            return Err(WriteError::Invalid("empty tag".into()));
        }
        self.exists(id)?;
        let mut connection = self.conn();
        let transaction = connection
            .transaction()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        transaction
            .execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [tag])
            .map_err(|error| WriteError::Query(error.to_string()))?;
        transaction
            .execute(
                "INSERT OR IGNORE INTO item_tags (item_id, tag) VALUES (?1, ?2)",
                params![id, tag],
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(())
    }

    pub fn remove_tag(&self, id: &str, tag: &str) -> Result<(), WriteError> {
        self.exists(id)?;
        self.conn()
            .execute(
                "DELETE FROM item_tags WHERE item_id = ?1 AND tag = ?2",
                params![id, tag],
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(())
    }

    pub fn tags(&self, id: &str) -> Result<Vec<String>, WriteError> {
        let connection = self.conn();
        let mut statement = connection
            .prepare("SELECT tag FROM item_tags WHERE item_id = ?1 ORDER BY tag")
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map([id], |row| row.get(0))
            .map_err(|error| WriteError::Query(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| WriteError::Query(error.to_string()))
    }

    /// Lists every distinct tag in use across all items, ordered by name.
    ///
    /// Unlike [`Self::tags`], which is scoped to one item, this is the global tag inventory the
    /// released app's `listAllTags` panel shows: a single tag attached to many items appears once.
    /// The list is derived from live `item_tags` associations, so a tag vanishes only when no
    /// item carries it any more; soft-deleting a row does not by itself remove its tags.
    pub fn all_tags(&self) -> Result<Vec<String>, WriteError> {
        let connection = self.conn();
        let mut statement = connection
            .prepare("SELECT DISTINCT tag FROM item_tags ORDER BY tag")
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map([], |row| row.get(0))
            .map_err(|error| WriteError::Query(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| WriteError::Query(error.to_string()))
    }

    /// Exports all non-deleted rows together with their tags as a JSON value.
    ///
    /// The result is a read-only snapshot shaped as:
    /// `{ version, schema_version, format, items: [...], tags: { <id>: [...] } }`.
    /// `version` is the document format version and `schema_version` records the database
    /// schema generation, so a future importer can reject or migrate older payloads.
    /// Soft-deleted rows are intentionally excluded; only active history is exported.
    pub fn export_all(&self) -> Result<Value, WriteError> {
        self.export_all_with_filter(None, false)
    }

    /// Filtered variant of [`Self::export_all`].
    ///
    /// `kind` restricts rows to that exact `kind` value (e.g. `text`, `link`, `image`, `file`);
    /// `favorite_only` keeps only live rows with `is_favorite = 1`. Both filters combine with
    /// AND. Passing `None`/`false` reproduces the unfiltered export byte-for-byte.
    pub fn export_all_with_filter(
        &self,
        kind: Option<&str>,
        favorite_only: bool,
    ) -> Result<Value, WriteError> {
        let connection = self.conn();
        // Always bind both placeholders so the unfiltered path binds exactly as many values as
        // the statement has parameters. A NULL kind/favorite makes its clause a no-op.
        let favorite_param: Option<i32> = if favorite_only { Some(1) } else { None };
        let sql = "SELECT id, kind, title, text_content, html_content, rtf_content, resource_path,
                    preview_path, content_hash, source_app, icon_path, size_bytes,
                    created_at_ms, last_used_at_ms, is_favorite, deleted, deleted_at_ms,
                    modified_at_ms, metadata_json
               FROM clipboard_items
              WHERE deleted = 0
                AND (?1 IS NULL OR kind = ?1)
                AND (?2 IS NULL OR is_favorite = 1)
              ORDER BY last_used_at_ms DESC, id DESC";
        let mut statement = connection
            .prepare(sql)
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map(params![kind, favorite_param], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "kind": row.get::<_, String>(1)?,
                    "title": row.get::<_, String>(2)?,
                    "text_content": row.get::<_, Option<String>>(3)?,
                    "html_content": row.get::<_, Option<String>>(4)?,
                    "rtf_content": row.get::<_, Option<String>>(5)?,
                    "resource_path": row.get::<_, Option<String>>(6)?,
                    "preview_path": row.get::<_, Option<String>>(7)?,
                    "content_hash": row.get::<_, String>(8)?,
                    "source_app": row.get::<_, Option<String>>(9)?,
                    "icon_path": row.get::<_, Option<String>>(10)?,
                    "size_bytes": row.get::<_, i64>(11)?,
                    "created_at_ms": row.get::<_, i64>(12)?,
                    "last_used_at_ms": row.get::<_, Option<i64>>(13)?,
                    "is_favorite": row.get::<_, i32>(14)? != 0,
                    "deleted": row.get::<_, i32>(15)? != 0,
                    "deleted_at_ms": row.get::<_, Option<i64>>(16)?,
                    "modified_at_ms": row.get::<_, Option<i64>>(17)?,
                    "metadata_json": row.get::<_, Option<String>>(18)?,
                }))
            })
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|error| WriteError::Query(error.to_string()))?);
        }

        // Tags for exactly the exported (live, filtered) ids, in a single ordered query.
        let mut tags = Map::new();
        let tag_sql = "SELECT item_id, tag FROM item_tags
             WHERE item_id IN (
                 SELECT id FROM clipboard_items
                 WHERE deleted = 0
                   AND (?1 IS NULL OR kind = ?1)
                   AND (?2 IS NULL OR is_favorite = 1)
             )
             ORDER BY item_id, tag";
        let mut tag_statement = connection
            .prepare(tag_sql)
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let tag_rows = tag_statement
            .query_map(params![kind, favorite_param], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| WriteError::Query(error.to_string()))?;
        for pair in tag_rows {
            let (id, tag) = pair.map_err(|error| WriteError::Query(error.to_string()))?;
            tags.entry(id)
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .expect("tag map values are always arrays")
                .push(Value::String(tag));
        }

        Ok(json!({
            "version": EXPORT_SCHEMA_VERSION,
            "schema_version": EXPORT_SCHEMA_VERSION,
            "format": EXPORT_FORMAT,
            "items": items,
            "tags": tags,
        }))
    }

    /// Exports all non-deleted rows as an RFC 4180 CSV document.
    ///
    /// The first line is the header `id,kind,title,text,source_app,is_favorite,created_at_ms,size_bytes`.
    /// `text` maps to `text_content` (empty when absent), `is_favorite` is `true`/`false`, and every
    /// field is escaped by [`csv_field`]. Rows use the same order as [`Self::export_all`]; soft-deleted
    /// rows are excluded so only active history is exported. Records end with `\n`.
    pub fn export_csv(&self) -> Result<String, WriteError> {
        self.export_csv_with_filter(None, false)
    }

    /// Filtered variant of [`Self::export_csv`]. `kind` and `favorite_only` have the same
    /// meaning as in [`Self::export_all_with_filter`]; `None`/`false` reproduces the unfiltered
    /// CSV byte-for-byte (same header, escaping and order).
    pub fn export_csv_with_filter(
        &self,
        kind: Option<&str>,
        favorite_only: bool,
    ) -> Result<String, WriteError> {
        use std::fmt::Write as _;

        let connection = self.conn();
        let favorite_param: Option<i32> = if favorite_only { Some(1) } else { None };
        let sql = "SELECT id, kind, title, text_content, source_app, is_favorite,
                    created_at_ms, size_bytes
               FROM clipboard_items
              WHERE deleted = 0
                AND (?1 IS NULL OR kind = ?1)
                AND (?2 IS NULL OR is_favorite = 1)
              ORDER BY last_used_at_ms DESC, id DESC";
        let mut statement = connection
            .prepare(sql)
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map(params![kind, favorite_param], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, i32>(5)? != 0,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            })
            .map_err(|error| WriteError::Query(error.to_string()))?;

        let mut output =
            String::from("id,kind,title,text,source_app,is_favorite,created_at_ms,size_bytes\n");
        for row in rows {
            let (id, kind, title, text, source_app, is_favorite, created_at_ms, size_bytes) =
                row.map_err(|error| WriteError::Query(error.to_string()))?;
            writeln!(
                output,
                "{},{},{},{},{},{},{},{}",
                csv_field(&id),
                csv_field(&kind),
                csv_field(&title),
                csv_field(text.as_deref().unwrap_or("")),
                csv_field(source_app.as_deref().unwrap_or("")),
                is_favorite,
                created_at_ms,
                size_bytes,
            )
            .expect("formatting into a String cannot fail");
        }
        Ok(output)
    }

    /// Returns read-only counts and total stored bytes from the SQLite table.
    pub fn stats(&self) -> Result<StoreStats, WriteError> {
        self.conn()
            .query_row(
                "SELECT
                    COUNT(*) AS total_items,
                    COALESCE(SUM(CASE WHEN deleted = 1 THEN 1 ELSE 0 END), 0) AS deleted_items,
                    COALESCE(SUM(CASE WHEN deleted = 0 AND is_favorite = 1 THEN 1 ELSE 0 END), 0) AS favorite_items,
                    COALESCE(SUM(size_bytes), 0) AS total_bytes
                 FROM clipboard_items",
                [],
                |row| {
                    Ok(StoreStats {
                        total_items: row.get(0)?,
                        deleted_items: row.get(1)?,
                        favorite_items: row.get(2)?,
                        total_bytes: row.get(3)?,
                    })
                },
            )
            .map_err(|error| WriteError::Query(error.to_string()))
    }

    pub fn list_live(&self) -> Result<Vec<String>, WriteError> {
        let connection = self.conn();
        let mut statement = connection
            .prepare("SELECT id FROM clipboard_items WHERE deleted = 0 ORDER BY last_used_at_ms DESC, id DESC")
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map([], |row| row.get(0))
            .map_err(|error| WriteError::Query(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| WriteError::Query(error.to_string()))
    }

    pub fn list_deleted(&self) -> Result<Vec<String>, WriteError> {
        let connection = self.conn();
        let mut statement = connection
            .prepare(
                "SELECT id FROM clipboard_items WHERE deleted = 1
                 ORDER BY COALESCE(deleted_at_ms, created_at_ms) DESC, id DESC",
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map([], |row| row.get(0))
            .map_err(|error| WriteError::Query(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| WriteError::Query(error.to_string()))
    }

    /// Applies the release's history-retention policy to the preview's **own** database.
    ///
    /// Mirrors `src-tauri/src/commands/cleanup.rs::enforce_history_cleanup_with_policy` (the three
    /// repository calls it makes) and `src-tauri/src/storage/repository/impls.rs`:
    ///
    /// - `max_age_days` (`delete_older_than`): hard-delete active, non-favorite rows whose last
    ///   activity is strictly older than `now - max_age_days`. `days == 0` disables this pass.
    /// - `max_items` (`enforce_capacity_limit`): count only evictable (active, non-favorite) rows
    ///   and hard-delete the oldest by last activity down to the cap. `0` disables this pass.
    ///
    /// Both passes share one `BEGIN IMMEDIATE` transaction so the count and the delete cannot race
    /// another writer, exactly as the release guards the capacity pass. Age uses last activity
    /// (`MAX(created_at_ms, COALESCE(last_used_at_ms, created_at_ms))`), matching the release's
    /// `LAST_ACTIVITY_SQL`: a row re-captured recently is not evicted by its frozen creation time.
    /// Favorites and soft-deleted (recycle-bin) rows are never touched: the release protects
    /// favorites on every cleanup path and ages rows out as a **hard** delete (`DELETE FROM
    /// clipboard_items`), not a soft one. Returns the number of rows removed.
    pub fn enforce_retention(&self, max_items: u32, max_age_days: u32) -> Result<u32, WriteError> {
        // `days == 0` in the release short-circuits to Ok(0) (a loaded 0 would wipe the whole
        // non-favorite history). A zero cap is likewise a no-op there. Skip the transaction when
        // both passes are disabled.
        if max_items == 0 && max_age_days == 0 {
            return Ok(0);
        }
        let mut connection = self.conn();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let mut removed = 0u32;

        if max_age_days > 0 {
            let cutoff_ms = now_ms() - i64::from(max_age_days) * 86_400_000;
            let deleted = transaction
                .execute(
                    &format!(
                        "DELETE FROM clipboard_items
                          WHERE is_favorite = 0
                            AND deleted = 0
                            AND {LAST_ACTIVITY_SQL} < ?1"
                    ),
                    [cutoff_ms],
                )
                .map_err(|error| WriteError::Query(error.to_string()))?;
            removed += u32::try_from(deleted).unwrap_or(u32::MAX);
        }

        if max_items > 0 {
            // Count only evictable rows: favorites are protected, so counting them would report a
            // phantom excess and evict more than intended when the library is mostly favorites.
            let count: i64 = transaction
                .query_row(
                    "SELECT COUNT(*) FROM clipboard_items WHERE deleted = 0 AND is_favorite = 0",
                    [],
                    |row| row.get(0),
                )
                .map_err(|error| WriteError::Query(error.to_string()))?;
            if count > i64::from(max_items) {
                let excess = count - i64::from(max_items);
                let deleted = transaction
                    .execute(
                        &format!(
                            "DELETE FROM clipboard_items WHERE id IN (
                              SELECT id FROM clipboard_items
                              WHERE is_favorite = 0 AND deleted = 0
                              ORDER BY {LAST_ACTIVITY_SQL} ASC
                              LIMIT ?1
                          )"
                        ),
                        [excess],
                    )
                    .map_err(|error| WriteError::Query(error.to_string()))?;
                removed += u32::try_from(deleted).unwrap_or(u32::MAX);
            }
        }

        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(removed)
    }

    fn exists(&self, id: &str) -> Result<(), WriteError> {
        let present: Option<i32> = self
            .conn()
            .query_row(
                "SELECT deleted FROM clipboard_items WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        match present {
            Some(0) => Ok(()),
            Some(_) => Err(WriteError::Missing(id.into())),
            None => Err(WriteError::Missing(id.into())),
        }
    }
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS clipboard_items (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('text', 'link', 'image', 'file')),
    title TEXT NOT NULL,
    text_content TEXT,
    html_content TEXT,
    rtf_content TEXT,
    resource_path TEXT,
    preview_path TEXT,
    content_hash TEXT NOT NULL,
    source_app TEXT,
    icon_path TEXT,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    created_at_ms INTEGER NOT NULL,
    last_used_at_ms INTEGER,
    is_favorite INTEGER NOT NULL DEFAULT 0 CHECK (is_favorite IN (0, 1)),
    deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
    deleted_at_ms INTEGER,
    modified_at_ms INTEGER,
    metadata_json TEXT DEFAULT '{}',
    UNIQUE (kind, content_hash)
);
CREATE INDEX IF NOT EXISTS preview_items_live_idx
    ON clipboard_items (deleted, last_used_at_ms DESC, id DESC);
CREATE TABLE IF NOT EXISTS tags (
    name TEXT PRIMARY KEY NOT NULL,
    color TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS item_tags (
    item_id TEXT NOT NULL,
    tag TEXT NOT NULL,
    PRIMARY KEY (item_id, tag),
    FOREIGN KEY (item_id) REFERENCES clipboard_items (id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS preview_item_tags_tag_idx ON item_tags (tag, item_id);
";

/// Escapes one field per RFC 4180: a field containing a comma, double quote, CR or LF is wrapped
/// in double quotes, and embedded quotes are doubled. Fields without those characters are emitted
/// verbatim. Formula-looking text is intentionally left literal — the Rune export targets generic
/// CSV interchange, not spreadsheet import.
fn csv_field(field: &str) -> String {
    if field.contains(',') || field.contains('"') || field.contains('\r') || field.contains('\n') {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

fn content_hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(tag: &str) -> (std::path::PathBuf, WriteStore) {
        let root = crate::test_support::scratch(tag);
        let store = WriteStore::open(&root).expect("open preview store");
        (root, store)
    }

    const DAY_MS: i64 = 86_400_000;

    /// Seeds a distinct active row with explicit activity times. `hash` must be unique so the
    /// `(kind, content_hash)` uniqueness constraint does not merge rows.
    fn seed(
        store: &WriteStore,
        hash: &str,
        created_at_ms: i64,
        last_used_at_ms: Option<i64>,
    ) -> String {
        let id = format!("text-{hash}");
        store
            .conn()
            .execute(
                "INSERT INTO clipboard_items
                    (id, kind, title, text_content, content_hash, size_bytes,
                     created_at_ms, last_used_at_ms, is_favorite, deleted, metadata_json)
                 VALUES (?1, 'text', ?2, ?2, ?3, 0, ?4, ?5, 0, 0, '{}')",
                params![id, hash, hash, created_at_ms, last_used_at_ms],
            )
            .expect("seed row");
        id
    }

    fn live_ids(store: &WriteStore) -> Vec<String> {
        store
            .conn()
            .prepare("SELECT id FROM clipboard_items WHERE deleted = 0 ORDER BY id")
            .expect("prepare live query")
            .query_map([], |row| row.get(0))
            .expect("query live")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect live")
    }

    #[test]
    fn dedup_reuses_a_row_and_records_reuse_as_usage() {
        let (_root, store) = store("dedup");
        let first = store
            .capture("hello", "test", false)
            .expect("first capture");
        assert!(first.inserted);

        let second = store
            .capture("hello", "test", false)
            .expect("second capture");
        assert!(
            !second.inserted,
            "identical content must not create a second row"
        );
        assert_eq!(second.id, first.id);
        assert_eq!(store.list_live().expect("list").len(), 1);
    }

    #[test]
    fn a_custom_title_survives_recapture() {
        let (_root, store) = store("title");
        let outcome = store.capture("body", "test", false).expect("capture");
        store
            .conn()
            .execute(
                "UPDATE clipboard_items SET title = 'Mine', metadata_json = '{\"customTitle\":1}' WHERE id = ?1",
                [&outcome.id],
            )
            .expect("mark custom title");
        store.capture("body", "test", false).expect("recapture");
        let title: String = store
            .conn()
            .query_row(
                "SELECT title FROM clipboard_items WHERE id = ?1",
                [&outcome.id],
                |row| row.get(0),
            )
            .expect("read title");
        assert_eq!(title, "Mine");
    }

    #[test]
    fn soft_delete_hides_from_live_and_restore_brings_it_back() {
        let (_root, store) = store("delete");
        let outcome = store.capture("secret", "test", false).expect("capture");
        store.soft_delete(&outcome.id).expect("delete");
        assert!(store.list_live().expect("live").is_empty());
        assert_eq!(store.list_deleted().expect("deleted").len(), 1);
        store.restore(&outcome.id).expect("restore");
        assert_eq!(store.list_live().expect("live").len(), 1);
        assert!(store.list_deleted().expect("deleted").is_empty());
    }

    #[test]
    fn delete_permanently_hard_deletes_a_live_row_and_rejects_a_missing_id() {
        let (_root, store) = store("perm-live");
        let live = store
            .capture("gone-for-good", "test", false)
            .expect("capture");
        store
            .delete_permanently(&live.id)
            .expect("hard delete the live row");
        // A hard delete removes the row entirely — it is not moved into the recycle bin.
        let stats = store.stats().expect("stats");
        assert_eq!(stats.total_items, 0, "row must be gone, not soft-deleted");
        assert!(store.list_live().expect("live").is_empty());
        assert!(store.list_deleted().expect("deleted").is_empty());
        assert!(
            matches!(
                store.delete_permanently(&live.id),
                Err(WriteError::Missing(_))
            ),
            "a second permanent delete has no row to remove"
        );
        assert!(matches!(
            store.delete_permanently("no-such-id"),
            Err(WriteError::Missing(_))
        ));
    }

    #[test]
    fn delete_permanently_removes_a_soft_deleted_row_and_cascades_its_tags() {
        let (_root, store) = store("perm-deleted");
        let recycled = store.capture("trashed", "test", false).expect("capture");
        store.add_tag(&recycled.id, "work").expect("tag");
        store.add_tag(&recycled.id, "secret").expect("tag");
        assert_eq!(store.tags(&recycled.id).expect("tags").len(), 2);
        store.soft_delete(&recycled.id).expect("soft delete");

        // "彻底删除" from the recycle bin: the soft-deleted row is eligible.
        store
            .delete_permanently(&recycled.id)
            .expect("hard delete the recycled row");
        assert_eq!(store.stats().expect("stats").total_items, 0);
        assert!(store.list_deleted().expect("deleted").is_empty());
        let item_tag_count: i64 = store
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM item_tags WHERE item_id = ?1",
                [&recycled.id],
                |row| row.get(0),
            )
            .expect("count cascaded tags");
        assert_eq!(item_tag_count, 0, "item_tags must cascade on hard delete");
    }

    #[test]
    fn empty_recycle_bin_deletes_only_deleted_rows_and_returns_the_count() {
        let (_root, store) = store("empty-bin");
        let keep = store.capture("keep-me", "test", false).expect("capture");
        store.add_tag(&keep.id, "work").expect("tag on live row");
        let first = store.capture("trash-one", "test", false).expect("capture");
        let second = store.capture("trash-two", "test", false).expect("capture");
        store
            .add_tag(&first.id, "hidden")
            .expect("tag on recycled row");
        store.soft_delete(&first.id).expect("delete first");
        store.soft_delete(&second.id).expect("delete second");

        assert_eq!(store.empty_recycle_bin().expect("empty bin"), 2);
        let stats = store.stats().expect("stats");
        assert_eq!(stats.total_items, 1, "only the live row survives");
        assert_eq!(stats.deleted_items, 0);
        assert_eq!(store.list_live().expect("live"), vec![keep.id.clone()]);
        assert_eq!(store.tags(&keep.id).expect("live tags"), vec!["work"]);
        let orphan: i64 = store
            .conn()
            .query_row("SELECT COUNT(*) FROM item_tags", [], |row| row.get(0))
            .expect("count all tags");
        assert_eq!(orphan, 1, "recycled row's tags must cascade away");

        // Emptying an already-empty bin is a successful no-op.
        assert_eq!(store.empty_recycle_bin().expect("empty again"), 0);
    }

    #[test]
    fn empty_recycle_bin_on_an_empty_store_returns_zero() {
        let (_root, store) = store("empty-bin-empty-store");
        assert_eq!(store.empty_recycle_bin().expect("empty"), 0);
        assert_eq!(store.stats().expect("stats").total_items, 0);
    }

    #[test]
    fn recapture_revives_a_soft_deleted_row() {
        let (_root, store) = store("revive");
        let outcome = store.capture("again", "test", false).expect("capture");
        store.soft_delete(&outcome.id).expect("delete");
        let revived = store.capture("again", "test", false).expect("recapture");
        assert!(!revived.inserted);
        assert_eq!(store.list_deleted().expect("deleted").len(), 0);
        assert_eq!(store.list_live().expect("live").len(), 1);
    }

    #[test]
    fn favorites_are_monotonic_on_dedup_but_can_be_cleared_explicitly() {
        let (_root, store) = store("favorite");
        let outcome = store.capture("fav", "test", false).expect("capture");
        store.set_favorite(&outcome.id, true).expect("favorite");
        store.capture("fav", "test", false).expect("recapture");
        let favorite: i32 = store
            .conn()
            .query_row(
                "SELECT is_favorite FROM clipboard_items WHERE id = ?1",
                [&outcome.id],
                |row| row.get(0),
            )
            .expect("read favorite");
        assert_eq!(favorite, 1, "a re-capture must not clear a user favorite");
        store.set_favorite(&outcome.id, false).expect("unfavorite");
        let favorite: i32 = store
            .conn()
            .query_row(
                "SELECT is_favorite FROM clipboard_items WHERE id = ?1",
                [&outcome.id],
                |row| row.get(0),
            )
            .expect("read favorite");
        assert_eq!(favorite, 0);
    }

    #[test]
    fn edit_and_tags_round_trip() {
        let (_root, store) = store("edit-tags");
        let outcome = store.capture("old", "test", false).expect("capture");
        store.edit_text(&outcome.id, "new").expect("edit");
        let text: String = store
            .conn()
            .query_row(
                "SELECT text_content FROM clipboard_items WHERE id = ?1",
                [&outcome.id],
                |row| row.get(0),
            )
            .expect("read text");
        assert_eq!(text, "new");
        store.add_tag(&outcome.id, "work").expect("add tag");
        store
            .add_tag(&outcome.id, "work")
            .expect("duplicate tag is ignored");
        assert_eq!(store.tags(&outcome.id).expect("tags"), vec!["work"]);
        store.remove_tag(&outcome.id, "work").expect("remove tag");
        assert!(store.tags(&outcome.id).expect("tags").is_empty());
    }

    #[test]
    fn all_tags_lists_distinct_tags_across_items_in_name_order() {
        let (_root, store) = store("all-tags");
        // Empty inventory is a valid read, not an error.
        assert!(store.all_tags().expect("empty all_tags").is_empty());

        let first = store.capture("alpha", "test", false).expect("capture");
        let second = store.capture("beta", "test", false).expect("capture");
        store.add_tag(&first.id, "zebra").expect("tag");
        store.add_tag(&first.id, "work").expect("tag");
        store.add_tag(&second.id, "work").expect("tag"); // duplicate across items
        store.add_tag(&second.id, "alpha").expect("tag");

        // "work" is attached to two items but must appear once; order is by tag name.
        assert_eq!(
            store.all_tags().expect("all_tags"),
            vec!["alpha", "work", "zebra"]
        );

        // Removing one item's association keeps the tag while any other item still carries it.
        store.remove_tag(&first.id, "work").expect("remove tag");
        assert_eq!(
            store.all_tags().expect("all_tags"),
            vec!["alpha", "work", "zebra"]
        );
        store.remove_tag(&second.id, "work").expect("remove tag");
        assert_eq!(store.all_tags().expect("all_tags"), vec!["alpha", "zebra"]);
    }

    #[test]
    fn rename_title_marks_a_custom_title_that_survives_recapture() {
        let (_root, store) = store("rename-title");
        let outcome = store.capture("body", "test", false).expect("capture");
        store
            .add_tag(&outcome.id, "work")
            .expect("tag survives rename");
        store
            .rename_title(&outcome.id, "My custom title")
            .expect("rename");

        let (title, text, hash, metadata): (String, String, String, String) = store
            .conn()
            .query_row(
                "SELECT title, text_content, content_hash, metadata_json
                   FROM clipboard_items WHERE id = ?1",
                [&outcome.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("read renamed row");
        assert_eq!(title, "My custom title");
        assert_eq!(text, "body", "rename must not alter the body");
        assert_eq!(hash, content_hash("body"), "rename must not alter the hash");
        let metadata: serde_json::Value =
            serde_json::from_str(&metadata).expect("metadata is valid JSON");
        assert_eq!(metadata["customTitle"], json!(1));
        assert_eq!(store.tags(&outcome.id).expect("tags"), vec!["work"]);

        // Re-capturing identical content must keep the custom title (the exact gap edit_text has).
        let again = store
            .capture("body", "test", false)
            .expect("recapture after rename");
        assert!(!again.inserted, "same content dedups onto the renamed row");
        let title: String = store
            .conn()
            .query_row(
                "SELECT title FROM clipboard_items WHERE id = ?1",
                [&outcome.id],
                |row| row.get(0),
            )
            .expect("read title after recapture");
        assert_eq!(title, "My custom title");
    }

    #[test]
    fn invalid_input_and_missing_rows_are_errors() {
        let (_root, store) = store("invalid");
        assert!(matches!(
            store.capture("  ", "test", false),
            Err(WriteError::Invalid(_))
        ));
        assert!(matches!(
            store.set_favorite("missing", true),
            Err(WriteError::Missing(_))
        ));
        assert!(matches!(
            store.edit_text("missing", "x"),
            Err(WriteError::Missing(_))
        ));
        assert!(matches!(
            store.rename_title("missing", "x"),
            Err(WriteError::Missing(_))
        ));
        let outcome = store.capture("body", "test", false).expect("capture");
        assert!(matches!(
            store.rename_title(&outcome.id, "  "),
            Err(WriteError::Invalid(_))
        ));
    }

    #[test]
    fn a_deleted_row_cannot_be_edited() {
        let (_root, store) = store("deleted-edit");
        let outcome = store.capture("gone", "test", false).expect("capture");
        store.soft_delete(&outcome.id).expect("delete");
        assert!(matches!(
            store.edit_text(&outcome.id, "x"),
            Err(WriteError::Missing(_))
        ));
    }

    #[test]
    fn empty_database_has_zero_stats_and_empty_export() {
        let (_root, store) = store("export-empty");
        assert_eq!(
            store.stats().expect("empty stats"),
            StoreStats {
                total_items: 0,
                deleted_items: 0,
                favorite_items: 0,
                total_bytes: 0,
            }
        );
        let export = store.export_all().expect("empty export");
        assert_eq!(export["version"], EXPORT_SCHEMA_VERSION);
        assert_eq!(export["schema_version"], EXPORT_SCHEMA_VERSION);
        assert_eq!(export["format"], EXPORT_FORMAT);
        assert_eq!(export["items"].as_array().expect("items array").len(), 0);
        assert_eq!(export["tags"].as_object().expect("tags object").len(), 0);
    }

    #[test]
    fn stats_and_export_reflect_rows_soft_delete_favorites_and_tags() {
        let (_root, store) = store("export-populated");
        let live = store.capture("alpha", "test", false).expect("capture");
        store.add_tag(&live.id, "work").expect("tag");
        store.add_tag(&live.id, "zebra").expect("tag");
        store.set_favorite(&live.id, true).expect("favorite");
        let deleted = store.capture("beta", "test", false).expect("capture");
        store
            .add_tag(&deleted.id, "hidden")
            .expect("tag on deleted");
        store.soft_delete(&deleted.id).expect("delete");

        let stats = store.stats().expect("stats");
        assert_eq!(stats.total_items, 2);
        assert_eq!(stats.deleted_items, 1);
        assert_eq!(stats.favorite_items, 1);
        assert_eq!(
            stats.total_bytes,
            "alpha".len() as i64 + "beta".len() as i64
        );

        let export = store.export_all().expect("export");
        let items = export["items"].as_array().expect("items array");
        assert_eq!(items.len(), 1, "soft-deleted rows must be excluded");
        assert_eq!(items[0]["id"], live.id);
        assert_eq!(items[0]["text_content"], "alpha");
        assert_eq!(items[0]["is_favorite"], true);

        let tags = export["tags"].as_object().expect("tags object");
        assert_eq!(tags.len(), 1, "deleted row's tags must be excluded");
        let live_tags = tags[&live.id].as_array().expect("live tags");
        assert_eq!(live_tags, &[json!("work"), json!("zebra")]);
    }

    #[test]
    fn csv_field_escapes_commas_quotes_and_newlines_per_rfc_4180() {
        assert_eq!(csv_field("plain text"), "plain text");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("he said \"hi\""), "\"he said \"\"hi\"\"\"");
        assert_eq!(csv_field("line1\nline2"), "\"line1\nline2\"");
        assert_eq!(csv_field("line1\r\nline2"), "\"line1\r\nline2\"");
        assert_eq!(csv_field("a,\"b\"\nc"), "\"a,\"\"b\"\"\nc\"");
        // No spreadsheet formula mangling and no apostrophe quoting: emitted verbatim.
        assert_eq!(csv_field("'=SUM(A1)"), "'=SUM(A1)");
    }

    #[test]
    fn export_csv_empty_database_emits_only_the_header() {
        let (_root, store) = store("csv-empty");
        assert_eq!(
            store.export_csv().expect("empty csv export"),
            "id,kind,title,text,source_app,is_favorite,created_at_ms,size_bytes\n"
        );
    }

    #[test]
    fn export_csv_escapes_special_text_and_excludes_soft_deleted_rows() {
        let (_root, store) = store("csv-special");
        let special = "comma, quote \" and\nnewline";
        let live = store.capture(special, "test,app", false).expect("capture");
        store.set_favorite(&live.id, true).expect("favorite");
        let deleted = store
            .capture("deleted,secret", "test", false)
            .expect("capture");
        store.soft_delete(&deleted.id).expect("delete");

        // Fix the volatile metadata so the expected CSV is fully deterministic.
        store
            .conn()
            .execute(
                "UPDATE clipboard_items SET created_at_ms = 1000, size_bytes = 7
                 WHERE id = ?1",
                [&live.id],
            )
            .expect("fix metadata");

        let csv = store.export_csv().expect("csv export");
        let expected_title: String = special.chars().take(80).collect();
        let expected = format!(
            "id,kind,title,text,source_app,is_favorite,created_at_ms,size_bytes\n\
             {},text,\"{}\",\"{}\",\"test,app\",true,1000,7\n",
            live.id,
            expected_title.replace('"', "\"\""),
            special.replace('"', "\"\""),
        );
        assert_eq!(csv, expected);
        assert!(
            !csv.contains("deleted,secret"),
            "soft-deleted row must be excluded"
        );
    }

    /// Seeds an active row with an explicit kind, favorite flag and activity time. The caller
    /// supplies a unique hash to avoid the `(kind, content_hash)` uniqueness constraint.
    fn seed_kind(
        store: &WriteStore,
        hash: &str,
        kind: &str,
        favorite: bool,
        last_used_at_ms: i64,
    ) -> String {
        let id = format!("{kind}-{hash}");
        store
            .conn()
            .execute(
                "INSERT INTO clipboard_items
                    (id, kind, title, text_content, content_hash, size_bytes,
                     created_at_ms, last_used_at_ms, is_favorite, deleted, metadata_json)
                 VALUES (?1, ?2, ?2, ?2, ?3, 0, 1000, ?4, ?5, 0, '{}')",
                params![id, kind, hash, last_used_at_ms, i32::from(favorite)],
            )
            .expect("seed kind row");
        id
    }

    #[test]
    fn export_all_with_filter_applies_kind_and_favorite_and_keeps_tags_aligned() {
        let (_root, store) = store("export-filter-json");
        let fav_text = seed_kind(&store, "fav-text", "text", true, 300);
        let plain_text = seed_kind(&store, "plain-text", "text", false, 200);
        let fav_link = seed_kind(&store, "fav-link", "link", true, 100);
        store.add_tag(&fav_text, "work").expect("tag fav text");
        store.add_tag(&plain_text, "work").expect("tag plain text");
        store.add_tag(&fav_link, "work").expect("tag fav link");

        // Unfiltered path is unchanged: all three live rows and their tags.
        let all = store.export_all().expect("all");
        assert_eq!(all["items"].as_array().expect("items").len(), 3);
        assert_eq!(all["tags"].as_object().expect("tags").len(), 3);

        // favorite_only keeps just favorites, and drops the non-favorite row's tags.
        let favorites = store
            .export_all_with_filter(None, true)
            .expect("favorite filter");
        let items = favorites["items"].as_array().expect("items");
        assert_eq!(items.len(), 2);
        let ids: Vec<&str> = items
            .iter()
            .map(|item| item["id"].as_str().expect("id"))
            .collect();
        assert!(ids.contains(&fav_text.as_str()));
        assert!(ids.contains(&fav_link.as_str()));
        assert!(!ids.contains(&plain_text.as_str()));
        let tags = favorites["tags"].as_object().expect("tags");
        assert_eq!(tags.len(), 2);
        assert!(tags.contains_key(&fav_text));
        assert!(tags.contains_key(&fav_link));

        // kind filter keeps only that kind regardless of favorite state.
        let texts = store
            .export_all_with_filter(Some("text"), false)
            .expect("kind filter");
        let items = texts["items"].as_array().expect("items");
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|item| item["kind"] == "text"));

        // Combined filters: favorite text only.
        let fav_texts = store
            .export_all_with_filter(Some("text"), true)
            .expect("combined filter");
        let items = fav_texts["items"].as_array().expect("items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], fav_text);
    }

    #[test]
    fn export_csv_with_filter_applies_kind_and_favorite() {
        let (_root, store) = store("export-filter-csv");
        let fav_text = seed_kind(&store, "fav-text", "text", true, 300);
        let plain_text = seed_kind(&store, "plain-text", "text", false, 200);
        let fav_link = seed_kind(&store, "fav-link", "link", true, 100);

        let all = store.export_csv().expect("all csv");
        assert_eq!(all.lines().count(), 4, "header + three live rows");

        let favorites = store
            .export_csv_with_filter(None, true)
            .expect("favorite csv");
        let lines: Vec<&str> = favorites.lines().collect();
        assert_eq!(lines.len(), 3, "header + two favorites");
        assert!(favorites.contains(&fav_text));
        assert!(favorites.contains(&fav_link));
        assert!(!favorites.contains(&plain_text));

        let texts = store
            .export_csv_with_filter(Some("text"), false)
            .expect("kind csv");
        assert_eq!(texts.lines().count(), 3, "header + two text rows");
        assert!(texts.contains(&fav_text));
        assert!(texts.contains(&plain_text));
        assert!(!texts.contains(&fav_link));

        let combined = store
            .export_csv_with_filter(Some("text"), true)
            .expect("combined csv");
        assert_eq!(
            combined.lines().count(),
            2,
            "header + one favorite text row"
        );
        assert!(combined.contains(&fav_text));
        assert!(!combined.contains(&plain_text));
        assert!(!combined.contains(&fav_link));
    }

    #[test]
    fn retention_evicts_only_the_oldest_rows_above_the_cap() {
        let (_root, store) = store("retention-cap");
        let now = now_ms();
        let oldest = seed(&store, "cap-oldest", now - 30 * DAY_MS, None);
        let middle = seed(&store, "cap-middle", now - 20 * DAY_MS, None);
        let newest = seed(&store, "cap-newest", now - DAY_MS, None);
        // Age-only disabled so this exercises the capacity pass alone.
        assert_eq!(store.enforce_retention(2, 0).expect("retention"), 1);
        assert_eq!(live_ids(&store), vec![middle, newest]);
        assert!(
            store.stats().expect("stats").total_items == 2,
            "capacity eviction must be a hard delete, not a soft one"
        );
        assert!(!live_ids(&store).contains(&oldest));
    }

    #[test]
    fn retention_hard_deletes_rows_older_than_the_age_window() {
        let (_root, store) = store("retention-age");
        let now = now_ms();
        let expired = seed(&store, "age-expired", now - 31 * DAY_MS, None);
        let kept = seed(&store, "age-kept", now - 29 * DAY_MS, None);
        // Capacity disabled so this exercises the age pass alone.
        assert_eq!(store.enforce_retention(0, 30).expect("retention"), 1);
        assert_eq!(live_ids(&store), vec![kept]);
        assert!(
            store.list_deleted().expect("recycle bin").is_empty(),
            "retention must hard-delete, not move rows into the recycle bin"
        );
        assert!(!live_ids(&store).contains(&expired));
    }

    #[test]
    fn retention_preserves_favorites_and_recycle_bin_rows() {
        let (_root, store) = store("retention-favorites");
        let now = now_ms();

        // An old favorite must survive the age pass.
        let old_favorite = seed(&store, "fav-old", now - 90 * DAY_MS, None);
        store
            .set_favorite(&old_favorite, true)
            .expect("favorite old row");

        // Six old non-favorites, aged out by the age pass.
        for index in 0..6 {
            seed(&store, &format!("old-{index}"), now - 60 * DAY_MS, None);
        }
        // A soft-deleted row must be left untouched even though it is old.
        let recycled = seed(&store, "recycled", now - 60 * DAY_MS, None);
        store.soft_delete(&recycled).expect("soft delete");

        let removed = store.enforce_retention(0, 30).expect("age pass");
        assert_eq!(removed, 6, "six old non-favorite rows must be aged out");
        assert_eq!(live_ids(&store), vec![old_favorite.clone()]);
        let stats = store.stats().expect("stats");
        assert_eq!(stats.deleted_items, 1, "recycle-bin rows must be untouched");
        assert!(
            !store.list_live().expect("live").contains(&recycled),
            "recycled row stays soft-deleted"
        );

        // Favorites are also excluded from the capacity count: a single favorite below a cap of
        // 2 must not be reported as a phantom excess and evicted.
        assert_eq!(store.enforce_retention(2, 0).expect("cap pass"), 0);
        assert_eq!(live_ids(&store), vec![old_favorite]);
    }

    #[test]
    fn retention_judges_age_by_last_activity_not_frozen_creation() {
        let (_root, store) = store("retention-reuse");
        let now = now_ms();
        // Created long ago, but re-captured (usage) recently: must survive.
        let recopied = seed(&store, "reused", now - 90 * DAY_MS, Some(now - DAY_MS));
        let stale = seed(&store, "stale", now - 90 * DAY_MS, None);
        assert_eq!(store.enforce_retention(0, 30).expect("retention"), 1);
        assert_eq!(live_ids(&store), vec![recopied]);
        assert!(!live_ids(&store).contains(&stale));
    }

    #[test]
    fn retention_is_at_boundary_and_noop_when_disabled_or_empty() {
        // Empty database: nothing to remove, no error.
        let (_root, empty) = store("retention-empty");
        assert_eq!(empty.enforce_retention(10, 30).expect("empty"), 0);

        // Zero values disable each pass independently (release semantics).
        let (_root, boundary_store) = store("retention-boundary");
        let now = now_ms();
        seed(&boundary_store, "one", now - 40 * DAY_MS, None);
        assert_eq!(
            boundary_store
                .enforce_retention(0, 0)
                .expect("both disabled"),
            0
        );
        assert_eq!(boundary_store.enforce_retention(1, 0).expect("cap only"), 0);
        assert_eq!(
            boundary_store.enforce_retention(0, 30).expect("age only"),
            1
        );
        assert!(live_ids(&boundary_store).is_empty());

        // Inside the window by a full day is retained (the strict `<` comparison with a
        // freshly read `now` cannot be raced at a one-day margin).
        let (_root, boundary) = store("retention-cutoff");
        let now = now_ms();
        let inside = seed(&boundary, "inside", now - 29 * DAY_MS, None);
        assert_eq!(boundary.enforce_retention(0, 30).expect("cutoff"), 0);
        assert_eq!(live_ids(&boundary), vec![inside]);

        // Exact cap is retained; cap+1 evicts exactly one (the oldest by last activity).
        let (_root, cap) = store("retention-cap-boundary");
        let now = now_ms();
        let c1 = seed(&cap, "c1", now - 3 * DAY_MS, None);
        let c2 = seed(&cap, "c2", now - 2 * DAY_MS, None);
        assert_eq!(cap.enforce_retention(2, 0).expect("exact cap"), 0);
        assert_eq!(live_ids(&cap).len(), 2);
        let c3 = seed(&cap, "c3", now - DAY_MS, None);
        assert_eq!(cap.enforce_retention(2, 0).expect("cap+1"), 1);
        assert_eq!(live_ids(&cap), vec![c2, c3]);
        assert!(!live_ids(&cap).contains(&c1), "oldest row must be evicted");
    }
}
