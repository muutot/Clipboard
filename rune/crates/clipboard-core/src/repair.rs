//! Pure, core-side database repair analysis for the Rune preview build.
//!
//! This mirrors the read-only side of the released build's repair path
//! (`src-tauri/src/storage/maintenance.rs`, `Database::repair`) and of its stricter recovery
//! validator (`src-tauri/src/storage/recovery.rs`, `validate_database_file`): run
//! `PRAGMA integrity_check` and report every message SQLite returns.
//!
//! It deliberately does **not** mirror the write side (`repair_database` -> `VACUUM INTO`
//! backup refresh, quarantine/rename, search-index reset). Those mutate files and belong to the
//! released app, not to UI-independent core. Every public function either takes a caller-owned
//! `Connection` or opens one file strictly read-only; all issue only read-only SQLite statements
//! and never write a database file. Callers must still pass a preview database: the released
//! database must never be handed to this module for writing, and this module never writes at all.

use std::path::Path;

use rusqlite::{Connection, OpenFlags};

/// What `PRAGMA integrity_check` reported for one database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityReport {
    /// `true` only when SQLite returned exactly one row containing `ok`, matching the released
    /// recovery validator rather than the looser first-row check in `Database::repair`.
    pub ok: bool,
    /// All message rows, in SQLite's order. A healthy database yields `["ok"]`; a damaged one
    /// yields one or more problem descriptions.
    pub messages: Vec<String>,
}

/// Failures raised while inspecting a database.
#[derive(Debug)]
pub enum RepairError {
    /// SQLite could not run the statement (not a database, locked file, I/O error, ...).
    Sqlite(rusqlite::Error),
}

impl From<rusqlite::Error> for RepairError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl std::fmt::Display for RepairError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(error) => write!(formatter, "database integrity check failed: {error}"),
        }
    }
}

impl std::error::Error for RepairError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(error) => Some(error),
        }
    }
}

/// Reduces the pragma's rows to a report. Kept separate so the `ok` rule is testable without
/// depending on SQLite producing a particular corruption message.
fn report_from_messages(messages: Vec<String>) -> IntegrityReport {
    let ok = messages.len() == 1 && messages.first().map(String::as_str) == Some("ok");
    IntegrityReport { ok, messages }
}

/// Runs `PRAGMA integrity_check` on `conn` and returns every message.
///
/// Read-only: the pragma inspects pages but writes none, and this function does no file I/O. The
/// connection's flags and `query_only` state remain the caller's responsibility (see
/// `crate::history::HistoryReader` for the read-only released-database handle).
pub fn check_integrity(conn: &Connection) -> Result<IntegrityReport, RepairError> {
    let mut statement = conn.prepare("PRAGMA integrity_check")?;
    let messages = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(report_from_messages(messages))
}

/// Opens `path` strictly read-only and runs [`check_integrity`] on it.
///
/// This is the app-facing entry point: it keeps the read-only connection flags and `query_only`
/// guard inside core, mirroring `crate::history::HistoryReader::open_file` (`history.rs:53-64`).
/// A missing file is reported as a SQLite open failure and is **never created**: `READ_ONLY`
/// without `SQLITE_OPEN_CREATE` cannot materialize an empty database. `PRAGMA query_only = ON`
/// is belt and braces so even a future edit that issues a write statement here fails instead of
/// damaging a user's history. The file is closed when this function returns.
pub fn check_integrity_file(path: &Path) -> Result<IntegrityReport, RepairError> {
    let connection = open_read_only_guarded(path)?;
    check_integrity(&connection)
}

/// Opens `path` with the same read-only guard as [`check_integrity_file`] and returns both the
/// pragma report and the extra read-only counts from [`check_integrity_detail`] using one
/// connection. The file is never created and no statement here writes to it.
pub fn check_integrity_file_with_detail(
    path: &Path,
) -> Result<(IntegrityReport, IntegrityDetail), RepairError> {
    let connection = open_read_only_guarded(path)?;
    Ok((
        check_integrity(&connection)?,
        check_integrity_detail(&connection)?,
    ))
}

