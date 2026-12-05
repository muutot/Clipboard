//! Pure command-line dispatch for the Rune preview (`clipboard-rune --cli <command> [args]`).
//!
//! This is a **local, read-only subset** of the released CLI contract documented in
//! `dsh/rune-cli-contract.md`: `list`, `search`, `stats` (count of live items via
//! `HistoryReader::item_count`) and `export` (json/csv/text snapshot with optional
//! `--favorite` / `--kind` filters). The default json path reuses the headless export path.
//! `copy`, `paste` and `delete` route to an "unsupported" diagnostic instead of being faked:
//! `copy`/`paste` need a platform clipboard and `paste` additionally needs the privacy gate
//! (`dsh/rune-cli-contract.md:56-70`), neither of which exists in Rune. No GUI, window or event
//! loop is started by anything in this module.
//!
//! Output intentionally matches the release CLI so scripts see the same shape: `list`/`search`
//! print `[id] title - text` (`src-tauri/src/cli/mod.rs:188-207`) and `stats` prints
//! `total clipboard items: N` (`src-tauri/src/cli/mod.rs:181-184`). The release format is
//! ambiguous when a title contains ` - `; if a machine-parseable stream is required, the local
//! JSON Lines variant can be reintroduced behind an explicit opt-in flag, but the default stays
//! release-aligned. Parsing mirrors the released `src-tauri/src/cli/args.rs:30-212` where it fits,
//! with one deliberate Rune difference: `list [limit]` and `search <query> [limit]` accept a
//! positional limit (the release build only accepts `--limit`).

use std::path::PathBuf;

use clipboard_core::Paths;
use clipboard_core::export_text::render_plain_text;
use clipboard_core::history::{HistoryReader, HistoryRow};
use clipboard_core::history_write::WriteStore;

/// Release CLI default from `src-tauri/src/cli/mod.rs:97`; `HistoryReader` clamps to 1..500
/// (`rune/crates/clipboard-core/src/history.rs:105`), matching the page-size cap.
const DEFAULT_LIST_LIMIT: u32 = 20;
/// Release CLI default from `src-tauri/src/cli/mod.rs:111`.
const DEFAULT_SEARCH_LIMIT: u32 = 50;

const COPY_UNSUPPORTED: &str = "copy unsupported: writing the system clipboard needs a platform \
     adapter that Rune does not have (dsh/rune-cli-contract.md:98)";
const PASTE_UNSUPPORTED: &str = "paste unsupported: needs platform clipboard read AND the privacy \
     gate (capture pause, sensitive patterns, max_text_capture_bytes); Rune has no execution \
     switch for either (dsh/rune-cli-contract.md:56-70,100)";
const DELETE_UNSUPPORTED: &str = "delete unsupported: the Rune CLI subset is read-only; the \
     released database is opened with SQLITE_OPEN_READ_ONLY (history.rs:57-63)";

const USAGE: &str = "usage: clipboard-rune --cli <list [limit]|search <query> [limit]|stats|export [--format json|csv|text] [--favorite] [--kind <kind>] <path>|copy|paste|delete>";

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
    },
    Stats,
    Export {
        path: PathBuf,
        format: ExportFormat,
        favorite_only: bool,
        kind: Option<String>,
    },
    Copy,
    Paste,
    Delete,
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

/// Parse `list/search/stats/export/copy/paste/delete` and their options. Unknown commands and
/// malformed options return `Err`, which `main` renders on stderr with a non-zero exit status.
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
        // Still validate options, but never pretend these writes are supported.
        "copy" => {
            let flags = collect(rest)?;
            reject_export_flags(&flags, "copy")?;
            Ok(Command::Copy)
        }
        "paste" => {
            let flags = collect(rest)?;
            reject_export_flags(&flags, "paste")?;
            Ok(Command::Paste)
        }
        "delete" => {
            let flags = collect(rest)?;
            reject_export_flags(&flags, "delete")?;
            Ok(Command::Delete)
        }
        other => Err(format!("unknown command '{other}'; {USAGE}")),
    }
}

