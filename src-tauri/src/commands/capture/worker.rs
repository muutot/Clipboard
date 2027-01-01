//! The shared clipboard ingestion loop and its failure backoff.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

use crate::commands::signal::{stop_signal_requested, wait_for_stop};

use super::capture_text::{prepare_capture_text, text_capture_metadata};
use super::files::{
    captured_file_metadata, image_file_preview_source, store_captured_file_references,
};
use super::helpers::{
    apply_capture_auto_tags, foreground_app_name, normalize_platform_image_to_png,
    should_skip_self_triggered_hash, should_skip_self_triggered_text,
};
use super::notice::{CaptureNoticeEmitter, CaptureNoticeReason};
use super::web_source;
use crate::content;
use crate::content::self_trigger::SelfTriggerGuard;
use crate::content::{FileStore, RESOURCE_METADATA_SCHEMA_VERSION, ThumbnailQueue};
use crate::domain::{ClipboardItem, ClipboardKind};
use crate::platform;
use crate::platform::windows::ClipboardChange;
use crate::state::CaptureState;
use crate::storage::{ClipboardRepository, Database, OcrRepository};

/// Shared clipboard ingestion loop used by both the startup path in `lib.rs`
/// and the `start_clipboard_monitoring` Tauri command. Handles all clipboard
/// content kinds (text/html, image, files) so a monitor (re)started at runtime
/// behaves identically to the one launched at startup — previously the command
/// path only ingested text/html and silently dropped image/file copies.
///
/// The function owns the worker thread's lifecycle resources (database, stop
/// flag, stop receiver, app handle) and returns once the loop has terminated.
/// Callers are responsible for spawning the thread and installing the
/// resulting `CaptureWorker`.
/// Counts one failed `save_item` and applies the shared backoff: after 10
/// consecutive failures the capture loop pauses briefly so a persistently
/// broken database cannot spin the worker. Returns true when a stop signal
/// arrived during the pause and the loop should exit. Media captures use the
/// same breaker as text captures — image/file writes fail just as hard when
/// the database is down.
fn note_capture_save_failure(
    consecutive_errors: &mut u32,
    stop_receiver: &mpsc::Receiver<()>,
    stop_flag: &AtomicBool,
) -> bool {
    *consecutive_errors += 1;
    if *consecutive_errors >= 10 {
        crate::log_warn!("[clipboard-worker] too many errors, pausing");
        if wait_for_stop(stop_receiver, stop_flag, Duration::from_secs(5)) {
            return true;
        }
        *consecutive_errors = 0;
    }
    false
}

/// Shared tail of every successful capture save: auto-tags, the item-added
/// emit, and the tray refresh. Branch-specific work (OCR enqueue, thumbnail
/// generation) happens in the caller before this runs.
///
/// The saved_item argument is the exact row returned by the save's INSERT or
/// upsert, not the transient capture item. A re-capture de-duplicates onto an
/// existing row with a frozen created_at_ms, so emitting the in-memory item
/// would lie about the capture time. Reading that row inside the save preserves
/// the stored identity; the post-tag read below refreshes best-effort enrichment.
fn finish_saved_capture(
    database: &Database,
    capture_state: &CaptureState,
    app_handle: &AppHandle,
    saved_item: &ClipboardItem,
) {
    apply_capture_auto_tags(database, capture_state, &saved_item.id, saved_item);
    // Auto-tags are applied after the save transaction, so `saved_item` is a
    // stale snapshot of any row that matched a rule. Emit the canonical row;
    // falling back keeps the event best-effort like the rest of this tail when
    // a read fails after the save already committed.
    let emit_item = database
        .get_item(&saved_item.id)
        .ok()
        .flatten()
        .unwrap_or_else(|| saved_item.clone());
    if let Err(error) = app_handle.emit("clipboard-item-added", &emit_item) {
        crate::log_error!("[clipboard-worker] failed to emit item-added: {error}");
    }
    crate::platform::refresh_tray_recent_menu(app_handle);
}

