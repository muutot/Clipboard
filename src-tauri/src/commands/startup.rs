//! Startup status, database recovery reporting, and recovery/failure UI commands.
//!
//! Database recovery already protects local data by validating and restoring
//! backups before the UI starts. This module records a safe, serializable view
//! of what happened (cause, restored backup generation, quarantined old
//! database, and relevant directories) so the frontend can explain recovery or
//! render an actionable failure page instead of exiting silently. Raw SQLite
//! and filesystem diagnostics stay in the log; the frontend only receives
//! stable reason codes and backend-owned paths.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde::{Deserialize, Serialize};

use crate::storage::{
    Database, DatabaseRecoveryReport, OcrRepository, StorageError, StoragePaths,
    discard_database_backups, discard_database_quarantine, quarantine_search_index,
    recover_database_if_needed, refresh_database_backup, reset_search_index,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartupState {
    Ok,
    Recovered,
    SchemaReset,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartupRecoveryCause {
    DatabaseCorrupt,
    DatabaseMissing,
    SchemaReset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartupBackupGeneration {
    Latest,
    Previous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartupFailureReason {
    RecoveryUnavailable,
    RecoveryFailed,
    UnsupportedSchema,
    MigrationFailed,
    IntegrityCheckFailed,
    DatabaseOpenFailed,
    StoragePreparationFailed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartupDirectory {
    Data,
    Quarantine,
    Logs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupRecovery {
    pub cause: StartupRecoveryCause,
    pub restored_from: Option<String>,
    pub backup_generation: Option<StartupBackupGeneration>,
    pub old_database_path: Option<String>,
    pub quarantined_search_index: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupFailure {
    pub reason: StartupFailureReason,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupPaths {
    pub database_path: Option<String>,
    pub data_directory: Option<String>,
    pub quarantine_directory: Option<String>,
    pub logs_directory: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupStatus {
    pub state: StartupState,
    pub dismissed: bool,
    pub recovery: Option<StartupRecovery>,
    pub failure: Option<StartupFailure>,
    pub paths: StartupPaths,
}

#[derive(Debug, Default)]
struct StartupDirectories {
    data: Option<PathBuf>,
    quarantine: Option<PathBuf>,
    logs: Option<PathBuf>,
}

#[derive(Debug)]
struct StartupStatusInner {
    status: StartupStatus,
    directories: StartupDirectories,
}

/// Managed startup state shared by the startup path and the frontend commands.
#[derive(Debug)]
pub struct StartupStatusState {
    inner: Mutex<StartupStatusInner>,
}

impl Default for StartupStatusState {
    fn default() -> Self {
        Self::new()
    }
}

impl StartupStatusState {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(StartupStatusInner {
                status: StartupStatus {
                    state: StartupState::Ok,
                    dismissed: false,
                    recovery: None,
                    failure: None,
                    paths: StartupPaths::default(),
                },
                directories: StartupDirectories::default(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, StartupStatusInner> {
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                crate::log_error!("[startup] status lock is poisoned; recovering the guard");
                poisoned.into_inner()
            }
        }
    }

    pub fn configure_paths(&self, paths: &StoragePaths, log_path: Option<&Path>) {
        let logs_directory = logs_directory_for(&paths.project, log_path);
        let mut inner = self.lock();
        inner.directories.data = Some(paths.data_directory.clone());
        inner.directories.quarantine = Some(paths.database_directory.clone());
        inner.directories.logs = Some(logs_directory.clone());
        inner.status.paths = StartupPaths {
            database_path: Some(path_string(&paths.database)),
            data_directory: Some(path_string(&paths.data_directory)),
            quarantine_directory: Some(path_string(&paths.database_directory)),
            logs_directory: Some(path_string(&logs_directory)),
        };
    }

    /// Used when storage path preparation itself fails before `StoragePaths`
    /// exists: only the log directory is known and safe to expose.
    pub fn configure_unavailable_storage(&self, project_directory: &Path, log_path: Option<&Path>) {
        let logs_directory = logs_directory_for(project_directory, log_path);
        let mut inner = self.lock();
        inner.directories.data = None;
        inner.directories.quarantine = None;
        inner.directories.logs = Some(logs_directory.clone());
        inner.status.paths = StartupPaths {
            database_path: None,
            data_directory: None,
            quarantine_directory: None,
            logs_directory: Some(path_string(&logs_directory)),
        };
    }

    pub fn mark_recovered(
        &self,
        report: &DatabaseRecoveryReport,
        quarantined_search_index: Option<PathBuf>,
    ) {
        let mut inner = self.lock();
        if let Some(old_database) = &report.quarantined_database
            && let Some(parent) = old_database.parent()
        {
            inner.directories.quarantine = Some(parent.to_path_buf());
            inner.status.paths.quarantine_directory = Some(path_string(parent));
        }
        inner.status.state = StartupState::Recovered;
        inner.status.dismissed = false;
        inner.status.failure = None;
        inner.status.recovery = Some(StartupRecovery {
            cause: if report.current_database_was_missing() {
                StartupRecoveryCause::DatabaseMissing
            } else {
                StartupRecoveryCause::DatabaseCorrupt
            },
            restored_from: Some(path_string(&report.restored_from)),
            backup_generation: Some(if report.restored_previous_generation() {
                StartupBackupGeneration::Previous
            } else {
                StartupBackupGeneration::Latest
            }),
            old_database_path: report.quarantined_database.as_deref().map(path_string),
            quarantined_search_index: quarantined_search_index.as_deref().map(path_string),
        });
    }

    pub fn mark_schema_reset(&self) {
        let mut inner = self.lock();
        inner.status.state = StartupState::SchemaReset;
        inner.status.dismissed = false;
        inner.status.failure = None;
        inner.status.recovery = Some(StartupRecovery {
            cause: StartupRecoveryCause::SchemaReset,
            restored_from: None,
            backup_generation: None,
            old_database_path: None,
            quarantined_search_index: None,
        });
    }

    pub fn mark_failed(&self, reason: StartupFailureReason) {
        let mut inner = self.lock();
        inner.status.state = StartupState::Failed;
        inner.status.dismissed = false;
        inner.status.recovery = None;
        inner.status.failure = Some(StartupFailure { reason });
    }

    pub fn snapshot(&self) -> StartupStatus {
        self.lock().status.clone()
    }

    pub fn dismiss_recovery(&self) -> StartupStatus {
        let mut inner = self.lock();
        if matches!(
            inner.status.state,
            StartupState::Recovered | StartupState::SchemaReset
        ) {
            inner.status.dismissed = true;
        }
        inner.status.clone()
    }

    pub fn directory(&self, target: StartupDirectory) -> Option<PathBuf> {
        let inner = self.lock();
        match target {
            StartupDirectory::Data => inner.directories.data.clone(),
            StartupDirectory::Quarantine => inner.directories.quarantine.clone(),
            StartupDirectory::Logs => inner.directories.logs.clone(),
        }
    }
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn logs_directory_for(project_directory: &Path, log_path: Option<&Path>) -> PathBuf {
    log_path
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| project_directory.join("logs"))
}

/// Runs the database startup sequence: recover if needed, open, reset/migrate,
/// verify integrity, refresh the backup, and requeue interrupted OCR work.
///
/// Recovery or unrecoverable-database errors are recorded on `status` instead
/// of bubbling out of Tauri setup so the main window can render an actionable
/// failure page. Details are logged; `status` only receives safe reason codes.
pub(crate) fn initialize_database(
    paths: &StoragePaths,
    status: &StartupStatusState,
) -> Result<Database, StartupFailureReason> {
    let database_existed = match paths.database.try_exists() {
        Ok(exists) => exists,
        Err(error) => {
            crate::log_warn!("[recovery] failed to inspect database path before startup: {error}");
            // Conservatively assume an existing database so a schema reset is
            // still reported rather than silently treated as first-run setup.
            true
        }
    };

    let recovery_report = match recover_database_if_needed(&paths.database) {
        Ok(report) => report,
        Err(error) => {
            crate::log_error!("[recovery] database recovery failed: {error}");
            let reason = classify_recovery_error(&error);
            status.mark_failed(reason);
            return Err(reason);
        }
    };
    if let Some(report) = &recovery_report {
        crate::log_warn!(
            "[recovery] restored database from {}",
            report.restored_from.display()
        );
        if let Some(quarantined_database) = &report.quarantined_database {
            crate::log_warn!(
                "[recovery] quarantined damaged database at {}",
                quarantined_database.display()
            );
        }
    }

    let database = match Database::open(&paths.database) {
        Ok(database) => database,
        Err(error) => {
            crate::log_error!("[storage] failed to open database: {error}");
            let reason = classify_open_error(&error);
            status.mark_failed(reason);
            return Err(reason);
        }
    };

    let mut report_schema_reset = false;
    let mut quarantined_search_index = None;
    if database.schema_was_reset() {
        crate::log_event!("[storage] initialized schema v1; reset derived and recovery state");
        if let Err(error) = discard_database_backups(&paths.database) {
            crate::log_error!("[recovery] failed to discard obsolete database backups: {error}");
            status.mark_failed(StartupFailureReason::StoragePreparationFailed);
            return Err(StartupFailureReason::StoragePreparationFailed);
        }
        if let Some(quarantined_database) = recovery_report
            .as_ref()
            .and_then(|report| report.quarantined_database.as_deref())
            && let Err(error) = discard_database_quarantine(quarantined_database)
        {
            crate::log_error!("[recovery] failed to discard obsolete database quarantine: {error}");
            status.mark_failed(StartupFailureReason::StoragePreparationFailed);
            return Err(StartupFailureReason::StoragePreparationFailed);
        }
        if let Err(error) = reset_search_index(&paths.search_index) {
            crate::log_error!("[recovery] failed to reset derived search index: {error}");
            status.mark_failed(StartupFailureReason::StoragePreparationFailed);
            return Err(StartupFailureReason::StoragePreparationFailed);
        }
        // A brand-new database also opens at schema v0 before initialization;
        // only an existing database or a restored backup represents data loss.
        report_schema_reset = database_existed || recovery_report.is_some();
    } else if recovery_report.is_some() {
        match quarantine_search_index(&paths.search_index) {
            Ok(path) => {
                if let Some(quarantined_index) = &path {
                    crate::log_warn!(
                        "[recovery] quarantined stale search index at {}",
                        quarantined_index.display()
                    );
                }
                quarantined_search_index = path;
            }
            Err(error) => {
                crate::log_error!("[recovery] failed to quarantine stale search index: {error}");
                status.mark_failed(StartupFailureReason::StoragePreparationFailed);
                return Err(StartupFailureReason::StoragePreparationFailed);
            }
        }
    }

    let repair_result = match database.repair() {
        Ok(result) => result,
        Err(error) => {
            crate::log_error!("[storage] database integrity check failed: {error}");
            status.mark_failed(StartupFailureReason::IntegrityCheckFailed);
            return Err(StartupFailureReason::IntegrityCheckFailed);
        }
    };
    if !repair_result.integrity_ok {
        crate::log_error!(
            "[storage] database integrity check failed: {}",
            repair_result.integrity_message
        );
        status.mark_failed(StartupFailureReason::IntegrityCheckFailed);
        return Err(StartupFailureReason::IntegrityCheckFailed);
    }
    if let Err(error) = refresh_database_backup(&database, &paths.database) {
        crate::log_error!("[recovery] failed to refresh database backup: {error}");
    }
    if let Err(error) = database.requeue_interrupted_ocr() {
        crate::log_error!("[storage] failed to requeue interrupted OCR work: {error}");
        status.mark_failed(StartupFailureReason::StoragePreparationFailed);
        return Err(StartupFailureReason::StoragePreparationFailed);
    }

    if report_schema_reset {
        status.mark_schema_reset();
    } else if let Some(report) = &recovery_report {
        status.mark_recovered(report, quarantined_search_index);
    }
    Ok(database)
}

fn classify_recovery_error(error: &StorageError) -> StartupFailureReason {
    match error {
        StorageError::DatabaseRecoveryUnavailable { .. } => {
            StartupFailureReason::RecoveryUnavailable
        }
        StorageError::DatabaseRecoveryFailed { .. } => StartupFailureReason::RecoveryFailed,
        _ => StartupFailureReason::RecoveryFailed,
    }
}

fn classify_open_error(error: &StorageError) -> StartupFailureReason {
    match error {
        StorageError::UnsupportedDatabaseSchemaVersion { .. } => {
            StartupFailureReason::UnsupportedSchema
        }
        StorageError::DatabaseMigrationFailed { .. }
        | StorageError::InvalidDatabaseMigrationPlan { .. } => {
            StartupFailureReason::MigrationFailed
        }
        StorageError::DatabaseRecoveryUnavailable { .. } => {
            StartupFailureReason::RecoveryUnavailable
        }
        _ => StartupFailureReason::DatabaseOpenFailed,
    }
}

#[tauri::command]
pub fn get_startup_status(state: tauri::State<'_, StartupStatusState>) -> StartupStatus {
    state.snapshot()
}

#[tauri::command]
pub fn dismiss_startup_recovery_notice(
    state: tauri::State<'_, StartupStatusState>,
) -> StartupStatus {
    state.dismiss_recovery()
}

/// Opens a directory owned by the startup status state. The frontend only
/// selects a known target; arbitrary filesystem paths are never accepted.
#[tauri::command]
pub fn open_startup_directory(
    state: tauri::State<'_, StartupStatusState>,
    target: StartupDirectory,
) -> Result<(), String> {
    let directory = state
        .directory(target)
        .ok_or_else(|| "startup_directory_unavailable".to_owned())?;
    if !directory.is_dir() {
        fs::create_dir_all(&directory).map_err(|error| {
            crate::log_warn!(
                "[startup] failed to prepare directory {}: {error}",
                directory.display()
            );
            "startup_directory_unavailable".to_owned()
        })?;
    }
    open::that(&directory).map_err(|error| {
        crate::log_warn!(
            "[startup] failed to open directory {}: {error}",
            directory.display()
        );
        "startup_directory_open_failed".to_owned()
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rusqlite::Connection;

    use super::*;
    use crate::domain::{ClipboardItem, ClipboardKind};
    use crate::storage::ClipboardRepository;

    fn temporary_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "clipboard-startup-{label}-{}",
            uuid::Uuid::new_v4()
        ))
    }

    fn item(id: &str) -> ClipboardItem {
        ClipboardItem {
            id: id.to_owned(),
            kind: ClipboardKind::Text,
            title: id.to_owned(),
            text_content: Some(format!("content-{id}")),
            html_content: None,
            rtf_content: None,
            resource_path: None,
            preview_path: None,
            content_hash: format!("hash-{id}"),
            source_app: None,
            icon_path: None,
            size_bytes: 1,
            created_at_ms: 1,
            last_used_at_ms: None,
            is_favorite: false,
            metadata_json: None,
        }
    }

    fn prepared_paths(label: &str) -> (PathBuf, StoragePaths) {
        let root = temporary_root(label);
        let paths = StoragePaths::initialize(root.clone()).unwrap();
        (root, paths)
    }

    fn state_with_paths(paths: &StoragePaths) -> StartupStatusState {
        let state = StartupStatusState::new();
        state.configure_paths(
            paths,
            Some(&paths.project.join("logs").join("clipboard.log")),
        );
        state
    }

    #[test]
    fn fresh_database_stays_ok_and_does_not_report_schema_reset() {
        let (root, paths) = prepared_paths("fresh");
        let status = state_with_paths(&paths);

        let database = initialize_database(&paths, &status).unwrap();
        drop(database);

        let snapshot = status.snapshot();
        assert_eq!(snapshot.state, StartupState::Ok);
        assert!(snapshot.recovery.is_none());
        assert!(snapshot.failure.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn corrupt_database_restore_reports_safe_recovery_details() {
        let (root, paths) = prepared_paths("corrupt");
        let status = state_with_paths(&paths);
        let database = Database::open(&paths.database).unwrap();
        database.save_item(&item("safe")).unwrap();
        refresh_database_backup(&database, &paths.database).unwrap();
        drop(database);
        fs::write(&paths.database, b"not a sqlite database").unwrap();

        let restored = initialize_database(&paths, &status).unwrap();
        assert!(restored.get_item("safe").unwrap().is_some());
        drop(restored);

        let snapshot = status.snapshot();
        assert_eq!(snapshot.state, StartupState::Recovered);
        assert!(!snapshot.dismissed);
        let recovery = snapshot.recovery.clone().unwrap();
        assert_eq!(recovery.cause, StartupRecoveryCause::DatabaseCorrupt);
        assert_eq!(
            recovery.backup_generation,
            Some(StartupBackupGeneration::Latest)
        );
        assert!(
            recovery
                .restored_from
                .as_deref()
                .unwrap()
                .ends_with(".backup")
        );
        let old_database = recovery.old_database_path.unwrap();
        assert!(old_database.contains(".corrupt-"));
        assert!(Path::new(&old_database).is_file());
        assert_eq!(
            snapshot.paths.quarantine_directory.as_deref(),
            Some(path_string(&paths.database_directory).as_str())
        );
        // Raw SQLite diagnostics must never reach the frontend payload.
        let payload = serde_json::to_string(&snapshot).unwrap();
        assert!(!payload.contains("not a sqlite database"));
        assert!(!payload.contains("SQLite error"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_database_restore_reports_missing_cause_and_no_old_database() {
        let (root, paths) = prepared_paths("missing");
        let status = state_with_paths(&paths);
        let database = Database::open(&paths.database).unwrap();
        database.save_item(&item("safe")).unwrap();
        refresh_database_backup(&database, &paths.database).unwrap();
        drop(database);
        fs::remove_file(&paths.database).unwrap();

        let restored = initialize_database(&paths, &status).unwrap();
        assert!(restored.get_item("safe").unwrap().is_some());
        drop(restored);

        let snapshot = status.snapshot();
        assert_eq!(snapshot.state, StartupState::Recovered);
        let recovery = snapshot.recovery.clone().unwrap();
        assert_eq!(recovery.cause, StartupRecoveryCause::DatabaseMissing);
        assert!(recovery.old_database_path.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn previous_backup_fallback_is_reported_in_status() {
        let (root, paths) = prepared_paths("previous");
        let status = state_with_paths(&paths);
        let database = Database::open(&paths.database).unwrap();
        database.save_item(&item("first")).unwrap();
        refresh_database_backup(&database, &paths.database).unwrap();
        database.save_item(&item("second")).unwrap();
        refresh_database_backup(&database, &paths.database).unwrap();
        drop(database);
        fs::write(
            crate::storage::backup_path(&paths.database),
            b"invalid latest backup",
        )
        .unwrap();
        fs::write(&paths.database, b"invalid current database").unwrap();

        let restored = initialize_database(&paths, &status).unwrap();
        assert!(restored.get_item("first").unwrap().is_some());
        assert!(restored.get_item("second").unwrap().is_none());
        drop(restored);

        let snapshot = status.snapshot();
        assert_eq!(snapshot.state, StartupState::Recovered);
        let recovery = snapshot.recovery.unwrap();
        assert_eq!(recovery.cause, StartupRecoveryCause::DatabaseCorrupt);
        assert_eq!(
            recovery.backup_generation,
            Some(StartupBackupGeneration::Previous)
        );
        assert!(
            recovery
                .restored_from
                .as_deref()
                .unwrap()
                .ends_with(".backup.prev")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unrecoverable_database_records_failure_without_raw_error_text() {
        let (root, paths) = prepared_paths("unavailable");
        let status = state_with_paths(&paths);
        fs::create_dir_all(&paths.database_directory).unwrap();
        fs::write(&paths.database, b"not a sqlite database").unwrap();

        assert_eq!(
            initialize_database(&paths, &status).err().unwrap(),
            StartupFailureReason::RecoveryUnavailable
        );

        let snapshot = status.snapshot();
        assert_eq!(snapshot.state, StartupState::Failed);
        assert_eq!(
            snapshot.failure.clone().unwrap().reason,
            StartupFailureReason::RecoveryUnavailable
        );
        assert!(snapshot.recovery.is_none());
        let payload = serde_json::to_string(&snapshot).unwrap();
        assert!(!payload.contains("not a sqlite database"));
        assert!(!payload.contains("no valid database backup"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn existing_legacy_database_reports_schema_reset() {
        let (root, paths) = prepared_paths("schema-reset");
        let status = state_with_paths(&paths);
        let database = Database::open(&paths.database).unwrap();
        database.save_item(&item("old")).unwrap();
        drop(database);
        {
            let connection = Connection::open(&paths.database).unwrap();
            connection.pragma_update(None, "user_version", 0).unwrap();
        }

        let database = initialize_database(&paths, &status).unwrap();
        assert!(database.get_item("old").unwrap().is_none());
        drop(database);

        let snapshot = status.snapshot();
        assert_eq!(snapshot.state, StartupState::SchemaReset);
        let recovery = snapshot.recovery.clone().unwrap();
        assert_eq!(recovery.cause, StartupRecoveryCause::SchemaReset);
        assert!(recovery.restored_from.is_none());
        assert!(recovery.old_database_path.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn newer_database_schema_reports_unsupported_schema_failure() {
        let (root, paths) = prepared_paths("unsupported");
        let status = state_with_paths(&paths);
        let database = Database::open(&paths.database).unwrap();
        drop(database);
        {
            let connection = Connection::open(&paths.database).unwrap();
            connection.pragma_update(None, "user_version", 99).unwrap();
        }

        assert_eq!(
            initialize_database(&paths, &status).err().unwrap(),
            StartupFailureReason::UnsupportedSchema
        );
        assert_eq!(
            status.snapshot().failure.unwrap().reason,
            StartupFailureReason::UnsupportedSchema
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn storage_preparation_failure_without_paths_only_exposes_logs_directory() {
        let root = temporary_root("logs-only");
        let status = StartupStatusState::new();
        let log_path = root.join("logs").join("clipboard.log");
        status.configure_unavailable_storage(&root, Some(&log_path));
        status.mark_failed(StartupFailureReason::StoragePreparationFailed);

        let snapshot = status.snapshot();
        assert_eq!(snapshot.state, StartupState::Failed);
        assert_eq!(
            snapshot.failure.unwrap().reason,
            StartupFailureReason::StoragePreparationFailed
        );
        assert!(snapshot.paths.database_path.is_none());
        assert!(snapshot.paths.data_directory.is_none());
        assert!(snapshot.paths.quarantine_directory.is_none());
        assert_eq!(
            snapshot.paths.logs_directory.as_deref(),
            Some(path_string(&root.join("logs")).as_str())
        );
        assert!(status.directory(StartupDirectory::Data).is_none());
        assert!(status.directory(StartupDirectory::Quarantine).is_none());
        assert_eq!(
            status.directory(StartupDirectory::Logs),
            Some(root.join("logs"))
        );
    }

    #[test]
    fn dismisses_recovery_notice_and_resolves_only_known_directories() {
        let (root, paths) = prepared_paths("directories");
        let status = state_with_paths(&paths);
        status.mark_schema_reset();
        assert!(!status.snapshot().dismissed);

        let dismissed = status.dismiss_recovery();
        assert!(dismissed.dismissed);
        assert_eq!(status.snapshot().state, StartupState::SchemaReset);

        assert_eq!(
            status.directory(StartupDirectory::Data),
            Some(paths.data_directory.clone())
        );
        assert_eq!(
            status.directory(StartupDirectory::Quarantine),
            Some(paths.database_directory.clone())
        );
        assert_eq!(
            status.directory(StartupDirectory::Logs),
            Some(paths.project.join("logs"))
        );

        let payload = serde_json::to_value(status.snapshot()).unwrap();
        assert_eq!(payload["state"], "schema-reset");
        assert_eq!(payload["recovery"]["cause"], "schema-reset");
        assert!(payload["paths"]["databasePath"].is_string());
        assert!(payload["paths"]["logsDirectory"].is_string());
        fs::remove_dir_all(root).unwrap();
    }
}