/// Execute a parsed invocation. All output goes to stdout; diagnostics are returned to `main`.
pub(crate) fn run(args: &[String]) -> Result<(), String> {
    match parse(args)? {
        Command::List { limit } => print_list(limit),
        Command::Search { query, limit } => print_search(&query, limit),
        Command::Stats => print_stats(),
        Command::Export {
            path,
            format,
            favorite_only,
            kind,
        } => {
            let data_root = Paths::for_current_executable().data_root().to_path_buf();
            // The exact default invocation keeps the headless path (JSON + `<stem>.stats.json`)
            // byte-for-byte. Any format or filter change takes the dedicated writers below.
            if format == ExportFormat::Json && !favorite_only && kind.is_none() {
                return crate::run_export(&data_root, &path);
            }
            match format {
                ExportFormat::Json => {
                    run_export_json_filtered(&data_root, &path, favorite_only, kind.as_deref())
                }
                ExportFormat::Csv => {
                    run_export_csv(&data_root, &path, favorite_only, kind.as_deref())
                }
                ExportFormat::Text => {
                    run_export_text(&data_root, &path, favorite_only, kind.as_deref())
                }
            }
        }
        Command::Copy => Err(COPY_UNSUPPORTED.to_owned()),
        Command::Paste => Err(PASTE_UNSUPPORTED.to_owned()),
        Command::Delete => Err(DELETE_UNSUPPORTED.to_owned()),
    }
}

/// Opens the preview's own writable store and applies the shared filters. The store opens/creates
/// the preview database on demand, matching `crate::run_export`.
fn filtered_store(data_root: &std::path::Path) -> Result<WriteStore, String> {
    WriteStore::open(data_root).map_err(|error| error.to_string())
}

/// Writes `bytes` to `path`, creating parent directories first. Shared by the three writers.
fn write_export(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, bytes).map_err(|error| error.to_string())
}

/// JSON export with filters. Mirrors `run_export` but passes the filter to the store and omits
/// the `<stem>.stats.json` sidecar (that sidecar belongs to the exact default invocation only).
fn run_export_json_filtered(
    data_root: &std::path::Path,
    path: &std::path::Path,
    favorite_only: bool,
    kind: Option<&str>,
) -> Result<(), String> {
    let store = filtered_store(data_root)?;
    let export = store
        .export_all_with_filter(kind, favorite_only)
        .map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec_pretty(&export).map_err(|error| error.to_string())?;
    write_export(path, &bytes)?;
    let count = export["items"].as_array().map_or(0, Vec::len);
    println!("exported {count} item(s) to {}", path.display());
    Ok(())
}

/// CSV export. Forces a `.csv` extension so the file's suffix matches its content.
fn run_export_csv(
    data_root: &std::path::Path,
    path: &std::path::Path,
    favorite_only: bool,
    kind: Option<&str>,
) -> Result<(), String> {
    let csv = filtered_store(data_root)?
        .export_csv_with_filter(kind, favorite_only)
        .map_err(|error| error.to_string())?;
    let path = with_extension(path, "csv");
    write_export(&path, csv.as_bytes())?;
    let rows = csv.lines().count().saturating_sub(1);
    println!("exported {rows} item(s) to {}", path.display());
    Ok(())
}

