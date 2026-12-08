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
            let data_root = Paths::for_current_executable().data_root().to_path_buf();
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

/// Opens the preview's own writable store and applies the shared filters. The store opens/creates
/// the preview database on demand, matching `crate::run_export`.
fn filtered_store(data_root: &std::path::Path) -> Result<WriteStore, String> {
    WriteStore::open(data_root).map_err(|error| error.to_string())
}

/// ADR-06 gate shared by both write-side commands: the resolved root must be the preview's own,
/// never the released app's read-only root. Reuses the exact predicate the pre-GUI API uses.
fn preview_write_root(paths: &Paths) -> Result<PathBuf, String> {
    if !crate::app::setup::api_write_capable(paths) {
        return Err(PREVIEW_ROOT_DENIED.to_owned());
    }
    Ok(paths.data_root().to_path_buf())
}

/// `get <id> [--output-path PATH]`: export one live row's full text. No OS clipboard write is
/// attempted — that is the released `copy` platform half, which Rune has no adapter for.
fn run_get(id: &str, output_path: Option<&std::path::Path>) -> Result<(), String> {
    let root = preview_write_root(&Paths::for_current_executable())?;
    run_get_at(&root, id, output_path)
}

/// File/DB half of `get`, parameterised by `data_root` so UTs use a disposable preview store
/// without mutating process-global env vars (same shape as `app/setup.rs::run_export`).
fn run_get_at(
    data_root: &std::path::Path,
    id: &str,
    output_path: Option<&std::path::Path>,
) -> Result<(), String> {
    let reader = HistoryReader::open(data_root).map_err(|error| error.to_string())?;
    let detail = reader
        .detail(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("no live item {id}"))?;
    match output_path {
        Some(path) => {
            write_export(path, detail.text.as_bytes())?;
            println!("exported item {id} to {}", path.display());
        }
        None => println!("{}", detail.text),
    }
    Ok(())
}

/// `copy <id>`: write one live row's full text to the OS clipboard through Rune's synchronous,
/// process-level clipboard worker (no `App`, `Tx`, event loop or startup-order change needed), then
/// print the release-aligned `copied item: {id}`. The row read is the same read-only `HistoryReader`
/// path `get` uses, so ADR-06 does not apply. The released `copy` also stamps `last_used_at_ms`;
/// that usage side effect has no preview write API and is deliberately not reproduced.
fn run_copy(id: &str) -> Result<(), String> {
    let reader = HistoryReader::open_file(&database_path()?).map_err(|error| error.to_string())?;
    let detail = reader
        .detail(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("no live item {id}"))?;
    run_copy_with(&detail.text, id, |offer| {
        rune::clipboard::clipboard_write_formats(offer).map_err(|error| error.to_string())
    })
}

/// Injectable tail of `run_copy`: builds the offer from the resolved text and writes it through the
/// supplied sink. `id` is forwarded only for the output line. Parameterising the write keeps UTs
/// off the real OS clipboard while still exercising id/output/error propagation.
fn run_copy_with<F>(text: &str, id: &str, write: F) -> Result<(), String>
where
    F: FnOnce(ClipboardOffer) -> Result<(), String>,
{
    let offer = ClipboardOffer::new().text(text.to_owned());
    write(offer)?;
    println!("{}", format_copied_line(id));
    Ok(())
}

/// `paste`: read plain text from the OS clipboard, run the pure privacy gate, and capture allowed
/// text into the preview store. ADR-06: the released read-only root is refused before any clipboard
/// read or store write. Rejections (paused / too large / sensitive) return the release reason and
/// never write a row or a last-action marker.
fn run_paste() -> Result<(), String> {
    run_paste_for_paths(&Paths::for_current_executable(), || {
        let bytes = rune::clipboard::clipboard_read_format(CLIPBOARD_TEXT_MIME)?;
        String::from_utf8(bytes).ok()
    })
}

/// ADR-06 gate seam for `paste`, parameterised by `Paths` so a UT can prove the released root is
/// refused before any clipboard read or store write.
fn run_paste_for_paths<F>(paths: &Paths, read: F) -> Result<(), String>
where
    F: FnOnce() -> Option<String>,
{
    let root = preview_write_root(paths)?;
    run_paste_at(&root, read)
}