/// Opens `path` read-only with the concurrent-writer guard. Shared with the unit test so the
/// applied pragmas are verified on the real production connection setup.
fn open_read_only_guarded(path: &Path) -> Result<Connection, RepairError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(path, flags)?;
    // Wait for a concurrent writer instead of failing instantly with SQLITE_BUSY. The released
    // build writes this same file; 5s matches `src-tauri/src/storage/recovery.rs`.
    connection.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA query_only = ON;")?;
    Ok(connection)
}

/// Read-only counts of tag-table inconsistencies in one database.
///
/// Both counters are informational: the released schema cascades `item_tags` on item deletion, so
/// a non-zero `dangling_associations` points at a legacy/damaged file, while `stale_registry` only
/// records `tags` rows no item references (harmless by design in `history_write::tags`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OrphanTagCounts {
    /// `item_tags` rows whose `item_id` has no matching `clipboard_items.id`.
    pub dangling_associations: usize,
    /// `tags` registry rows never referenced by any `item_tags` row.
    pub stale_registry: usize,
}

/// Read-only counts of repeated `content_hash` values in one database.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DuplicateHashCounts {
    /// Distinct `content_hash` values used by more than one row.
    pub distinct_hashes: usize,
    /// Total rows inside those duplicate groups (at least twice `distinct_hashes`).
    pub rows: usize,
}

/// Extra read-only integrity counts that complement [`IntegrityReport`].
///
/// Every field comes from a `SELECT` / `PRAGMA table_info` against a caller-owned connection; no
/// table is created, no row is written, and a legacy database missing a table or column reports
/// zero for that check instead of an error.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IntegrityDetail {
    pub orphan_tags: OrphanTagCounts,
    pub duplicate_hashes: DuplicateHashCounts,
    /// Rows with a non-NULL `metadata_json` that SQLite's `json_valid` rejects.
    pub malformed_metadata_json: usize,
}

/// True when `name` is a real table (not a view) in `sqlite_master`.
fn has_table(conn: &Connection, name: &str) -> Result<bool, RepairError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

/// True when `clipboard_items` declares `column`. Legacy profiles predate `metadata_json`, so the
/// checks must degrade to zero rather than fail with "no such column".
fn has_column(conn: &Connection, column: &str) -> Result<bool, RepairError> {
    let mut statement = conn.prepare("PRAGMA table_info(clipboard_items)")?;
    let columns = statement.query_map([], |row| row.get::<_, String>(1))?;
    for name in columns {
        if name? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Counts tag associations that point at no item plus registry tags no item references.
///
/// Read-only: two `SELECT COUNT(*)` statements with `NOT EXISTS` subqueries. Missing `item_tags`
/// or `tags` tables are treated as "nothing to check" (older profiles have no tag tables), and
/// nothing is created.
pub fn check_orphan_tags(conn: &Connection) -> Result<OrphanTagCounts, RepairError> {
    if !has_table(conn, "clipboard_items")? || !has_table(conn, "item_tags")? {
        return Ok(OrphanTagCounts::default());
    }
    let dangling: i64 = conn.query_row(
        "SELECT COUNT(*) FROM item_tags AS it
          WHERE NOT EXISTS (SELECT 1 FROM clipboard_items AS ci WHERE ci.id = it.item_id)",
        [],
        |row| row.get(0),
    )?;
    let stale = if has_table(conn, "tags")? {
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tags AS t
              WHERE NOT EXISTS (SELECT 1 FROM item_tags AS it WHERE it.tag = t.name)",
            [],
            |row| row.get(0),
        )?;
        count as usize
    } else {
        0
    };
    Ok(OrphanTagCounts {
        dangling_associations: dangling as usize,
        stale_registry: stale,
    })
}

/// Counts `content_hash` values shared by more than one `clipboard_items` row.
///
/// Read-only: one grouped `SELECT`. The released schema has `UNIQUE(kind, content_hash)`, so a
/// repeated hash is normally a cross-kind collision; a legacy file without that constraint can
/// also produce same-kind duplicates. Both are counted here. Empty/NULL hashes are ignored.
pub fn check_duplicate_hashes(conn: &Connection) -> Result<DuplicateHashCounts, RepairError> {
    if !has_table(conn, "clipboard_items")? || !has_column(conn, "content_hash")? {
        return Ok(DuplicateHashCounts::default());
    }
    let (distinct, rows): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(n), 0) FROM (
            SELECT content_hash, COUNT(*) AS n
              FROM clipboard_items
             WHERE content_hash IS NOT NULL AND content_hash <> ''
             GROUP BY content_hash
            HAVING COUNT(*) > 1
         )",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(DuplicateHashCounts {
        distinct_hashes: distinct as usize,
        rows: rows as usize,
    })
}