/// Plain-text export. Reuses `export_all` items, maps each to `(title, text_content)` and lets
/// `render_plain_text` apply the release framing/escaping. Forces a `.txt` extension.
fn run_export_text(
    data_root: &std::path::Path,
    path: &std::path::Path,
    favorite_only: bool,
    kind: Option<&str>,
) -> Result<(), String> {
    let export = filtered_store(data_root)?
        .export_all_with_filter(kind, favorite_only)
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

fn print_search(query: &str, limit: u32) -> Result<(), String> {
    let reader = HistoryReader::open_file(&database_path()?).map_err(|error| error.to_string())?;
    let rows = reader
        .list_filtered(Some(query), false, None, limit)
        .map_err(|error| error.to_string())?;
    print_rows(rows)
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
    output_path: Option<String>,
    format: Option<String>,
    favorite: bool,
    kind: Option<String>,
    positionals: Vec<String>,
}

impl Flags {
    /// True when any export-only flag was supplied; non-export commands reject these so adding
    /// the flags to the shared scanner does not silently widen their accepted grammar.
    fn has_export_flags(&self) -> bool {
        self.format.is_some() || self.favorite || self.kind.is_some()
    }
}

fn reject_export_flags(flags: &Flags, command: &str) -> Result<(), String> {
    if flags.has_export_flags() {
        Err(format!("{command} does not accept export flags"))
    } else {
        Ok(())
    }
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
                "output-path" => set_once(&mut flags.output_path, value, "--output-path")?,
                "format" => set_once(&mut flags.format, value, "--format")?,
                "kind" => set_once(&mut flags.kind, value, "--kind")?,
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
    Ok(Command::Search { query, limit })
}

fn parse_export(rest: &[String]) -> Result<Command, String> {
    let flags = collect(rest)?;
    if flags.query.is_some() {
        return Err("export does not accept --query".to_owned());
    }
    if flags.limit.is_some() {
        return Err("export does not accept --limit".to_owned());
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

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
                limit: 50
            }
        );
        assert_eq!(
            parse(&args(&["search", "alpha", "9"])).unwrap(),
            Command::Search {
                query: "alpha".into(),
                limit: 9
            }
        );
        assert_eq!(
            parse(&args(&["search", "--query", "alpha", "--limit=3"])).unwrap(),
            Command::Search {
                query: "alpha".into(),
                limit: 3
            }
        );
        assert!(parse(&args(&["search"])).is_err());
        assert!(parse(&args(&["search", "a", "--query", "b"])).is_err());
        assert!(parse(&args(&["search", "a", "1", "2"])).is_err());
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
            }
        );
        assert_eq!(
            parse(&args(&["export", "--output-path", "out.json"])).unwrap(),
            Command::Export {
                path: PathBuf::from("out.json"),
                format: ExportFormat::Json,
                favorite_only: false,
                kind: None,
            }
        );
        assert!(parse(&args(&["export"])).is_err());
        assert_eq!(
            parse(&args(&["copy", "--query", "id"])).unwrap(),
            Command::Copy
        );
        assert_eq!(parse(&args(&["paste"])).unwrap(), Command::Paste);
        assert_eq!(parse(&args(&["delete", "id"])).unwrap(), Command::Delete);
        assert!(parse(&args(&["bogus"])).is_err());
        assert!(parse(&[]).is_err());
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
            }
        );
        assert_eq!(
            export_of(&["--format", "csv", "out"]),
            Command::Export {
                path: PathBuf::from("out"),
                format: ExportFormat::Csv,
                favorite_only: false,
                kind: None,
            }
        );
        assert_eq!(
            export_of(&["--format=text", "out"]),
            Command::Export {
                path: PathBuf::from("out"),
                format: ExportFormat::Text,
                favorite_only: false,
                kind: None,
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
            }
        );
        assert_eq!(
            export_of(&["--kind", "link", "out.json"]),
            Command::Export {
                path: PathBuf::from("out.json"),
                format: ExportFormat::Json,
                favorite_only: false,
                kind: Some("link".into()),
            }
        );
        assert_eq!(
            export_of(&["--format", "csv", "--favorite", "--kind=text", "out"]),
            Command::Export {
                path: PathBuf::from("out"),
                format: ExportFormat::Csv,
                favorite_only: true,
                kind: Some("text".into()),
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
    fn non_export_commands_reject_export_flags() {
        assert!(parse(&args(&["list", "--format", "csv"])).is_err());
        assert!(parse(&args(&["search", "x", "--favorite"])).is_err());
        assert!(parse(&args(&["copy", "--kind", "text"])).is_err());
        assert!(parse(&args(&["paste", "--format=json"])).is_err());
        assert!(parse(&args(&["delete", "--favorite"])).is_err());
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
}
