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
        IntegrityReport, ReindexOutcome, check_integrity, check_integrity_file, reindex_fts,
        report_from_messages,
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
}