/// Counts rows whose `metadata_json` is present but not valid JSON according to SQLite.
///
/// Read-only: `json_valid` is a pure scalar function. A missing column or table yields zero.
pub fn check_malformed_metadata_json(conn: &Connection) -> Result<usize, RepairError> {
    if !has_table(conn, "clipboard_items")? || !has_column(conn, "metadata_json")? {
        return Ok(0);
    }
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM clipboard_items
          WHERE metadata_json IS NOT NULL AND NOT json_valid(metadata_json)",
        [],
        |row| row.get(0),
    )?;
    Ok(count as usize)
}

/// Runs every extra read-only check on `conn`. See [`check_orphan_tags`],
/// [`check_duplicate_hashes`] and [`check_malformed_metadata_json`] for their definitions.
pub fn check_integrity_detail(conn: &Connection) -> Result<IntegrityDetail, RepairError> {
    Ok(IntegrityDetail {
        orphan_tags: check_orphan_tags(conn)?,
        duplicate_hashes: check_duplicate_hashes(conn)?,
        malformed_metadata_json: check_malformed_metadata_json(conn)?,
    })
}

/// Outcome of an FTS reindex request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReindexOutcome {
    /// The database has no FTS virtual table. Nothing was created, rebuilt or otherwise changed.
    NoIndex,
    /// FTS virtual tables were found by inspecting `sqlite_master`; their names are returned for
    /// a preview-only rebuild step. This module never issues that write SQL itself, because the
    /// same function can be handed a connection to the released database.
    NeedsRebuild(Vec<String>),
}

/// Detects SQLite FTS virtual tables on `conn` without creating or modifying anything.
///
/// Rune has no FTS table anywhere in `rune/` and keeps its derived search index in a separate
/// directory, so a Rune database returns [`ReindexOutcome::NoIndex`] — there is no index to
/// rebuild. Detection reads `sqlite_master.sql` rather than guessing from table names, so a
/// plain table called `fts` is not mistaken for a virtual one.
///
/// A future preview-only caller can rebuild each reported table with
/// `INSERT INTO "name"("name") VALUES('rebuild')`, quoting the identifier as the private
/// `quote_identifier` helper does; that operation is intentionally outside this read-only module.
pub fn reindex_fts(conn: &Connection) -> Result<ReindexOutcome, RepairError> {
    let mut statement = conn.prepare(
        "SELECT name FROM sqlite_master
          WHERE type = 'table'
            AND sql LIKE '%VIRTUAL TABLE%'
            AND sql LIKE '%USING FTS%'
          ORDER BY name",
    )?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if names.is_empty() {
        Ok(ReindexOutcome::NoIndex)
    } else {
        Ok(ReindexOutcome::NeedsRebuild(names))
    }
}

