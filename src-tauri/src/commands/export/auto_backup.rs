//! Scheduled local encrypted backups: a default-off background worker, the
//! manual "back up now" command, and the shared run path.
//!
//! Every run writes a new encrypted `.clipbackup` into the configured folder,
//! rotates older scheduled files beyond the keep count, and records the
//! last-run status. Rotation only removes files matching the scheduled naming
//! scheme, so manual backups in the same folder are never deleted.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Local;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

use super::start_backup;
use crate::background_operations::{
    BackgroundOperations, CANCELLED, Operation, OperationKind, OperationPhase,
};
use crate::config::{AutoBackupConfig, ConfigStore};
use crate::export::backup::{
    BackupPreferences, auto_backup_file_name, create_backup_with_progress, prune_auto_backups,
};
use crate::storage::Database;

/// How often the worker checks whether a scheduled backup is due. Intervals
/// are measured in hours, so a 30-second poll is cheap while still running a
/// catch-up backup promptly after launch.
const POLL_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoBackupRunResult {
    pub path: String,
    pub byte_count: u64,
    pub rotated_count: usize,
    pub ran_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoBackupTrigger {
    Scheduled,
    Manual,
}

impl AutoBackupTrigger {
    fn label(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Manual => "manual",
        }
    }
}

fn current_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

fn auto_backup_directory(config: &AutoBackupConfig) -> Result<PathBuf, String> {
    let directory = config
        .directory
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "scheduled backup folder is missing".to_string())?;
    let path = PathBuf::from(directory);
    if !path.is_absolute() {
        return Err("scheduled backup folder must be an absolute path".into());
    }
    if path.exists() && !path.is_dir() {
        return Err("scheduled backup folder is not a directory".into());
    }
    Ok(path)
}

fn auto_backup_password(config: &AutoBackupConfig) -> Result<&str, String> {
    config
        .password
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "scheduled backup password is missing".to_string())
}

/// Validates the configuration, writes one encrypted backup and rotates old
/// scheduled files. Kept free of Tauri state so the core run is unit-testable.
fn perform_auto_backup(
    database: &Database,
    preferences: &BackupPreferences,
    config: &AutoBackupConfig,
    now: chrono::DateTime<Local>,
    progress: &mut dyn FnMut(OperationPhase, u64, Option<u64>) -> Result<(), String>,
) -> Result<AutoBackupRunResult, String> {
    config.validate()?;
    let directory = auto_backup_directory(config)?;
    let password = auto_backup_password(config)?;
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("failed to create backup folder: {error}"))?;
    let file_name = auto_backup_file_name(now, |name| directory.join(name).exists());
    let target = directory.join(&file_name);
    let path = target.to_string_lossy().into_owned();
    let byte_count = create_backup_with_progress(
        database,
        Some(preferences),
        &target,
        Some(password),
        progress,
    )?;
    let rotated_count = prune_auto_backups(&directory, config.normalized().keep_count as usize);
    Ok(AutoBackupRunResult {
        path,
        byte_count,
        rotated_count,
        ran_at_ms: now.timestamp_millis(),
    })
}

fn record_auto_backup_result(
    app: &AppHandle,
    run_ms: i64,
    status: &str,
    path: Option<&str>,
    error: Option<&str>,
) -> bool {
    let recorded = (|| -> Result<(), String> {
        let config_state = app.state::<Mutex<ConfigStore>>();
        let mut guard =
            crate::commands::lock::lock_state(&config_state, "configuration lock is poisoned")?;
        guard
            .record_auto_backup_result(run_ms, status, path, error)
            .map_err(|error| error.to_string())
    })();
    match recorded {
        Ok(()) => {
            if let Err(error) = app.emit("export-config-changed", ()) {
                crate::log_warn!("[auto-backup] failed to emit export-config-changed: {error}");
            }
            true
        }
        Err(error) => {
            crate::log_error!("[auto-backup] failed to persist the last-run status: {error}");
            false
        }
    }
}

