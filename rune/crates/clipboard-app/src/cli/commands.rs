// CLI command execution and pure output/report formatters.

use super::*;

/// Opens the preview's own writable store and applies the shared filters. The store opens/creates
/// the preview database on demand, matching `crate::run_export`.
fn filtered_store(data_root: &std::path::Path) -> Result<WriteStore, String> {
    WriteStore::open(data_root).map_err(|error| error.to_string())
}

/// ADR-06 gate shared by both write-side commands: the resolved root must be the preview's own,
/// never the released app's read-only root. Reuses the exact predicate the pre-GUI API uses.
pub(super) fn preview_write_root(paths: &Paths) -> Result<PathBuf, String> {
    if !crate::app::setup::api_write_capable(paths) {
        return Err(PREVIEW_ROOT_DENIED.to_owned());
    }
    Ok(paths.data_root().to_path_buf())
}

/// `get <id> [--output-path PATH]`: export one live row's full text. No OS clipboard write is
/// attempted — that is the released `copy` platform half, which Rune has no adapter for.
pub(super) fn run_get(id: &str, output_path: Option<&std::path::Path>) -> Result<(), String> {
    let root = preview_write_root(&Paths::for_current_executable())?;
    run_get_at(&root, id, output_path)
}

/// File/DB half of `get`, parameterised by `data_root` so UTs use a disposable preview store
/// without mutating process-global env vars (same shape as `app/setup.rs::run_export`).
pub(super) fn run_get_at(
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
pub(super) fn run_copy(id: &str) -> Result<(), String> {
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
pub(super) fn run_copy_with<F>(text: &str, id: &str, write: F) -> Result<(), String>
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
pub(super) fn run_paste() -> Result<(), String> {
    run_paste_for_paths(&Paths::for_current_executable(), || {
        let bytes = rune::clipboard::clipboard_read_format(CLIPBOARD_TEXT_MIME)?;
        String::from_utf8(bytes).ok()
    })
}

/// ADR-06 gate seam for `paste`, parameterised by `Paths` so a UT can prove the released root is
/// refused before any clipboard read or store write.
pub(super) fn run_paste_for_paths<F>(paths: &Paths, read: F) -> Result<(), String>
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
pub(super) fn load_capture_policy(data_root: &std::path::Path) -> CapturePolicy {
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
pub(super) fn run_paste_at<F>(data_root: &std::path::Path, read: F) -> Result<(), String>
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
pub(super) fn run_delete(id: &str, permanent: bool) -> Result<(), String> {
    let root = preview_write_root(&Paths::for_current_executable())?;
    run_delete_at(&root, id, permanent)
}

pub(super) fn run_delete_at(
    data_root: &std::path::Path,
    id: &str,
    permanent: bool,
) -> Result<(), String> {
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

/// ADR-06 gate shared by every export writer, including the GUI filtered-export action which
/// passes only a `data_root`. Refuse a collapsed root before `WriteStore::open` (schema DDL).
fn ensure_export_writable() -> Result<(), String> {
    if !Paths::for_current_executable().writable_ok() {
        return Err(
            "preview data root collapses into the released data root; refusing writes (ADR-06)"
                .to_owned(),
        );
    }
    Ok(())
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
    ensure_export_writable()?;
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
    ensure_export_writable()?;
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
    ensure_export_writable()?;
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
pub(super) fn run_import(path: &std::path::Path, format: ImportFormat) -> Result<(), String> {
    run_import_for_paths(path, format, &Paths::for_current_executable())
}

/// ADR-06 gate seam for `import`, parameterised by `Paths` so a UT can prove a collapsed root is
/// refused before any database file is created.
pub(super) fn run_import_for_paths(
    path: &std::path::Path,
    format: ImportFormat,
    paths: &Paths,
) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let data_root = preview_write_root(paths)?;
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
pub(super) fn run_backup_create(path: &std::path::Path) -> Result<(), String> {
    run_backup_create_for_paths(path, &Paths::for_current_executable())
}

/// ADR-06 gate seam for `backup-create`, parameterised by `Paths` for collapsed-root UTs.
pub(super) fn run_backup_create_for_paths(
    path: &std::path::Path,
    paths: &Paths,
) -> Result<(), String> {
    let data_root = preview_write_root(paths)?;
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
pub(super) fn run_backup_inspect(path: &std::path::Path) -> Result<(), String> {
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
pub(super) fn format_backup_inspect(kind: &str, count: u64) -> String {
    format!("backup_kind: {kind}, item_count: {count}")
}

/// F61 stage B: build a Rune-native byte ZIP from `export_all()` in the preview data root. ADR-06:
/// the released read-only root is refused before any database or file work.
pub(super) fn run_backup_create_zip() -> Result<(), String> {
    run_backup_create_zip_for_paths(&Paths::for_current_executable())
}

/// ADR-06 gate seam for `backup-create-zip`, parameterised by `Paths` so a UT can prove the
/// released root is refused before any database or file work.
pub(super) fn run_backup_create_zip_for_paths(paths: &Paths) -> Result<(), String> {
    let root = preview_write_root(paths)?;
    run_backup_create_zip_at(&root)
}

/// File/DB half of `backup-create-zip`, parameterised by `data_root` so UTs use a disposable
/// preview store without mutating process-global env vars (same shape as `run_get_at`).
pub(super) fn run_backup_create_zip_at(data_root: &Path) -> Result<(), String> {
    let export = filtered_store(data_root)?
        .export_all()
        .map_err(|error| error.to_string())?;
    let count = export["items"].as_array().map_or(0, Vec::len) as u64;
    let zip_path = create_backup_zip(&export, data_root).map_err(|error| error.to_string())?;
    println!("{}", format_backup_create_zip(&zip_path, count));
    Ok(())
}

/// Pure formatter for `backup-create-zip`: the artifact path and its item count.
pub(super) fn format_backup_create_zip(path: &Path, count: u64) -> String {
    format!(
        "created backup zip at {} with {count} item(s)",
        path.display()
    )
}

/// F61 stage C: read a byte archive's manifest counts. Read-only — no extraction, no data-root
/// write, and no released-library access. A corrupt or unsafe manifest fails closed.
pub(super) fn run_backup_preview(path: &std::path::Path) -> Result<(), String> {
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
pub(super) fn format_backup_preview(
    kind: &str,
    item_count: usize,
    resource_count: usize,
) -> String {
    format!("backup_kind: {kind}, item_count: {item_count}, resource_count: {resource_count}")
}

/// F61 stage D: verify a byte archive and restore text/link rows into the preview store. ADR-06:
/// only the preview root is accepted; the released read-only root is refused before any work.
pub(super) fn run_backup_restore(path: &Path) -> Result<(), String> {
    run_backup_restore_for_paths(path, &Paths::for_current_executable())
}

/// ADR-06 gate seam for `backup-restore`, parameterised by `Paths` so a UT can prove the released
/// root is refused before any archive read or store write.
pub(super) fn run_backup_restore_for_paths(path: &Path, paths: &Paths) -> Result<(), String> {
    let root = preview_write_root(paths)?;
    run_backup_restore_at(path, &root)
}

/// File/DB half of `backup-restore`, parameterised by `data_root` so UTs use a disposable preview
/// store without mutating process-global env vars (same shape as `run_get_at`).
pub(super) fn run_backup_restore_at(path: &Path, data_root: &Path) -> Result<(), String> {
    let report = restore_backup_zip(path, data_root).map_err(|error| error.to_string())?;
    println!("{}", format_restore_report(&report));
    Ok(())
}

/// Pure formatter for the restore report, mirroring `format_import_report`'s count-line shape.
pub(super) fn format_restore_report(report: &RestoreReport) -> String {
    format!(
        "restored {}, skipped {}, failed {}",
        report.restored, report.skipped, report.failed
    )
}

/// Pure formatter for the CLI report line, kept separate from file/DB I/O for unit tests.
pub(super) fn format_import_report(report: &ImportReport) -> String {
    format!(
        "imported {}, skipped {}, failed {}",
        report.imported, report.skipped, report.failed
    )
}

/// Replaces the destination's extension with `ext`, so `report.json --format csv` writes
/// `report.csv` instead of overwriting the input-looking path with CSV bytes.
pub(super) fn with_extension(path: &std::path::Path, ext: &str) -> PathBuf {
    path.with_extension(ext)
}

/// Print the release CLI's `[id] title - text` summary, one line per row, with preview text
/// bounded to 80 chars exactly like `format_items` in `src-tauri/src/cli/mod.rs:188-207`.
pub(super) fn print_list(limit: u32) -> Result<(), String> {
    let reader = HistoryReader::open_file(&database_path()?).map_err(|error| error.to_string())?;
    let rows = reader
        .list(None, false, limit)
        .map_err(|error| error.to_string())?;
    print_rows(rows)
}

/// Pure ordering step for `search`. Default off keeps the SQL recency order byte-for-byte; opt-in
/// applies core's approximate in-page ranker. Kept out of `print_search` so both branches are
/// unit-testable without a database. This is NOT release BM25 parity (see module docs).
pub(super) fn order_search_rows(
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

pub(super) fn print_search(query: &str, limit: u32, sort_relevance: bool) -> Result<(), String> {
    let reader = HistoryReader::open_file(&database_path()?).map_err(|error| error.to_string())?;
    let rows = reader
        .list_filtered(Some(query), false, None, limit)
        .map_err(|error| error.to_string())?;
    print_rows(order_search_rows(rows, query, sort_relevance))
}

/// `total clipboard items: N` with the same query and wording as the release CLI
/// (`src-tauri/src/cli/mod.rs:181-184`).
pub(super) fn print_stats() -> Result<(), String> {
    let reader = HistoryReader::open_file(&database_path()?).map_err(|error| error.to_string())?;
    let count = reader.item_count().map_err(|error| error.to_string())?;
    println!("{}", format_stats(count));
    Ok(())
}

/// Pure formatter kept separate from DB/IO so the release-aligned output can be unit-tested.
pub(super) fn format_stats(count: u32) -> String {
    format!("total clipboard items: {count}")
}

/// Pure row formatter: `[id] title - text` with text truncated to 80 chars by Unicode scalar,
/// byte-for-byte the released `format_items` shape (`src-tauri/src/cli/mod.rs:188-207`).
pub(super) fn format_row(row: &HistoryRow) -> String {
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
