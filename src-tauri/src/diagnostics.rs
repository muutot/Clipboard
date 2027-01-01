//! User-initiated, local-only diagnostic bundle export.
//!
//! The bundle is assembled as a ZIP and written atomically to a path the user
//! chooses. Nothing is uploaded automatically. Configuration is represented by
//! an explicit whitelist summary instead of serializing `AppConfig`, and known
//! local paths in log files are replaced with placeholders before archiving.
//! Clipboard content, credentials, tokens, password hashes, sensitive patterns,
//! custom CSS, tag rules, source mappings, and storage paths are never included.

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use zip::{ZipWriter, write::SimpleFileOptions};

use crate::{
    config::{AppConfig, SyncProvider},
    platform::{Platform, PlatformCapabilities},
    search::{SEARCH_INDEX_VERSION, SearchIndex},
    storage::{ClipboardRepository, Database, ResourceRootRole, StoragePaths},
};

pub const DIAGNOSTIC_BUNDLE_VERSION: u32 = 1;
const BUNDLE_FORMAT: &str = "clipboard-diagnostic-bundle";
const MAX_INCLUDED_LOG_BYTES: u64 = 512 * 1024;
const TRUNCATED_LOG_PREFIX: &str = "[... earlier log content truncated ...]\n";
const REDACTION_NOTICE: &str = "Local paths are replaced with placeholders. Clipboard content, credentials, tokens, passwords, sensitive patterns, custom CSS, tag rules, and source mappings are excluded.";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticBundleResult {
    pub path: String,
    pub byte_count: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BundleManifest {
    bundle_version: u32,
    format: &'static str,
    generated_at: String,
    app_version: String,
    automatic_upload: bool,
    redaction: &'static str,
    files: Vec<ManifestFile>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestFile {
    name: String,
    bytes: u64,
    sha256: String,
    truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticRuntime {
    pub app_version: String,
    pub operating_system: String,
    pub architecture: String,
    pub platform: String,
    pub capabilities: PlatformCapabilities,
}

impl DiagnosticRuntime {
    pub fn collect() -> Self {
        let info = crate::platform::runtime_info();
        Self {
            app_version: info.app_version.to_owned(),
            operating_system: info.operating_system.to_owned(),
            architecture: info.architecture.to_owned(),
            platform: Platform::detect().to_string(),
            capabilities: info.capabilities,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticStorage {
    pub item_count: u64,
    pub text_count: u64,
    pub link_count: u64,
    pub image_count: u64,
    pub image_size_bytes: u64,
    pub file_count: u64,
    pub file_size_bytes: u64,
    pub database_size_bytes: u64,
    pub uses_custom_data_directory: bool,
    pub image_cleanup_enabled: bool,
    pub file_cleanup_enabled: bool,
    pub resource_ownership_required: bool,
    pub resource_owned: bool,
    pub search_index_version: u32,
    pub search_index_rebuild_required: bool,
}

impl DiagnosticStorage {
    pub fn collect(
        database: &Database,
        paths: &StoragePaths,
        search_index: &SearchIndex,
    ) -> Result<Self, String> {
        let resource_owned = (!paths.image_marker_required
            || paths.resource_root_marker_valid(ResourceRootRole::Image))
            && (!paths.file_marker_required
                || paths.resource_root_marker_valid(ResourceRootRole::File));
        Ok(Self {
            item_count: database.item_count().map_err(|error| error.to_string())?,
            text_count: database.count_by_kind("text").unwrap_or(0),
            link_count: database.count_by_kind("link").unwrap_or(0),
            image_count: database.count_by_kind("image").unwrap_or(0),
            image_size_bytes: database.size_by_kind("image").unwrap_or(0),
            file_count: database.count_by_kind("file").unwrap_or(0),
            file_size_bytes: database.size_by_kind("file").unwrap_or(0),
            database_size_bytes: database_size(&paths.database),
            uses_custom_data_directory: paths.uses_custom_data_directory(),
            image_cleanup_enabled: paths.image_cleanup_enabled,
            file_cleanup_enabled: paths.file_cleanup_enabled,
            resource_ownership_required: paths.image_marker_required || paths.file_marker_required,
            resource_owned,
            search_index_version: SEARCH_INDEX_VERSION,
            search_index_rebuild_required: search_index.requires_full_rebuild(),
        })
    }
}

fn database_size(path: &Path) -> u64 {
    let size = |candidate: &Path| fs::metadata(candidate).map(|meta| meta.len()).unwrap_or(0);
    size(path)
        + size(&path.with_extension("sqlite3-wal"))
        + size(&path.with_extension("sqlite3-shm"))
}

fn known_or_other(value: &str, allowed: &[&str]) -> String {
    if allowed.contains(&value) {
        value.to_owned()
    } else {
        "other".to_owned()
    }
}

fn configured(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.trim().is_empty())
}

fn normalized_ocr_idle_release(value: u64) -> u64 {
    match value {
        0 | 30 | 60 | 180 | 300 | 600 | u64::MAX => value,
        _ => 600,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticConfigSummary {
    pub general: DiagnosticGeneralSummary,
    pub history: DiagnosticHistorySummary,
    pub privacy: DiagnosticPrivacySummary,
    pub permissions: DiagnosticPermissionsSummary,
    pub window: DiagnosticWindowSummary,
    pub storage: DiagnosticStorageSettings,
    pub ocr: DiagnosticOcrSummary,
    pub sync: DiagnosticSyncSummary,
    pub tags: DiagnosticRuleCountSummary,
    pub source_mapping: DiagnosticRuleCountSummary,
    pub export: DiagnosticExportSummary,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticGeneralSummary {
    pub language: String,
    pub ui_font_family: String,
    pub theme: String,
    pub custom_css_enabled: bool,
    pub font_size_base: u16,
    pub font_size_secondary: u16,
    pub font_size_tiny: u16,
    pub font_size_card_title: u16,
    pub font_size_card_preview: u16,
    pub show_secondary_text: bool,
    pub max_text_lines: u16,
    pub window_transparency: u8,
    pub window_effect: String,
    pub window_opacity_affects_text: bool,
    pub pin_copied_to_top: bool,
    pub use_recycle_bin: bool,
    pub show_toast_notifications: bool,
    pub always_on_top: bool,
    pub use_system_title_bar: bool,
    pub image_fullscreen_mode: String,
    pub viewer_backdrop_opacity: u8,
    pub float_panel_position: String,
    pub search_suggestion_mode: String,
    pub search_history_enabled: bool,
    pub clear_search_on_blur: bool,
    pub clear_search_on_blur_seconds: u32,
    pub show_settings_close_button: bool,
    pub page_size_limit: u32,
    pub search_page_size_limit: u32,
    pub search_index_sync_mode: String,
    pub update_source: String,
    pub max_text_capture_bytes: u64,
    pub log_level: String,
    pub local_api_enabled: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticHistorySummary {
    pub max_items: u32,
    pub retention_days: u32,
    pub favorites_exempt: bool,
    pub recycle_bin_days: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticPrivacySummary {
    pub local_only: bool,
    pub paused: bool,
    pub sensitive_pattern_count: usize,
    pub ignored_application_count: usize,
    pub master_password_set: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticPermissionsSummary {
    pub request_accessibility_on_demand: bool,
    pub allow_network_access: bool,
    pub start_at_login: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticWindowSummary {
    pub launch_at_startup: bool,
    pub close_to_tray: bool,
    pub single_instance: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticStorageSettings {
    pub uses_custom_data_directory: bool,
    pub custom_image_storage_path: bool,
    pub custom_file_storage_path: bool,
    pub max_file_copy_size_bytes: u64,
    pub max_screenshot_size_bytes: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticOcrSummary {
    pub engine: String,
    pub ppocr_model_variant: String,
    pub custom_models_dir: bool,
    pub custom_ppocr_model_path: bool,
    pub det_score_threshold: f32,
    pub det_box_threshold: f32,
    pub det_unclip_ratio: f32,
    pub idle_release_secs: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticSyncSummary {
    pub provider: String,
    pub endpoint_configured: bool,
    pub remote_path_configured: bool,
    pub s3_region_configured: bool,
    pub s3_bucket_configured: bool,
    pub s3_access_key_configured: bool,
    pub s3_secret_key_configured: bool,
    pub sync_password_configured: bool,
    pub allow_plaintext_upload: bool,
    pub last_sync_ms: Option<i64>,
    pub last_sync_status: Option<String>,
    pub last_sync_skipped_resources: u64,
    pub auto_sync: bool,
    pub auto_sync_interval_secs: u64,
    pub segment_max_entries: u32,
    pub resource_gc_mode: String,
    pub max_sync_image_bytes: u64,
    pub max_sync_file_bytes: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticRuleCountSummary {
    pub count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticExportSummary {
    pub auto_backup_enabled: bool,
    pub auto_backup_interval_hours: u32,
    pub auto_backup_keep_count: u32,
    pub auto_backup_directory_configured: bool,
    pub auto_backup_password_configured: bool,
    pub auto_backup_last_status: Option<String>,
}

impl DiagnosticConfigSummary {
    /// Builds a strictly whitelisted view of the persisted configuration. Any
    /// string field that is not a known enum value is reported as `other` so a
    /// hand-edited or future free-form value cannot leak into the bundle.
    pub fn from_config(config: &AppConfig) -> Self {
        let general = &config.general;
        let history = &config.history;
        let privacy = &config.privacy;
        let permissions = &config.permissions;
        let window = &config.window;
        let storage = &config.storage;
        let ocr = &config.ocr;
        let sync = &config.sync;
        Self {
            general: DiagnosticGeneralSummary {
                language: known_or_other(&general.language, &["system", "en", "zh-CN", "zh-TW"]),
                ui_font_family: known_or_other(&general.ui_font_family, &["mono", "system"]),
                theme: known_or_other(&general.theme, &["system", "dark", "light", "custom"]),
                custom_css_enabled: general.custom_css_enabled,
                font_size_base: general.font_sizes.base,
                font_size_secondary: general.font_sizes.secondary,
                font_size_tiny: general.font_sizes.tiny,
                font_size_card_title: general.font_sizes.card_title,
                font_size_card_preview: general.font_sizes.card_preview,
                show_secondary_text: general.display.show_secondary_text,
                max_text_lines: general.display.max_text_lines,
                window_transparency: general.window_transparency,
                window_effect: known_or_other(&general.window_effect, &["off", "acrylic", "mica"]),
                window_opacity_affects_text: general.window_opacity_affects_text,
                pin_copied_to_top: general.pin_copied_to_top,
                use_recycle_bin: general.use_recycle_bin,
                show_toast_notifications: general.show_toast_notifications,
                always_on_top: general.always_on_top,
                use_system_title_bar: general.use_system_title_bar,
                image_fullscreen_mode: known_or_other(
                    &general.image_fullscreen_mode,
                    &["overlay", "desktop"],
                ),
                viewer_backdrop_opacity: general.viewer_backdrop_opacity,
                float_panel_position: known_or_other(
                    &general.float_panel_position,
                    &["topLeft", "topRight", "bottomLeft", "bottomRight", "center"],
                ),
                search_suggestion_mode: known_or_other(
                    &general.search_suggestion_mode,
                    &["off", "panel", "inline"],
                ),
                search_history_enabled: general.search_history_enabled,
                clear_search_on_blur: general.clear_search_on_blur,
                clear_search_on_blur_seconds: general.clear_search_on_blur_seconds,
                show_settings_close_button: general.show_settings_close_button,
                page_size_limit: general.page_size_limit,
                search_page_size_limit: general.search_page_size_limit,
                search_index_sync_mode: known_or_other(
                    &general.search_index_sync_mode,
                    &["lazy", "background"],
                ),
                update_source: known_or_other(&general.update_source, &["github", "gitcode"]),
                max_text_capture_bytes: general.max_text_capture_bytes,
                log_level: crate::logging::LogLevel::from_str_lossy(&general.log_level)
                    .as_str()
                    .to_owned(),
                local_api_enabled: general.local_api_enabled,
            },
            history: DiagnosticHistorySummary {
                max_items: history.max_items,
                retention_days: history.retention_days,
                favorites_exempt: history.favorites_exempt,
                recycle_bin_days: history.recycle_bin_days,
            },
            privacy: DiagnosticPrivacySummary {
                local_only: privacy.local_only,
                paused: privacy.paused,
                sensitive_pattern_count: privacy.sensitive_patterns.len(),
                ignored_application_count: privacy.ignored_applications.len(),
                master_password_set: privacy.master_password_hash.is_some(),
            },
            permissions: DiagnosticPermissionsSummary {
                request_accessibility_on_demand: permissions.request_accessibility_on_demand,
                allow_network_access: permissions.allow_network_access,
                start_at_login: permissions.start_at_login,
            },
            window: DiagnosticWindowSummary {
                launch_at_startup: window.launch_at_startup,
                close_to_tray: window.close_to_tray,
                single_instance: window.single_instance,
            },
            storage: DiagnosticStorageSettings {
                uses_custom_data_directory: storage.data_directory.is_some(),
                custom_image_storage_path: storage.image_storage_path.is_some(),
                custom_file_storage_path: storage.file_storage_path.is_some(),
                max_file_copy_size_bytes: storage.max_file_copy_size_bytes,
                max_screenshot_size_bytes: storage.max_screenshot_size_bytes,
            },
            ocr: DiagnosticOcrSummary {
                engine: known_or_other(&ocr.engine, &["ppocr", "tesseract", "none"]),
                ppocr_model_variant: known_or_other(
                    &ocr.ppocr_model_variant,
                    &["tiny", "small", "medium", "large"],
                ),
                custom_models_dir: ocr.models_dir.is_some(),
                custom_ppocr_model_path: configured(ocr.ppocr_model_path.as_deref()),
                det_score_threshold: ocr.det_score_threshold.clamp(0.0, 1.0),
                det_box_threshold: ocr.det_box_threshold.clamp(0.0, 1.0),
                det_unclip_ratio: ocr.det_unclip_ratio.clamp(0.0, 10.0),
                idle_release_secs: normalized_ocr_idle_release(ocr.idle_release_secs),
            },
            sync: DiagnosticSyncSummary {
                provider: match sync.provider {
                    SyncProvider::S3 => "s3".to_owned(),
                    SyncProvider::Off => "off".to_owned(),
                },
                endpoint_configured: configured(sync.endpoint.as_deref()),
                remote_path_configured: configured(sync.remote_path.as_deref()),
                s3_region_configured: configured(sync.s3_region.as_deref()),
                s3_bucket_configured: configured(sync.s3_bucket.as_deref()),
                s3_access_key_configured: configured(sync.s3_access_key.as_deref()),
                s3_secret_key_configured: configured(sync.s3_secret_key.as_deref()),
                sync_password_configured: configured(sync.sync_password.as_deref()),
                allow_plaintext_upload: sync.allow_plaintext_upload,
                last_sync_ms: sync.last_sync_ms,
                last_sync_status: sync.last_sync_status.as_deref().map(|status| {
                    known_or_other(status, &["success", "partial", "cancelled", "failed"])
                }),
                last_sync_skipped_resources: sync.last_sync_skipped_resources,
                auto_sync: sync.auto_sync,
                auto_sync_interval_secs: sync.auto_sync_interval_secs,
                segment_max_entries: sync.segment_max_entries,
                resource_gc_mode: known_or_other(
                    &sync.resource_gc_mode,
                    &["off", "referenceScan", "manifest"],
                ),
                max_sync_image_bytes: sync.max_sync_image_bytes,
                max_sync_file_bytes: sync.max_sync_file_bytes,
            },
            tags: DiagnosticRuleCountSummary {
                count: config.tags.auto_tag_rules.len(),
            },
            source_mapping: DiagnosticRuleCountSummary {
                count: config.source_mapping.rules.len(),
            },
            export: DiagnosticExportSummary {
                auto_backup_enabled: config.export.auto_backup.enabled,
                auto_backup_interval_hours: crate::config::normalize_auto_backup_interval_hours(
                    config.export.auto_backup.interval_hours,
                ),
                auto_backup_keep_count: config.export.auto_backup.keep_count.clamp(
                    crate::config::AUTO_BACKUP_MIN_KEEP_COUNT,
                    crate::config::AUTO_BACKUP_MAX_KEEP_COUNT,
                ),
                auto_backup_directory_configured: configured(
                    config.export.auto_backup.directory.as_deref(),
                ),
                auto_backup_password_configured: configured(
                    config.export.auto_backup.password.as_deref(),
                ),
                auto_backup_last_status: config
                    .export
                    .auto_backup
                    .last_status
                    .as_deref()
                    .map(|status| known_or_other(status, &["success", "failed"])),
            },
        }
    }
}

/// Ordered path replacements applied to archived log text. Longer paths are
/// replaced first so a specific resource directory wins over its parent.
#[derive(Debug, Clone, Default)]
pub struct RedactionPaths {
    replacements: Vec<(String, &'static str)>,
}

impl RedactionPaths {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn for_application(
        paths: &StoragePaths,
        config_path: &Path,
        keyboard_config_path: &Path,
    ) -> Self {
        let mut redactor = Self::new();
        redactor = redactor
            .with_path(&paths.database, "<database>")
            .with_path(&paths.database_directory, "<database-dir>")
            .with_path(&paths.search_index, "<search-index>")
            .with_path(&paths.images, "<images>")
            .with_path(&paths.previews, "<previews>")
            .with_path(&paths.files, "<files>")
            .with_path(&paths.storage, "<storage>")
            .with_path(&paths.data_directory, "<data-directory>")
            .with_path(&paths.project, "<app-project>")
            .with_path(config_path, "<config>")
            .with_path(keyboard_config_path, "<keyboard-config>");
        if let Ok(executable) = std::env::current_exe() {
            redactor = redactor.with_path(&executable, "<executable>");
            if let Some(directory) = executable.parent() {
                redactor = redactor.with_path(directory, "<install-dir>");
            }
        }
        for (variable, placeholder) in [
            ("USERPROFILE", "<home>"),
            ("HOME", "<home>"),
            ("APPDATA", "<appdata>"),
            ("LOCALAPPDATA", "<localappdata>"),
            ("TEMP", "<temp>"),
            ("TMP", "<temp>"),
        ] {
            if let Some(value) = std::env::var_os(variable) {
                redactor = redactor.with_path(Path::new(&value), placeholder);
            }
        }
        if let (Some(drive), Some(home)) =
            (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH"))
        {
            redactor = redactor.with_path(&PathBuf::from(drive).join(home), "<home>");
        }
        redactor.with_path(&std::env::temp_dir(), "<temp>")
    }

    pub fn with_path(mut self, path: &Path, placeholder: &'static str) -> Self {
        for variant in path_variants(path) {
            if is_safe_redaction_path(&variant)
                && !self
                    .replacements
                    .iter()
                    .any(|(existing, _)| existing == &variant)
            {
                self.replacements.push((variant, placeholder));
            }
        }
        self.replacements
            .sort_by_key(|left| std::cmp::Reverse(left.0.len()));
        self
    }

    pub fn redact(&self, text: &str) -> String {
        let mut redacted = text.to_owned();
        for (needle, placeholder) in &self.replacements {
            if redacted.contains(needle) {
                redacted = redacted.replace(needle, placeholder);
            }
        }
        redacted
    }
}

fn path_variants(path: &Path) -> Vec<String> {
    let mut variants = Vec::new();
    let mut push = |value: String| {
        if !value.is_empty() && !variants.contains(&value) {
            variants.push(value);
        }
    };
    let mut add_raw = |raw: String| {
        push(raw.clone());
        let trimmed = raw.trim_end_matches(['\\', '/']).to_owned();
        push(trimmed.clone());
        let forward = raw.replace('\\', "/");
        push(forward.clone());
        push(forward.trim_end_matches('/').to_owned());
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            push(stripped.to_owned());
            push(stripped.replace('\\', "/"));
        }
        if let Some(stripped) = trimmed.strip_prefix(r"\\?\") {
            push(stripped.to_owned());
            push(stripped.replace('\\', "/"));
        }
    };
    add_raw(path.to_string_lossy().into_owned());
    if let Ok(canonical) = fs::canonicalize(path) {
        add_raw(canonical.to_string_lossy().into_owned());
    }
    variants
}

fn is_safe_redaction_path(path: &str) -> bool {
    let trimmed = path.trim_end_matches(['\\', '/']);
    !trimmed.is_empty() && trimmed != "/" && !trimmed.ends_with(':') && trimmed.len() >= 4
}

pub struct DiagnosticBundleInput {
    pub generated_at: String,
    pub runtime: DiagnosticRuntime,
    pub config: DiagnosticConfigSummary,
    pub storage: DiagnosticStorage,
    pub redactor: RedactionPaths,
    pub logs: Vec<(&'static str, PathBuf)>,
}

struct PreparedLog {
    name: &'static str,
    bytes: Vec<u8>,
    truncated: bool,
}

fn prepare_log(name: &'static str, path: &Path, redactor: &RedactionPaths) -> Option<PreparedLog> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let length = metadata.len();
    let truncated = length > MAX_INCLUDED_LOG_BYTES;
    let start = length.saturating_sub(MAX_INCLUDED_LOG_BYTES);
    let mut file = File::open(path).ok()?;
    if start > 0 {
        file.seek(SeekFrom::Start(start)).ok()?;
    }
    let mut bytes = Vec::new();
    file.take(MAX_INCLUDED_LOG_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    if truncated && start > 0 {
        // Drop the partial first line created by seeking into the middle of a
        // log file; keep the first complete line after it.
        if let Some(newline) = bytes.iter().position(|byte| *byte == b'\n') {
            bytes.drain(..=newline);
        }
    }
    let mut content = redactor.redact(&String::from_utf8_lossy(&bytes));
    if truncated {
        content.insert_str(0, TRUNCATED_LOG_PREFIX);
    }
    Some(PreparedLog {
        name,
        bytes: content.into_bytes(),
        truncated,
    })
}

fn json_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(value).map_err(|error| error.to_string())
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn export_bundle(
    path: &Path,
    input: &DiagnosticBundleInput,
) -> Result<DiagnosticBundleResult, String> {
    let runtime_bytes = json_bytes(&input.runtime)?;
    let config_bytes = json_bytes(&input.config)?;
    let storage_bytes = json_bytes(&input.storage)?;
    let mut entries: Vec<(String, Vec<u8>, bool)> = vec![
        ("runtime.json".to_owned(), runtime_bytes, false),
        ("config-summary.json".to_owned(), config_bytes, false),
        ("storage.json".to_owned(), storage_bytes, false),
    ];
    for (name, log_path) in &input.logs {
        if let Some(log) = prepare_log(name, log_path, &input.redactor) {
            entries.push((log.name.to_owned(), log.bytes, log.truncated));
        }
    }
    let manifest = BundleManifest {
        bundle_version: DIAGNOSTIC_BUNDLE_VERSION,
        format: BUNDLE_FORMAT,
        generated_at: input.generated_at.clone(),
        app_version: input.runtime.app_version.clone(),
        automatic_upload: false,
        redaction: REDACTION_NOTICE,
        files: entries
            .iter()
            .map(|(name, bytes, truncated)| ManifestFile {
                name: name.clone(),
                bytes: bytes.len() as u64,
                sha256: sha256_hex(bytes),
                truncated: *truncated,
            })
            .collect(),
    };
    let manifest_bytes = json_bytes(&manifest)?;
    let byte_count = write_zip_atomic(path, &manifest_bytes, &entries)?;
    Ok(DiagnosticBundleResult {
        path: path.to_string_lossy().into_owned(),
        byte_count,
    })
}

fn write_zip_atomic(
    path: &Path,
    manifest: &[u8],
    entries: &[(String, Vec<u8>, bool)],
) -> Result<u64, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = parent.join(format!(
        ".clipboard-diagnostics-{}-{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> Result<u64, String> {
        let file = OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| error.to_string())?;
        let mut zip = ZipWriter::new(file);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("manifest.json", options)
            .map_err(|error| error.to_string())?;
        zip.write_all(manifest).map_err(|error| error.to_string())?;
        for (name, bytes, _) in entries {
            zip.start_file(name.as_str(), options)
                .map_err(|error| error.to_string())?;
            zip.write_all(bytes).map_err(|error| error.to_string())?;
        }
        let file = zip.finish().map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        file.metadata()
            .map(|metadata| metadata.len())
            .map_err(|error| error.to_string())
    })();
    let result = result.and_then(|size| {
        crate::storage::replace_file(&temporary, path)
            .map(|()| size)
            .map_err(|error| error.to_string())
    });
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;
    use zip::ZipArchive;

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "clipboard-diagnostics-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn read_zip(path: &Path) -> HashMap<String, Vec<u8>> {
        let mut archive = ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut entries = HashMap::new();
        for index in 0..archive.len() {
            let mut file = archive.by_index(index).unwrap();
            let name = file.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            entries.insert(name, bytes);
        }
        entries
    }

    fn sample_storage() -> DiagnosticStorage {
        DiagnosticStorage {
            item_count: 4,
            text_count: 1,
            link_count: 1,
            image_count: 1,
            image_size_bytes: 100,
            file_count: 1,
            file_size_bytes: 200,
            database_size_bytes: 4096,
            uses_custom_data_directory: false,
            image_cleanup_enabled: true,
            file_cleanup_enabled: true,
            resource_ownership_required: false,
            resource_owned: true,
            search_index_version: SEARCH_INDEX_VERSION,
            search_index_rebuild_required: false,
        }
    }

    fn sample_runtime() -> DiagnosticRuntime {
        DiagnosticRuntime {
            app_version: "1.2.3".to_owned(),
            operating_system: "windows".to_owned(),
            architecture: "x86_64".to_owned(),
            platform: "Windows".to_owned(),
            capabilities: crate::platform::PlatformCapabilities {
                clipboard_monitoring: true,
                global_shortcut: true,
                quick_paste: true,
                system_tray: true,
                requires_accessibility_permission: false,
            },
        }
    }

    #[test]
    fn config_summary_excludes_secrets_paths_and_user_rules() {
        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        value["general"]["customCss"] = json!("CUSTOM_CSS_SENTINEL");
        value["general"]["customCssEnabled"] = json!(true);
        value["general"]["theme"] = json!("THEME_SENTINEL");
        value["general"]["windowEffect"] = json!("EFFECT_SENTINEL");
        value["general"]["uiFontFamily"] = json!("FONT_SENTINEL");
        value["general"]["imageFullscreenMode"] = json!("FULLSCREEN_SENTINEL");
        value["general"]["floatPanelPosition"] = json!("FLOAT_SENTINEL");
        value["general"]["searchSuggestionMode"] = json!("SUGGEST_SENTINEL");
        value["general"]["searchIndexSyncMode"] = json!("SYNC_MODE_SENTINEL");
        value["general"]["updateSource"] = json!("UPDATE_SENTINEL");
        value["general"]["logLevel"] = json!("LOG_SENTINEL");
        value["general"]["language"] = json!("LANG_SENTINEL");
        value["general"]["pageSizeLimit"] = json!(1234);
        value["general"]["localApiEnabled"] = json!(false);
        value["general"]["unknownSecret"] = json!("GENERAL_EXTRA_SENTINEL");
        value["storage"]["dataDirectory"] = json!(r"C:\Users\secret\DATA_DIR_SENTINEL");
        value["storage"]["imageStoragePath"] = json!("/secret/IMAGE_PATH_SENTINEL");
        value["storage"]["fileStoragePath"] = json!("/secret/FILE_PATH_SENTINEL");
        value["privacy"]["sensitivePatterns"] = json!(["SENSITIVE_PATTERN_SENTINEL"]);
        value["privacy"]["ignoredApplications"] = json!(["IGNORED_APP_SENTINEL"]);
        value["privacy"]["masterPasswordHash"] = json!("MASTER_HASH_SENTINEL");
        value["sync"]["provider"] = json!("s3");
        value["sync"]["endpoint"] = json!("https://ENDPOINT_SENTINEL.example");
        value["sync"]["remotePath"] = json!("REMOTE_PATH_SENTINEL");
        value["sync"]["s3Bucket"] = json!("BUCKET_SENTINEL");
        value["sync"]["s3AccessKey"] = json!("ACCESS_KEY_SENTINEL");
        value["sync"]["s3SecretKey"] = json!("SECRET_KEY_SENTINEL");
        value["sync"]["syncPassword"] = json!("SYNC_PASSWORD_SENTINEL");
        value["sync"]["lastSyncStatus"] = json!("LAST_STATUS_SENTINEL");
        value["ocr"]["modelsDir"] = json!("/secret/MODELS_DIR_SENTINEL");
        value["ocr"]["ppocrModelPath"] = json!("/secret/PPOCR_PATH_SENTINEL");
        value["ocr"]["tesseractLanguages"] = json!("TESSERACT_LANG_SENTINEL");
        value["ocr"]["engine"] = json!("OCR_ENGINE_SENTINEL");
        value["ocr"]["ppocrModelVariant"] = json!("VARIANT_SENTINEL");
        value["export"]["scheduleAutoExport"] = json!("EXPORT_SCHEDULE_SENTINEL");
        value["export"]["autoBackup"]["enabled"] = json!(true);
        value["export"]["autoBackup"]["directory"] =
            json!(r"C:\Users\secret\AUTO_BACKUP_DIR_SENTINEL");
        value["export"]["autoBackup"]["password"] = json!("AUTO_BACKUP_PASSWORD_SENTINEL");
        value["export"]["autoBackup"]["lastPath"] = json!("/secret/AUTO_BACKUP_PATH_SENTINEL");
        value["export"]["autoBackup"]["lastError"] = json!("AUTO_BACKUP_ERROR_SENTINEL");
        value["export"]["autoBackup"]["lastStatus"] = json!("AUTO_BACKUP_STATUS_SENTINEL");
        value["tags"]["autoTagRules"] = json!([{
            "pattern": "TAG_PATTERN_SENTINEL",
            "tag": "TAG_SENTINEL",
            "sourceApp": "APP_SENTINEL"
        }]);
        value["sourceMapping"]["rules"] = json!([{
            "domain": "DOMAIN_SENTINEL",
            "titleKeyword": "TITLE_SENTINEL",
            "name": "NAME_SENTINEL"
        }]);
        value["extraUnknown"] = json!("TOP_EXTRA_SENTINEL");
        let config: AppConfig = serde_json::from_value(value).unwrap();

        let summary = DiagnosticConfigSummary::from_config(&config);
        let text = serde_json::to_string_pretty(&summary).unwrap();
        for sentinel in [
            "CUSTOM_CSS_SENTINEL",
            "THEME_SENTINEL",
            "EFFECT_SENTINEL",
            "FONT_SENTINEL",
            "FULLSCREEN_SENTINEL",
            "FLOAT_SENTINEL",
            "SUGGEST_SENTINEL",
            "SYNC_MODE_SENTINEL",
            "UPDATE_SENTINEL",
            "LOG_SENTINEL",
            "LANG_SENTINEL",
            "GENERAL_EXTRA_SENTINEL",
            "DATA_DIR_SENTINEL",
            "IMAGE_PATH_SENTINEL",
            "FILE_PATH_SENTINEL",
            "SENSITIVE_PATTERN_SENTINEL",
            "IGNORED_APP_SENTINEL",
            "MASTER_HASH_SENTINEL",
            "ENDPOINT_SENTINEL",
            "REMOTE_PATH_SENTINEL",
            "BUCKET_SENTINEL",
            "ACCESS_KEY_SENTINEL",
            "SECRET_KEY_SENTINEL",
            "SYNC_PASSWORD_SENTINEL",
            "LAST_STATUS_SENTINEL",
            "MODELS_DIR_SENTINEL",
            "PPOCR_PATH_SENTINEL",
            "TESSERACT_LANG_SENTINEL",
            "OCR_ENGINE_SENTINEL",
            "VARIANT_SENTINEL",
            "EXPORT_SCHEDULE_SENTINEL",
            "AUTO_BACKUP_DIR_SENTINEL",
            "AUTO_BACKUP_PASSWORD_SENTINEL",
            "AUTO_BACKUP_PATH_SENTINEL",
            "AUTO_BACKUP_ERROR_SENTINEL",
            "AUTO_BACKUP_STATUS_SENTINEL",
            "TAG_PATTERN_SENTINEL",
            "TAG_SENTINEL",
            "APP_SENTINEL",
            "DOMAIN_SENTINEL",
            "TITLE_SENTINEL",
            "NAME_SENTINEL",
            "TOP_EXTRA_SENTINEL",
        ] {
            assert!(!text.contains(sentinel), "{sentinel} leaked into {text}");
        }
        assert!(text.contains("\"pageSizeLimit\": 1234"));
        assert!(text.contains("\"customCssEnabled\": true"));
        assert!(text.contains("\"sensitivePatternCount\": 1"));
        assert!(text.contains("\"ignoredApplicationCount\": 1"));
        assert!(text.contains("\"masterPasswordSet\": true"));
        assert!(text.contains("\"provider\": \"s3\""));
        assert!(text.contains("\"endpointConfigured\": true"));
        assert!(text.contains("\"s3SecretKeyConfigured\": true"));
        assert!(text.contains("\"syncPasswordConfigured\": true"));
        assert!(text.contains("\"count\": 1"));
        assert!(text.contains("\"theme\": \"other\""));
        assert!(text.contains("\"logLevel\": \"info\""));
        assert!(text.contains("\"autoBackupEnabled\": true"));
        assert!(text.contains("\"autoBackupDirectoryConfigured\": true"));
        assert!(text.contains("\"autoBackupPasswordConfigured\": true"));
        assert!(text.contains("\"autoBackupLastStatus\": \"other\""));
        assert!(text.contains("\"autoBackupIntervalHours\": 24"));
        assert!(text.contains("\"autoBackupKeepCount\": 3"));
    }

    #[test]
    fn runtime_info_omits_executable_path() {
        let runtime = DiagnosticRuntime::collect();
        let text = serde_json::to_string(&runtime).unwrap();
        assert!(!text.contains("executablePath"));
        assert!(text.contains(&format!("\"appVersion\":\"{}\"", env!("CARGO_PKG_VERSION"))));
        if let Ok(executable) = std::env::current_exe() {
            let display = executable.to_string_lossy();
            assert!(!text.contains(display.as_ref()));
        }
    }

    #[test]
    fn redaction_prefers_specific_paths_and_handles_both_separators() {
        let root = temp_root("redaction");
        let project = root.join("project");
        let images = project.join("data").join("images");
        fs::create_dir_all(&images).unwrap();
        let redactor = RedactionPaths::new()
            .with_path(&project, "<app-project>")
            .with_path(&images, "<images>");
        let slash_images = images.to_string_lossy().replace('\\', "/");
        let text = format!(
            "image={} slash={} project={}",
            images.join("shot.png").display(),
            slash_images,
            project.display()
        );
        let redacted = redactor.redact(&text);
        assert!(redacted.contains("<images>/shot.png") || redacted.contains("<images>\\shot.png"));
        assert!(redacted.contains("slash=<images>"));
        assert!(redacted.contains("project=<app-project>"));
        assert!(!redacted.contains(&root.to_string_lossy().into_owned()));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn bundle_includes_expected_files_and_never_leaks_paths_or_secrets() {
        let root = temp_root("bundle");
        let project = root.join("project");
        let data = project.join("data");
        let storage = data.join("storage");
        let images = storage.join("images");
        let previews = images.join("previews");
        let files = storage.join("files");
        let database_directory = data.join("database");
        let database = database_directory.join("clipboard.sqlite3");
        let search_index = data.join("search-index");
        for directory in [&previews, &files, &database_directory, &search_index] {
            fs::create_dir_all(directory).unwrap();
        }
        let config_path = project.join("conf").join("conf.json");
        let keyboard_path = project.join("conf").join("keyboard.json");
        let paths = StoragePaths {
            project: project.clone(),
            data_directory: data.clone(),
            storage: storage.clone(),
            images: images.clone(),
            previews: previews.clone(),
            files: files.clone(),
            database_directory: database_directory.clone(),
            database: database.clone(),
            search_index: search_index.clone(),
            image_cleanup_enabled: true,
            file_cleanup_enabled: true,
            image_marker_required: false,
            file_marker_required: false,
        };
        let log_path = root.join("clipboard.log");
        let slash_images = images.to_string_lossy().replace('\\', "/");
        let log = format!(
            "[INFO] image saved at {}\n[WARN] config {}\n[DEBUG] slash {}\n[INFO] plain line\n",
            images.join("shot.png").display(),
            config_path.display(),
            slash_images
        );
        fs::write(&log_path, log).unwrap();

        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        value["privacy"]["sensitivePatterns"] = json!(["BUNDLE_SECRET_SENTINEL"]);
        value["general"]["customCss"] = json!("BUNDLE_CSS_SENTINEL");
        value["sync"]["syncPassword"] = json!("BUNDLE_SYNC_PASSWORD_SENTINEL");
        let config: AppConfig = serde_json::from_value(value).unwrap();
        let input = DiagnosticBundleInput {
            generated_at: "2026-12-28T00:00:00Z".to_owned(),
            runtime: sample_runtime(),
            config: DiagnosticConfigSummary::from_config(&config),
            storage: sample_storage(),
            redactor: RedactionPaths::for_application(&paths, &config_path, &keyboard_path),
            logs: vec![("logs/clipboard.log", log_path.clone())],
        };
        let output = root.join("diagnostics.zip");
        let result = export_bundle(&output, &input).unwrap();
        assert_eq!(result.path, output.to_string_lossy());
        assert!(result.byte_count > 0);
        assert!(output.is_file());

        let entries = read_zip(&output);
        assert!(entries.contains_key("manifest.json"));
        assert!(entries.contains_key("runtime.json"));
        assert!(entries.contains_key("config-summary.json"));
        assert!(entries.contains_key("storage.json"));
        assert!(entries.contains_key("logs/clipboard.log"));

        let manifest: serde_json::Value =
            serde_json::from_slice(entries.get("manifest.json").unwrap()).unwrap();
        assert_eq!(manifest["bundleVersion"], 1);
        assert_eq!(manifest["format"], "clipboard-diagnostic-bundle");
        assert_eq!(manifest["automaticUpload"], false);
        assert_eq!(manifest["generatedAt"], "2026-12-28T00:00:00Z");
        assert_eq!(manifest["appVersion"], "1.2.3");
        let files = manifest["files"].as_array().unwrap();
        assert_eq!(files.len(), 4);
        let log_entry = files
            .iter()
            .find(|entry| entry["name"] == "logs/clipboard.log")
            .unwrap();
        assert_eq!(log_entry["truncated"], false);
        assert_eq!(
            log_entry["sha256"],
            sha256_hex(entries.get("logs/clipboard.log").unwrap())
        );

        let log_text =
            String::from_utf8(entries.get("logs/clipboard.log").unwrap().clone()).unwrap();
        assert!(log_text.contains("<images>"));
        assert!(log_text.contains("<config>"));
        assert!(log_text.contains("plain line"));
        assert!(!log_text.contains(&root.to_string_lossy().into_owned()));

        for bytes in entries.values() {
            let text = String::from_utf8_lossy(bytes);
            for forbidden in [
                root.to_string_lossy().as_ref(),
                "BUNDLE_SECRET_SENTINEL",
                "BUNDLE_CSS_SENTINEL",
                "BUNDLE_SYNC_PASSWORD_SENTINEL",
                "executablePath",
            ] {
                assert!(!text.contains(forbidden), "{forbidden} leaked into bundle");
            }
        }
        let leftovers: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temporary files left behind: {leftovers:?}"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_and_oversized_logs_are_tolerated() {
        let root = temp_root("logs");
        let oversized = root.join("clipboard.log");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"OLD_SENTINEL\n");
        while (bytes.len() as u64) < MAX_INCLUDED_LOG_BYTES + 16 * 1024 {
            bytes.extend_from_slice(b"[INFO] repeated diagnostic line for size\n");
        }
        bytes.extend_from_slice(b"TAIL_SENTINEL\n");
        fs::write(&oversized, bytes).unwrap();

        let input = DiagnosticBundleInput {
            generated_at: "2026-12-28T00:00:00Z".to_owned(),
            runtime: sample_runtime(),
            config: DiagnosticConfigSummary::from_config(&AppConfig::default()),
            storage: sample_storage(),
            redactor: RedactionPaths::new(),
            logs: vec![
                ("logs/clipboard.log", oversized),
                ("logs/clipboard.log.old", root.join("missing.log")),
            ],
        };
        let output = root.join("diagnostics.zip");
        export_bundle(&output, &input).unwrap();
        let entries = read_zip(&output);
        assert!(entries.contains_key("logs/clipboard.log"));
        assert!(!entries.contains_key("logs/clipboard.log.old"));
        let log_text =
            String::from_utf8(entries.get("logs/clipboard.log").unwrap().clone()).unwrap();
        assert!(log_text.starts_with(TRUNCATED_LOG_PREFIX));
        assert!(log_text.contains("TAIL_SENTINEL"));
        assert!(!log_text.contains("OLD_SENTINEL"));
        assert!(log_text.len() <= MAX_INCLUDED_LOG_BYTES as usize + TRUNCATED_LOG_PREFIX.len());
        let manifest: serde_json::Value =
            serde_json::from_slice(entries.get("manifest.json").unwrap()).unwrap();
        let log_entry = manifest["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "logs/clipboard.log")
            .unwrap();
        assert_eq!(log_entry["truncated"], true);

        let no_logs = DiagnosticBundleInput {
            generated_at: "2026-12-28T00:00:00Z".to_owned(),
            runtime: sample_runtime(),
            config: DiagnosticConfigSummary::from_config(&AppConfig::default()),
            storage: sample_storage(),
            redactor: RedactionPaths::new(),
            logs: vec![("logs/clipboard.log", root.join("absent.log"))],
        };
        let no_logs_output = root.join("no-logs.zip");
        export_bundle(&no_logs_output, &no_logs).unwrap();
        let entries = read_zip(&no_logs_output);
        assert!(!entries.keys().any(|name| name.starts_with("logs/")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_output_cleans_up_temporary_file() {
        let root = temp_root("failure");
        let target = root.join("existing-directory");
        fs::create_dir(&target).unwrap();
        let input = DiagnosticBundleInput {
            generated_at: "2026-12-28T00:00:00Z".to_owned(),
            runtime: sample_runtime(),
            config: DiagnosticConfigSummary::from_config(&AppConfig::default()),
            storage: sample_storage(),
            redactor: RedactionPaths::new(),
            logs: Vec::new(),
        };
        let result = export_bundle(&target, &input);
        assert!(result.is_err());
        assert!(target.is_dir());
        let leftovers: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temporary files left behind: {leftovers:?}"
        );
        let _ = fs::remove_dir_all(root);
    }
}
