//! Core `WriteStore` write path: open, capture, lifecycle and save-as-new.

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params};

use super::{
    DATABASE_RELATIVE_PATH, SCHEMA, WriteError, content_hash, is_unique_violation,
    merge_custom_title, now_ms, unique_suffix,
};
use crate::history_write::WriteStore;

/// One row's lifecycle summary, returned by write operations so the UI can refresh by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOutcome {
    pub id: String,
    pub inserted: bool,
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

    pub(in crate::history_write) fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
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

    /// Stores text plus optional raw rich payloads and returns the surviving row id.
    ///
    /// The content hash still comes from `text` alone, so dedup stays on
    /// `UNIQUE(kind, content_hash)` exactly as [`Self::capture`] does: the same plain text copied
    /// with different formatting resolves to one row. On conflict the rich columns are
    /// **overwritten** (like `text_content`), so a later capture refreshes the stored payload.
    /// Callers with no rich payload should still use [`Self::capture`]; passing `None` for both
    /// here writes SQL NULLs, which is correct but needlessly touches the rich columns and — on a
    /// dedup hit — clears any payload a previous `capture_rich` stored.
    pub fn capture_rich(
        &self,
        text: &str,
        html: Option<&str>,
        rtf: Option<&str>,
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

        // Same reuse semantics as `capture` (custom title kept, creation frozen, newer capture
        // recorded as usage). The only difference is the two rich columns: written on INSERT and
        // refreshed on conflict, so a recapture with new formatting updates the stored payload.
        transaction
            .execute(
                "INSERT INTO clipboard_items
                    (id, kind, title, text_content, html_content, rtf_content, content_hash,
                     source_app, size_bytes, created_at_ms, last_used_at_ms, is_favorite, deleted,
                     metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, 0, '{}')
                 ON CONFLICT(kind, content_hash) DO UPDATE SET
                     title = CASE
                         WHEN json_valid(clipboard_items.metadata_json)
                              AND json_extract(clipboard_items.metadata_json, '$.customTitle') = 1
                         THEN clipboard_items.title ELSE excluded.title END,
                     text_content = excluded.text_content,
                     html_content = excluded.html_content,
                     rtf_content = excluded.rtf_content,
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
                    html,
                    rtf,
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

    /// Saves the current text/body of a live item as a **new** row ("另存为新条目").
    ///
    /// Unlike [`Self::edit_text`]/[`Self::rename_title`] this never reuses the source row: it
    /// inserts a fresh item carrying its own id, body, title and custom-title flag while
    /// inheriting `kind` and `source_app`, and copies the source's `item_tags` to the new id.
    /// The released build's `save_clipboard_item_as_new_record` (duplicate.rs) is the reference.
    ///
    /// `capture` dedups on `UNIQUE(kind, content_hash)`, so saving an unchanged body beside its
    /// source — or saving any text whose hash already exists — would otherwise trip that
    /// constraint. The release escapes it with a UUID suffix appended **both** to the id and (on
    /// collision) to the content hash; Rune has no uuid dependency and this file is the only
    /// writable scope, so [`unique_suffix`] derives an equivalent namespacing suffix from the
    /// clock, a process-wide atomic counter and the process id. Retrying inside the transaction
    /// with a fresh suffix guarantees no collision even in the theoretically impossible case of
    /// a repeated suffix. The constraint itself is never removed.
    pub fn save_as_new(
        &self,
        id: &str,
        new_title: &str,
        new_text: &str,
    ) -> Result<WriteOutcome, WriteError> {
        let new_text = new_text.trim();
        if new_text.is_empty() {
            return Err(WriteError::Invalid("empty text".into()));
        }
        let now = now_ms();
        let proposed_hash = content_hash(new_text);

        let mut connection = self.conn();
        let transaction = connection
            .transaction()
            .map_err(|error| WriteError::Query(error.to_string()))?;

        // Source must be a live row; soft-deleted and missing rows are alike rejected.
        let source: Option<(String, String, Option<String>)> = transaction
            .query_row(
                "SELECT kind, source_app, metadata_json FROM clipboard_items
                  WHERE id = ?1 AND deleted = 0",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, Option<String>>(2)?)),
            )
            .optional()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let (kind, source_app, metadata_json) =
            source.ok_or_else(|| WriteError::Missing(id.to_owned()))?;

        // Preserve existing metadata keys (e.g. a released app's custom tags) while forcing
        // customTitle = 1, matching the release's set_custom_title_metadata step.
        let metadata = merge_custom_title(metadata_json.as_deref());

        // A fresh suffix each attempt: the first normally succeeds, a retry only happens if a
        // row already occupies the proposed (kind, hash) or id. Namespacing both fields keeps
        // the new item distinct from its source and every other row without deleting the source
        // or touching the UNIQUE constraint.
        for _ in 0..16 {
            let suffix = unique_suffix();
            let new_id = format!("{proposed_hash}-{suffix}");
            let new_hash = format!("{proposed_hash}-{suffix}");
            let result = transaction.execute(
                "INSERT INTO clipboard_items
                    (id, kind, title, text_content, content_hash, source_app, size_bytes,
                     created_at_ms, last_used_at_ms, is_favorite, deleted, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, ?10)",
                params![
                    new_id,
                    kind,
                    new_title,
                    new_text,
                    new_hash,
                    source_app,
                    new_text.len() as i64,
                    now,
                    now,
                    metadata,
                ],
            );
            match result {
                Ok(_) => {
                    // Copy tag associations from the source row to the new id.
                    transaction
                        .execute(
                            "INSERT OR IGNORE INTO item_tags (item_id, tag)
                             SELECT ?2, tag FROM item_tags WHERE item_id = ?1",
                            params![id, new_id],
                        )
                        .map_err(|error| WriteError::Query(error.to_string()))?;
                    transaction
                        .commit()
                        .map_err(|error| WriteError::Query(error.to_string()))?;
                    return Ok(WriteOutcome {
                        id: new_id,
                        inserted: true,
                    });
                }
                // Only a uniqueness conflict is retried (id PK or (kind, content_hash)); a
                // malformed schema or a bad value is a real error and must surface.
                Err(error) if is_unique_violation(&error) => continue,
                Err(error) => return Err(WriteError::Query(error.to_string())),
            }
        }
        Err(WriteError::Query(
            "could not allocate a unique id for save-as-new".into(),
        ))
    }

    pub(in crate::history_write) fn exists(&self, id: &str) -> Result<(), WriteError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_write::test_support::*;
    use serde_json::json;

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
    fn capture_rich_writes_all_three_columns_and_falls_back_to_plain_text() {
        let (_root, store) = store("capture-rich");
        let outcome = store
            .capture_rich(
                "hello rich",
                Some("<p>hello <b>rich</b></p>"),
                Some(r"{\rtf1 hello rich}"),
                "test",
                false,
            )
            .expect("rich capture");
        assert!(outcome.inserted);
        let (text, html, rtf): (String, Option<String>, Option<String>) = store
            .conn()
            .query_row(
                "SELECT text_content, html_content, rtf_content FROM clipboard_items WHERE id = ?1",
                [&outcome.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("read rich columns");
        assert_eq!(text, "hello rich");
        assert_eq!(html.as_deref(), Some("<p>hello <b>rich</b></p>"));
        assert_eq!(rtf.as_deref(), Some(r"{\rtf1 hello rich}"));

        // No rich payload: SQL NULLs, text still stored and hash still text-based.
        let plain = store
            .capture_rich("plain body", None, None, "test", false)
            .expect("plain capture");
        let (text, html, rtf): (String, Option<String>, Option<String>) = store
            .conn()
            .query_row(
                "SELECT text_content, html_content, rtf_content FROM clipboard_items WHERE id = ?1",
                [&plain.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("read plain columns");
        assert_eq!(text, "plain body");
        assert!(
            html.is_none() && rtf.is_none(),
            "rich columns fall back to NULL"
        );
        assert_eq!(plain.id, format!("text-{}", content_hash("plain body")));
    }

    #[test]
    fn capture_rich_dedups_on_text_and_overwrites_rich_columns() {
        let (_root, store) = store("capture-rich-dedup");
        let first = store
            .capture_rich("shared text", Some("<i>old</i>"), None, "test", false)
            .expect("first capture");
        assert!(first.inserted);
        let second = store
            .capture_rich(
                "shared text",
                Some("<b>new</b>"),
                Some(r"{\rtf1 new}"),
                "test",
                false,
            )
            .expect("second capture");
        assert!(!second.inserted, "text-based hash must dedup");
        assert_eq!(second.id, first.id);
        assert_eq!(store.list_live().expect("list").len(), 1);
        let (html, rtf): (Option<String>, Option<String>) = store
            .conn()
            .query_row(
                "SELECT html_content, rtf_content FROM clipboard_items WHERE id = ?1",
                [&first.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read overwritten columns");
        assert_eq!(
            html.as_deref(),
            Some("<b>new</b>"),
            "rich payload refreshed"
        );
        assert_eq!(rtf.as_deref(), Some(r"{\rtf1 new}"));
        // Recapturing the same text with no payload clears the rich columns (documented above).
        store
            .capture_rich("shared text", None, None, "test", false)
            .expect("clear capture");
        let (html, rtf): (Option<String>, Option<String>) = store
            .conn()
            .query_row(
                "SELECT html_content, rtf_content FROM clipboard_items WHERE id = ?1",
                [&first.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read cleared columns");
        assert!(
            html.is_none() && rtf.is_none(),
            "recapture with None clears"
        );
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

    /// Seeds a live row with explicit kind/source/favorite and a distinct hash, plus tags, so
    /// save-as-new's inheritance and copy behavior can be checked deterministically.
    fn seed_source(
        store: &WriteStore,
        hash: &str,
        kind: &str,
        source_app: &str,
        favorite: bool,
    ) -> String {
        let id = format!("{kind}-{hash}");
        store
            .conn()
            .execute(
                "INSERT INTO clipboard_items
                    (id, kind, title, text_content, content_hash, source_app, size_bytes,
                     created_at_ms, last_used_at_ms, is_favorite, deleted, metadata_json)
                 VALUES (?1, ?2, ?2, ?2, ?3, ?4, 0, 1000, 1000, ?5, 0, '{\"keep\":true}')",
                params![id, kind, hash, source_app, i32::from(favorite)],
            )
            .expect("seed source row");
        id
    }

    #[test]
    fn save_as_new_creates_a_distinct_row_even_with_identical_text() {
        let (_root, store) = store("save-as-new-same");
        let source = store
            .capture("same body", "test-app", false)
            .expect("capture source");
        let new = store
            .save_as_new(&source.id, "Copy title", "same body")
            .expect("save as new");

        assert!(new.inserted);
        assert_ne!(new.id, source.id, "a new row must get a new id");
        assert_eq!(store.list_live().expect("live").len(), 2);
        // The new hash is namespaced, so it does not collide with the source's hash.
        let mut hashes: Vec<String> = store
            .conn()
            .prepare("SELECT content_hash FROM clipboard_items ORDER BY id")
            .expect("prepare")
            .query_map([], |row| row.get(0))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("collect");
        hashes.sort();
        assert_eq!(hashes.len(), 2);
        assert_ne!(hashes[0], hashes[1]);
    }

    #[test]
    #[allow(clippy::type_complexity)] // one-off 10-column row assertion in a test
    fn save_as_new_writes_title_text_custom_title_and_inherits_source_fields() {
        let (_root, store) = store("save-as-new-fields");
        let source = seed_source(&store, "src-hash", "link", "browser", true);
        store.add_tag(&source, "work").expect("tag source");
        store.add_tag(&source, "secret").expect("tag source");

        let new = store
            .save_as_new(&source, "My copy", "  edited body  ")
            .expect("save as new");

        let (kind, title, text, source_app, size, favorite, deleted, created, last_used, metadata): (
            String,
            String,
            String,
            Option<String>,
            i64,
            i32,
            i32,
            i64,
            Option<i64>,
            String,
        ) = store
            .conn()
            .query_row(
                "SELECT kind, title, text_content, source_app, size_bytes, is_favorite,
                        deleted, created_at_ms, last_used_at_ms, metadata_json
                   FROM clipboard_items WHERE id = ?1",
                [&new.id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                        row.get(8)?,
                        row.get(9)?,
                    ))
                },
            )
            .expect("read new row");
        assert_eq!(kind, "link", "inherits source kind");
        assert_eq!(title, "My copy");
        assert_eq!(text, "edited body", "text is trimmed");
        assert_eq!(
            source_app.as_deref(),
            Some("browser"),
            "inherits source_app"
        );
        assert_eq!(size, "edited body".len() as i64);
        assert_eq!(favorite, 0, "a copy is never a favorite");
        assert_eq!(deleted, 0);
        assert!(created >= 1000, "created_at_ms is refreshed to now");
        assert_eq!(last_used, Some(created));
        let (html, rtf): (Option<String>, Option<String>) = store
            .conn()
            .query_row(
                "SELECT html_content, rtf_content FROM clipboard_items WHERE id = ?1",
                [&new.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read rich fields");
        assert!(html.is_none() && rtf.is_none(), "rich content is cleared");
        let metadata: serde_json::Value =
            serde_json::from_str(&metadata).expect("metadata is JSON");
        assert_eq!(metadata["customTitle"], json!(1));
        assert_eq!(metadata["keep"], json!(true), "other metadata keys survive");
    }

    #[test]
    fn save_as_new_copies_tags_without_mutating_the_source() {
        let (_root, store) = store("save-as-new-tags");
        let source = store
            .capture("tagged", "test", false)
            .expect("capture source")
            .id;
        store.add_tag(&source, "work").expect("tag work");
        store.add_tag(&source, "zebra").expect("tag zebra");

        let new = store
            .save_as_new(&source, "Tagged copy", "tagged")
            .expect("save as new");

        assert_eq!(
            store.tags(&new.id).expect("new tags"),
            vec!["work", "zebra"]
        );
        assert_eq!(
            store.tags(&source).expect("source tags"),
            vec!["work", "zebra"],
            "source tags are unchanged"
        );
        let (title, text, hash): (String, String, String) = store
            .conn()
            .query_row(
                "SELECT title, text_content, content_hash FROM clipboard_items WHERE id = ?1",
                [&source],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("read source");
        assert_eq!(title, "tagged", "source title is untouched");
        assert_eq!(text, "tagged", "source body is untouched");
        assert_eq!(hash, content_hash("tagged"), "source hash is untouched");
    }

    #[test]
    fn save_as_new_rejects_missing_soft_deleted_and_empty_text() {
        let (_root, store) = store("save-as-new-errors");
        assert!(matches!(
            store.save_as_new("missing", "t", "body"),
            Err(WriteError::Missing(_))
        ));
        let source = store.capture("body", "test", false).expect("capture");
        assert!(matches!(
            store.save_as_new(&source.id, "t", "   "),
            Err(WriteError::Invalid(_))
        ));
        store.soft_delete(&source.id).expect("soft delete");
        assert!(matches!(
            store.save_as_new(&source.id, "t", "body"),
            Err(WriteError::Missing(_))
        ));
        assert_eq!(store.list_live().expect("live").len(), 0);
    }

    #[test]
    fn repeated_save_as_new_never_collides() {
        let (_root, store) = store("save-as-new-repeat");
        let source = store.capture("one body", "test", false).expect("capture");
        let mut ids = Vec::new();
        for _ in 0..8 {
            ids.push(
                store
                    .save_as_new(&source.id, "copy", "one body")
                    .expect("save as new")
                    .id,
            );
        }
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 8, "every save-as-new must get a unique id");
        assert_eq!(store.list_live().expect("live").len(), 9);
    }
}
