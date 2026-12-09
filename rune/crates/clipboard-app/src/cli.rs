//! Pure command-line dispatch for the Rune preview (`clipboard-rune --cli <command> [args]`).
//!
//! This is a **local, mostly read-only subset** of the released CLI contract documented in
//! `dsh/rune-cli-contract.md`: `list`, `search`, `stats` (count of live items via
//! `HistoryReader::item_count`) and `export` (json/csv/text snapshot with optional
//! `--favorite` / `--kind` / `--from` / `--to` filters). The default json path reuses the headless
//! export path. `--from`/`--to` accept UTC epoch milliseconds or `YYYY-MM-DD` (midnight UTC) and
//! use a half-open `[from, to)` interval; the calendar form is parsed with `chrono`.
//! Three write-side commands are also closed locally:
//! - `get <id> [--output-path PATH]` exports one live row's **full text** from the preview store
//!   to stdout (or a file), the data-export half of the released `copy` contract.
//! - `copy <id>` goes one step further: it writes that text to the OS clipboard through Rune's
//!   synchronous, process-level clipboard worker (`rune::clipboard::clipboard_write_formats`) and
//!   prints `copied item: {id}`. It needs no `App`, `Tx`, event loop or startup-order change; the
//!   worker spawns its own OS thread on first use. Reading the row stays read-only, so ADR-06 does
//!   not apply. The released `copy` also stamps `last_used_at_ms`; that usage side effect is not
//!   reproduced here (the preview core has no such write API).
//! - `delete <id> [--permanent]` soft-deletes a live row, or hard-deletes a row **already in the
//!   recycle bin** when `--permanent` is given (`WriteStore::list_deleted` gate).
//!
//! `paste` reads plain text from the same lazy worker, runs the pure
//! `clipboard_core::capture_gate::evaluate` privacy decision (paused → too large → sensitive →
//! allow) with policy values from the preview `conf/settings.json` in **Regex** sensitive mode,
//! and captures allowed text through `WriteStore::capture(text, "CLI", false)`. Rejections return
//! the release reason and write nothing. Like `delete`, `paste` refuses the released app's
//! read-only root through the same predicate as `app/setup.rs::api_write_capable` (ADR-06).
//! `backup-create` and `backup-inspect` implement only the F61 stage-A **metadata snapshot**
//! (`dsh/rune-backup-contract.md` §4): they never carry image/file resource bytes and never claim
//! to restore them. No GUI, window or event loop is started by anything in this module.
//!
//! F61 stage B/C/D are also wired here, with the ADR-06 preview-root gate on both write paths:
//! - `backup-create-zip` builds a Rune-native byte ZIP from `export_all()` into the preview root;
//! - `backup-preview <zip-path>` reads a ZIP's manifest counts without extracting or writing;
//! - `backup-restore <zip-path>` verifies the ZIP and restores text/link rows into the preview
//!   store only. These never touch the released library. The three new subcommands take exactly
//!   one path and reject export/import flags like the stage-A backup commands.
//!
//! Output intentionally matches the release CLI so scripts see the same shape: `list`/`search`
//! print `[id] title - text` (`src-tauri/src/cli/mod.rs:188-207`) and `stats` prints
//! `total clipboard items: N` (`src-tauri/src/cli/mod.rs:181-184`). The release format is
//! ambiguous when a title contains ` - `; if a machine-parseable stream is required, the local
//! JSON Lines variant can be reintroduced behind an explicit opt-in flag, but the default stays
//! release-aligned. Parsing mirrors the released `src-tauri/src/cli/args.rs:30-212` where it fits,
//! with one deliberate Rune difference: `list [limit]` and `search <query> [limit]` accept a
//! positional limit (the release build only accepts `--limit`).
//!
//! `search` also accepts an opt-in `--sort relevance`, OFF by default so the plain recency order
//! is byte-for-byte unchanged. It only reorders the rows already fetched by `list_filtered`, using
//! core's approximate title/text/source TF + first-position scorer. The released build ranks BM25
//! over a whitespace-joined N-gram index, so neither the scores nor the order are guaranteed to
//! match it; this flag does NOT claim F10 ranking equivalence.

use chrono::NaiveDate;
use std::path::{Path, PathBuf};

use clipboard_core::Paths;
use clipboard_core::backup::{
    RestoreReport, create_backup_zip, create_metadata_snapshot, preview_backup_zip,
    restore_backup_zip, validate_metadata_snapshot,
};
use clipboard_core::capture_gate::{self, CapturePolicy, CaptureVerdict, SensitiveMatchMode};
use clipboard_core::export_text::render_plain_text;
use clipboard_core::history::{HistoryReader, HistoryRow};
use clipboard_core::history_write::{ImportReport, WriteStore};
use clipboard_core::settings::SettingsStore;
use rune::clipboard::ClipboardOffer;

mod commands;
mod parse;

use commands::*;
pub(crate) use commands::{run_export_csv, run_export_json_filtered, run_export_text};
use parse::*;

/// F59 GUI arbitrary-date export: re-expose the CLI's `--from`/`--to` boundary parser to the
/// main-window export action so the GUI accepts exactly the same `YYYY-MM-DD` (UTC midnight) and
/// UTC-epoch-millisecond forms the CLI does — one parser, no divergent copy. The wrapper lives in
/// `cli.rs` because `parse_boundary` itself is `pub(super)` inside the private `parse` submodule;
/// keeping it here avoids widening that submodule's API just for the view.
pub(crate) fn parse_export_boundary(value: &str, name: &str) -> Result<i64, String> {
    parse_boundary(value, name)
}

/// Release CLI default from `src-tauri/src/cli/mod.rs:97`; `HistoryReader` clamps to 1..500
/// (`rune/crates/clipboard-core/src/history.rs:105`), matching the page-size cap.
const DEFAULT_LIST_LIMIT: u32 = 20;
/// Release CLI default from `src-tauri/src/cli/mod.rs:111`.
const DEFAULT_SEARCH_LIMIT: u32 = 50;

const PREVIEW_ROOT_DENIED: &str = "ADR-06: refused - the released data root is read-only; \
     --cli get/delete/paste/backup only run against the preview data root";

/// Plain-text UTF-8 MIME read by Rune's clipboard worker. Windows maps this to `CF_UNICODETEXT`
/// (decoded to UTF-8) before falling back to a registered format of the same name.
const CLIPBOARD_TEXT_MIME: &str = "text/plain;charset=utf-8";
/// Released inventory keys mirrored by `app/write.rs::capture_policy`.
const SETTINGS_MAX_BYTES_KEY: &str = "general.max-text-capture-size";
const SETTINGS_PAUSE_KEY: &str = "recording.pause";
const SETTINGS_SENSITIVE_KEY: &str = "capture.sensitive-patterns";
/// Released settings-file path under the preview data root (ADR-06: never the released root).
const SETTINGS_RELATIVE_PATH: &str = "conf/settings.json";

