pub mod misc;
mod paste_batch;
mod paste_error;
pub use paste_batch::{begin_paste_batch, end_paste_batch, validate_paste_batch};
pub use paste_error::PasteDeliveryError;
mod privacy_auto_clear;
pub mod settings;
pub mod storage;

use serde::{Deserialize, Serialize};

use crate::config::{AutoBackupConfig, GeneralConfig};
use crate::storage::KindStorageStats;

pub use misc::*;
pub use privacy_auto_clear::ClipboardAutoClearWorker;
pub use settings::*;
pub use storage::*;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageStatus {
    item_count: u64,
    image_count: u64,
    image_size_bytes: u64,
    file_count: u64,
    file_size_bytes: u64,
    text_count: u64,
    link_count: u64,
    project_path: String,
    config_path: String,
    keyboard_config_path: String,
    data_directory_path: String,
    uses_custom_data_directory: bool,
    storage_path: String,
    icons_dir: String,
    database_path: String,
    database_size_bytes: u64,
    files_path: String,
    image_path: String,
    image_cleanup_enabled: bool,
    file_cleanup_enabled: bool,
    resource_ownership_required: bool,
    resource_owned: bool,
    search_index_path: String,
    search_index_size_bytes: u64,
    search_index_version: u32,
    search_index_rebuild_required: bool,
    disk_total_bytes: Option<u64>,
    disk_available_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageKindStats {
    item_count: u64,
    size_bytes: u64,
}

impl From<KindStorageStats> for StorageKindStats {
    fn from(stats: KindStorageStats) -> Self {
        Self {
            item_count: stats.item_count,
            size_bytes: stats.size_bytes,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageDirectoryUpdate {
    data_directory_path: String,
    storage_path: String,
    restart_required: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceStorageUpdate {
    image_storage_path: String,
    file_storage_path: String,
    restart_required: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiscoveredApplication {
    name: String,
    icon_path: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationFilterSettings {
    discovered_applications: Vec<String>,
    discovered_applications_with_icons: Vec<DiscoveredApplication>,
    ignored_applications: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowConfigInfo {
    launch_at_startup: bool,
    close_to_tray: bool,
    single_instance: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoBackupConfigInfo {
    enabled: bool,
    interval_hours: u32,
    directory: Option<String>,
    keep_count: u32,
    has_password: bool,
    last_run_ms: Option<i64>,
    last_status: Option<String>,
    last_path: Option<String>,
    last_error: Option<String>,
    next_run_ms: Option<i64>,
}

impl AutoBackupConfigInfo {
    /// Projects the decrypted in-memory configuration into the write-only
    /// frontend view: the password itself never crosses IPC.
    pub fn from_config(config: &AutoBackupConfig, now_ms: i64) -> Self {
        let config = config.normalized();
        Self {
            enabled: config.enabled,
            interval_hours: config.interval_hours,
            directory: config.directory.clone(),
            keep_count: config.keep_count,
            has_password: config
                .password
                .as_deref()
                .is_some_and(|value| !value.is_empty()),
            last_run_ms: config.last_run_ms,
            last_status: config.last_status.clone(),
            last_path: config.last_path.clone(),
            last_error: config.last_error.clone(),
            next_run_ms: config.next_run_ms(now_ms),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportConfigInfo {
    auto_backup: AutoBackupConfigInfo,
}

impl ExportConfigInfo {
    pub fn from_config(config: &AutoBackupConfig, now_ms: i64) -> Self {
        Self {
            auto_backup: AutoBackupConfigInfo::from_config(config, now_ms),
        }
    }
}

/// Settings-panel update for the scheduled local encrypted backup. The
/// password is write-only: `None`/blank keeps the stored password, and any
/// other value replaces it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportConfigUpdate {
    pub enabled: bool,
    pub interval_hours: u32,
    pub directory: Option<String>,
    pub keep_count: u32,
    #[serde(default)]
    pub password: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneralSettingsInfo {
    settings: GeneralConfig,
    legacy_migration_required: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryConfigInfo {
    max_items: u32,
    retention_days: u32,
    recycle_bin_days: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageConfigInfo {
    max_file_copy_size_bytes: u64,
    max_screenshot_size_bytes: u64,
    image_storage_path: Option<String>,
    file_storage_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyPauseState {
    pub paused: bool,
    pub pause_until_ms: Option<u64>,
    pub skip_next_capture: bool,
}

impl From<crate::privacy::PauseSnapshot> for PrivacyPauseState {
    fn from(snapshot: crate::privacy::PauseSnapshot) -> Self {
        Self {
            paused: snapshot.paused,
            pause_until_ms: snapshot.pause_until_ms,
            skip_next_capture: snapshot.skip_next_capture,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyStatus {
    pub paused: bool,
    pub pause_until_ms: Option<u64>,
    pub skip_next_capture: bool,
    pub master_password_hash_set: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacySettings {
    pub paused: bool,
    pub local_only: bool,
    pub sensitive_patterns: Vec<String>,
    pub auto_clear_clipboard_minutes: u32,
}