fn run_auto_backup_operation(
    app: &AppHandle,
    operation: Operation,
    trigger: AutoBackupTrigger,
) -> Result<AutoBackupRunResult, String> {
    let now = Local::now();
    let run_ms = now.timestamp_millis();
    let outcome = (|| -> Result<AutoBackupRunResult, String> {
        let (config, preferences) = {
            let config_state = app.state::<Mutex<ConfigStore>>();
            let guard =
                crate::commands::lock::lock_state(&config_state, "configuration lock is poisoned")?;
            (
                guard.auto_backup_config(),
                BackupPreferences::capture(&guard),
            )
        };
        let database = app.state::<Database>();
        perform_auto_backup(
            database.inner(),
            &preferences,
            &config,
            now,
            &mut |phase, completed, total| operation.progress(phase, completed, total),
        )
    })();
    let result = operation.finish(outcome);
    match &result {
        Ok(result) => {
            record_auto_backup_result(app, run_ms, "success", Some(&result.path), None);
            crate::log_event!(
                "[auto-backup] {} run created a backup ({} bytes, {} old file(s) rotated)",
                trigger.label(),
                result.byte_count,
                result.rotated_count
            );
        }
        Err(error) => {
            let closing = app
                .try_state::<BackgroundOperations>()
                .is_some_and(|operations| operations.is_closing());
            // A shutdown cancellation is not a failed backup: leave the last
            // run untouched so the next launch retries when due.
            if error.as_str() != CANCELLED || !closing {
                record_auto_backup_result(app, run_ms, "failed", None, Some(error));
            }
            if error.as_str() != CANCELLED {
                crate::log_warn!("[auto-backup] {} run failed: {error}", trigger.label());
            }
        }
    }
    result
}

/// Manual "back up now" action from the settings panel. Uses the same backup
/// operation slot as manual backups and scheduled runs, so concurrent runs
/// fail fast instead of interleaving.
#[tauri::command]
pub async fn run_auto_backup_now(app: AppHandle) -> Result<AutoBackupRunResult, String> {
    let operation = start_backup(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        run_auto_backup_operation(&app, operation, AutoBackupTrigger::Manual)
    })
    .await
    .map_err(|error| format!("scheduled backup task join failed: {error}"))?
}

#[derive(Default)]
struct AutoBackupWorkerState {
    /// Fingerprint of the schedule settings seen on the previous tick; a
    /// change clears the in-memory retry block so new settings apply promptly.
    settings_key: Option<u64>,
    /// Fallback throttle after an attempted run, used only when the persisted
    /// last-run timestamp did not advance (for example a failed config save),
    /// so a broken config cannot trigger a backup on every poll.
    retry_not_before_ms: Option<i64>,
}

impl AutoBackupWorkerState {
    fn should_attempt(&mut self, config: &AutoBackupConfig, now_ms: i64) -> bool {
        let key = schedule_settings_key(config);
        if self.settings_key != Some(key) {
            self.settings_key = Some(key);
            self.retry_not_before_ms = None;
        }
        if !config.enabled || !config.is_due(now_ms) {
            self.retry_not_before_ms = None;
            return false;
        }
        !self.retry_not_before_ms.is_some_and(|until| now_ms < until)
    }

    fn mark_attempt(&mut self, config: &AutoBackupConfig, now_ms: i64) {
        self.retry_not_before_ms = Some(now_ms.saturating_add(config.interval_ms()));
    }
}

fn schedule_settings_key(config: &AutoBackupConfig) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    config.enabled.hash(&mut hasher);
    config.interval_hours.hash(&mut hasher);
    config.directory.hash(&mut hasher);
    config.keep_count.hash(&mut hasher);
    config.enabled_at_ms.hash(&mut hasher);
    // The stored envelope/marker (never decrypted in the poll loop) changes
    // when the password is replaced. Hashing it keeps plaintext out of memory.
    let password = config.password.as_deref().unwrap_or("");
    let digest: [u8; 32] = Sha256::digest(password.as_bytes()).into();
    digest.hash(&mut hasher);
    hasher.finish()
}

fn read_auto_backup_settings(app: &AppHandle) -> Option<AutoBackupConfig> {
    let config_state = app.try_state::<Mutex<ConfigStore>>()?;
    let guard = match config_state.lock() {
        Ok(guard) => guard,
        Err(_) => {
            crate::log_warn!("[auto-backup] configuration lock is poisoned; skipping tick");
            return None;
        }
    };
    Some(guard.auto_backup_settings())
}