/// Reads the preview settings from `<data_root>/conf/settings.json`, falling back to
/// `CapturePolicy::default()` on a missing or malformed file. Sensitive patterns are compiled in
/// **Regex** mode (`SensitiveMatchMode::Regex`), matching the released `regex_lite::Regex::new`
/// semantics; `CapturePolicy::default()` is Literal (see `capture_gate.rs:85`).
fn load_capture_policy(data_root: &std::path::Path) -> CapturePolicy {
    let mut policy = CapturePolicy {
        sensitive_mode: SensitiveMatchMode::Regex,
        ..CapturePolicy::default()
    };
    let Ok(bytes) = std::fs::read(data_root.join(SETTINGS_RELATIVE_PATH)) else {
        return policy;
    };
    let Ok(store) = serde_json::from_slice::<SettingsStore>(&bytes) else {
        return policy;
    };
    if let Some(paused) = store
        .values
        .get(SETTINGS_PAUSE_KEY)
        .and_then(serde_json::Value::as_bool)
    {
        policy.paused = paused;
    }
    if let Some(max) = store
        .values
        .get(SETTINGS_MAX_BYTES_KEY)
        .and_then(serde_json::Value::as_u64)
        .and_then(|bytes| usize::try_from(bytes).ok())
    {
        policy.max_text_bytes = max;
    }
    if let Some(patterns) = store
        .values
        .get(SETTINGS_SENSITIVE_KEY)
        .and_then(serde_json::Value::as_str)
    {
        policy.sensitive_patterns = patterns
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
    }
    policy
}

/// Injectable core of `paste`: `read` supplies the clipboard text so UTs never touch the OS
/// clipboard. The gate runs before any store write; `Allow` captures with `source_app = "CLI"` and
/// `is_link = false` (no link-marker detection in Rune core), printing the release-aligned
/// `saved clipboard item: {id}`.
fn run_paste_at<F>(data_root: &std::path::Path, read: F) -> Result<(), String>
where
    F: FnOnce() -> Option<String>,
{
    let text = read().filter(|text| !text.trim().is_empty());
    let Some(text) = text else {
        return Err("system clipboard does not contain text".to_owned());
    };
    let policy = load_capture_policy(data_root);
    match capture_gate::evaluate(&text, &policy) {
        CaptureVerdict::Allow => {}
        verdict => return Err(format_paste_rejection(verdict)),
    }
    let store = filtered_store(data_root)?;
    let outcome = store
        .capture(&text, "CLI", false)
        .map_err(|error| error.to_string())?;
    println!("{}", format_saved_clipboard_line(&outcome.id));
    Ok(())
}

/// `delete <id> [--permanent]`: soft-delete by default; `--permanent` hard-deletes only a row
/// already in the preview recycle bin, matching the released `DELETE /items/{id}/permanent`.
fn run_delete(id: &str, permanent: bool) -> Result<(), String> {
    let root = preview_write_root(&Paths::for_current_executable())?;
    run_delete_at(&root, id, permanent)
}

fn run_delete_at(data_root: &std::path::Path, id: &str, permanent: bool) -> Result<(), String> {
    let store = filtered_store(data_root)?;
    if permanent {
        let recycled = store.list_deleted().map_err(|error| error.to_string())?;
        if !recycled.iter().any(|candidate| candidate == id) {
            return Err(format!(
                "no recycle-bin item {id}; --permanent only deletes soft-deleted rows"
            ));
        }
        store
            .delete_permanently(id)
            .map_err(|error| error.to_string())?;
        println!("permanently deleted item: {id}");
    } else {
        // `soft_delete` rejects missing and already-soft-deleted ids via `WriteError::Missing`.
        store.soft_delete(id).map_err(|error| error.to_string())?;
        println!("deleted item: {id}");
    }
    Ok(())
}

/// Writes `bytes` to `path`, creating parent directories first. Shared by the export writers and
/// `get --output-path`.
fn write_export(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, bytes).map_err(|error| error.to_string())
}

/// JSON export with filters. Mirrors `run_export` but passes the filter to the store and omits
/// the `<stem>.stats.json` sidecar (that sidecar belongs to the exact default invocation only).
///
/// `pub(crate)` for the main-window export action (`view/chrome.rs`): when any GUI filter preset is
/// active, the action delegates here with the exact same `(favorite_only, kind, from_ms, to_ms)`
/// tuple the CLI passes, instead of pretending the unfiltered `crate::run_export` honoured it.
/// With no filters active the GUI keeps the original `run_export` path byte-for-byte.
pub(crate) fn run_export_json_filtered(
    data_root: &std::path::Path,
    path: &std::path::Path,
    favorite_only: bool,
    kind: Option<&str>,
    from_ms: Option<i64>,
    to_ms: Option<i64>,
) -> Result<(), String> {
    let store = filtered_store(data_root)?;
    let export = store
        .export_all_with_date_filter(kind, favorite_only, from_ms, to_ms)
        .map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec_pretty(&export).map_err(|error| error.to_string())?;
    write_export(path, &bytes)?;
    let count = export["items"].as_array().map_or(0, Vec::len);
    println!("exported {count} item(s) to {}", path.display());
    Ok(())
}