/// Rejection reasons aligned with the released `ManualTextRejection::message`
/// (`src-tauri/src/state.rs:256-263`). The CLI returns them as errors and writes nothing.
fn format_paste_rejection(verdict: CaptureVerdict) -> String {
    match verdict {
        CaptureVerdict::Paused => "clipboard capture is paused".to_owned(),
        CaptureVerdict::TooLarge { .. } => {
            "text exceeds the configured maximum capture size".to_owned()
        }
        CaptureVerdict::Sensitive { .. } => {
            "clipboard text matches a sensitive-content pattern".to_owned()
        }
        CaptureVerdict::Allow => {
            unreachable!("format_paste_rejection is only called for non-allow verdicts")
        }
    }
}

/// Release-aligned success lines, kept as pure formatters so output shape is unit-testable
/// (`src-tauri/src/cli/mod.rs:124` and `:148`).
fn format_copied_line(id: &str) -> String {
    format!("copied item: {id}")
}

fn format_saved_clipboard_line(id: &str) -> String {
    format!("saved clipboard item: {id}")
}

const USAGE: &str = "usage: clipboard-rune --cli <list [limit]|search <query> [limit] [--sort recency|relevance]|stats|export [--format json|csv|text] [--favorite] [--kind <kind>] [--from <utc-ms|YYYY-MM-DD>] [--to <utc-ms|YYYY-MM-DD>] <path>|import <path> [--format json|csv]|backup-create <path>|backup-inspect <path>|backup-create-zip|backup-preview <zip-path>|backup-restore <zip-path>|copy <id> [--query ID]|paste|get <id> [--output-path PATH]|delete <id> [--permanent]>";

/// Export format selected by `export --format`. Defaults to `Json` for backwards compatibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    Json,
    Csv,
    Text,
}

impl ExportFormat {
    /// Parses a `--format` value. Unknown formats are rejected rather than silently defaulted.
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "json" => Ok(Self::Json),
            "csv" => Ok(Self::Csv),
            "text" => Ok(Self::Text),
            other => Err(format!(
                "unknown export format '{other}'; expected json, csv or text"
            )),
        }
    }

    /// Next format in the GUI's JSON → CSV → TEXT → JSON cycle. Pure so the cycle is unit-testable
    /// without touching the view-local `EXPORT_FORMAT` cell in `view/chrome.rs`.
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Json => Self::Csv,
            Self::Csv => Self::Text,
            Self::Text => Self::Json,
        }
    }

    /// Short label for the format button and the status line. Living on the enum keeps the two
    /// surfaces from drifting apart.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Csv => "CSV",
            Self::Text => "TEXT",
        }
    }

    /// Canonical file suffix. The GUI builds `<preview data root>/export.<suffix>` from this, and
    /// the CSV/TXT writers below force the same suffix through `with_extension`.
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Csv => "csv",
            Self::Text => "txt",
        }
    }
}

/// Import format selected by `import --format`. Unknown formats are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImportFormat {
    Json,
    Csv,
}

impl ImportFormat {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "json" => Ok(Self::Json),
            "csv" => Ok(Self::Csv),
            other => Err(format!(
                "unknown import format '{other}'; expected json or csv"
            )),
        }
    }
}

/// Parsed commands. Kept small and pure so routing is unit-testable without touching a database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    List {
        limit: u32,
    },
    Search {
        query: String,
        limit: u32,
        /// Opt-in approximate relevance ordering; false keeps the SQL recency order.
        sort_relevance: bool,
    },
    Stats,
    Export {
        path: PathBuf,
        format: ExportFormat,
        favorite_only: bool,
        kind: Option<String>,
        from_ms: Option<i64>,
        to_ms: Option<i64>,
    },
    Import {
        path: PathBuf,
        format: ImportFormat,
    },
    BackupCreate {
        path: PathBuf,
    },
    BackupInspect {
        path: PathBuf,
    },
    /// F61 stage B: build a Rune-native byte ZIP from `export_all()` in the preview root.
    BackupCreateZip,
    /// F61 stage C: read a ZIP manifest's counts without extracting or writing anything.
    BackupPreview {
        path: PathBuf,
    },
    /// F61 stage D: verify a ZIP and restore text/link rows into the preview store only.
    BackupRestore {
        path: PathBuf,
    },
    /// Export one live row's full text: the preview-only half of the released `copy`.
    Get {
        id: String,
        output_path: Option<PathBuf>,
    },
    /// Writes one live row's full text to the OS clipboard (released `copy` contract).
    Copy {
        id: String,
    },
    /// Reads OS clipboard text through the privacy gate and captures it into the preview store.
    Paste,
    /// Soft-delete a live row, or hard-delete a recycle-bin row with `--permanent`.
    Delete {
        id: String,
        permanent: bool,
    },
}

/// Read the process arguments and return the tail after `--cli`. Returns `None` when this is a
/// normal GUI launch. Non-UTF-8 arguments are rejected explicitly instead of panicking, matching
/// the release contract "arguments must be UTF-8" (`dsh/rune-cli-contract.md:26`).
pub(crate) fn extract_cli_args() -> Option<Vec<String>> {
    let mut args = std::env::args_os();
    let _executable = args.next()?;
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--cli")) {
        return None;
    }
    let parsed = args
        .map(|arg| match arg.into_string() {
            Ok(value) => value,
            Err(_) => {
                eprintln!("clipboard-rune cli failed: arguments must be valid UTF-8");
                std::process::exit(1);
            }
        })
        .collect::<Vec<_>>();
    Some(parsed)
}

/// Parse `list/search/stats/export/import/backup-create/backup-inspect/get/delete/copy/paste` and
/// their options. Unknown commands and malformed options return `Err`, which `main` renders on
/// stderr with a non-zero exit status.
pub(crate) fn parse(args: &[String]) -> Result<Command, String> {
    let Some((name, rest)) = args.split_first() else {
        return Err(format!("missing command; {USAGE}"));
    };
    match name.as_str() {
        "list" => parse_list(rest),
        "search" => parse_search(rest),
        "stats" => {
            if !rest.is_empty() {
                return Err("stats takes no arguments".to_owned());
            }
            Ok(Command::Stats)
        }
        "export" => parse_export(rest),
        "import" => parse_import(rest),
        "backup-create" => parse_backup(rest, "backup-create"),
        "backup-inspect" => parse_backup(rest, "backup-inspect"),
        "backup-create-zip" => parse_backup_zip(rest, "backup-create-zip"),
        "backup-preview" => parse_backup_zip(rest, "backup-preview"),
        "backup-restore" => parse_backup_zip(rest, "backup-restore"),
        "get" => parse_get(rest),
        "delete" => parse_delete(rest),
        "copy" => parse_copy(rest),
        "paste" => parse_paste(rest),
        other => Err(format!("unknown command '{other}'; {USAGE}")),
    }
}

