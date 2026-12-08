// CLI argument grammar: the shared flag scanner and per-subcommand parsers.

use super::*;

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
pub(super) fn parse_boundary(value: &str, name: &str) -> Result<i64, String> {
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

pub(super) fn parse_list(rest: &[String]) -> Result<Command, String> {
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

pub(super) fn parse_search(rest: &[String]) -> Result<Command, String> {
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

pub(super) fn parse_export(rest: &[String]) -> Result<Command, String> {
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
pub(super) fn parse_import(rest: &[String]) -> Result<Command, String> {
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
pub(super) fn parse_get(rest: &[String]) -> Result<Command, String> {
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
pub(super) fn parse_copy(rest: &[String]) -> Result<Command, String> {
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
pub(super) fn parse_paste(rest: &[String]) -> Result<Command, String> {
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
pub(super) fn parse_delete(rest: &[String]) -> Result<Command, String> {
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
pub(super) fn parse_backup(rest: &[String], command: &str) -> Result<Command, String> {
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
pub(super) fn parse_backup_zip(rest: &[String], command: &str) -> Result<Command, String> {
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
