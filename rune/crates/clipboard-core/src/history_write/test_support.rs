//! UT helpers shared by the `history_write` submodules.

use rusqlite::params;

use crate::history_write::WriteStore;

pub(super) const DAY_MS: i64 = 86_400_000;

pub(super) fn store(tag: &str) -> (std::path::PathBuf, WriteStore) {
    let root = crate::test_support::scratch(tag);
    let store = WriteStore::open(&root).expect("open preview store");
    (root, store)
}

/// Seeds a distinct active row with explicit activity times. `hash` must be unique so the
/// `(kind, content_hash)` uniqueness constraint does not merge rows.
pub(super) fn seed(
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

pub(super) fn live_ids(store: &WriteStore) -> Vec<String> {
    store
        .conn()
        .prepare("SELECT id FROM clipboard_items WHERE deleted = 0 ORDER BY id")
        .expect("prepare live query")
        .query_map([], |row| row.get(0))
        .expect("query live")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect live")
}
