use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use tauri::Manager;

use crate::commands::sync::{
    PLAINTEXT_UPLOAD_CONFIRMATION_REQUIRED, SyncCancellation, SyncRunSource, run_sync_cancellable,
};
use crate::config::ConfigStore;
use clipboard_sync::cancellation::CancellationToken;

/// Last-resort bound for an uninterruptible local OS call. Network waits,
/// retries and engine batches cooperate with cancellation before this deadline.
const STOP_JOIN_TIMEOUT: Duration = Duration::from_secs(30);

/// Background worker that periodically runs the same S3-first v1 engine as the
/// manual `sync_now` command. Both paths share `SYNC_RUN_LOCK`, so a second run
/// fails fast instead of interleaving local publication state.
///
/// The worker owns an `AppHandle` only; all managed states are resolved from it
/// on each tick. Config is re-read every second so a settings change to
/// `auto_sync` or `auto_sync_interval_secs` takes effect without a restart.
pub struct AutoSyncWorker {
    stop_flag: CancellationToken,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl AutoSyncWorker {
    pub fn start(app: tauri::AppHandle) -> Result<Self, String> {
        let stop_flag = app.state::<SyncCancellation>().0.child_token();
        let worker_stop_flag = stop_flag.clone();

        let handle = std::thread::Builder::new()
            .name("auto-sync".to_owned())
            .spawn(move || {
                let mut last_sync_ms: i64 = 0;
                let mut last_plaintext_notice_ms: i64 = 0;
                while !worker_stop_flag.is_cancelled() {
                    let (enabled, interval_secs, needs_plaintext_confirmation) = {
                        let config = app.state::<std::sync::Mutex<ConfigStore>>();
                        let lock_result = config.lock();
                        if let Err(e) = &lock_result {
                            crate::log_error!("[auto-sync] config lock poisoned: {e}");
                        }
                        let guard = match lock_result {
                            Ok(guard) => guard,
                            // Sleep before retrying: falling through to the
                            // loop-end sleep keeps a poisoned lock from
                            // spinning the thread at full CPU.
                            Err(_) => {
                                std::thread::sleep(Duration::from_millis(1000));
                                continue;
                            }
                        };
                        // Read the values, then drop the guard so it no longer
                        // borrows the config state across the loop body.
                        let enabled = guard.auto_sync() && !guard.privacy_local_only();
                        let interval_secs = guard.auto_sync_interval_secs();
                        let needs_plaintext_confirmation =
                            guard.sync_run_needs_plaintext_confirmation();
                        drop(guard);
                        (enabled, interval_secs, needs_plaintext_confirmation)
                    };
                    let interval_secs = interval_secs.max(1);

                    let now_ms = SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as i64;

                    let interval_ms = interval_secs.saturating_mul(1000) as i64;
                    if enabled && now_ms - last_sync_ms >= interval_ms {
                        if needs_plaintext_confirmation {
                            // Uploading without a password stays blocked until
                            // the user confirms it in settings. Do not emit a
                            // failed-run event or advance last_sync_ms, so the
                            // first tick after confirmation runs immediately.
                            if now_ms - last_plaintext_notice_ms >= interval_ms {
                                crate::log_warn!(
                                    "[auto-sync] skipped: {PLAINTEXT_UPLOAD_CONFIRMATION_REQUIRED}"
                                );
                                last_plaintext_notice_ms = now_ms;
                            }
                        } else {
                            match run_sync_cancellable(
                                &app,
                                &worker_stop_flag,
                                SyncRunSource::Auto,
                            ) {
                                Ok(result) => {
                                    crate::log_event!(
                                        "[auto-sync] done: {} uploaded, {} downloaded, {} applied, {} peers failed",
                                        result.uploaded_entries,
                                        result.downloaded_entries,
                                        result.applied_entries,
                                        result.failed_peers,
                                    );
                                    last_sync_ms = SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .unwrap_or_default()
                                        .as_millis()
                                        as i64;
                                }
                                Err(e) => {
                                    if worker_stop_flag.is_cancelled() { break; }
                                    // A manual sync holding SYNC_RUN_LOCK is not
                                    // a completed auto-sync cycle: keep the old
                                    // last_sync_ms so the next tick retries
                                    // immediately instead of deferring a full
                                    // interval.
                                    if e != "sync already in progress" {
                                        last_sync_ms = SystemTime::now()
                                            .duration_since(std::time::UNIX_EPOCH)
                                            .unwrap_or_default()
                                            .as_millis()
                                            as i64;
                                    }
                                    crate::log_error!("[auto-sync] failed: {e}");
                                }
                            }
                        }
                    }

                    std::thread::sleep(Duration::from_millis(1000));
                }
            })
            .map_err(|e| format!("failed to start auto-sync worker: {e}"))?;

        Ok(Self {
            stop_flag,
            handle: Some(handle),
        })
    }

    pub fn stop(&mut self) {
        self.stop_flag.cancel();
        if let Some(handle) = self.handle.take() {
            // Join through a helper thread so the wait is bounded: if the
            // worker is stuck in an uninterruptible OS call, log it — the stop flag
            // stays set (the loop exits after the in-flight run) and process
            // exit reclaims the thread.
            let (done_tx, done_rx) = mpsc::channel::<()>();
            let join_helper = std::thread::Builder::new()
                .name("auto-sync-join".to_owned())
                .spawn(move || {
                    if let Err(panic) = handle.join() {
                        crate::log_error!("[auto-sync] worker terminated with a panic: {panic:?}");
                    }
                    let _ = done_tx.send(());
                });
            match join_helper {
                Ok(_) => {
                    if done_rx.recv_timeout(STOP_JOIN_TIMEOUT).is_err() {
                        crate::log_warn!(
                            "[auto-sync] worker still running after 30s; leaking the thread so shutdown can proceed"
                        );
                    }
                }
                Err(error) => {
                    crate::log_error!("[auto-sync] failed to spawn the join helper: {error}");
                }
            }
        }
    }
}

impl Drop for AutoSyncWorker {
    fn drop(&mut self) {
        self.stop();
    }
}