/// Execute a parsed invocation. All output goes to stdout; diagnostics are returned to `main`.
pub(crate) fn run(args: &[String]) -> Result<(), String> {
    match parse(args)? {
        Command::List { limit } => print_list(limit),
        Command::Search {
            query,
            limit,
            sort_relevance,
        } => print_search(&query, limit, sort_relevance),
        Command::Stats => print_stats(),
        Command::Export {
            path,
            format,
            favorite_only,
            kind,
            from_ms,
            to_ms,
        } => {
            let data_root = preview_write_root(&Paths::for_current_executable())?;
            // The exact default invocation keeps the headless path (JSON + `<stem>.stats.json`)
            // byte-for-byte. Any format or filter change takes the dedicated writers below.
            // A date bound must also bypass that path or it would be silently ignored.
            if format == ExportFormat::Json
                && !favorite_only
                && kind.is_none()
                && from_ms.is_none()
                && to_ms.is_none()
            {
                return crate::run_export(&data_root, &path);
            }
            match format {
                ExportFormat::Json => run_export_json_filtered(
                    &data_root,
                    &path,
                    favorite_only,
                    kind.as_deref(),
                    from_ms,
                    to_ms,
                ),
                ExportFormat::Csv => run_export_csv(
                    &data_root,
                    &path,
                    favorite_only,
                    kind.as_deref(),
                    from_ms,
                    to_ms,
                ),
                ExportFormat::Text => run_export_text(
                    &data_root,
                    &path,
                    favorite_only,
                    kind.as_deref(),
                    from_ms,
                    to_ms,
                ),
            }
        }
        Command::Import { path, format } => run_import(&path, format),
        Command::BackupCreate { path } => run_backup_create(&path),
        Command::BackupInspect { path } => run_backup_inspect(&path),
        Command::BackupCreateZip => run_backup_create_zip(),
        Command::BackupPreview { path } => run_backup_preview(&path),
        Command::BackupRestore { path } => run_backup_restore(&path),
        Command::Get { id, output_path } => run_get(&id, output_path.as_deref()),
        Command::Copy { id } => run_copy(&id),
        Command::Paste => run_paste(),
        Command::Delete { id, permanent } => run_delete(&id, permanent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn list_defaults_to_release_limit_and_accepts_positional_or_flag() {
        assert_eq!(
            parse(&args(&["list"])).unwrap(),
            Command::List { limit: 20 }
        );
        assert_eq!(
            parse(&args(&["list", "5"])).unwrap(),
            Command::List { limit: 5 }
        );
        assert_eq!(
            parse(&args(&["list", "--limit=7"])).unwrap(),
            Command::List { limit: 7 }
        );
        assert!(parse(&args(&["list", "5", "--limit", "7"])).is_err());
        assert!(parse(&args(&["list", "--query", "x"])).is_err());
        assert!(parse(&args(&["list", "0"])).is_err());
        assert!(parse(&args(&["list", "--limit=0"])).is_err());
    }

    #[test]
    fn search_routes_query_and_limit_in_both_forms() {
        assert_eq!(
            parse(&args(&["search", "alpha"])).unwrap(),
            Command::Search {
                query: "alpha".into(),
                limit: 50,
                sort_relevance: false,
            }
        );
        assert_eq!(
            parse(&args(&["search", "alpha", "9"])).unwrap(),
            Command::Search {
                query: "alpha".into(),
                limit: 9,
                sort_relevance: false,
            }
        );
        assert_eq!(
            parse(&args(&["search", "--query", "alpha", "--limit=3"])).unwrap(),
            Command::Search {
                query: "alpha".into(),
                limit: 3,
                sort_relevance: false,
            }
        );
        assert!(parse(&args(&["search"])).is_err());
        assert!(parse(&args(&["search", "a", "--query", "b"])).is_err());
        assert!(parse(&args(&["search", "a", "1", "2"])).is_err());
    }

    #[test]
    fn search_sort_flag_defaults_to_recency_and_accepts_relevance() {
        assert_eq!(
            parse(&args(&["search", "alpha"])).unwrap(),
            Command::Search {
                query: "alpha".into(),
                limit: 50,
                sort_relevance: false,
            }
        );
        assert_eq!(
            parse(&args(&["search", "alpha", "--sort", "relevance"])).unwrap(),
            Command::Search {
                query: "alpha".into(),
                limit: 50,
                sort_relevance: true,
            }
        );
        assert_eq!(
            parse(&args(&["search", "alpha", "--sort=recency"])).unwrap(),
            Command::Search {
                query: "alpha".into(),
                limit: 50,
                sort_relevance: false,
            }
        );
        assert!(parse(&args(&["search", "alpha", "--sort", "bm25"])).is_err());
        assert!(parse(&args(&["search", "alpha", "--sort"])).is_err());
        assert!(
            parse(&args(&[
                "search",
                "alpha",
                "--sort",
                "relevance",
                "--sort",
                "recency"
            ]))
            .is_err()
        );
        // Search-only flag: other commands must reject it, not silently ignore it.
        assert!(parse(&args(&["list", "--sort", "relevance"])).is_err());
        assert!(parse(&args(&["export", "--sort", "relevance", "out.json"])).is_err());
    }

    /// Default off keeps SQL recency exactly; opt-in reorders the same page by core's approximate
    /// score; an empty query is a no-op even with the flag on.
    #[test]
    fn search_row_order_defaults_to_recency_and_reorders_on_opt_in() {
        let rows = || {
            vec![
                row("recent", "unrelated", "plain"),
                row("older", "alpha note", "alpha"),
            ]
        };
        let ids =
            |rows: Vec<HistoryRow>| -> Vec<String> { rows.into_iter().map(|row| row.id).collect() };
        assert_eq!(
            ids(order_search_rows(rows(), "alpha", false)),
            vec!["recent", "older"],
            "default off: recency untouched"
        );
        assert_eq!(
            ids(order_search_rows(rows(), "alpha", true)),
            vec!["older", "recent"],
            "opt-in: relevance order changes"
        );
        assert_eq!(
            ids(order_search_rows(rows(), "", true)),
            vec!["recent", "older"],
            "empty query: nothing to rank"
        );
    }

    fn row(id: &str, title: &str, preview: &str) -> HistoryRow {
        HistoryRow {
            id: id.to_owned(),
            kind: "text".to_owned(),
            title: title.to_owned(),
            preview: preview.to_owned(),
            source_app: "fixture".to_owned(),
            is_favorite: false,
            created_at_ms: 0,
            last_used_at_ms: 0,
            size_bytes: 0,
            tags: Vec::new(),
        }
    }

    #[test]
    fn format_stats_matches_released_wording() {
        assert_eq!(format_stats(0), "total clipboard items: 0");
        assert_eq!(format_stats(42), "total clipboard items: 42");
    }

    #[test]
    fn format_row_matches_released_id_title_text_shape() {
        assert_eq!(
            format_row(&row("abc", "My title", "the body")),
            "[abc] My title - the body"
        );
        // Empty title/text still keeps the two separators, byte-for-byte like `format_items`.
        assert_eq!(format_row(&row("x", "", "")), "[x]  - ");
    }

    #[test]
    fn format_row_truncates_text_to_80_chars() {
        let long = "界".repeat(81);
        let line = format_row(&row("x", "title", &long));
        assert_eq!(line, format!("[x] title - {}", "界".repeat(80)));
        assert_eq!(line.chars().count(), "[x] title - ".chars().count() + 80);
    }

    #[test]
    fn stats_export_and_unsupported_writes_route_as_declared() {
        assert_eq!(parse(&args(&["stats"])).unwrap(), Command::Stats);
        assert!(parse(&args(&["stats", "--limit", "2"])).is_err());
        assert_eq!(
            parse(&args(&["export", "out.json"])).unwrap(),
            Command::Export {
                path: PathBuf::from("out.json"),
                format: ExportFormat::Json,
                favorite_only: false,
                kind: None,
                from_ms: None,
                to_ms: None,
            }
        );
        assert_eq!(
            parse(&args(&["export", "--output-path", "out.json"])).unwrap(),
            Command::Export {
                path: PathBuf::from("out.json"),
                format: ExportFormat::Json,
                favorite_only: false,
                kind: None,
                from_ms: None,
                to_ms: None,
            }
        );
        assert!(parse(&args(&["export"])).is_err());
        assert_eq!(
            parse(&args(&["copy", "--query", "id"])).unwrap(),
            Command::Copy { id: "id".into() }
        );
        assert_eq!(parse(&args(&["paste"])).unwrap(), Command::Paste);
        assert_eq!(
            parse(&args(&["delete", "id"])).unwrap(),
            Command::Delete {
                id: "id".into(),
                permanent: false,
            }
        );
        assert!(parse(&args(&["bogus"])).is_err());
        assert!(parse(&[]).is_err());
    }

    #[test]
    fn get_and_delete_route_id_and_permanent_flag() {
        assert_eq!(
            parse(&args(&["get", "text-abc"])).unwrap(),
            Command::Get {
                id: "text-abc".into(),
                output_path: None,
            }
        );
        assert_eq!(
            parse(&args(&[
                "get",
                "--query",
                "text-abc",
                "--output-path",
                "one.txt"
            ]))
            .unwrap(),
            Command::Get {
                id: "text-abc".into(),
                output_path: Some(PathBuf::from("one.txt")),
            }
        );
        assert_eq!(
            parse(&args(&["delete", "--query", "text-abc", "--permanent"])).unwrap(),
            Command::Delete {
                id: "text-abc".into(),
                permanent: true,
            }
        );
        // Missing/duplicate id and flags that would silently widen either grammar.
        assert!(parse(&args(&["get"])).is_err());
        assert!(parse(&args(&["delete"])).is_err());
        assert!(parse(&args(&["get", "a", "b"])).is_err());
        assert!(parse(&args(&["get", "a", "--query", "b"])).is_err());
        assert!(parse(&args(&["delete", "--permanent"])).is_err());
        assert!(parse(&args(&["delete", "a", "--permanent", "--permanent"])).is_err());
        assert!(parse(&args(&["delete", "--permanent=true", "a"])).is_err());
        assert!(parse(&args(&["delete", "a", "--permanent", "--", "b"])).is_err());
        assert!(parse(&args(&["get", "a", "--permanent"])).is_err());
        assert!(parse(&args(&["get", "a", "--limit", "2"])).is_err());
        assert!(parse(&args(&["delete", "a", "--output-path", "x"])).is_err());
        assert!(parse(&args(&["delete", "a", "--format", "csv"])).is_err());
    }

    #[test]
    fn preview_write_root_gate_rejects_the_released_root() {
        use crate::test_support;
        let scratch = test_support::scratch("cli-preview-root-gate");
        let preview = Paths::resolve(Some(scratch.clone()), None);
        assert_ne!(preview.data_root(), preview.existing_data_root());
        assert_eq!(
            preview_write_root(&preview).unwrap(),
            preview.data_root().to_path_buf()
        );

        let collapsed = Paths::resolve(Some(scratch.clone()), Some(scratch));
        assert_eq!(collapsed.data_root(), collapsed.existing_data_root());
        let error = preview_write_root(&collapsed).expect_err("released root refused");
        assert!(error.contains("ADR-06"), "unexpected gate error: {error}");
    }

    /// ADR-06: every direct-write CLI command refuses a collapsed root before creating any
    /// database file, and keeps working on a normal distinct preview root (zero regression).
    #[test]
    fn cli_write_commands_fail_closed_on_collapsed_root_and_work_by_default() {
        use crate::test_support;
        let scratch = test_support::scratch("cli-write-gate");

        // Collapsed root: import / backup-create / backup-create-zip / backup-restore must all
        // refuse before opening WriteStore (which would run schema DDL on the released DB).
        let collapsed = Paths::resolve(Some(scratch.clone()), Some(scratch.clone()));
        assert!(!collapsed.writable_ok());
        let input = scratch.join("input.json");
        std::fs::write(&input, b"{\"version\":1,\"items\":[]}").expect("seed import file");
        let err = run_import_for_paths(&input, ImportFormat::Json, &collapsed)
            .expect_err("import refused on collapsed root");
        assert!(err.contains("ADR-06"), "import gate: {err}");
        let err = run_backup_create_for_paths(&scratch.join("backup.json"), &collapsed)
            .expect_err("backup-create refused on collapsed root");
        assert!(err.contains("ADR-06"), "backup-create gate: {err}");
        let err = run_backup_create_zip_for_paths(&collapsed)
            .expect_err("backup-create-zip refused on collapsed root");
        assert!(err.contains("ADR-06"), "backup-create-zip gate: {err}");
        let err = run_backup_restore_for_paths(&input, &collapsed)
            .expect_err("backup-restore refused on collapsed root");
        assert!(err.contains("ADR-06"), "backup-restore gate: {err}");
        let db = scratch.join("storage/database/clipboard.sqlite3");
        assert!(
            !db.exists(),
            "no writable database was created on the released root"
        );

        // Distinct default root: the same gates pass and writes proceed normally.
        let base = test_support::scratch("cli-write-gate-normal");
        let normal = Paths::resolve(Some(base.clone()), None);
        assert!(normal.writable_ok());
        let normal_input = base.join("input.json");
        std::fs::write(&normal_input, b"{\"version\":1,\"items\":[]}").expect("seed");
        run_backup_create_for_paths(&base.join("backup.json"), &normal)
            .expect("backup-create works on the default preview root");
        run_backup_create_zip_for_paths(&normal).expect("backup-create-zip works by default");
    }

    #[test]
    fn get_exports_one_row_and_delete_soft_then_hard_deletes_in_preview_store() {
        use crate::test_support;
        let scratch = test_support::scratch("cli-get-delete");
        let root = scratch.join("data-root");
        let paths = Paths::resolve(None, Some(root.clone()));
        let store = WriteStore::open(paths.data_root()).expect("open preview store");
        let first = store
            .capture("cli body", "test", false)
            .expect("capture first");

        // `get` reads the row's full text (not the 80-char preview) and can write it to a file.
        let out = scratch.join("nested").join("one.txt");
        run_get_at(paths.data_root(), &first.id, Some(&out)).expect("get to file");
        assert_eq!(
            std::fs::read_to_string(&out).expect("file exists"),
            "cli body"
        );
        assert!(run_get_at(paths.data_root(), "no-such-id", None).is_err());

        // Default `delete` soft-deletes: the row leaves the live list and enters the bin.
        run_delete_at(paths.data_root(), &first.id, false).expect("soft delete");
        assert!(!store.list_live().expect("live").contains(&first.id));
        assert!(store.list_deleted().expect("deleted").contains(&first.id));
        // Soft-deleting the same id again is an error, not a silent no-op.
        assert!(run_delete_at(paths.data_root(), &first.id, false).is_err());

        // `--permanent` refuses a live row, then hard-deletes the recycled one.
        let second = store
            .capture("second body", "test", false)
            .expect("capture second");
        let error = run_delete_at(paths.data_root(), &second.id, true)
            .expect_err("live row cannot be permanently deleted");
        assert!(error.contains("recycle-bin"), "unexpected error: {error}");
        store.soft_delete(&second.id).expect("soft delete second");
        run_delete_at(paths.data_root(), &second.id, true).expect("permanent delete");
        assert!(!store.list_deleted().expect("deleted").contains(&second.id));
        assert!(run_delete_at(paths.data_root(), &second.id, true).is_err());
    }

    fn export_of(values: &[&str]) -> Command {
        let mut full = vec!["export"];
        full.extend_from_slice(values);
        parse(&args(&full)).expect("export parses")
    }

    #[test]
    fn export_format_parses_all_values_and_defaults_to_json() {
        assert_eq!(
            export_of(&["out.json"]),
            Command::Export {
                path: PathBuf::from("out.json"),
                format: ExportFormat::Json,
                favorite_only: false,
                kind: None,
                from_ms: None,
                to_ms: None,
            }
        );
        assert_eq!(
            export_of(&["--format", "csv", "out"]),
            Command::Export {
                path: PathBuf::from("out"),
                format: ExportFormat::Csv,
                favorite_only: false,
                kind: None,
                from_ms: None,
                to_ms: None,
            }
        );
        assert_eq!(
            export_of(&["--format=text", "out"]),
            Command::Export {
                path: PathBuf::from("out"),
                format: ExportFormat::Text,
                favorite_only: false,
                kind: None,
                from_ms: None,
                to_ms: None,
            }
        );
        assert_eq!(ExportFormat::parse("json").unwrap(), ExportFormat::Json);
        assert_eq!(ExportFormat::parse("csv").unwrap(), ExportFormat::Csv);
        assert_eq!(ExportFormat::parse("text").unwrap(), ExportFormat::Text);
    }

    #[test]
    fn export_rejects_unknown_format_and_duplicate_format() {
        assert!(
            parse(&args(&["export", "--format", "xml", "out"])).is_err(),
            "an unknown format must be rejected, not silently defaulted"
        );
        assert!(parse(&args(&["export", "--format=JSON", "out"])).is_err());
        assert!(
            parse(&args(&[
                "export", "--format", "csv", "--format", "text", "out"
            ]))
            .is_err()
        );
    }

    #[test]
    fn export_parses_favorite_and_kind_filters_in_both_forms() {
        assert_eq!(
            export_of(&["--favorite", "out.json"]),
            Command::Export {
                path: PathBuf::from("out.json"),
                format: ExportFormat::Json,
                favorite_only: true,
                kind: None,
                from_ms: None,
                to_ms: None,
            }
        );
        assert_eq!(
            export_of(&["--kind", "link", "out.json"]),
            Command::Export {
                path: PathBuf::from("out.json"),
                format: ExportFormat::Json,
                favorite_only: false,
                kind: Some("link".into()),
                from_ms: None,
                to_ms: None,
            }
        );
        assert_eq!(
            export_of(&["--format", "csv", "--favorite", "--kind=text", "out"]),
            Command::Export {
                path: PathBuf::from("out"),
                format: ExportFormat::Csv,
                favorite_only: true,
                kind: Some("text".into()),
                from_ms: None,
                to_ms: None,
            }
        );
        // Repeat rejects and a valueless `--favorite` must not steal the path.
        assert!(parse(&args(&["export", "--favorite", "--favorite", "out"])).is_err());
        assert!(parse(&args(&["export", "--favorite=true", "out"])).is_err());
        assert!(
            parse(&args(&[
                "export", "--kind", "text", "--kind", "link", "out"
            ]))
            .is_err()
        );
    }

    #[test]
    fn export_parses_date_bounds_in_both_forms_and_rejects_invalid_values() {
        assert_eq!(
            export_of(&["--from", "1000", "--to=2000", "out.json"]),
            Command::Export {
                path: PathBuf::from("out.json"),
                format: ExportFormat::Json,
                favorite_only: false,
                kind: None,
                from_ms: Some(1000),
                to_ms: Some(2000),
            }
        );
        assert_eq!(
            export_of(&["--favorite", "--kind", "link", "--from=-1000", "out"]),
            Command::Export {
                path: PathBuf::from("out"),
                format: ExportFormat::Json,
                favorite_only: true,
                kind: Some("link".into()),
                from_ms: Some(-1000),
                to_ms: None,
            }
        );
        assert_eq!(parse_boundary("0", "--from").unwrap(), 0);
        // YYYY-MM-DD is midnight UTC: 1970-01-02 = 86_400_000 ms, 2026-01-01 = 1_767_225_600_000 ms.
        assert_eq!(parse_boundary("1970-01-02", "--from").unwrap(), 86_400_000);
        assert_eq!(
            parse_boundary("2026-01-01", "--to").unwrap(),
            1_767_225_600_000
        );
        assert!(matches!(
            parse(&args(&["export", "--from", "2026-01-01", "out"])).unwrap(),
            Command::Export {
                from_ms: Some(1_767_225_600_000),
                ..
            }
        ));
        // Malformed values are rejected rather than guessed.
        assert!(parse(&args(&["export", "--to", "abc", "out"])).is_err());
        assert!(parse(&args(&["export", "--from", "2026-13-40", "out"])).is_err());
        assert!(parse(&args(&["export", "--from", "1", "--from", "2", "out"])).is_err());
        assert!(parse(&args(&["export", "--to=1", "--to=2", "out"])).is_err());
        // Date bounds stay export-only filters, like --favorite/--kind.
        assert!(parse(&args(&["list", "--from", "1"])).is_err());
        assert!(parse(&args(&["search", "x", "--to", "1"])).is_err());
        assert!(parse(&args(&["import", "--from", "1", "in"])).is_err());
        assert!(parse(&args(&["copy", "--to", "1"])).is_err());
    }

    #[test]
    fn non_export_commands_reject_export_flags() {
        assert!(parse(&args(&["list", "--format", "csv"])).is_err());
        assert!(parse(&args(&["search", "x", "--favorite"])).is_err());
        assert!(parse(&args(&["copy", "--kind", "text"])).is_err());
        assert!(parse(&args(&["paste", "--format=json"])).is_err());
        assert!(parse(&args(&["delete", "--favorite"])).is_err());
    }

    #[test]
    fn import_parses_path_and_format_in_both_forms_and_defaults_to_json() {
        assert_eq!(
            parse(&args(&["import", "in.json"])).unwrap(),
            Command::Import {
                path: PathBuf::from("in.json"),
                format: ImportFormat::Json,
            }
        );
        assert_eq!(
            parse(&args(&["import", "--format", "csv", "in"])).unwrap(),
            Command::Import {
                path: PathBuf::from("in"),
                format: ImportFormat::Csv,
            }
        );
        assert_eq!(
            parse(&args(&[
                "import",
                "--format=csv",
                "--output-path",
                "in.csv"
            ]))
            .unwrap(),
            Command::Import {
                path: PathBuf::from("in.csv"),
                format: ImportFormat::Csv,
            }
        );
        assert_eq!(ImportFormat::parse("json").unwrap(), ImportFormat::Json);
        assert_eq!(ImportFormat::parse("csv").unwrap(), ImportFormat::Csv);
    }

    #[test]
    fn import_rejects_unknown_format_missing_path_and_export_filters() {
        assert!(parse(&args(&["import", "--format", "xml", "in"])).is_err());
        assert!(parse(&args(&["import", "--format=CSV", "in"])).is_err());
        assert!(parse(&args(&["import"])).is_err());
        assert!(parse(&args(&["import", "a", "b"])).is_err());
        assert!(parse(&args(&["import", "--favorite", "in"])).is_err());
        assert!(parse(&args(&["import", "--kind", "text", "in"])).is_err());
        assert!(parse(&args(&["import", "--query", "x", "in"])).is_err());
    }

    #[test]
    fn import_report_uses_the_release_aligned_count_line() {
        assert_eq!(
            format_import_report(&ImportReport {
                imported: 3,
                skipped: 2,
                failed: 1,
            }),
            "imported 3, skipped 2, failed 1"
        );
        assert_eq!(
            format_import_report(&ImportReport::default()),
            "imported 0, skipped 0, failed 0"
        );
    }

    #[test]
    fn backup_subcommands_route_positional_and_output_path_forms() {
        assert_eq!(
            parse(&args(&["backup-create", "snap.json"])).unwrap(),
            Command::BackupCreate {
                path: PathBuf::from("snap.json"),
            }
        );
        assert_eq!(
            parse(&args(&["backup-inspect", "--output-path", "snap.json"])).unwrap(),
            Command::BackupInspect {
                path: PathBuf::from("snap.json"),
            }
        );
    }

    #[test]
    fn backup_subcommands_reject_missing_duplicate_and_unrelated_flags() {
        assert!(parse(&args(&["backup-create"])).is_err());
        assert!(parse(&args(&["backup-inspect"])).is_err());
        assert!(parse(&args(&["backup-create", "a", "b"])).is_err());
        assert!(parse(&args(&["backup-inspect", "a", "b"])).is_err());
        assert!(parse(&args(&["backup-create", "--format", "json", "a"])).is_err());
        assert!(parse(&args(&["backup-inspect", "--favorite", "a"])).is_err());
        assert!(parse(&args(&["backup-create", "--query", "x", "a"])).is_err());
        assert!(parse(&args(&["backup-inspect", "--limit", "2", "a"])).is_err());
        assert!(parse(&args(&["backup-create", "--output-path", "a", "b"])).is_err());
        assert!(parse(&args(&["backup-inspect", "--kind", "text", "a"])).is_err());
    }

    #[test]
    fn backup_inspect_report_shows_kind_and_count_without_restore_claim() {
        let line = format_backup_inspect("metadata-only", 3);
        assert_eq!(line, "backup_kind: metadata-only, item_count: 3");
        assert!(!line.to_lowercase().contains("restore"));
    }

    #[test]
    fn with_extension_replaces_the_suffix() {
        assert_eq!(
            with_extension(Path::new("a/b/report.json"), "csv"),
            PathBuf::from("a/b/report.csv")
        );
        assert_eq!(
            with_extension(Path::new("export"), "txt"),
            PathBuf::from("export.txt")
        );
    }

    /// F59 GUI format selector: the pure enum cycle/label/suffix that the view-local cell and the
    /// status line depend on. Kept here (not in chrome.rs) so the CLI and GUI share one definition.
    #[test]
    fn export_format_cycle_label_and_extension_are_consistent() {
        let formats = [ExportFormat::Json, ExportFormat::Csv, ExportFormat::Text];
        for (index, format) in formats.iter().enumerate() {
            assert_eq!(format.next(), formats[(index + 1) % formats.len()]);
        }
        assert_eq!(ExportFormat::Json.label(), "JSON");
        assert_eq!(ExportFormat::Csv.label(), "CSV");
        assert_eq!(ExportFormat::Text.label(), "TEXT");
        assert_eq!(ExportFormat::Json.extension(), "json");
        assert_eq!(ExportFormat::Csv.extension(), "csv");
        assert_eq!(ExportFormat::Text.extension(), "txt");
    }

    // ---- F61 stage B/C/D: byte-archive CLI wiring ----

    #[test]
    fn backup_zip_subcommands_route_one_path_and_reject_unrelated_flags() {
        assert_eq!(
            parse(&args(&["backup-create-zip"])).unwrap(),
            Command::BackupCreateZip
        );
        assert_eq!(
            parse(&args(&["backup-preview", "backup-v1.zip"])).unwrap(),
            Command::BackupPreview {
                path: PathBuf::from("backup-v1.zip"),
            }
        );
        assert_eq!(
            parse(&args(&["backup-restore", "backup-v1.zip"])).unwrap(),
            Command::BackupRestore {
                path: PathBuf::from("backup-v1.zip"),
            }
        );
        // Strict grammar: exactly one positional path; `--output-path` is an export/get alias and
        // must not silently widen these commands (stage-A backup-create/inspect keep their alias).
        assert!(parse(&args(&["backup-restore", "--output-path", "in.zip"])).is_err());
        assert!(parse(&args(&["backup-preview", "--output-path", "in.zip"])).is_err());
        // `backup-create-zip` takes no arguments at all; the artifact name is fixed in core.
        assert!(parse(&args(&["backup-create-zip", "x.zip"])).is_err());
        assert!(parse(&args(&["backup-create-zip", "--format", "json"])).is_err());
        for command in ["backup-create-zip", "backup-preview", "backup-restore"] {
            for flags in [
                vec!["--format", "json"],
                vec!["--favorite"],
                vec!["--kind", "text"],
                vec!["--from", "1"],
                vec!["--to", "1"],
                vec!["--query", "x"],
                vec!["--limit", "2"],
            ] {
                let mut invoked = vec![command];
                invoked.extend(flags);
                if command != "backup-create-zip" {
                    invoked.push("in.zip");
                }
                assert!(
                    parse(&args(&invoked)).is_err(),
                    "{command} must reject export/import flags: {invoked:?}"
                );
            }
        }
        assert!(parse(&args(&["backup-preview"])).is_err());
        assert!(parse(&args(&["backup-restore"])).is_err());
        assert!(parse(&args(&["backup-preview", "a", "b"])).is_err());
        assert!(parse(&args(&["backup-restore", "a", "b"])).is_err());
    }

    #[test]
    fn backup_zip_report_lines_match_the_release_aligned_count_shape() {
        assert_eq!(
            format_backup_create_zip(Path::new("root/backup-v1.zip"), 3),
            "created backup zip at root/backup-v1.zip with 3 item(s)"
        );
        assert_eq!(
            format_backup_preview("bytes-v1", 3, 2),
            "backup_kind: bytes-v1, item_count: 3, resource_count: 2"
        );
        assert_eq!(
            format_restore_report(&RestoreReport {
                restored: 2,
                skipped: 1,
                failed: 1,
            }),
            "restored 2, skipped 1, failed 1"
        );
        assert_eq!(
            format_restore_report(&RestoreReport::default()),
            "restored 0, skipped 0, failed 0"
        );
    }

    #[test]
    fn backup_zip_write_commands_refuse_the_released_root() {
        use crate::test_support;
        let scratch_root = test_support::scratch("cli-backup-zip-root-gate");
        let preview = Paths::resolve(Some(scratch_root.clone()), None);
        assert_ne!(preview.data_root(), preview.existing_data_root());

        // A released root must be refused before any database or file work, even with a bogus zip
        // path: the ADR-06 gate runs first in both write commands.
        let collapsed = Paths::resolve(Some(scratch_root.clone()), Some(scratch_root.clone()));
        assert_eq!(collapsed.data_root(), collapsed.existing_data_root());
        let bogus = scratch_root.join("does-not-exist.zip");
        let create_error = run_backup_create_zip_for_paths(&collapsed).expect_err("create refused");
        assert!(
            create_error.contains("ADR-06"),
            "unexpected: {create_error}"
        );
        let restore_error =
            run_backup_restore_for_paths(&bogus, &collapsed).expect_err("restore refused");
        assert!(
            restore_error.contains("ADR-06"),
            "unexpected: {restore_error}"
        );
        // No artifact was created at the released root by the refused create.
        assert!(!collapsed.data_root().join("backup-v1.zip").exists());
    }

    #[test]
    fn backup_zip_preview_reports_bad_zip_path_gracefully() {
        let missing = Path::new("definitely-missing-backup-v1.zip");
        let error = run_backup_preview(missing).expect_err("missing zip is an error");
        assert!(!error.is_empty(), "error must carry a diagnostic");
        assert!(
            error.to_lowercase().contains("backup")
                || error.to_lowercase().contains("i/o")
                || error.to_lowercase().contains("file"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn backup_zip_create_preview_restore_round_trip_in_preview_store() {
        use crate::test_support;
        let scratch_root = test_support::scratch("cli-backup-zip-round-trip");
        let source = scratch_root.join("source");
        let target = scratch_root.join("target");

        // Seed a preview store with two text rows plus a tag, then archive it through the same
        // `export_all()` path the CLI uses.
        let store = WriteStore::open(&source).expect("open source store");
        let first = store
            .capture("alpha body", "test", false)
            .expect("capture alpha");
        store
            .capture("beta body", "test", true)
            .expect("capture beta");
        store.add_tag(&first.id, "work").expect("tag alpha");
        run_backup_create_zip_at(&source).expect("create zip");

        let zip_path = source.join("backup-v1.zip");
        assert!(zip_path.is_file(), "archive written to preview data root");
        // Preview is read-only: no target store is created just by reading the manifest.
        run_backup_preview(&zip_path).expect("preview zip");
        assert!(!target.exists(), "preview must not create a data root");

        // Restore into a fresh preview root: only the two text/link rows are writeable through
        // the public API; the count line reflects the core's restore report.
        run_backup_restore_at(&zip_path, &target).expect("restore zip");
        let restored = WriteStore::open(&target).expect("open target store");
        let live = restored.list_live().expect("list live");
        assert_eq!(live.len(), 2, "both text/link rows restored");
        // Re-restoring is dedup-safe: the same rows are skipped, none fail.
        run_backup_restore_at(&zip_path, &target).expect("idempotent restore");
        assert_eq!(
            restored.list_live().expect("list live again").len(),
            2,
            "dedup keeps exactly two rows"
        );
    }

    // ---- CLI copy / paste (F63) ----

    #[test]
    fn copy_routes_both_id_forms_and_rejects_widening_flags() {
        assert_eq!(
            parse(&args(&["copy", "text-abc"])).unwrap(),
            Command::Copy {
                id: "text-abc".into()
            }
        );
        assert_eq!(
            parse(&args(&["copy", "--query", "text-abc"])).unwrap(),
            Command::Copy {
                id: "text-abc".into()
            }
        );
        // Missing/duplicate id and flags that would silently widen the grammar.
        assert!(parse(&args(&["copy"])).is_err());
        assert!(parse(&args(&["copy", "a", "b"])).is_err());
        assert!(parse(&args(&["copy", "a", "--query", "b"])).is_err());
        assert!(parse(&args(&["copy", "a", "--limit", "2"])).is_err());
        assert!(parse(&args(&["copy", "a", "--output-path", "x"])).is_err());
        assert!(parse(&args(&["copy", "a", "--permanent"])).is_err());
        assert!(parse(&args(&["copy", "a", "--format", "json"])).is_err());
    }

    #[test]
    fn paste_accepts_no_arguments_and_rejects_every_option() {
        assert_eq!(parse(&args(&["paste"])).unwrap(), Command::Paste);
        for flags in [
            vec!["--query", "x"],
            vec!["--limit", "2"],
            vec!["--output-path", "x"],
            vec!["--format", "csv"],
            vec!["--favorite"],
            vec!["--kind", "text"],
            vec!["--from", "1"],
            vec!["--to", "1"],
        ] {
            let mut invoked = vec!["paste"];
            invoked.extend(flags);
            assert!(
                parse(&args(&invoked)).is_err(),
                "paste must reject its flags: {invoked:?}"
            );
        }
        assert!(parse(&args(&["paste", "positional"])).is_err());
    }

    #[test]
    fn copy_success_and_failure_lines_and_offer_payload_are_release_aligned() {
        assert_eq!(format_copied_line("id-1"), "copied item: id-1");
        assert_eq!(
            format_saved_clipboard_line("text-abc"),
            "saved clipboard item: text-abc"
        );

        // Success: the injected sink receives an offer carrying the full text in both plain-text
        // MIME forms, and the id appears verbatim in the output line (asserted via the formatter).
        let mut seen = None;
        run_copy_with("full body text", "text-abc", |offer| {
            seen = Some(offer);
            Ok(())
        })
        .expect("copy through injected sink");
        let offer = seen.expect("sink was called");
        assert!(!offer.is_empty());
        assert_eq!(
            offer.resolve(CLIPBOARD_TEXT_MIME).as_deref(),
            Some(b"full body text".as_slice())
        );

        // Failure: a write error is propagated, not swallowed into a success line.
        let error = run_copy_with("body", "id-1", |_| {
            Err("clipboard worker stopped".to_owned())
        })
        .expect_err("write failure propagates");
        assert_eq!(error, "clipboard worker stopped");
    }

    /// Writes a minimal settings.json under `root`. `SettingsStore` deserializes a `values` map,
    /// so the caller's flat key/value object is nested under that field.
    fn seed_settings(root: &std::path::Path, values: serde_json::Value) {
        let conf = root.join("conf");
        std::fs::create_dir_all(&conf).expect("conf dir");
        let document = serde_json::json!({ "values": values });
        std::fs::write(
            conf.join("settings.json"),
            serde_json::to_vec(&document).unwrap(),
        )
        .expect("settings file");
    }

    #[test]
    fn load_capture_policy_defaults_and_reads_preview_settings_in_regex_mode() {
        use crate::test_support;
        let root = test_support::scratch("cli-paste-policy");
        // Missing file: release defaults with Regex sensitive mode (not CapturePolicy's Literal).
        let policy = load_capture_policy(&root);
        assert_eq!(
            policy,
            CapturePolicy {
                sensitive_mode: SensitiveMatchMode::Regex,
                ..CapturePolicy::default()
            }
        );
        assert_eq!(SensitiveMatchMode::default(), SensitiveMatchMode::Literal);

        seed_settings(
            &root,
            serde_json::json!({
                "recording.pause": true,
                "general.max-text-capture-size": 4,
                "capture.sensitive-patterns": "SECRET\n\n\\d{3}-\\d{2}-\\d{4}"
            }),
        );
        let policy = load_capture_policy(&root);
        assert!(policy.paused);
        assert_eq!(policy.max_text_bytes, 4);
        assert_eq!(
            policy.sensitive_patterns,
            vec!["SECRET", "\\d{3}-\\d{2}-\\d{4}"]
        );
        assert_eq!(policy.sensitive_mode, SensitiveMatchMode::Regex);

        // Regex semantics are active: the SSN pattern matches a real SSN under Regex mode.
        assert_eq!(
            capture_gate::evaluate("SSN 123-45-6789", &policy),
            CaptureVerdict::Paused, // paused wins the short-circuit before sensitive
        );
        let unpaused = CapturePolicy {
            paused: false,
            max_text_bytes: 500_000,
            ..policy
        };
        assert_eq!(
            capture_gate::evaluate("SSN 123-45-6789", &unpaused),
            CaptureVerdict::Sensitive {
                pattern: "\\d{3}-\\d{2}-\\d{4}".to_owned()
            }
        );
        // A malformed settings file is ignored, not guessed into a permissive policy.
        std::fs::write(root.join("conf").join("settings.json"), b"not json").unwrap();
        assert_eq!(load_capture_policy(&root).max_text_bytes, 500_000);
    }

    #[test]
    fn paste_rejects_blank_text_and_all_four_rejection_classes_without_writing() {
        use crate::test_support;
        let root = test_support::scratch("cli-paste-rejections");
        let store = WriteStore::open(&root).expect("open preview store");

        // Blank / non-text clipboard: no row, release-aligned error.
        let error = run_paste_at(&root, || Some("  \n ".to_owned()))
            .expect_err("blank clipboard text is rejected");
        assert_eq!(error, "system clipboard does not contain text");
        let error = run_paste_at(&root, || None).expect_err("missing text is rejected");
        assert_eq!(error, "system clipboard does not contain text");
        assert!(store.list_live().expect("live").is_empty(), "zero writes");

        // Paused: wins over every other rule (short-circuit), zero writes.
        seed_settings(&root, serde_json::json!({"recording.pause": true}));
        let error =
            run_paste_at(&root, || Some("ordinary text".to_owned())).expect_err("paused rejects");
        assert_eq!(error, "clipboard capture is paused");
        assert!(store.list_live().expect("live").is_empty());

        // Too large: UTF-8 bytes, strict >, wins over sensitive.
        seed_settings(
            &root,
            serde_json::json!({
                "general.max-text-capture-size": 4,
                "capture.sensitive-patterns": "secret"
            }),
        );
        let error =
            run_paste_at(&root, || Some("secret long".to_owned())).expect_err("oversize rejects");
        assert_eq!(error, "text exceeds the configured maximum capture size");
        assert!(store.list_live().expect("live").is_empty());

        // Sensitive: regex-mode pattern hit (case-sensitive, metacharacters active).
        seed_settings(
            &root,
            serde_json::json!({
                "capture.sensitive-patterns": "\\d{3}-\\d{2}-\\d{4}"
            }),
        );
        let error = run_paste_at(&root, || Some("SSN 123-45-6789".to_owned()))
            .expect_err("sensitive rejects");
        assert_eq!(error, "clipboard text matches a sensitive-content pattern");
        assert!(store.list_live().expect("live").is_empty());
    }

    #[test]
    fn paste_allows_and_captures_one_cli_row_in_preview_store() {
        use crate::test_support;
        let root = test_support::scratch("cli-paste-allow");
        // Explicitly allow: default policy is unpaused, 500k ceiling, no patterns.
        run_paste_at(&root, || Some("  hello from CLI  ".to_owned())).expect("allow captures");
        let store = WriteStore::open(&root).expect("open preview store");
        let live = store.list_live().expect("live");
        assert_eq!(live.len(), 1, "exactly one row captured");
        let detail = HistoryReader::open(&root)
            .expect("reader")
            .detail(&live[0])
            .expect("detail")
            .expect("row exists");
        // `capture` trims, stores plain text, source_app = CLI, is_link = false.
        assert_eq!(detail.text, "hello from CLI");
        assert_eq!(detail.source_app, "CLI");
        assert_eq!(detail.kind, "text");
        // Re-pasting the same text is dedup-safe: no second row.
        run_paste_at(&root, || Some("hello from CLI".to_owned())).expect("dedup paste");
        assert_eq!(
            store.list_live().expect("live again").len(),
            1,
            "same content is reused"
        );
    }

    #[test]
    fn paste_refuses_the_released_root_before_any_clipboard_read_or_write() {
        use crate::test_support;
        let scratch = test_support::scratch("cli-paste-root-gate");
        let collapsed = Paths::resolve(Some(scratch.clone()), Some(scratch.clone()));
        assert_eq!(collapsed.data_root(), collapsed.existing_data_root());
        // The injected reader would panic if called: the ADR-06 gate must short-circuit first.
        let error = run_paste_for_paths(&collapsed, || -> Option<String> {
            panic!("clipboard must not be read at the released root")
        })
        .expect_err("released root refused");
        assert!(error.contains("ADR-06"), "unexpected gate error: {error}");
        assert!(!collapsed.data_root().join("storage").exists());
    }
}
