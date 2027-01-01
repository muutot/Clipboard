use serde::{Deserialize, Serialize};

use crate::domain::{ClipboardItem, ClipboardKind};
use crate::export::{ExportFormat, ExportOptions, export_database, export_database_to_file};
use crate::item_operations::{
    CopyContext, CopyError, MembershipAction, change_membership, copy_item_with,
};
use crate::state::CaptureState;
use crate::storage::{ClipboardRepository, Database};

mod api;
pub mod args;
pub use api::LocalApiServer;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CliCommand {
    List,
    Search,
    Copy,
    Paste,
    Delete,
    Export,
    Stats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliArgs {
    pub command: CliCommand,
    pub query: Option<String>,
    pub limit: Option<usize>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub output_path: Option<String>,
}

/// Test convenience wrapper with no capture-policy gate. Every production
/// entry point must call [`run_cli_command_with_context`] with the live
/// [`CaptureState`] so CLI paste obeys the privacy rules.
pub fn run_cli_command(
    args: &CliArgs,
    database: &Database,
    page_size_limit: u32,
    search_page_size_limit: u32,
) -> Result<String, String> {
    run_cli_command_with_context(
        args,
        database,
        page_size_limit,
        search_page_size_limit,
        &CopyContext::default(),
        None,
    )
}

/// `capture` carries the privacy gate (pause state, sensitive-content
/// patterns, and the text capture ceiling) that the paste path must obey.
/// `None` is only for in-memory test harnesses.
pub fn run_cli_command_with_context(
    args: &CliArgs,
    database: &Database,
    page_size_limit: u32,
    search_page_size_limit: u32,
    context: &CopyContext,
    capture: Option<&CaptureState>,
) -> Result<String, String> {
    run_cli_command_with_clipboard(
        args,
        database,
        page_size_limit,
        search_page_size_limit,
        read_system_clipboard_text,
        |item| context.write(database, item),
        capture,
    )
}

fn run_cli_command_with_clipboard<Read, Write>(
    args: &CliArgs,
    database: &Database,
    page_size_limit: u32,
    search_page_size_limit: u32,
    mut read_clipboard: Read,
    mut write_clipboard: Write,
    capture: Option<&CaptureState>,
) -> Result<String, String>
where
    Read: FnMut() -> Result<String, String>,
    Write: FnMut(&ClipboardItem) -> Result<(), CopyError>,
{
    match args.command {
        CliCommand::List => {
            let items = database
                .list_recent(
                    args.limit.unwrap_or(20).clamp(1, page_size_limit as usize) as u32,
                    0,
                    &crate::storage::HistoryFilter::default(),
                )
                .map_err(|e| e.to_string())?;
            format_items(&items)
        }
        CliCommand::Search => {
            let query = args
                .query
                .as_deref()
                .ok_or_else(|| "search requires a query".to_owned())?;
            let wanted = args
                .limit
                .unwrap_or(50)
                .clamp(1, search_page_size_limit as usize);
            let items =
                search_items_by_scanning(database, query, wanted, page_size_limit as usize)?;
            format_items(&items)
        }
        CliCommand::Copy => {
            let id = args
                .query
                .as_deref()
                .ok_or_else(|| "copy requires an item id".to_owned())?;
            let (item, _) =
                copy_item_with(database, id, &mut write_clipboard).map_err(|e| e.to_string())?;
            Ok(format!("copied item: {}", item.id))
        }

        CliCommand::Paste => {
            let text = read_clipboard()?;
            if text.is_empty() {
                return Err("system clipboard does not contain text".to_owned());
            }
            // The paste path writes to the database directly instead of going
            // through the clipboard worker, so it must enforce the same
            // privacy rules itself.
            if let Some(rejection) = capture.and_then(|capture| capture.reject_manual_text(&text)) {
                return Err(rejection.message().to_owned());
            }
            let markers = crate::content::detect_markers(&text);
            let kind = if markers.is_link {
                ClipboardKind::Link
            } else {
                ClipboardKind::Text
            };
            let item = build_text_clipboard_item(text, kind, "cli", "CLI");
            let saved_id = database
                .save_item(&item)
                .map_err(|error| error.to_string())?;
            Ok(format!("saved clipboard item: {saved_id}"))
        }
        CliCommand::Delete => {
            let query = args
                .query
                .as_deref()
                .ok_or_else(|| "delete requires an item id".to_owned())?;
            if !change_membership(database, query, MembershipAction::Delete)? {
                return Err(format!("item not found: {query}"));
            }
            Ok(format!("deleted item: {query}"))
        }
        CliCommand::Export => {
            let format = parse_export_format(
                args.format
                    .as_deref()
                    .or(args.query.as_deref())
                    .unwrap_or("json"),
            )?;
            let options = ExportOptions {
                format,
                include_favorites: true,
                date_from_ms: None,
                date_to_ms: None,
                content_types: Vec::new(),
            };
            if let Some(path) = args.output_path.as_deref() {
                export_database_to_file(database, &options, std::path::Path::new(path))?;
                Ok(format!("exported clipboard items to: {path}"))
            } else {
                export_database(database, &options)
            }
        }
        CliCommand::Stats => {
            let count = database.item_count().map_err(|e| e.to_string())?;
            Ok(format!("total clipboard items: {count}"))
        }
    }
}

fn format_items(items: &[ClipboardItem]) -> Result<String, String> {
    let out = items
        .iter()
        .map(|item| {
            format!(
                "[{}] {} - {}",
                item.id,
                item.title,
                item.text_content
                    .as_deref()
                    .unwrap_or("")
                    .chars()
                    .take(80)
                    .collect::<String>()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok(out)
}

fn parse_export_format(format: &str) -> Result<ExportFormat, String> {
    match format.trim().to_ascii_lowercase().as_str() {
        "json" => Ok(ExportFormat::Json),
        "csv" => Ok(ExportFormat::Csv),
        "text" | "txt" | "plain" | "plaintext" | "plain-text" => Ok(ExportFormat::PlainText),
        other => Err(format!("unknown export format: {other}")),
    }
}

pub(crate) fn build_text_clipboard_item(
    text: String,
    kind: ClipboardKind,
    id_prefix: &str,
    source_app: &str,
) -> ClipboardItem {
    let kind_name = match kind {
        ClipboardKind::Link => "link",
        ClipboardKind::Text => "text",
        _ => "text",
    };
    let content_hash = crate::content::hash::compute_content_hash(kind_name, &text, None);
    let now_ms = current_time_ms();
    let size_bytes = text.len() as u64;
    let title = text.chars().take(200).collect();
    ClipboardItem {
        id: format!("{id_prefix}-{content_hash}-{now_ms}"),
        kind,
        title,
        text_content: Some(text),
        html_content: None,
        rtf_content: None,
        resource_path: None,
        preview_path: None,
        content_hash,
        source_app: Some(source_app.to_owned()),
        size_bytes,
        created_at_ms: now_ms,
        last_used_at_ms: Some(now_ms),
        is_favorite: false,
        icon_path: None,
        metadata_json: None,
    }
}

pub(crate) fn search_items_by_scanning(
    database: &Database,
    query: &str,
    limit: usize,
    scan_page_size: usize,
) -> Result<Vec<ClipboardItem>, String> {
    // A zero page size would make `list_recent` return an empty page while the
    // offset never advances, looping forever; clamp it at the boundary.
    let scan_page_size = scan_page_size.max(1);
    let normalized = query.to_lowercase();
    let mut offset = 0u32;
    let mut matches = Vec::new();
    loop {
        let page = database
            .list_recent(
                scan_page_size as u32,
                offset,
                &crate::storage::HistoryFilter::default(),
            )
            .map_err(|e| e.to_string())?;
        let page_len = page.len();
        matches.extend(page.into_iter().filter(|item| {
            item.title.to_lowercase().contains(&normalized)
                || item
                    .text_content
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&normalized)
                || item
                    .source_app
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&normalized)
        }));
        if matches.len() >= limit || page_len < scan_page_size {
            break;
        }
        offset = offset.saturating_add(scan_page_size as u32);
    }
    matches.truncate(limit);
    Ok(matches)
}

pub(crate) fn current_time_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

#[cfg(target_os = "windows")]
fn read_system_clipboard_text() -> Result<String, String> {
    crate::platform::windows::read_clipboard_text()
        .ok_or_else(|| "system clipboard does not contain readable text".to_owned())
}

#[cfg(target_os = "macos")]
fn read_system_clipboard_text() -> Result<String, String> {
    read_clipboard_command("pbpaste", &[])
}

#[cfg(target_os = "linux")]
fn read_system_clipboard_text() -> Result<String, String> {
    let commands: [(&str, &[&str]); 3] = [
        ("wl-paste", &["--no-newline"]),
        ("xclip", &["-selection", "clipboard", "-out"]),
        ("xsel", &["--clipboard", "--output"]),
    ];
    let mut errors = Vec::new();
    for (program, args) in commands {
        match read_clipboard_command(program, args) {
            Ok(text) => return Ok(text),
            Err(error) => errors.push(error),
        }
    }
    Err(format!(
        "no supported clipboard reader succeeded: {}",
        errors.join("; ")
    ))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn read_clipboard_command(program: &str, args: &[&str]) -> Result<String, String> {
    let mut command = std::process::Command::new(program);
    command.args(args);
    read_clipboard_output(&mut command, program)
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn read_clipboard_output(
    command: &mut std::process::Command,
    program: &str,
) -> Result<String, String> {
    // Match the native text-read ceiling and bound selection-owner/helper stalls.
    read_clipboard_output_with_limit(command, program, 64 * 1024 * 1024)
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn read_clipboard_output_with_limit(
    command: &mut std::process::Command,
    program: &str,
    max_bytes: usize,
) -> Result<String, String> {
    use crate::platform::bounded_command::BoundedCommandExt;
    let output = command
        .bounded_output(max_bytes)
        .map_err(|error| format!("{program}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|error| format!("{program} returned invalid UTF-8: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ClipboardItem, ClipboardKind};

    fn item(id: &str, created_at_ms: i64) -> ClipboardItem {
        ClipboardItem {
            id: id.to_owned(),
            kind: ClipboardKind::Text,
            title: format!("title-{id}"),
            text_content: Some(format!("content-{id}")),
            html_content: None,
            rtf_content: None,
            resource_path: None,
            preview_path: None,
            content_hash: format!("hash-{id}"),
            source_app: None,
            size_bytes: id.len() as u64,
            created_at_ms,
            last_used_at_ms: None,
            is_favorite: false,
            icon_path: None,
            metadata_json: None,
        }
    }

    fn args(command: CliCommand) -> CliArgs {
        CliArgs {
            command,
            query: None,
            limit: None,
            format: None,
            output_path: None,
        }
    }

    fn reader_fixture(mode: &str) -> std::process::Command {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "platform::bounded_command::tests::child_fixture",
                "--ignored",
                "--nocapture",
            ])
            .env("CLIPBOARD_HELPER_FIXTURE", mode);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        command
    }

    #[test]
    fn cli_reader_rejects_stalled_helper_within_a_bounded_time() {
        let started = std::time::Instant::now();
        let result = read_clipboard_output(&mut reader_fixture("stall"), "reader fixture");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "CLI clipboard read waited for the stalled helper to finish"
        );
        let error = result.expect_err("an expired helper must not return captured text");
        assert!(error.contains("reader fixture") && error.contains("timed out"));
    }

    #[test]
    fn cli_reader_preserves_completed_output_and_rejects_failure() {
        let result =
            read_clipboard_output(&mut reader_fixture("normal"), "reader fixture").unwrap();
        assert!(result.contains("fixture payload\n"));
        let error =
            read_clipboard_output(&mut reader_fixture("exit7"), "reader fixture").unwrap_err();
        assert!(error.contains("reader fixture") && error.contains('7'));
    }

    #[test]
    fn cli_reader_rejects_output_above_the_native_text_ceiling() {
        // Exercise the exceeds-limit branch with a small payload: streaming the
        // full 64 MiB ceiling must finish inside the shared 600 ms helper
        // deadline, which is a throughput assumption slower runners violate.
        let mut command = reader_fixture("large");
        command.env("CLIPBOARD_HELPER_OUTPUT_BYTES", (4096 + 1).to_string());
        let error = match read_clipboard_output_with_limit(&mut command, "reader fixture", 4096) {
            Err(error) => error,
            Ok(text) => panic!("oversized helper returned {} bytes of text", text.len()),
        };
        assert!(error.contains("reader fixture") && error.contains("exceeds limit"));
    }

    #[test]
    fn cli_paste_does_not_save_an_expired_reader_result() {
        let database = Database::open_in_memory().unwrap();
        let capture = gated_capture_state(500_000);
        let result = run_cli_command_with_clipboard(
            &args(CliCommand::Paste),
            &database,
            500,
            500,
            || read_clipboard_output(&mut reader_fixture("stall"), "reader fixture"),
            |_| panic!("paste must not write the system clipboard"),
            Some(&capture),
        );
        assert!(result.unwrap_err().contains("timed out"));
        assert_eq!(database.item_count().unwrap(), 0);
    }

    #[test]
    fn zero_scan_page_size_does_not_hang() {
        let database = Database::open_in_memory().unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = search_items_by_scanning(&database, "content", 10, 0);
            let _ = sender.send(result.is_ok());
        });
        match receiver.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(returned) => assert!(returned),
            Err(_) => panic!("search_items_by_scanning with scan_page_size 0 did not return"),
        }
    }

    #[test]
    fn parse_cli_args_from_serde() {
        let json = r#"{"command":"list","limit":10}"#;
        let args: CliArgs = serde_json::from_str(json).unwrap();
        assert_eq!(args.command, CliCommand::List);
        assert_eq!(args.limit, Some(10));
        assert!(args.query.is_none());
        assert!(args.format.is_none());
        assert!(args.output_path.is_none());
    }

    #[test]
    fn cli_stats_returns_item_count() {
        let database = Database::open_in_memory().unwrap();
        let item = ClipboardItem {
            id: "test".to_owned(),
            kind: ClipboardKind::Text,
            title: "test".to_owned(),
            text_content: Some("content".to_owned()),
            html_content: None,
            rtf_content: None,
            resource_path: None,
            preview_path: None,
            content_hash: "hash".to_owned(),
            source_app: None,
            size_bytes: 7,
            created_at_ms: 1000,
            last_used_at_ms: None,
            is_favorite: false,
            icon_path: None,
            metadata_json: None,
        };
        ClipboardRepository::save_item(&database, &item).unwrap();

        let args = args(CliCommand::Stats);
        let result = run_cli_command(&args, &database, 500, 500).unwrap();
        assert_eq!(result, "total clipboard items: 1");
    }

    #[test]
    fn cli_delete_removes_item() {
        let database = Database::open_in_memory().unwrap();
        let item = ClipboardItem {
            id: "to-delete".to_owned(),
            kind: ClipboardKind::Text,
            title: "delete me".to_owned(),
            text_content: Some("bye".to_owned()),
            html_content: None,
            rtf_content: None,
            resource_path: None,
            preview_path: None,
            content_hash: "hash".to_owned(),
            source_app: None,
            size_bytes: 3,
            created_at_ms: 1000,
            last_used_at_ms: None,
            is_favorite: false,
            icon_path: None,
            metadata_json: None,
        };
        ClipboardRepository::save_item(&database, &item).unwrap();

        let mut args = args(CliCommand::Delete);
        args.query = Some("to-delete".to_owned());
        let result = run_cli_command(&args, &database, 500, 500).unwrap();
        assert!(result.contains("deleted item"));
        assert_eq!(database.item_count().unwrap(), 0);
        assert_eq!(database.list_deleted(10, 0).unwrap().len(), 1);
    }

    #[test]
    fn cli_copy_requires_an_item_id() {
        let database = Database::open_in_memory().unwrap();
        let args = args(CliCommand::Copy);
        let result = run_cli_command_with_clipboard(
            &args,
            &database,
            500,
            500,
            || Ok(String::new()),
            |_| Ok(()),
            None,
        );
        assert_eq!(result.unwrap_err(), "copy requires an item id");
    }

    #[test]
    fn cli_copy_writes_the_selected_item() {
        let database = Database::open_in_memory().unwrap();
        database.save_item(&item("copy-me", 1)).unwrap();
        let mut args = args(CliCommand::Copy);
        args.query = Some("copy-me".to_owned());
        let mut copied = String::new();

        let result = run_cli_command_with_clipboard(
            &args,
            &database,
            500,
            500,
            || Ok(String::new()),
            |item| {
                copied = item.text_content.clone().unwrap();
                Ok(())
            },
            None,
        )
        .unwrap();

        assert_eq!(result, "copied item: copy-me");
        assert_eq!(copied, "content-copy-me");
    }

    #[test]
    fn cli_paste_persists_system_clipboard_text() {
        let database = Database::open_in_memory().unwrap();
        let args = args(CliCommand::Paste);

        let result = run_cli_command_with_clipboard(
            &args,
            &database,
            500,
            500,
            || Ok("https://example.com".to_owned()),
            |_| Ok(()),
            None,
        )
        .unwrap();

        assert!(result.starts_with("saved clipboard item: "));
        let saved = database
            .list_recent(10, 0, &crate::storage::HistoryFilter::default())
            .unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].kind, ClipboardKind::Link);
        assert_eq!(
            saved[0].text_content.as_deref(),
            Some("https://example.com")
        );
        assert_eq!(saved[0].source_app.as_deref(), Some("CLI"));
    }

    fn gated_capture_state(text_limit: u64) -> CaptureState {
        crate::state::CaptureState::new(
            &crate::privacy::PrivacyManager::new(),
            Vec::new(),
            1024 * 1024,
            text_limit,
        )
    }

    #[test]
    fn cli_paste_refuses_text_matching_a_sensitive_pattern() {
        let database = Database::open_in_memory().unwrap();
        let mut privacy = crate::privacy::PrivacyManager::new();
        privacy.sensitive_patterns =
            vec![crate::privacy::SensitivePattern::compile("secret").unwrap()];
        let capture = CaptureState::new(&privacy, Vec::new(), 1024 * 1024, 500_000);
        let args = args(CliCommand::Paste);

        let result = run_cli_command_with_clipboard(
            &args,
            &database,
            500,
            500,
            || Ok("the secret is out".to_owned()),
            |_| Ok(()),
            Some(&capture),
        );

        assert_eq!(
            result.unwrap_err(),
            "clipboard text matches a sensitive-content pattern"
        );
        assert_eq!(database.item_count().unwrap(), 0);
    }

    #[test]
    fn cli_paste_blocks_default_structured_credentials_before_storage() {
        let database = Database::open_in_memory().unwrap();
        let capture = gated_capture_state(500_000);
        let args = args(CliCommand::Paste);
        for text in [
            "PASSWORD=synthetic",
            r#"{"token":"synthetic"}"#,
            "-----BEGIN PRIVATE KEY-----",
        ] {
            let result = run_cli_command_with_clipboard(
                &args,
                &database,
                500,
                500,
                || Ok(text.to_owned()),
                |_| panic!("rejected input must not write clipboard"),
                Some(&capture),
            );
            assert!(result.is_err());
            assert_eq!(database.item_count().unwrap(), 0);
            assert_eq!(database.count_sync_outbox().unwrap(), 0);
        }
    }

    #[test]
    fn cli_paste_refuses_text_above_the_capture_ceiling() {
        let database = Database::open_in_memory().unwrap();
        let capture = gated_capture_state(8);
        let args = args(CliCommand::Paste);

        let result = run_cli_command_with_clipboard(
            &args,
            &database,
            500,
            500,
            || Ok("more than eight bytes".to_owned()),
            |_| Ok(()),
            Some(&capture),
        );

        assert_eq!(
            result.unwrap_err(),
            "text exceeds the configured maximum capture size"
        );
        assert_eq!(database.item_count().unwrap(), 0);
    }

    #[test]
    fn cli_paste_refuses_everything_while_capture_is_paused() {
        let database = Database::open_in_memory().unwrap();
        let capture = gated_capture_state(500_000);
        capture.set_paused(true);
        let args = args(CliCommand::Paste);

        let result = run_cli_command_with_clipboard(
            &args,
            &database,
            500,
            500,
            || Ok("plain text".to_owned()),
            |_| Ok(()),
            Some(&capture),
        );

        assert_eq!(result.unwrap_err(), "clipboard capture is paused");
        assert_eq!(database.item_count().unwrap(), 0);
    }

    #[test]
    fn cli_search_scans_beyond_the_first_database_page() {
        let database = Database::open_in_memory().unwrap();
        for index in 0..501 {
            let mut record = item(&format!("item-{index}"), index);
            if index == 0 {
                record.source_app = Some("Needle App".to_owned());
            }
            database.save_item(&record).unwrap();
        }
        let mut args = args(CliCommand::Search);
        args.query = Some("needle app".to_owned());

        let result = run_cli_command(&args, &database, 500, 500).unwrap();

        assert!(result.contains("[item-0]"));
    }

    #[test]
    fn cli_export_includes_records_beyond_the_first_database_page() {
        let database = Database::open_in_memory().unwrap();
        for index in 0..501 {
            database
                .save_item(&item(&format!("export-{index}"), index))
                .unwrap();
        }
        let args = args(CliCommand::Export);

        let result = run_cli_command(&args, &database, 500, 500).unwrap();
        let exported: Vec<ClipboardItem> = serde_json::from_str(&result).unwrap();

        assert_eq!(exported.len(), 501);
        assert!(exported.iter().any(|item| item.id == "export-0"));
    }
}