fn run_scheduled_tick(app: &AppHandle, state: &mut AutoBackupWorkerState, now_ms: i64) -> bool {
    let Some(config) = read_auto_backup_settings(app) else {
        return false;
    };
    if !state.should_attempt(&config, now_ms) {
        return false;
    }
    let Some(operations) = app.try_state::<BackgroundOperations>() else {
        return false;
    };
    let operation = match operations.start(
        OperationKind::Backup,
        &clipboard_sync::cancellation::CancellationToken::default(),
    ) {
        Ok(operation) => operation,
        // Another backup owns the slot; try again on the next poll without
        // consuming this scheduled slot.
        Err(_) => return false,
    };
    state.mark_attempt(&config, now_ms);
    run_auto_backup_operation(app, operation, AutoBackupTrigger::Scheduled).is_ok()
}

fn run_auto_backup_loop(
    app: &AppHandle,
    stop_flag: &AtomicBool,
    stop_receiver: &mpsc::Receiver<()>,
) {
    let mut state = AutoBackupWorkerState::default();
    loop {
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }
        run_scheduled_tick(app, &mut state, current_time_ms());
        if crate::commands::signal::wait_for_stop(stop_receiver, stop_flag, POLL_INTERVAL) {
            break;
        }
    }
}

/// Background worker for scheduled local encrypted backups. Mirrors the
/// `ClipboardAutoClearWorker` lifecycle: a stop flag, a wakeup channel so
/// shutdown does not wait out the poll interval, and a bounded join.
pub struct AutoBackupWorker {
    stop_flag: Arc<AtomicBool>,
    stop_sender: Mutex<Option<mpsc::Sender<()>>>,
    handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl AutoBackupWorker {
    pub fn start(app: AppHandle) -> Result<Self, String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let worker_flag = Arc::clone(&stop_flag);
        let (stop_sender, stop_receiver) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("auto-backup".to_owned())
            .spawn(move || run_auto_backup_loop(&app, &worker_flag, &stop_receiver))
            .map_err(|error| format!("failed to start scheduled backup worker: {error}"))?;

        Ok(Self {
            stop_flag,
            stop_sender: Mutex::new(Some(stop_sender)),
            handle: Mutex::new(Some(handle)),
        })
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(sender) = self
            .stop_sender
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            let _ = sender.send(());
        }

        let handle = self
            .handle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(handle) = handle {
            if handle.thread().id() == thread::current().id() {
                return;
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !handle.is_finished() && std::time::Instant::now() < deadline {
                thread::sleep(Duration::from_millis(50));
            }
            if handle.is_finished() {
                if handle.join().is_err() {
                    crate::log_error!(
                        "[auto-backup] scheduled backup thread terminated with a panic"
                    );
                }
            } else {
                crate::log_error!(
                    "[auto-backup] scheduled backup thread did not finish within 5s of stop; detaching"
                );
            }
        }
    }
}