/// Logs a failed capture save with its branch context, then runs the shared
/// circuit-breaker; returns whether the capture loop must stop.
fn handle_capture_save_failure(
    consecutive_errors: &mut u32,
    stop_receiver: &mpsc::Receiver<()>,
    stop_flag: &AtomicBool,
    context: &str,
    error: impl std::fmt::Display,
) -> bool {
    crate::log_error!("[clipboard-worker] failed to save {context}: {error}");
    note_capture_save_failure(consecutive_errors, stop_receiver, stop_flag)
}

/// Consumes the one-shot "skip next copy" flag for a real external capture.
/// Self-triggered writes and empty/unsupported payloads return before reaching
/// this helper, so they cannot spend the armed skip. Returns true when the
/// capture must be dropped.
fn skip_next_capture_once(
    capture_state: &CaptureState,
    capture_notices: &mut CaptureNoticeEmitter,
    app_handle: &AppHandle,
) -> bool {
    if !capture_state.take_skip_next_capture() {
        return false;
    }
    // Each armed skip is an explicit user action, so show a fresh notice even
    // if the previous capture was also skipped once.
    capture_notices.reset();
    capture_notices.emit(app_handle, CaptureNoticeReason::SkippedOnce);
    crate::commands::config::emit_privacy_pause_changed(app_handle, capture_state.pause_snapshot());
    crate::platform::refresh_tray_recent_menu(app_handle);
    true
}

