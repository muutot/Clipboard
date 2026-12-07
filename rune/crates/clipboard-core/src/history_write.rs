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

use std::sync::Mutex;

use rusqlite::Connection;

mod export;
mod import;
mod schema;
mod stats;
mod store;
mod tags;
#[cfg(test)]
mod test_support;

pub use export::EXPORT_SCHEMA_VERSION;
pub use import::ImportReport;
pub use stats::StoreStats;
pub use store::WriteOutcome;

pub(in crate::history_write) use schema::{
    DATABASE_RELATIVE_PATH, SCHEMA, content_hash, csv_field, is_unique_violation,
    merge_custom_title, now_ms, unique_suffix,
};

/// Human-readable product marker stored in the export document.
pub(in crate::history_write) const EXPORT_FORMAT: &str = "clipboard-rune-preview";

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