impl Drop for AutoBackupWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AUTO_BACKUP_DEFAULT_INTERVAL_HOURS;
    use crate::export::backup::{BackupFormat, inspect_backup, preview_backup_with_progress};
    use chrono::TimeZone;

    fn sample_config(directory: &std::path::Path) -> AutoBackupConfig {
        let mut config = AutoBackupConfig::default();
        config.enabled = true;
        config.interval_hours = 6;
        config.directory = Some(directory.to_string_lossy().into_owned());
        config.keep_count = 2;
        config.password = Some("scheduled fixture password".to_owned());
        config
    }

    #[test]
    fn scheduled_runs_create_encrypted_backups_and_rotate_only_old_scheduled_files() {
        let root = std::env::temp_dir().join(format!(
            "clipboard-auto-backup-run-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        for name in [
            "clipboard-auto-20260101-000000.clipbackup",
            "clipboard-auto-20260101-010000.clipbackup",
            "manual.clipbackup",
        ] {
            std::fs::write(root.join(name), b"older fixture").unwrap();
        }
        let database = Database::open_in_memory().unwrap();
        let preferences = BackupPreferences::default();
        let config = sample_config(&root);
        let now = Local
            .with_ymd_and_hms(2027, 1, 2, 15, 30, 45)
            .single()
            .unwrap();
        let mut progress = |_, _, _| Ok(());

        let first =
            perform_auto_backup(&database, &preferences, &config, now, &mut progress).unwrap();
        assert_eq!(
            first.path,
            root.join("clipboard-auto-20270102-153045.clipbackup")
                .to_string_lossy()
        );
        assert!(first.byte_count > 0);
        assert_eq!(first.rotated_count, 1);
        assert_eq!(
            inspect_backup(std::path::Path::new(&first.path)).unwrap(),
            BackupFormat::Encrypted
        );
        assert!(
            !root
                .join("clipboard-auto-20260101-000000.clipbackup")
                .exists()
        );
        assert!(
            root.join("clipboard-auto-20260101-010000.clipbackup")
                .exists()
        );
        assert!(root.join("manual.clipbackup").exists());
        preview_backup_with_progress(
            std::path::Path::new(&first.path),
            Some("scheduled fixture password"),
            &database,
            &mut |_, _, _| Ok(()),
        )
        .expect("the scheduled backup opens with the configured password");

        // A second run in the same second gets a suffix and rotates the next
        // oldest scheduled file while keeping the manual backup.
        let second =
            perform_auto_backup(&database, &preferences, &config, now, &mut progress).unwrap();
        assert_eq!(
            second.path,
            root.join("clipboard-auto-20270102-153045-2.clipbackup")
                .to_string_lossy()
        );
        assert_eq!(second.rotated_count, 1);
        assert!(
            !root
                .join("clipboard-auto-20260101-010000.clipbackup")
                .exists()
        );
        assert!(
            root.join("clipboard-auto-20270102-153045.clipbackup")
                .exists()
        );
        assert!(
            root.join("clipboard-auto-20270102-153045-2.clipbackup")
                .exists()
        );
        assert!(root.join("manual.clipbackup").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn invalid_schedule_settings_fail_before_writing_any_file() {
        let root = std::env::temp_dir().join(format!(
            "clipboard-auto-backup-invalid-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let database = Database::open_in_memory().unwrap();
        let preferences = BackupPreferences::default();
        let now = Local
            .with_ymd_and_hms(2027, 1, 2, 15, 30, 45)
            .single()
            .unwrap();
        let mut progress = |_, _, _| Ok(());

        let mut missing_password = sample_config(&root);
        missing_password.password = None;
        assert_eq!(
            perform_auto_backup(
                &database,
                &preferences,
                &missing_password,
                now,
                &mut progress
            )
            .unwrap_err(),
            "scheduled backup password is required"
        );

        let mut relative = sample_config(&root);
        relative.directory = Some("relative/backups".into());
        assert_eq!(
            perform_auto_backup(&database, &preferences, &relative, now, &mut progress)
                .unwrap_err(),
            "scheduled backup folder must be an absolute path"
        );

        let mut file_target = sample_config(&root);
        let file = root.join("not-a-folder");
        std::fs::write(&file, b"fixture").unwrap();
        file_target.directory = Some(file.to_string_lossy().into_owned());
        assert_eq!(
            perform_auto_backup(&database, &preferences, &file_target, now, &mut progress)
                .unwrap_err(),
            "scheduled backup folder is not a directory"
        );
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn worker_respects_interval_and_retries_without_a_persisted_timestamp() {
        let mut config = AutoBackupConfig::default();
        config.enabled = true;
        config.interval_hours = 6;
        config.enabled_at_ms = Some(1_000);
        let mut state = AutoBackupWorkerState::default();
        // Disabled configs never run.
        let mut disabled = config.clone();
        disabled.enabled = false;
        assert!(!state.should_attempt(&disabled, 10_000_000));
        assert!(!state.should_attempt(&config, 1_000 + 6 * 3_600_000 - 1));
        let due_ms = 1_000 + 6 * 3_600_000;
        assert!(state.should_attempt(&config, due_ms));
        // The run failed to persist its timestamp: the fallback throttle still
        // prevents a backup on every poll.
        state.mark_attempt(&config, due_ms);
        assert!(!state.should_attempt(&config, due_ms + 30_000));
        assert!(!state.should_attempt(&config, due_ms + 6 * 3_600_000 - 1));
        assert!(state.should_attempt(&config, due_ms + 6 * 3_600_000));
        // Shortening the interval clears the fallback throttle so the new
        // persisted schedule applies immediately.
        state.mark_attempt(&config, due_ms);
        config.interval_hours = 1;
        assert!(state.should_attempt(&config, due_ms + 30_000));
    }

    #[test]
    fn defaults_keep_scheduled_backup_off() {
        let config = AutoBackupConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.interval_hours, AUTO_BACKUP_DEFAULT_INTERVAL_HOURS);
        assert_eq!(config.keep_count, 3);
        assert!(config.directory.is_none());
        assert!(config.password.is_none());
        assert!(config.next_run_ms(1_000).is_none());
        assert!(!config.is_due(1_000));
    }
}