/// Quotes a SQLite identifier for safe interpolation (`"` doubled). Used by documentation only
/// today; kept here so a future rebuild helper cannot forget to escape a `sqlite_master` name.
#[allow(dead_code)]
fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::{
        DuplicateHashCounts, IntegrityDetail, IntegrityReport, OrphanTagCounts, ReindexOutcome,
        check_duplicate_hashes, check_integrity, check_integrity_detail, check_integrity_file,
        check_integrity_file_with_detail, check_malformed_metadata_json, check_orphan_tags,
        reindex_fts, report_from_messages,
    };
    use rusqlite::Connection;

    #[test]
    fn healthy_database_reports_ok() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE items (id TEXT PRIMARY KEY, body TEXT);")
            .unwrap();
        conn.execute(
            "INSERT INTO items (id, body) VALUES (?1, ?2)",
            rusqlite::params!["one", "content"],
        )
        .unwrap();

        assert_eq!(
            check_integrity(&conn).unwrap(),
            IntegrityReport {
                ok: true,
                messages: vec!["ok".to_owned()],
            }
        );
    }

    #[test]
    fn check_integrity_file_reports_ok_on_a_healthy_file() {
        let dir = crate::test_support::scratch("repair-file-healthy");
        let path = dir.join("healthy.sqlite3");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE items (id TEXT PRIMARY KEY, body TEXT);")
                .unwrap();
        }

        assert_eq!(
            check_integrity_file(&path).unwrap(),
            IntegrityReport {
                ok: true,
                messages: vec!["ok".to_owned()],
            }
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn check_integrity_file_never_creates_a_missing_file() {
        let dir = crate::test_support::scratch("repair-file-missing");
        let path = dir.join("absent.sqlite3");
        assert!(!path.exists());

        assert!(matches!(
            check_integrity_file(&path),
            Err(super::RepairError::Sqlite(_))
        ));
        assert!(
            !path.exists(),
            "a read-only open must not materialize an empty database"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn check_integrity_file_opens_with_query_only() {
        // Structural proof of the read-only boundary: the file helper uses the same flags as
        // `HistoryReader::open_file`; a write through such a connection is rejected by SQLite.
        let dir = crate::test_support::scratch("repair-file-readonly");
        let path = dir.join("readonly.sqlite3");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE items (id TEXT PRIMARY KEY);")
                .unwrap();
        }
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&path, flags).unwrap();
        conn.execute_batch("PRAGMA query_only = ON;").unwrap();
        assert_eq!(
            check_integrity(&conn).unwrap(),
            IntegrityReport {
                ok: true,
                messages: vec!["ok".to_owned()],
            }
        );
        assert!(
            conn.execute("INSERT INTO items (id) VALUES ('x')", [])
                .is_err(),
            "query_only must reject writes on the connection used for the check"
        );
        drop(conn);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn read_only_connection_has_busy_timeout_and_query_only() {
        // Structural proof of the concurrent-writer guard: the opened file connection must carry
        // both pragmas. A timing-based "waits instead of failing" test would depend on wall-clock
        // scheduling and be flaky; reading the pragmas back is deterministic and proves the exact
        // setting that makes SQLite wait rather than return SQLITE_BUSY immediately.
        let dir = crate::test_support::scratch("repair-file-busy-timeout");
        let path = dir.join("guarded.sqlite3");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE items (id TEXT PRIMARY KEY);")
                .unwrap();
        }
        let conn = super::open_read_only_guarded(&path).unwrap();

        let timeout: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .unwrap();
        let query_only: i64 = conn
            .query_row("PRAGMA query_only", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            timeout, 5000,
            "busy_timeout must hold when a writer is active"
        );
        assert_eq!(query_only, 1, "read-only guard must remain in place");

        drop(conn);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn multiple_integrity_messages_are_not_ok() {
        // Covers the damaged-database branch without relying on a particular SQLite corruption
        // fixture: the released validator likewise requires exactly one "ok" row.
        assert_eq!(
            report_from_messages(vec![
                "*** in database main ***".to_owned(),
                "Page 3 is never used".to_owned(),
            ]),
            IntegrityReport {
                ok: false,
                messages: vec![
                    "*** in database main ***".to_owned(),
                    "Page 3 is never used".to_owned(),
                ],
            }
        );
        assert!(!report_from_messages(vec![]).ok);
        assert!(!report_from_messages(vec!["ok".to_owned(), "ok".to_owned()]).ok);
    }

    #[test]
    fn damaged_database_file_is_reported_as_a_sqlite_error() {
        let dir = crate::test_support::scratch("repair-corrupt");
        let path = dir.join("damaged.sqlite3");
        std::fs::write(&path, b"not a sqlite database").unwrap();
        let conn = Connection::open(&path).unwrap();

        assert!(matches!(
            check_integrity(&conn),
            Err(super::RepairError::Sqlite(_))
        ));

        drop(conn);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_fts_table_means_no_index_to_rebuild() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE items (id TEXT PRIMARY KEY);
             CREATE TABLE fts (note TEXT);",
        )
        .unwrap();

        assert_eq!(reindex_fts(&conn).unwrap(), ReindexOutcome::NoIndex);

        // Nothing was created or changed by the analysis.
        let tables: Vec<String> = {
            let mut statement = conn
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
                .unwrap();
            statement
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert_eq!(tables, vec!["fts".to_owned(), "items".to_owned()]);
    }

    #[test]
    fn orphan_tags_counts_dangling_associations_and_stale_registry() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE clipboard_items (id TEXT PRIMARY KEY);
             CREATE TABLE tags (name TEXT PRIMARY KEY, color TEXT NOT NULL DEFAULT '');
             CREATE TABLE item_tags (item_id TEXT NOT NULL, tag TEXT NOT NULL,
                                     PRIMARY KEY (item_id, tag));
             INSERT INTO clipboard_items (id) VALUES ('a');
             INSERT INTO tags (name) VALUES ('work'), ('zebra');
             INSERT INTO item_tags (item_id, tag) VALUES ('a', 'work'), ('ghost', 'orphan');",
        )
        .unwrap();

        assert_eq!(
            check_orphan_tags(&conn).unwrap(),
            OrphanTagCounts {
                dangling_associations: 1,
                stale_registry: 1,
            }
        );
    }

    #[test]
    fn duplicate_hashes_counts_repeated_values_and_affected_rows() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE clipboard_items (
                 id TEXT PRIMARY KEY, kind TEXT NOT NULL, content_hash TEXT NOT NULL,
                 UNIQUE (kind, content_hash));
             INSERT INTO clipboard_items (id, kind, content_hash) VALUES
                 ('a', 'text', 'h1'), ('b', 'link', 'h1'),
                 ('c', 'text', 'h2'), ('d', 'file', 'h2'), ('e', 'text', 'h3');",
        )
        .unwrap();

        assert_eq!(
            check_duplicate_hashes(&conn).unwrap(),
            DuplicateHashCounts {
                distinct_hashes: 2,
                rows: 4,
            }
        );
    }

    #[test]
    fn malformed_metadata_json_counts_only_invalid_text() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE clipboard_items (id TEXT PRIMARY KEY, metadata_json TEXT);
             INSERT INTO clipboard_items (id, metadata_json) VALUES
                 ('valid-object', '{}'), ('valid-array', '[]'),
                 ('broken', 'not json'), ('absent', NULL);",
        )
        .unwrap();

        assert_eq!(check_malformed_metadata_json(&conn).unwrap(), 1);
    }

    #[test]
    fn legacy_database_without_tag_tables_or_columns_yields_zero_detail() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE clipboard_items (id TEXT PRIMARY KEY);")
            .unwrap();

        assert_eq!(
            check_integrity_detail(&conn).unwrap(),
            IntegrityDetail::default()
        );
    }

    #[test]
    fn integrity_detail_runs_on_a_query_only_connection() {
        // Structural proof of the read-only boundary: the grouped SELECTs and PRAGMA reads must
        // succeed on a connection that rejects every write.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE clipboard_items (id TEXT PRIMARY KEY, content_hash TEXT, metadata_json TEXT);
             CREATE TABLE tags (name TEXT PRIMARY KEY);
             CREATE TABLE item_tags (item_id TEXT, tag TEXT);",
        )
        .unwrap();
        conn.execute_batch("PRAGMA query_only = ON;").unwrap();

        assert_eq!(
            check_integrity_detail(&conn).unwrap(),
            IntegrityDetail::default()
        );
        assert!(
            conn.execute("INSERT INTO tags (name) VALUES ('x')", [])
                .is_err(),
            "query_only must reject writes on the check connection"
        );
    }

    #[test]
    fn check_integrity_file_with_detail_reports_ok_and_zero_counts() {
        let dir = crate::test_support::scratch("repair-file-detail");
        let path = dir.join("healthy.sqlite3");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE clipboard_items (id TEXT PRIMARY KEY, content_hash TEXT, metadata_json TEXT);",
            )
            .unwrap();
        }

        let (report, detail) = check_integrity_file_with_detail(&path).unwrap();
        assert_eq!(
            report,
            IntegrityReport {
                ok: true,
                messages: vec!["ok".to_owned()],
            }
        );
        assert_eq!(detail, IntegrityDetail::default());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