/// CSV export. Forces a `.csv` extension so the file's suffix matches its content.
///
/// Also reused by the main-window export action (`view/chrome.rs`), which passes the preview data
/// root and default (no) filters so the GUI writes real CSV through this exact core-backed writer
/// instead of mounting a fake format button.
pub(crate) fn run_export_csv(
    data_root: &std::path::Path,
    path: &std::path::Path,
    favorite_only: bool,
    kind: Option<&str>,
    from_ms: Option<i64>,
    to_ms: Option<i64>,
) -> Result<(), String> {
    let csv = filtered_store(data_root)?
        .export_csv_with_date_filter(kind, favorite_only, from_ms, to_ms)
        .map_err(|error| error.to_string())?;
    let path = with_extension(path, "csv");
    write_export(&path, csv.as_bytes())?;
    let rows = csv.lines().count().saturating_sub(1);
    println!("exported {rows} item(s) to {}", path.display());
    Ok(())
}

/// Plain-text export. Reuses `export_all` items, maps each to `(title, text_content)` and lets
/// `render_plain_text` apply the release framing/escaping. Forces a `.txt` extension.
///
/// Also reused by the main-window export action (`view/chrome.rs`) with default filters, so the
/// GUI's TEXT button writes real renderer output (ADR-06: preview store only).
pub(crate) fn run_export_text(
    data_root: &std::path::Path,
    path: &std::path::Path,
    favorite_only: bool,
    kind: Option<&str>,
    from_ms: Option<i64>,
    to_ms: Option<i64>,
) -> Result<(), String> {
    let export = filtered_store(data_root)?
        .export_all_with_date_filter(kind, favorite_only, from_ms, to_ms)
        .map_err(|error| error.to_string())?;
    let entries: Vec<(String, String)> = export["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            (
                item["title"].as_str().unwrap_or_default().to_owned(),
                item["text_content"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    let text = render_plain_text(&entries);
    let path = with_extension(path, "txt");
    write_export(&path, text.as_bytes())?;
    println!("exported {} item(s) to {}", entries.len(), path.display());
    Ok(())
}

/// Reads the input file, dispatches to the core importer and prints the shared report line.
/// Reading is the only file I/O here; the core import functions accept in-memory data.
fn run_import(path: &std::path::Path, format: ImportFormat) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let data_root = Paths::for_current_executable().data_root().to_path_buf();
    let store = filtered_store(&data_root)?;
    let report = match format {
        ImportFormat::Json => {
            let value: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            store
                .import_json(&value)
                .map_err(|error| error.to_string())?
        }
        ImportFormat::Csv => {
            let text = String::from_utf8(bytes).map_err(|error| error.to_string())?;
            store.import_csv(&text).map_err(|error| error.to_string())?
        }
    };
    println!("{}", format_import_report(&report));
    Ok(())
}

/// F61 stage A: export an `export_all` document into a metadata-only snapshot and write it as
/// pretty JSON. Deliberately no ZIP, no resource bytes, no restore promise.
fn run_backup_create(path: &std::path::Path) -> Result<(), String> {
    let data_root = Paths::for_current_executable().data_root().to_path_buf();
    let store = filtered_store(&data_root)?;
    let export = store.export_all().map_err(|error| error.to_string())?;
    let snapshot = create_metadata_snapshot(&export);
    // The snapshot builder cannot invent items; fail before writing if the document is unusable.
    validate_metadata_snapshot(&snapshot)
        .map_err(|error| format!("refusing to write an invalid metadata snapshot: {error}"))?;
    let bytes = serde_json::to_vec_pretty(&snapshot).map_err(|error| error.to_string())?;
    write_export(path, &bytes)?;
    let count = snapshot["item_count"].as_u64().unwrap_or(0);
    println!(
        "created metadata-only snapshot with {count} item(s) at {} (no resource bytes; not restorable)",
        path.display()
    );
    Ok(())
}

/// F61 stage A: read a metadata snapshot, validate it and print its counts. Does **not** restore
/// anything and does **not** inspect resource bytes — validation is metadata-only (fail-closed).
fn run_backup_inspect(path: &std::path::Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    validate_metadata_snapshot(&value)?;
    let count = value["item_count"].as_u64().unwrap_or(0);
    let kind = value["backup_kind"].as_str().unwrap_or("unknown");
    println!("{}", format_backup_inspect(kind, count));
    Ok(())
}

/// Pure formatter for `backup-inspect`, kept separate from file I/O for unit tests.
fn format_backup_inspect(kind: &str, count: u64) -> String {
    format!("backup_kind: {kind}, item_count: {count}")
}

/// F61 stage B: build a Rune-native byte ZIP from `export_all()` in the preview data root. ADR-06:
/// the released read-only root is refused before any database or file work.
fn run_backup_create_zip() -> Result<(), String> {
    run_backup_create_zip_for_paths(&Paths::for_current_executable())
}

/// ADR-06 gate seam for `backup-create-zip`, parameterised by `Paths` so a UT can prove the
/// released root is refused before any database or file work.
fn run_backup_create_zip_for_paths(paths: &Paths) -> Result<(), String> {
    let root = preview_write_root(paths)?;
    run_backup_create_zip_at(&root)
}

/// File/DB half of `backup-create-zip`, parameterised by `data_root` so UTs use a disposable
/// preview store without mutating process-global env vars (same shape as `run_get_at`).
fn run_backup_create_zip_at(data_root: &Path) -> Result<(), String> {
    let export = filtered_store(data_root)?
        .export_all()
        .map_err(|error| error.to_string())?;
    let count = export["items"].as_array().map_or(0, Vec::len) as u64;
    let zip_path = create_backup_zip(&export, data_root).map_err(|error| error.to_string())?;
    println!("{}", format_backup_create_zip(&zip_path, count));
    Ok(())
}

/// Pure formatter for `backup-create-zip`: the artifact path and its item count.
fn format_backup_create_zip(path: &Path, count: u64) -> String {
    format!(
        "created backup zip at {} with {count} item(s)",
        path.display()
    )
}

/// F61 stage C: read a byte archive's manifest counts. Read-only — no extraction, no data-root
/// write, and no released-library access. A corrupt or unsafe manifest fails closed.
fn run_backup_preview(path: &std::path::Path) -> Result<(), String> {
    let preview = preview_backup_zip(path).map_err(|error| error.to_string())?;
    println!(
        "{}",
        format_backup_preview(
            &preview.backup_kind,
            preview.item_count,
            preview.resource_count
        )
    );
    Ok(())
}

/// Pure formatter for `backup-preview`, kept separate from ZIP I/O for unit tests.
fn format_backup_preview(kind: &str, item_count: usize, resource_count: usize) -> String {
    format!("backup_kind: {kind}, item_count: {item_count}, resource_count: {resource_count}")
}

/// F61 stage D: verify a byte archive and restore text/link rows into the preview store. ADR-06:
/// only the preview root is accepted; the released read-only root is refused before any work.
fn run_backup_restore(path: &Path) -> Result<(), String> {
    run_backup_restore_for_paths(path, &Paths::for_current_executable())
}

/// ADR-06 gate seam for `backup-restore`, parameterised by `Paths` so a UT can prove the released
/// root is refused before any archive read or store write.
fn run_backup_restore_for_paths(path: &Path, paths: &Paths) -> Result<(), String> {
    let root = preview_write_root(paths)?;
    run_backup_restore_at(path, &root)
}

/// File/DB half of `backup-restore`, parameterised by `data_root` so UTs use a disposable preview
/// store without mutating process-global env vars (same shape as `run_get_at`).
fn run_backup_restore_at(path: &Path, data_root: &Path) -> Result<(), String> {
    let report = restore_backup_zip(path, data_root).map_err(|error| error.to_string())?;
    println!("{}", format_restore_report(&report));
    Ok(())
}

/// Pure formatter for the restore report, mirroring `format_import_report`'s count-line shape.
fn format_restore_report(report: &RestoreReport) -> String {
    format!(
        "restored {}, skipped {}, failed {}",
        report.restored, report.skipped, report.failed
    )
}

/// Pure formatter for the CLI report line, kept separate from file/DB I/O for unit tests.
fn format_import_report(report: &ImportReport) -> String {
    format!(
        "imported {}, skipped {}, failed {}",
        report.imported, report.skipped, report.failed
    )
}

/// Replaces the destination's extension with `ext`, so `report.json --format csv` writes
/// `report.csv` instead of overwriting the input-looking path with CSV bytes.
fn with_extension(path: &std::path::Path, ext: &str) -> PathBuf {
    path.with_extension(ext)
}

/// Print the release CLI's `[id] title - text` summary, one line per row, with preview text
/// bounded to 80 chars exactly like `format_items` in `src-tauri/src/cli/mod.rs:188-207`.
fn print_list(limit: u32) -> Result<(), String> {
    let reader = HistoryReader::open_file(&database_path()?).map_err(|error| error.to_string())?;
    let rows = reader
        .list(None, false, limit)
        .map_err(|error| error.to_string())?;
    print_rows(rows)
}

/// Pure ordering step for `search`. Default off keeps the SQL recency order byte-for-byte; opt-in
/// applies core's approximate in-page ranker. Kept out of `print_search` so both branches are
/// unit-testable without a database. This is NOT release BM25 parity (see module docs).
fn order_search_rows(
    mut rows: Vec<HistoryRow>,
    query: &str,
    sort_relevance: bool,
) -> Vec<HistoryRow> {
    if sort_relevance {
        let terms = clipboard_core::history::relevance_terms(Some(query));
        clipboard_core::history::sort_by_relevance(&mut rows, &terms, true);
    }
    rows
}

fn print_search(query: &str, limit: u32, sort_relevance: bool) -> Result<(), String> {
    let reader = HistoryReader::open_file(&database_path()?).map_err(|error| error.to_string())?;
    let rows = reader
        .list_filtered(Some(query), false, None, limit)
        .map_err(|error| error.to_string())?;
    print_rows(order_search_rows(rows, query, sort_relevance))
}

/// `total clipboard items: N` with the same query and wording as the release CLI
/// (`src-tauri/src/cli/mod.rs:181-184`).
fn print_stats() -> Result<(), String> {
    let reader = HistoryReader::open_file(&database_path()?).map_err(|error| error.to_string())?;
    let count = reader.item_count().map_err(|error| error.to_string())?;
    println!("{}", format_stats(count));
    Ok(())
}

/// Pure formatter kept separate from DB/IO so the release-aligned output can be unit-tested.
fn format_stats(count: u32) -> String {
    format!("total clipboard items: {count}")
}

/// Pure row formatter: `[id] title - text` with text truncated to 80 chars by Unicode scalar,
/// byte-for-byte the released `format_items` shape (`src-tauri/src/cli/mod.rs:188-207`).
fn format_row(row: &HistoryRow) -> String {
    let text: String = row.preview.chars().take(80).collect();
    format!("[{}] {} - {}", row.id, row.title, text)
}

fn print_rows(rows: Vec<HistoryRow>) -> Result<(), String> {
    for row in &rows {
        println!("{}", format_row(row));
    }
    Ok(())
}

/// The same read-only database path the main list uses (`src/main.rs:175-183`): a fixture DB is
/// honoured only when headless verification is explicitly enabled, otherwise the released app's
/// data root is queried through `HistoryReader`, which opens it read-only.
fn database_path() -> Result<PathBuf, String> {
    if std::env::var_os("CLIPBOARD_RUNE_HEADLESS").is_some()
        && let Some(fixture) = std::env::var_os("CLIPBOARD_RUNE_FIXTURE_DB")
    {
        return Ok(PathBuf::from(fixture));
    }
    Ok(Paths::for_current_executable()
        .existing_data_root()
        .join("storage/database/clipboard.sqlite3"))
}

#[derive(Default)]
struct Flags {
    query: Option<String>,
    limit: Option<u32>,
    /// `--sort recency|relevance`, accepted only by `search`; defaults to recency.
    sort: Option<String>,
    output_path: Option<String>,
    format: Option<String>,
    favorite: bool,
    kind: Option<String>,
    from: Option<i64>,
    to: Option<i64>,
    positionals: Vec<String>,
}

impl Flags {
    /// True when a flag belonging to another command was supplied. Non-export commands reject
    /// these so the shared scanner does not silently widen their grammar; `search` consumes
    /// `--sort` before calling this guard because that flag does belong to `search`.
    fn has_export_flags(&self) -> bool {
        self.format.is_some()
            || self.favorite
            || self.sort.is_some()
            || self.kind.is_some()
            || self.from.is_some()
            || self.to.is_some()
    }

    /// Import shares `--format` with export by contract (`USAGE`: `import <path> [--format
    /// json|csv]`), so only the filters remain export-only for that subcommand.
    fn has_export_only_filters(&self) -> bool {
        self.favorite
            || self.sort.is_some()
            || self.kind.is_some()
            || self.from.is_some()
            || self.to.is_some()
    }
}

fn reject_export_flags(flags: &Flags, command: &str) -> Result<(), String> {
    if flags.has_export_flags() {
        Err(format!("{command} does not accept export flags"))
    } else {
        Ok(())
    }
}

fn reject_export_only_filters(flags: &Flags, command: &str) -> Result<(), String> {
    if flags.has_export_only_filters() {
        Err(format!("{command} does not accept export flags"))
    } else {
        Ok(())
    }
}

/// Parses an export date bound: a UTC epoch `i64` millisecond value, or a `YYYY-MM-DD` calendar
/// date interpreted as midnight UTC. The calendar form uses `chrono` (a workspace dependency of
/// this crate); malformed values are rejected rather than silently guessed.
fn parse_boundary(value: &str, name: &str) -> Result<i64, String> {
    if let Ok(millis) = value.parse::<i64>() {
        return Ok(millis);
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|datetime| datetime.and_utc().timestamp_millis())
        .ok_or_else(|| {
            format!("{name} must be UTC epoch milliseconds or YYYY-MM-DD (got '{value}')")
        })
}

/// Option scan mirrors `src-tauri/src/cli/args.rs:63-106`: `--name value`, `--name=value`, `--`
/// terminator, one positional at most per consumer, and no bare `-` options.
fn collect(rest: &[String]) -> Result<Flags, String> {
    let mut flags = Flags::default();
    let mut index = 0;
    while index < rest.len() {
        let token = &rest[index];
        if token == "--" {
            flags.positionals.extend_from_slice(&rest[index + 1..]);
            break;
        }
        if let Some(option) = token.strip_prefix("--") {
            let (name, inline) = option
                .split_once('=')
                .map_or((option, None), |(name, value)| (name, Some(value)));
            // `--favorite` is a valueless flag; handle it before the value-consuming path so it
            // cannot steal the positional export path that follows it.
            if name == "favorite" {
                if inline.is_some() {
                    return Err("--favorite takes no value".to_owned());
                }
                if flags.favorite {
                    return Err("--favorite given more than once".to_owned());
                }
                flags.favorite = true;
                index += 1;
                continue;
            }
            let value = match inline {
                Some(value) => value.to_owned(),
                None => {
                    index += 1;
                    rest.get(index)
                        .filter(|value| !value.starts_with('-'))
                        .cloned()
                        .ok_or_else(|| format!("option --{name} requires a value"))?
                }
            };
            match name {
                "query" => set_once(&mut flags.query, value, "--query")?,
                "limit" => {
                    let parsed = value
                        .parse::<u32>()
                        .map_err(|_| "--limit must be a positive integer".to_owned())?;
                    if parsed == 0 {
                        return Err("--limit must be a positive integer".to_owned());
                    }
                    set_once(&mut flags.limit, parsed, "--limit")?;
                }
                "sort" => set_once(&mut flags.sort, value, "--sort")?,
                "output-path" => set_once(&mut flags.output_path, value, "--output-path")?,
                "format" => set_once(&mut flags.format, value, "--format")?,
                "kind" => set_once(&mut flags.kind, value, "--kind")?,
                "from" => set_once(&mut flags.from, parse_boundary(&value, "--from")?, "--from")?,
                "to" => set_once(&mut flags.to, parse_boundary(&value, "--to")?, "--to")?,
                other => return Err(format!("unknown option --{other}")),
            }
        } else if token.starts_with('-') {
            return Err(format!("unknown option {token}"));
        } else {
            flags.positionals.push(token.clone());
        }
        index += 1;
    }
    Ok(flags)
}

fn set_once<T>(slot: &mut Option<T>, value: T, name: &str) -> Result<(), String> {
    if slot.replace(value).is_some() {
        Err(format!("{name} given more than once"))
    } else {
        Ok(())
    }
}

fn one_positional(positionals: &[String], what: &str) -> Result<Option<String>, String> {
    match positionals {
        [] => Ok(None),
        [value] => Ok(Some(value.clone())),
        _ => Err(format!("only one {what} is supported")),
    }
}

fn parse_list(rest: &[String]) -> Result<Command, String> {
    let flags = collect(rest)?;
    reject_export_flags(&flags, "list")?;
    if flags.query.is_some() {
        return Err("list does not accept --query".to_owned());
    }
    if flags.output_path.is_some() {
        return Err("list does not accept --output-path".to_owned());
    }
    let positional = one_positional(&flags.positionals, "limit")?;
    let limit = match (flags.limit, positional) {
        (Some(limit), None) => limit,
        (None, Some(value)) => value
            .parse::<u32>()
            .map_err(|_| "limit must be a positive integer".to_owned())?,
        (Some(_), Some(_)) => return Err("list accepts only one limit".to_owned()),
        (None, None) => DEFAULT_LIST_LIMIT,
    };
    if limit == 0 {
        return Err("limit must be a positive integer".to_owned());
    }
    Ok(Command::List { limit })
}

fn parse_search(rest: &[String]) -> Result<Command, String> {
    let mut flags = collect(rest)?;
    // `--sort` is search-only: consume and validate it before the shared guard so a legal
    // search flag is not rejected as an export flag. Absent means recency (zero regression).
    let sort_relevance = match flags.sort.take() {
        None => false,
        Some(value) => match value.as_str() {
            "relevance" => true,
            "recency" => false,
            other => {
                return Err(format!(
                    "unknown --sort value '{other}'; expected recency or relevance"
                ));
            }
        },
    };
    reject_export_flags(&flags, "search")?;
    if flags.output_path.is_some() {
        return Err("search does not accept --output-path".to_owned());
    }
    let positional_query = if flags.positionals.is_empty() {
        None
    } else {
        Some(flags.positionals.remove(0))
    };
    let query = match (flags.query, positional_query) {
        (Some(query), None) => query,
        (None, Some(query)) => query,
        (Some(_), Some(_)) => return Err("search accepts only one query".to_owned()),
        (None, None) => return Err("search requires <query> or --query TEXT".to_owned()),
    };
    let limit = match (flags.limit, flags.positionals.as_slice()) {
        (Some(limit), []) => limit,
        (None, []) => DEFAULT_SEARCH_LIMIT,
        (Some(_), [_]) => return Err("search accepts only one limit".to_owned()),
        (None, [value]) => value
            .parse::<u32>()
            .map_err(|_| "limit must be a positive integer".to_owned())?,
        (_, _) => return Err("search accepts at most a query and a limit".to_owned()),
    };
    if limit == 0 {
        return Err("limit must be a positive integer".to_owned());
    }
    Ok(Command::Search {
        query,
        limit,
        sort_relevance,
    })
}

fn parse_export(rest: &[String]) -> Result<Command, String> {
    let flags = collect(rest)?;
    if flags.query.is_some() {
        return Err("export does not accept --query".to_owned());
    }
    if flags.limit.is_some() {
        return Err("export does not accept --limit".to_owned());
    }
    if flags.sort.is_some() {
        return Err("export does not accept --sort".to_owned());
    }
    let positional = one_positional(&flags.positionals, "path")?;
    let path = match (flags.output_path, positional) {
        (Some(path), None) => path,
        (None, Some(path)) => path,
        (Some(_), Some(_)) => return Err("export accepts only one path".to_owned()),
        (None, None) => return Err("export requires <path>".to_owned()),
    };
    let format = match flags.format {
        Some(value) => ExportFormat::parse(&value)?,
        None => ExportFormat::Json,
    };
    let kind = flags.kind.filter(|kind| !kind.is_empty());
    Ok(Command::Export {
        path: PathBuf::from(path),
        format,
        favorite_only: flags.favorite,
        kind,
        from_ms: flags.from,
        to_ms: flags.to,
    })
}

/// Parses `import <path> [--format json|csv]`. Reuses the shared flag scanner but rejects the
/// export-only filters so they cannot be silently accepted on the import path. `--format` is part
/// of the import contract and is validated by `ImportFormat::parse` below.
fn parse_import(rest: &[String]) -> Result<Command, String> {
    let flags = collect(rest)?;
    reject_export_only_filters(&flags, "import")?;
    if flags.query.is_some() {
        return Err("import does not accept --query".to_owned());
    }
    if flags.limit.is_some() {
        return Err("import does not accept --limit".to_owned());
    }
    let positional = one_positional(&flags.positionals, "path")?;
    let path = match (flags.output_path, positional) {
        (Some(path), None) => path,
        (None, Some(path)) => path,
        (Some(_), Some(_)) => return Err("import accepts only one path".to_owned()),
        (None, None) => return Err("import requires <path>".to_owned()),
    };
    let format = match flags.format {
        Some(value) => ImportFormat::parse(&value)?,
        None => ImportFormat::Json,
    };
    Ok(Command::Import {
        path: PathBuf::from(path),
        format,
    })
}

/// Resolves the single item id for `get`/`delete`. Mirrors the released copy/delete contract that
/// accepts either `--query ITEM_ID` or one positional (`dsh/rune-cli-contract.md:19,21`).
fn one_id(flags: &Flags, command: &str) -> Result<String, String> {
    let positional = one_positional(&flags.positionals, "id")?;
    match (flags.query.as_deref(), positional) {
        (Some(_), Some(_)) => Err(format!("{command} accepts only one id")),
        (Some(id), None) => Ok(id.to_owned()),
        (None, Some(id)) => Ok(id),
        (None, None) => Err(format!("{command} requires <id>")),
    }
}

/// Parses `get <id> [--output-path PATH]`. `--query <id>` is accepted as the released copy/delete
/// alias; export filters and limits are rejected so the grammar cannot silently widen.
fn parse_get(rest: &[String]) -> Result<Command, String> {
    let flags = collect(rest)?;
    reject_export_flags(&flags, "get")?;
    if flags.limit.is_some() {
        return Err("get does not accept --limit".to_owned());
    }
    Ok(Command::Get {
        id: one_id(&flags, "get")?,
        output_path: flags.output_path.map(PathBuf::from),
    })
}

/// Parses `copy <id> [--query ID]`. Shares `one_id` with `get`/`delete` so both the positional
/// and released `--query` alias forms are accepted; export filters and limits are rejected so the
/// grammar cannot silently widen.
fn parse_copy(rest: &[String]) -> Result<Command, String> {
    let flags = collect(rest)?;
    reject_export_flags(&flags, "copy")?;
    if flags.limit.is_some() {
        return Err("copy does not accept --limit".to_owned());
    }
    if flags.output_path.is_some() {
        return Err("copy does not accept --output-path".to_owned());
    }
    Ok(Command::Copy {
        id: one_id(&flags, "copy")?,
    })
}

/// Parses `paste` (no arguments). Reuses the shared scanner so an option typo is rejected instead
/// of silently ignored, matching the released paste grammar.
fn parse_paste(rest: &[String]) -> Result<Command, String> {
    let flags = collect(rest)?;
    reject_export_flags(&flags, "paste")?;
    if !flags.positionals.is_empty() {
        return Err("paste takes no arguments".to_owned());
    }
    if flags.limit.is_some() {
        return Err("paste does not accept --limit".to_owned());
    }
    if flags.query.is_some() {
        return Err("paste does not accept --query".to_owned());
    }
    if flags.output_path.is_some() {
        return Err("paste does not accept --output-path".to_owned());
    }
    Ok(Command::Paste)
}

/// Parses `delete <id> [--permanent]`. `--permanent` is a valueless flag stripped before the
/// shared scanner so it cannot steal the positional id; a duplicate, `--permanent=value`, or a
/// flag after `--` is rejected instead of being silently ignored.
fn parse_delete(rest: &[String]) -> Result<Command, String> {
    let mut permanent = false;
    let mut scanned = Vec::with_capacity(rest.len());
    let mut terminated = false;
    for token in rest {
        if !terminated && token == "--" {
            terminated = true;
            scanned.push(token.clone());
        } else if !terminated && token == "--permanent" {
            if permanent {
                return Err("--permanent given more than once".to_owned());
            }
            permanent = true;
        } else {
            scanned.push(token.clone());
        }
    }
    let flags = collect(&scanned)?;
    reject_export_flags(&flags, "delete")?;
    if flags.limit.is_some() {
        return Err("delete does not accept --limit".to_owned());
    }
    if flags.output_path.is_some() {
        return Err("delete does not accept --output-path".to_owned());
    }
    Ok(Command::Delete {
        id: one_id(&flags, "delete")?,
        permanent,
    })
}

/// Parses `backup-create <path>` and `backup-inspect <path>`. Both take exactly one path and
/// accept no export/import flags, so an option typo cannot silently change the command's meaning.
fn parse_backup(rest: &[String], command: &str) -> Result<Command, String> {
    let flags = collect(rest)?;
    reject_export_flags(&flags, command)?;
    if flags.query.is_some() || flags.limit.is_some() {
        return Err(format!("{command} does not accept --query or --limit"));
    }
    if flags.sort.is_some() {
        return Err(format!("{command} does not accept --sort"));
    }
    let positional = one_positional(&flags.positionals, "path")?;
    let path = match (flags.output_path, positional) {
        (Some(path), None) => path,
        (None, Some(path)) => path,
        (Some(_), Some(_)) => return Err(format!("{command} accepts only one path")),
        (None, None) => return Err(format!("{command} requires <path>")),
    };
    let path = PathBuf::from(path);
    match command {
        "backup-create" => Ok(Command::BackupCreate { path }),
        "backup-inspect" => Ok(Command::BackupInspect { path }),
        _ => unreachable!("parse_backup is only called for the two backup subcommands"),
    }
}

/// Parses the F61 byte-archive subcommands. `backup-create-zip` takes no arguments at all (the
/// archive name is fixed); `backup-preview` and `backup-restore` take exactly one positional zip
/// path. All three reject export/import flags and the other commands' aliases so an option typo
/// cannot silently change their meaning.
fn parse_backup_zip(rest: &[String], command: &str) -> Result<Command, String> {
    let flags = collect(rest)?;
    reject_export_flags(&flags, command)?;
    if flags.query.is_some() || flags.limit.is_some() {
        return Err(format!("{command} does not accept --query or --limit"));
    }
    if flags.output_path.is_some() {
        return Err(format!("{command} does not accept --output-path"));
    }
    if command == "backup-create-zip" {
        if !flags.positionals.is_empty() {
            return Err("backup-create-zip takes no arguments".to_owned());
        }
        return Ok(Command::BackupCreateZip);
    }
    let positional = one_positional(&flags.positionals, "path")?;
    let path = positional.ok_or_else(|| format!("{command} requires <zip-path>"))?;
    let path = PathBuf::from(path);
    match command {
        "backup-preview" => Ok(Command::BackupPreview { path }),
        "backup-restore" => Ok(Command::BackupRestore { path }),
        _ => unreachable!("parse_backup_zip is only called for the three byte-archive subcommands"),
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
