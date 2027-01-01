use std::sync::Mutex;

use crate::state::CaptureState;
use tauri::Manager;

/// Lock a managed `Mutex<T>` while keeping the stop path alive: a poisoned
/// lock means the last holder panicked, not that the worker stopped, so the
/// guard is recovered with `into_inner()` and the stop still runs. Skipping
/// the stop would leave background writers (SQLite/S3) running through
/// process teardown.
fn lock_or_recover<'a, T>(lock: &'a Mutex<T>, label: &str) -> std::sync::MutexGuard<'a, T> {
    match lock.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            crate::log_error!("[shutdown] {label} lock is poisoned; recovering the guard");
            poisoned.into_inner()
        }
    }
}

pub fn stop_runtime_services(app: &tauri::AppHandle) {
    // Signal all runs before any join can wait for the database mutex.
    if let Some(cancellation) = app.try_state::<crate::commands::sync::SyncCancellation>() {
        cancellation.0.cancel();
    }
    if let Some(operations) = app.try_state::<crate::background_operations::BackgroundOperations>()
        && !operations.shutdown(std::time::Duration::from_secs(30))
    {
        crate::log_warn!("[shutdown] background operations exceeded the cancellation deadline");
    }
    if let Some(worker) = app.try_state::<Mutex<crate::item_operations::ExternalChangeWorker>>() {
        lock_or_recover(&worker, "external item changes").stop();
    }
    if let Some(worker) = app.try_state::<Mutex<crate::commands::sync::AutoSyncWorker>>() {
        lock_or_recover(&worker, "auto-sync worker").stop();
    }
    if let Some(worker) =
        app.try_state::<Mutex<Option<crate::commands::export::AutoBackupWorker>>>()
        && let Some(worker) = lock_or_recover(&worker, "auto-backup worker").as_mut()
    {
        worker.stop();
    }

    if let Some(cleanup) = app.try_state::<Mutex<crate::CleanupWorker>>() {
        lock_or_recover(&cleanup, "history cleanup").stop();
    }

    if let Some(worker) =
        app.try_state::<Mutex<crate::commands::config::ClipboardAutoClearWorker>>()
    {
        lock_or_recover(&worker, "clipboard auto-clear worker").stop();
    }

    if let Some(monitor) = app.try_state::<Mutex<crate::platform::ClipboardMonitor>>()
        && let Err(error) = lock_or_recover(&monitor, "clipboard monitor").stop()
    {
        crate::log_error!("[shutdown] failed to stop clipboard monitor: {error}");
    }

    if let Some(capture) = app.try_state::<CaptureState>() {
        capture.stop_worker();
    }

    if let Some(worker) = app.try_state::<crate::OcrWorkerManager>() {
        worker.stop();
    }

    if let Some(thumbnails) = app.try_state::<Mutex<crate::content::ThumbnailWorker>>() {
        lock_or_recover(&thumbnails, "thumbnail worker").stop();
    }

    if let Some(hotkey) = app.try_state::<Mutex<crate::platform::windows::hotkey::HotkeyManager>>()
    {
        lock_or_recover(&hotkey, "hotkey manager").stop();
    }

    if let Some(api) = app.try_state::<Mutex<crate::cli::LocalApiServer>>()
        && let Err(error) = lock_or_recover(&api, "local API").stop()
    {
        crate::log_error!("[shutdown] failed to stop local API: {error}");
    }

    if let Some(worker) = app.try_state::<Mutex<Option<crate::search::SearchSyncWorker>>>()
        && let Some(worker) = lock_or_recover(&worker, "search-sync worker").as_mut()
    {
        worker.stop();
    }
}