/// The function owns the worker thread's lifecycle resources (database, stop
/// flag, stop receiver, app handle) and returns once the loop has terminated.
/// Callers are responsible for spawning the thread and installing the
/// resulting `CaptureWorker`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_capture_loop(
    receiver: mpsc::Receiver<ClipboardChange>,
    database: Database,
    capture_state: CaptureState,
    self_trigger_guard: Arc<Mutex<SelfTriggerGuard>>,
    stop_flag: Arc<AtomicBool>,
    stop_receiver: mpsc::Receiver<()>,
    storage_path: PathBuf,
    image_storage_path: PathBuf,
    file_storage_path: PathBuf,
    thumbnail_queue: ThumbnailQueue,
    app_handle: AppHandle,
) {
    let mut consecutive_errors = 0u32;
    let mut capture_notices = CaptureNoticeEmitter::default();

    loop {
        if stop_flag.load(Ordering::SeqCst) || stop_signal_requested(&stop_receiver) {
            break;
        }
        match receiver.recv_timeout(Duration::from_millis(500)) {
            Ok(_change) => {
                let _ingestion_guard = capture_state
                    .ingestion_guard
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if stop_flag.load(Ordering::SeqCst) || stop_signal_requested(&stop_receiver) {
                    break;
                }

                #[cfg(any(target_os = "linux", target_os = "macos"))]
                let _helper_budget =
                    platform::bounded_command::CaptureBudget::enter(stop_flag.clone());
                let app_info = platform::platform().get_foreground_app();
                let source_app = foreground_app_name(&app_info);
                if let Some(reason) = capture_state.skip_reason(source_app.as_deref(), None) {
                    capture_notices.emit(&app_handle, reason);
                    continue;
                }

                let _resource_publication = match database.begin_resource_write() {
                    Ok(guard) => guard,
                    Err(error) => {
                        if handle_capture_save_failure(
                            &mut consecutive_errors,
                            &stop_receiver,
                            &stop_flag,
                            "resource publication",
                            error,
                        ) {
                            break;
                        }
                        capture_notices.emit(&app_handle, CaptureNoticeReason::StorageUnavailable);
                        continue;
                    }
                };

                // Extract and cache app icon
                let icon_dir = storage_path.join("icons");
                let icon_path = if let Some(source_name) = source_app.as_deref() {
                    platform::platform().extract_app_icon(
                        &icon_dir,
                        source_name,
                        &app_info.exe_path,
                    )
                } else {
                    None
                };

                let platform = platform::platform();
                let max_text_capture_bytes = capture_state.max_text_capture_bytes() as usize;
                let Some(snapshot) = platform::clipboard_snapshot::read_consistent_snapshot(
                    platform,
                    max_text_capture_bytes,
                ) else {
                    if stop_flag.load(Ordering::SeqCst) || stop_signal_requested(&stop_receiver) {
                        break;
                    }
                    capture_notices.emit(&app_handle, CaptureNoticeReason::ClipboardUnstable);
                    continue;
                };
                if snapshot.read_failed {
                    capture_notices.emit(&app_handle, CaptureNoticeReason::ClipboardUnstable);
                    continue;
                }
                let platform::clipboard_snapshot::ClipboardSnapshot {
                    text,
                    text_truncated_bytes,
                    html,
                    rtf,
                    image: image_data,
                    files: file_paths,
                    source_url,
                    ..
                } = snapshot;

                // Prepare text before the privacy checks so a rich-only
                // capture's derived plain fallback is also scanned for
                // sensitive content. Image/file branches keep using their
                // payload and never require this preparation to succeed.
                let had_rich_only_content = text.is_none() && (html.is_some() || rtf.is_some());
                let prepared = prepare_capture_text(text, text_truncated_bytes, html, rtf);
                let privacy_text = prepared.as_ref().map(|item| item.text.as_str());

                if let Some(reason) = capture_state.skip_reason(source_app.as_deref(), privacy_text)
                {
                    capture_notices.emit(&app_handle, reason);
                    continue;
                }

                // The foreground window may have changed while the clipboard
                // formats were being read (or before this event was handled).
                // The clipboard carries no source attribution, so a single
                // sample cannot prove where the content came from. Re-sample
                // and skip when either endpoint is sensitive/paused: this
                // conservatively closes the copy-in-sensitive-app then
                // alt-tab-before-handling bypass without dropping captures
                // that moved between two ordinary windows.
                let app_info_after = platform::platform().get_foreground_app();
                let source_app_after = foreground_app_name(&app_info_after);
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if platform::bounded_command::capture_aborted() {
                    continue;
                }
                if source_app_after != source_app
                    && let Some(reason) =
                        capture_state.skip_reason(source_app_after.as_deref(), privacy_text)
                {
                    capture_notices.emit(&app_handle, reason);
                    continue;
                }

                if let Some((img, img_width, img_height)) = image_data {
                    if stop_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    // Linux/macOS adapters return raw RGBA pixels; re-encode
                    // them here so the persisted `{hash}.png` is decodable.
                    let img = normalize_platform_image_to_png(img, img_width, img_height);
                    if img.is_empty() {
                        // Never persist a dangling resource (see the write
                        // path below): normalization produced nothing usable.
                        capture_notices.emit(&app_handle, CaptureNoticeReason::UnsupportedContent);
                        continue;
                    }
                    // One pass computes the raw + normalized hashes and checks
                    // them against recent self-writes; the raw hash doubles as
                    // the stored identity, avoiding a second SHA-256 of the
                    // same (potentially tens-of-MB) buffer below.
                    let (self_triggered, img_hashes) = {
                        let mut guard = self_trigger_guard
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        let hashes = guard.media_write_hashes("image", &img);
                        let triggered = hashes
                            .iter()
                            .any(|content_hash| guard.is_self_triggered(content_hash));
                        (triggered, hashes)
                    };
                    if self_triggered {
                        continue;
                    }
                    if skip_next_capture_once(&capture_state, &mut capture_notices, &app_handle) {
                        continue;
                    }
                    let img_hash = img_hashes[0].clone();
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as i64;

                    let image_dir = image_storage_path.clone();
                    if let Err(e) = std::fs::create_dir_all(&image_dir) {
                        // Without the directory the write below reports a
                        // misleading error, so name the root cause here.
                        crate::log_error!(
                            "[clipboard-worker] failed to create image directory {}: {}",
                            image_dir.display(),
                            e
                        );
                        // A record pointing at an unwritten file renders
                        // broken forever and fails every OCR/thumbnail job,
                        // so drop this capture instead of saving it.
                        capture_notices.emit(&app_handle, CaptureNoticeReason::StorageUnavailable);
                        continue;
                    }
                    let img_path = image_dir.join(format!("{}.png", img_hash));
                    // Content-addressed bytes go through the atomic writer:
                    // a bare `fs::write` interrupted by a crash leaves a
                    // truncated `{hash}.png` that later captures would never
                    // repair, poisoning every OCR/thumbnail/copy job for it.
                    if let Err(e) = FileStore::save_bytes_atomically(&img_path, &img) {
                        crate::log_error!(
                            "[clipboard-worker] failed to write image {}: {}",
                            img_path.display(),
                            e
                        );
                        // Same as above: never persist a dangling resource.
                        capture_notices.emit(&app_handle, CaptureNoticeReason::SaveFailed);
                        continue;
                    }
                    crate::log_event!("[clipboard-worker] saved image: {}", img_path.display());

                    let image_path = img_path.to_string_lossy().to_string();
                    let metadata = serde_json::json!({
                        "schemaVersion": RESOURCE_METADATA_SCHEMA_VERSION,
                        "width": img_width,
                        "height": img_height,
                        "mimeType": "image/png",
                        "extension": "png",
                        "sizeBytes": img.len(),
                        "resourcePath": image_path,
                        "previewPath": image_path,
                        "storagePath": image_path,
                        "contentHash": img_hash,
                    });

                    let item = ClipboardItem {
                        id: format!("img_{}", img_hash),
                        kind: ClipboardKind::Image,
                        title: img_path
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string(),
                        text_content: None,
                        html_content: None,
                        rtf_content: None,
                        resource_path: Some(image_path.clone()),
                        preview_path: Some(image_path),
                        content_hash: img_hash,
                        source_app: source_app.clone(),
                        icon_path: icon_path.clone(),
                        size_bytes: img.len() as u64,
                        created_at_ms: now_ms,
                        last_used_at_ms: Some(now_ms),
                        is_favorite: false,
                        metadata_json: Some(metadata.to_string()),
                    };

                    if stop_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    match database.save_item_returning(&item) {
                        Ok(saved) => {
                            consecutive_errors = 0;
                            capture_notices.reset();
                            let saved_id = saved.id.clone();
                            let ocr_available = app_handle
                                .try_state::<crate::ocr::OcrWorkerManager>()
                                .is_some_and(|worker| worker.engine_available());
                            if ocr_available {
                                if let Err(e) = database.enqueue_ocr(&saved_id) {
                                    // A missed enqueue means the screenshot never
                                    // becomes searchable text; at least log it.
                                    crate::log_error!(
                                        "[clipboard-worker] failed to enqueue OCR for {saved_id}: {e}"
                                    );
                                }
                            } else {
                                // No engine installed: don't create an OCR row that
                                // can only fail. Installing or switching an engine
                                // requeues missing image OCR automatically.
                                crate::log_event!(
                                    "[clipboard-worker] skipped OCR enqueue for {saved_id}: no engine available"
                                );
                            }
                            thumbnail_queue.enqueue(saved_id.clone(), img_path.clone());
                            finish_saved_capture(&database, &capture_state, &app_handle, &saved);
                            continue;
                        }
                        Err(e) => {
                            if handle_capture_save_failure(
                                &mut consecutive_errors,
                                &stop_receiver,
                                &stop_flag,
                                "image",
                                &e,
                            ) {
                                break;
                            }
                            capture_notices.emit(&app_handle, CaptureNoticeReason::SaveFailed);
                        }
                    }
                    continue;
                }

                if !file_paths.is_empty() {
                    if stop_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as i64;

                    if file_paths.len() == 1 {
                        let file_path = &file_paths[0];
                        let file_hash = content::hash::compute_file_capture_hash(
                            std::slice::from_ref(file_path),
                        );
                        if should_skip_self_triggered_hash(
                            &mut self_trigger_guard
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner()),
                            &file_hash,
                        ) {
                            continue;
                        }
                        if skip_next_capture_once(&capture_state, &mut capture_notices, &app_handle)
                        {
                            continue;
                        }
                        let stored_files = store_captured_file_references(
                            std::slice::from_ref(file_path),
                            &file_storage_path,
                            capture_state.max_file_copy_size_bytes(),
                        );
                        let stored_file = &stored_files[0];
                        let preview_source = image_file_preview_source(&stored_files);

                        let item = ClipboardItem {
                            id: format!("file_{}", file_hash),
                            kind: ClipboardKind::File,
                            title: stored_file.original_name.clone(),
                            text_content: None,
                            html_content: None,
                            rtf_content: None,
                            resource_path: Some(stored_file.storage_path.clone()),
                            preview_path: preview_source
                                .as_ref()
                                .map(|_| stored_file.storage_path.clone()),
                            content_hash: file_hash,
                            source_app: source_app.clone(),
                            icon_path: icon_path.clone(),
                            size_bytes: stored_file.size_bytes,
                            created_at_ms: now_ms,
                            last_used_at_ms: Some(now_ms),
                            is_favorite: false,
                            metadata_json: Some(captured_file_metadata(&stored_files)),
                        };

                        if stop_flag.load(Ordering::SeqCst) {
                            break;
                        }
                        match database.save_item_returning(&item) {
                            Ok(saved) => {
                                consecutive_errors = 0;
                                capture_notices.reset();
                                if let Some(preview_source) = preview_source {
                                    thumbnail_queue.enqueue(saved.id.clone(), preview_source);
                                }
                                finish_saved_capture(
                                    &database,
                                    &capture_state,
                                    &app_handle,
                                    &saved,
                                );
                            }
                            Err(e) => {
                                if handle_capture_save_failure(
                                    &mut consecutive_errors,
                                    &stop_receiver,
                                    &stop_flag,
                                    "file",
                                    &e,
                                ) {
                                    break;
                                }
                                capture_notices.emit(&app_handle, CaptureNoticeReason::SaveFailed);
                            }
                        }
                    } else {
                        let group_hash = content::hash::compute_file_capture_hash(&file_paths);
                        if should_skip_self_triggered_hash(
                            &mut self_trigger_guard
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner()),
                            &group_hash,
                        ) {
                            continue;
                        }
                        if skip_next_capture_once(&capture_state, &mut capture_notices, &app_handle)
                        {
                            continue;
                        }

                        let stored_files = store_captured_file_references(
                            &file_paths,
                            &file_storage_path,
                            capture_state.max_file_copy_size_bytes(),
                        );
                        let total_size = stored_files.iter().map(|file| file.size_bytes).sum();
                        let stored_paths = stored_files
                            .iter()
                            .map(|file| file.storage_path.clone())
                            .collect::<Vec<_>>();
                        let paths_json = serde_json::to_string(&stored_paths).unwrap_or_default();
                        let preview_source = image_file_preview_source(&stored_files);

                        let item = ClipboardItem {
                            id: format!("files_{}", group_hash),
                            kind: ClipboardKind::File,
                            title: stored_files[0].original_name.clone(),
                            text_content: Some(paths_json),
                            html_content: None,
                            rtf_content: None,
                            resource_path: Some(stored_files[0].storage_path.clone()),
                            preview_path: preview_source
                                .as_ref()
                                .map(|_| stored_files[0].storage_path.clone()),
                            content_hash: group_hash,
                            source_app: source_app.clone(),
                            icon_path: icon_path.clone(),
                            size_bytes: total_size,
                            created_at_ms: now_ms,
                            last_used_at_ms: Some(now_ms),
                            is_favorite: false,
                            metadata_json: Some(captured_file_metadata(&stored_files)),
                        };

                        if stop_flag.load(Ordering::SeqCst) {
                            break;
                        }
                        match database.save_item_returning(&item) {
                            Ok(saved) => {
                                consecutive_errors = 0;
                                capture_notices.reset();
                                if let Some(preview_source) = preview_source {
                                    thumbnail_queue.enqueue(saved.id.clone(), preview_source);
                                }
                                finish_saved_capture(
                                    &database,
                                    &capture_state,
                                    &app_handle,
                                    &saved,
                                );
                            }
                            Err(e) => {
                                if handle_capture_save_failure(
                                    &mut consecutive_errors,
                                    &stop_receiver,
                                    &stop_flag,
                                    "file batch",
                                    &e,
                                ) {
                                    break;
                                }
                                capture_notices.emit(&app_handle, CaptureNoticeReason::SaveFailed);
                            }
                        }
                    }
                    continue;
                }

                let Some(prepared) = prepared else {
                    // Empty clipboards stay silent; rich-only content whose
                    // plain fallback could not be extracted is unsupported.
                    if had_rich_only_content {
                        capture_notices.emit(&app_handle, CaptureNoticeReason::UnsupportedContent);
                    }
                    continue;
                };
                let text = prepared.text;
                let html = prepared.html;
                let rtf = prepared.rtf;
                let truncated_original_bytes = prepared.truncated_original_bytes;

                // Only the is_link flag is consumed on the capture path. The
                // full marker scan would run every regex over the entire text
                // just to discard its other results; readers, quick actions and
                // the API still call detect_markers in full. detect_markers
                // derives is_link from is_standalone_link(trimmed), so this
                // classification is identical.
                let kind = if content::detector::is_standalone_link(text.trim()) {
                    ClipboardKind::Link
                } else {
                    ClipboardKind::Text
                };

                let content_hash = content::hash::compute_content_hash(
                    if kind == ClipboardKind::Link {
                        "link"
                    } else {
                        "text"
                    },
                    &text,
                    None,
                );

                if should_skip_self_triggered_text(
                    &mut self_trigger_guard
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()),
                    kind,
                    &text,
                ) {
                    continue;
                }
                if skip_next_capture_once(&capture_state, &mut capture_notices, &app_handle) {
                    continue;
                }

                let title = text.chars().take(200).collect::<String>();
                let size_bytes = text.len() as u64;
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64;

                let item = ClipboardItem {
                    id: format!("{}_{}", content_hash, now_ms),
                    kind,
                    title,
                    text_content: Some(text),
                    html_content: html,
                    rtf_content: rtf,
                    resource_path: None,
                    preview_path: None,
                    content_hash,
                    source_app: source_app.clone(),
                    icon_path: icon_path.clone(),
                    size_bytes,
                    created_at_ms: now_ms,
                    last_used_at_ms: Some(now_ms),
                    is_favorite: false,
                    metadata_json: text_capture_metadata(
                        web_source::web_source_metadata(
                            &app_info.exe_path,
                            &app_info.window_title,
                            source_url.as_deref(),
                        ),
                        truncated_original_bytes,
                    ),
                };

                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                match database.save_item_returning(&item) {
                    Ok(saved) => {
                        consecutive_errors = 0;
                        capture_notices.reset();
                        finish_saved_capture(&database, &capture_state, &app_handle, &saved);
                    }
                    Err(e) => {
                        if handle_capture_save_failure(
                            &mut consecutive_errors,
                            &stop_receiver,
                            &stop_flag,
                            "item",
                            &e,
                        ) {
                            break;
                        }
                        capture_notices.emit(&app_handle, CaptureNoticeReason::SaveFailed);
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                crate::log_event!("[clipboard-worker] monitor disconnected, stopping");
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaker_counts_failures_without_pausing_below_the_threshold() {
        let (sender, receiver) = mpsc::channel();
        let flag = AtomicBool::new(false);
        let mut consecutive = 0u32;
        for _ in 0..9 {
            assert!(!note_capture_save_failure(
                &mut consecutive,
                &receiver,
                &flag
            ));
        }
        assert_eq!(consecutive, 9);
        drop(sender);
    }

    #[test]
    fn breaker_exits_when_stop_arrives_during_the_pause() {
        let (_sender, receiver) = mpsc::channel();
        // A pre-set stop flag makes the 5-second pause return immediately.
        let flag = AtomicBool::new(true);
        let mut consecutive = 9u32;
        assert!(note_capture_save_failure(
            &mut consecutive,
            &receiver,
            &flag
        ));
        assert_eq!(consecutive, 10, "the tripping failure is counted");
    }

    #[test]
    fn breaker_resets_after_surviving_the_pause() {
        // The sender must stay alive: a dropped channel reads as a stop
        // signal, which would exit instead of exercising the reset path.
        let (sender, receiver) = mpsc::channel();
        let flag = AtomicBool::new(false);
        let mut consecutive = 9u32;
        assert!(!note_capture_save_failure(
            &mut consecutive,
            &receiver,
            &flag
        ));
        assert_eq!(consecutive, 0, "surviving the pause must reset the breaker");
        drop(sender);
    }

    #[test]
    fn saved_row_for_emit_matches_readback_for_fresh_and_dedup_saves() {
        let database = Database::open_in_memory().unwrap();
        let base = ClipboardItem {
            id: "fresh-id".to_owned(),
            kind: ClipboardKind::Text,
            title: "fresh".to_owned(),
            text_content: Some("fresh body".to_owned()),
            html_content: None,
            rtf_content: None,
            resource_path: None,
            preview_path: None,
            content_hash: "hash-fresh".to_owned(),
            source_app: None,
            icon_path: None,
            size_bytes: 10,
            created_at_ms: 1000,
            last_used_at_ms: Some(1000),
            is_favorite: false,
            metadata_json: None,
        };

        let fresh = database.save_item_returning(&base).unwrap();
        assert_eq!(fresh, database.get_item(&fresh.id).unwrap().unwrap());

        // A re-capture of the same content hash upserts onto the existing row:
        // created_at_ms is frozen while last_used_at_ms advances. The row
        // returned by the save must equal the later readback, which is exactly
        // the payload the capture loop emits.
        let mut recapture = base.clone();
        recapture.created_at_ms = 9000;
        recapture.last_used_at_ms = Some(9000);
        let dedup = database.save_item_returning(&recapture).unwrap();
        assert_eq!(dedup.created_at_ms, 1000);
        assert_eq!(dedup.last_used_at_ms, Some(9000));
        assert_eq!(dedup, database.get_item(&dedup.id).unwrap().unwrap());
    }

    #[test]
    fn canonical_emit_row_includes_tags_added_after_the_save() {
        use crate::config::AutoTagRule;
        use crate::privacy::PrivacyManager;
        use crate::tags::compile_auto_tag_rules;

        let database = Database::open_in_memory().unwrap();
        let capture_state = CaptureState::new(&PrivacyManager::new(), vec![], 0, 100_000);
        capture_state.set_auto_tag_rules(compile_auto_tag_rules(&[AutoTagRule {
            pattern: "TODO".to_owned(),
            tag: "todo".to_owned(),
            ..AutoTagRule::default()
        }]));
        let saved = database
            .save_item_returning(&ClipboardItem {
                id: "tagged-id".to_owned(),
                kind: crate::domain::ClipboardKind::Text,
                title: "TODO note".to_owned(),
                text_content: Some("TODO note".to_owned()),
                html_content: None,
                rtf_content: None,
                resource_path: None,
                preview_path: None,
                content_hash: "hash-todo".to_owned(),
                source_app: None,
                icon_path: None,
                size_bytes: 9,
                created_at_ms: 1000,
                last_used_at_ms: Some(1000),
                is_favorite: false,
                metadata_json: None,
            })
            .unwrap();
        let saved_metadata: Option<serde_json::Value> = saved
            .metadata_json
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok());
        assert!(
            saved_metadata
                .as_ref()
                .and_then(|metadata| metadata.get("tags"))
                .is_none()
        );

        apply_capture_auto_tags(&database, &capture_state, &saved.id, &saved);
        // The capture event reads this canonical row after enrichment; using
        // `saved` itself would emit an item without the new auto-tag.
        let emit_item = database.get_item(&saved.id).unwrap().unwrap();
        let metadata: serde_json::Value =
            serde_json::from_str(emit_item.metadata_json.as_deref().unwrap()).unwrap();
        assert_eq!(metadata["tags"][0], "todo");
    }
}
