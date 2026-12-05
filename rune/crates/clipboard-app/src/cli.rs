//! Pure command-line dispatch for the Rune preview (`clipboard-rune --cli <command> [args]`).
//!
//! This is a **local, read-only subset** of the released CLI contract documented in
//! `dsh/rune-cli-contract.md`: `list`, `search`, `export` (json snapshot, reusing the headless
//! export path) and an explicit gap report for `stats`. `copy`, `paste` and `delete` route to an
//! "unsupported" diagnostic instead of being faked: `copy`/`paste` need a platform clipboard and
//! `paste` additionally needs the privacy gate (`dsh/rune-cli-contract.md:56-70`), neither of
//! which exists in Rune. No GUI, window or event loop is started by anything in this module.
//!
//! Parsing mirrors the released `src-tauri/src/cli/args.rs:30-212` where it fits, with two
//! deliberate Rune-specific differences that are called out in the report: `list [limit]` and
//! `search <query> [limit]` accept a positional limit (the release build only accepts `--limit`),
//! and rows are printed as JSON Lines instead of `[id] title - text` (`src-tauri/src/cli/mod.rs:188-207`).

use std::path::PathBuf;

use clipboard_core::Paths;
use clipboard_core::history::{HistoryReader, HistoryRow};

/// Release CLI default from `src-tauri/src/cli/mod.rs:97`; `HistoryReader` clamps to 1..500
/// (`rune/crates/clipboard-core/src/history.rs:105`), matching the page-size cap.
const DEFAULT_LIST_LIMIT: u32 = 20;
/// Release CLI default from `src-tauri/src/cli/mod.rs:111`.
const DEFAULT_SEARCH_LIMIT: u32 = 50;

const STATS_GAP: &str = "stats unavailable: HistoryReader has no item_count/stats API; Rune core \
     only exposes WriteStore::stats() for the preview-owned database, not the read-only released \
     history (dsh/rune-cli-contract.md:85-89,95)";
const COPY_UNSUPPORTED: &str = "copy unsupported: writing the system clipboard needs a platform \
     adapter that Rune does not have (dsh/rune-cli-contract.md:98)";
const PASTE_UNSUPPORTED: &str = "paste unsupported: needs platform clipboard read AND the privacy \
     gate (capture pause, sensitive patterns, max_text_capture_bytes); Rune has no execution \
     switch for either (dsh/rune-cli-contract.md:56-70,100)";
const DELETE_UNSUPPORTED: &str = "delete unsupported: the Rune CLI subset is read-only; the \
     released database is opened with SQLITE_OPEN_READ_ONLY (history.rs:57-63)";

const USAGE: &str = "usage: clipboard-rune --cli <list [limit]|search <query> [limit]|stats|export <path>|copy|paste|delete>";

/// Parsed commands. Kept small and pure so routing is unit-testable without touching a database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    List { limit: u32 },
    Search { query: String, limit: u32 },
    Stats,
    Export { path: PathBuf },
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
            collect(rest)?;
            Ok(Command::Copy)
        }
        "paste" => {
            collect(rest)?;
            Ok(Command::Paste)
        }
        "delete" => {
            collect(rest)?;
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
        Command::Stats => Err(STATS_GAP.to_owned()),
        Command::Export { path } => {
            let data_root = Paths::for_current_executable().data_root().to_path_buf();
            crate::run_export(&data_root, &path)
        }
        Command::Copy => Err(COPY_UNSUPPORTED.to_owned()),
        Command::Paste => Err(PASTE_UNSUPPORTED.to_owned()),
        Command::Delete => Err(DELETE_UNSUPPORTED.to_owned()),
    }
}

/// Print one compact JSON object per row with the requested `id`/`kind`/`title` summary.
///
/// JSON Lines is chosen over TSV on evidence: clipboard titles and previews routinely contain
/// tabs and newlines, which would break a tab-separated line, while the release format
/// `[id] title - text` (`src-tauri/src/cli/mod.rs:188-207`) is also ambiguous when a title
/// contains ` - `. JSON Lines keeps the release's one-line-per-item stdout shape and is safely
/// machine-parseable. `serde_json` is already a direct dependency of this crate (`Cargo.toml:27`).
fn print_list(limit: u32) -> Result<(), String> {
    let reader = HistoryReader::open_file(&database_path()?).map_err(|error| error.to_string())?;
    let rows = reader
        .list(None, false, limit)
        .map_err(|error| error.to_string())?;
    print_row_summaries(rows)
}

fn print_search(query: &str, limit: u32) -> Result<(), String> {
    let reader = HistoryReader::open_file(&database_path()?).map_err(|error| error.to_string())?;
    let rows = reader
        .list_filtered(Some(query), false, None, limit)
        .map_err(|error| error.to_string())?;
    print_row_summaries(rows)
}

fn print_row_summaries(rows: Vec<HistoryRow>) -> Result<(), String> {
    for row in rows {
        let line = serde_json::json!({
            "id": row.id,
            "kind": row.kind,
            "title": row.title,
        });
        println!(
            "{}",
            serde_json::to_string(&line).map_err(|error| error.to_string())?
        );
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
    positionals: Vec<String>,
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
    Ok(Command::Export {
        path: PathBuf::from(path),
    })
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

    #[test]
    fn stats_export_and_unsupported_writes_route_as_declared() {
        assert_eq!(parse(&args(&["stats"])).unwrap(), Command::Stats);
        assert!(parse(&args(&["stats", "--limit", "2"])).is_err());
        assert_eq!(
            parse(&args(&["export", "out.json"])).unwrap(),
            Command::Export {
                path: PathBuf::from("out.json")
            }
        );
        assert_eq!(
            parse(&args(&["export", "--output-path", "out.json"])).unwrap(),
            Command::Export {
                path: PathBuf::from("out.json")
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
}
