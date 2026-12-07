//! Schema DDL and pure helpers shared by the `history_write` submodules.
//!
//! Copied verbatim from the original single-file module: no SQL, hash or helper logic changed.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// Database path under the preview data root.
pub(in crate::history_write) const DATABASE_RELATIVE_PATH: &str =
    "storage/database/clipboard.sqlite3";

pub(in crate::history_write) const SCHEMA: &str = "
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
pub(in crate::history_write) fn csv_field(field: &str) -> String {
    if field.contains(',') || field.contains('"') || field.contains('\r') || field.contains('\n') {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

pub(in crate::history_write) fn content_hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(in crate::history_write) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// Process-wide counter that makes [`unique_suffix`] distinct even when two save-as-new calls
/// land in the same nanosecond (or the clock moves backwards).
pub(in crate::history_write) static SAVE_AS_NEW_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Builds a collision-resistant namespacing suffix without adding a uuid/rand dependency.
///
/// Combines the wall clock (nanoseconds), a monotonic atomic counter and the process id; the
/// counter alone already guarantees distinct values within one process, and the pid separates
/// concurrent preview processes that happen to share a data root. The caller additionally
/// re-checks uniqueness against the table, so even a hypothetical repeat of this suffix cannot
/// overwrite or collide with an existing row.
pub(in crate::history_write) fn unique_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let sequence = SAVE_AS_NEW_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:x}-{sequence:x}-{:x}", std::process::id())
}

/// True for the SQLite constraint errors that `save_as_new` can safely retry with a fresh
/// suffix (duplicate primary key or a `UNIQUE(kind, content_hash)` violation).
pub(in crate::history_write) fn is_unique_violation(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(info, _)
            if info.code == rusqlite::ErrorCode::ConstraintViolation
    )
}

/// Merges `customTitle = 1` into the source's metadata, preserving every other key.
pub(in crate::history_write) fn merge_custom_title(metadata_json: Option<&str>) -> String {
    let mut metadata: Map<String, Value> = metadata_json
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    metadata.insert("customTitle".to_owned(), json!(1));
    serde_json::to_string(&Value::Object(metadata))
        .unwrap_or_else(|_| "{\"customTitle\":1}".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_field_escapes_commas_quotes_and_newlines_per_rfc_4180() {
        assert_eq!(csv_field("plain text"), "plain text");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("he said \"hi\""), "\"he said \"\"hi\"\"\"");
        assert_eq!(csv_field("line1\nline2"), "\"line1\nline2\"");
    }
}
