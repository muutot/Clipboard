use std::collections::BTreeMap;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::geometry::WindowPosition;

use super::saved_searches::SavedSearch;

pub(crate) const CONFIG_DIRECTORY_NAME: &str = "conf";
pub(crate) const CONFIG_FILE_NAME: &str = "conf.json";

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppConfig {
    pub storage: StorageConfig,
    pub history: HistoryConfig,
    pub privacy: PrivacyConfig,
    pub permissions: PermissionConfig,
    pub window: WindowConfig,
    pub general: GeneralConfig,
    pub export: ExportConfig,
    pub ocr: OcrConfig,
    pub sync: SyncConfig,
    pub tags: TagsConfig,
    pub source_mapping: SourceMappingConfig,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FontSizeConfig {
    pub base: u16,
    pub secondary: u16,
    pub tiny: u16,
    pub card_title: u16,
    pub card_preview: u16,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for FontSizeConfig {
    fn default() -> Self {
        Self {
            base: 14,
            secondary: 11,
            tiny: 10,
            card_title: 13,
            card_preview: 11,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DisplayConfig {
    pub show_secondary_text: bool,
    pub max_text_lines: u16,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            show_secondary_text: true,
            max_text_lines: 3,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GeneralConfig {
    pub language: String,
    /// Interface font family: "mono" (default) or "system". The frontend owns
    /// validation and CSS application; the config only persists the choice.
    pub ui_font_family: String,
    pub font_sizes: FontSizeConfig,
    pub display: DisplayConfig,
    pub window_transparency: u8,
    pub window_effect: String,
    pub window_opacity_affects_text: bool,
    #[serde(alias = "compactPaddingTop")]
    pub card_padding_top: u16,
    #[serde(alias = "compactPaddingBottom")]
    pub card_padding_bottom: u16,
    #[serde(alias = "compactCardGap")]
    pub card_gap: u16,
    #[serde(alias = "compactTextHeight")]
    pub card_text_height: u16,
    #[serde(alias = "compactTallTextHeight")]
    pub card_tall_text_height: u16,
    #[serde(alias = "compactImageHeight")]
    pub card_image_height: u16,
    #[serde(alias = "compactSearchHeight")]
    pub search_height: u16,
    #[serde(alias = "compactSearchFontSize")]
    pub search_font_size: u16,
    #[serde(alias = "compactCardBorderRadius")]
    pub card_border_radius: u16,
    pub pin_copied_to_top: bool,
    pub use_recycle_bin: bool,
    pub show_toast_notifications: bool,
    pub remember_window_position: bool,
    pub always_on_top: bool,
    pub use_system_title_bar: bool,
    pub theme: String,
    pub custom_css_enabled: bool,
    pub custom_css: String,
    pub image_fullscreen_mode: String,
    pub viewer_backdrop_opacity: u8,
    pub float_panel_position: String,
    pub search_suggestion_mode: String,
    pub search_history_enabled: bool,
    /// Clear the main-window search box N seconds after the window loses
    /// focus (hiding a focused window also fires the focus-lost event).
    pub clear_search_on_blur: bool,
    pub clear_search_on_blur_seconds: u32,
    pub show_settings_close_button: bool,
    pub page_size_limit: u32,
    pub search_page_size_limit: u32,
    pub search_index_sync_mode: String,
    pub update_source: String,
    pub max_text_capture_bytes: u64,
    pub log_level: String,
    /// Whether the loopback HTTP API starts with the app. Enabled by default
    /// so existing scripts keep working; the settings panel can turn it off
    /// and stop the running listener immediately.
    pub local_api_enabled: bool,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            // "system" follows the OS locale on the frontend: zh-Hant/TW/HK/MO
            // → zh-TW, other zh → zh-CN, everything else → en. Keep in sync
            // with the frontend default (DEFAULT_GENERAL_SETTINGS.language).
            language: "system".to_owned(),
            ui_font_family: "mono".to_owned(),
            font_sizes: FontSizeConfig::default(),
            display: DisplayConfig::default(),
            window_transparency: 95,
            window_effect: "off".to_owned(),
            window_opacity_affects_text: false,
            card_padding_top: 3,
            card_padding_bottom: 3,
            card_gap: 2,
            card_text_height: 42,
            card_tall_text_height: 42,
            card_image_height: 80,
            search_height: 30,
            search_font_size: 20,
            card_border_radius: 5,
            pin_copied_to_top: true,
            use_recycle_bin: true,
            show_toast_notifications: true,
            remember_window_position: false,
            always_on_top: false,
            use_system_title_bar: false,
            theme: "system".to_owned(),
            custom_css_enabled: false,
            custom_css: String::new(),
            image_fullscreen_mode: "overlay".to_owned(),
            viewer_backdrop_opacity: 92,
            float_panel_position: "bottomRight".to_owned(),
            search_suggestion_mode: "off".to_owned(),
            search_history_enabled: false,
            clear_search_on_blur: false,
            clear_search_on_blur_seconds: 5,
            show_settings_close_button: true,
            page_size_limit: 500,
            search_page_size_limit: 500,
            search_index_sync_mode: "lazy".to_owned(),
            update_source: "gitcode".to_owned(),
            max_text_capture_bytes: 500_000,
            log_level: "info".to_owned(),
            local_api_enabled: true,
            extra: BTreeMap::new(),
        }
    }
}

impl GeneralConfig {
    /// Normalized saved searches stored in the frontend-owned extension field.
    pub fn saved_searches(&self) -> Vec<SavedSearch> {
        super::normalize_saved_searches_value(self.extra.get("savedSearches"))
    }

    pub(crate) fn set_saved_searches(&mut self, searches: &[SavedSearch]) {
        self.extra.insert(
            "savedSearches".to_owned(),
            serde_json::to_value(searches).unwrap_or_else(|_| Value::Array(Vec::new())),
        );
    }

    /// Native backdrop for the actual system appearance or an explicit palette.
    ///
    /// `themeColors` lives in the flattened extra map because the frontend owns
    /// the palette. System mode ignores cached colors from a previous appearance;
    /// missing system information is light. Explicit saved choices are retained.
    pub fn theme_background(&self, system_dark: bool) -> &str {
        if self.theme == "system" {
            return if system_dark { "#1b1b1b" } else { "#f8f8f9" };
        }
        self.extra
            .get("themeColors")
            .and_then(|colors| colors.get("bg"))
            .and_then(|bg| bg.as_str())
            .unwrap_or(if self.theme == "dark" || self.theme == "custom" {
                "#1b1b1b"
            } else {
                "#f8f8f9"
            })
    }

    /// Whether the configured theme resolves to a dark palette, matching the
    /// frontend's `resolveThemeMode` + `isLightColor` rules. `system_dark`
    /// supplies the current OS appearance for `"system"` and is ignored by the
    /// explicit modes.
    pub fn theme_is_dark(&self, system_dark: bool) -> bool {
        match self.theme.as_str() {
            "light" => false,
            "dark" => true,
            "system" => system_dark,
            "custom" => !is_light_color(self.theme_background(system_dark)),
            _ => system_dark,
        }
    }
}

/// Mirrors the frontend `isLightColor` luminance threshold (0.55).
fn is_light_color(hex: &str) -> bool {
    let hex = hex.trim().trim_start_matches('#');
    if hex.len() < 6 {
        return false;
    }
    let channel = |range: std::ops::Range<usize>| {
        u8::from_str_radix(hex.get(range)?, 16)
            .ok()
            .map(|value| f64::from(value) / 255.0)
    };
    match (channel(0..2), channel(2..4), channel(4..6)) {
        (Some(r), Some(g), Some(b)) => 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.55,
        _ => false,
    }
}

/// How the Tantivy search index follows clipboard record changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchIndexSyncMode {
    /// Drain the search outbox synchronously inside the search command
    /// (with a cheap empty-outbox probe) so results are always fresh.
    Lazy,
    /// A background worker continuously drains the outbox; the search hot
    /// path never blocks on indexing.
    Background,
}

impl SearchIndexSyncMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lazy => "lazy",
            Self::Background => "background",
        }
    }
}

impl FromStr for SearchIndexSyncMode {
    type Err = std::convert::Infallible;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "background" => Ok(Self::Background),
            _ => Ok(Self::Lazy),
        }
    }
}

/// Which release source the About panel checks for updates against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateSource {
    /// Upstream GitHub repository `muutot/Clipboard`.
    Github,
    /// GitCode mirror `m2u/Clipboard`.
    Gitcode,
}

impl UpdateSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitcode => "gitcode",
        }
    }
}

impl FromStr for UpdateSource {
    type Err = std::convert::Infallible;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "github" => Ok(Self::Github),
            _ => Ok(Self::Gitcode),
        }
    }
}

/// Captured files above this size are referenced by path instead of being
/// copied into managed storage. The ceiling matches the sync resource limit.
pub const MAX_FILE_COPY_SIZE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// The capture worker treats 0 as unlimited, so the floor must stay above 0.
pub const MIN_FILE_COPY_SIZE_BYTES: u64 = 1;

/// Captured screenshots above this size are rejected. Shares the file-copy
/// ceiling because the screenshot saver treats 0 the same unlimited way.
pub const MAX_SCREENSHOT_SIZE_BYTES: u64 = MAX_FILE_COPY_SIZE_BYTES;

/// The screenshot saver treats 0 as unlimited, so the floor must stay above 0.
pub const MIN_SCREENSHOT_SIZE_BYTES: u64 = 1;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StorageConfig {
    pub data_directory: Option<PathBuf>,
    pub image_storage_path: Option<PathBuf>,
    pub file_storage_path: Option<PathBuf>,
    pub max_file_copy_size_bytes: u64,
    pub max_screenshot_size_bytes: u64,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            data_directory: None,
            image_storage_path: None,
            file_storage_path: None,
            max_file_copy_size_bytes: 100 * 1024 * 1024,
            max_screenshot_size_bytes: 50 * 1024 * 1024,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OcrConfig {
    pub engine: String,
    pub tesseract_languages: String,
    pub models_dir: Option<PathBuf>,
    pub ppocr_model_path: Option<String>,
    pub ppocr_model_variant: String,
    pub det_score_threshold: f32,
    pub det_box_threshold: f32,
    pub det_unclip_ratio: f32,
    /// Seconds of OCR-worker idle time after which the ppocr session is
    /// released. `0` releases as soon as the queue drains; `u64::MAX` never
    /// releases (session follows the app lifetime). Values outside the
    /// supported set are normalized to the default by the store getter.
    pub idle_release_secs: u64,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            engine: "ppocr".to_string(),
            tesseract_languages: "chi_sim+eng".to_string(),
            models_dir: None,
            ppocr_model_path: None,
            ppocr_model_variant: "small".to_string(),
            det_score_threshold: 0.3,
            det_box_threshold: 0.6,
            det_unclip_ratio: 1.5,
            idle_release_secs: 600,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HistoryConfig {
    pub max_items: u32,
    pub retention_days: u32,
    pub favorites_exempt: bool,
    pub recycle_bin_days: u32,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            max_items: 10_000,
            retention_days: 30,
            favorites_exempt: true,
            recycle_bin_days: 7,
        }
    }
}

/// Intervals offered for the optional system-clipboard auto-clear timer
/// (minutes after a copy). `0` in the config disables the timer and is the
/// default; any other value outside this list normalizes to disabled.
pub const AUTO_CLEAR_CLIPBOARD_MINUTES: [u32; 4] = [1, 5, 15, 30];

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PrivacyConfig {
    pub local_only: bool,
    pub sensitive_patterns: Vec<String>,
    pub ignored_applications: Vec<String>,
    pub paused: bool,
    pub pause_until_ms: Option<u64>,
    pub master_password_hash: Option<String>,
    /// Minutes after a clipboard change before the system clipboard is
    /// cleared automatically; `0` (default) disables the timer. Never deletes
    /// history or favorites.
    pub auto_clear_clipboard_minutes: u32,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            local_only: true,
            sensitive_patterns: crate::privacy::DEFAULT_SENSITIVE_PATTERNS
                .iter()
                .map(|pattern| (*pattern).to_owned())
                .collect(),
            ignored_applications: crate::privacy::default_password_manager_apps(),
            paused: false,
            pause_until_ms: None,
            master_password_hash: None,
            auto_clear_clipboard_minutes: 0,
        }
    }
}

/// One user-configured auto-tag rule: records whose captured text matches
/// `pattern` are tagged with `tag` at capture time.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AutoTagRule {
    pub pattern: String,
    pub tag: String,
    pub source_app: String,
    pub kind: Option<crate::domain::ClipboardKind>,
}

impl AutoTagRule {
    pub fn normalized(&self) -> Self {
        fn bounded(value: &str, limit: usize) -> String {
            value
                .chars()
                .take(limit)
                .collect::<String>()
                .trim()
                .to_owned()
        }
        Self {
            pattern: bounded(&self.pattern, 500),
            tag: bounded(&self.tag, 64),
            source_app: bounded(&self.source_app, 256),
            kind: self.kind,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TagsConfig {
    pub auto_tag_rules: Vec<AutoTagRule>,
}

/// One user-configured web-source mapping rule: a browser capture whose web
/// metadata matches `domain` or `title_keyword` displays `name` instead of
/// the raw page title.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SourceMappingRule {
    pub domain: String,
    pub title_keyword: String,
    pub name: String,
}

impl SourceMappingRule {
    pub fn normalized(&self) -> Self {
        fn bounded(value: &str, limit: usize) -> String {
            value
                .chars()
                .take(limit)
                .collect::<String>()
                .trim()
                .to_owned()
        }
        Self {
            domain: bounded(&self.domain, 253).to_ascii_lowercase(),
            title_keyword: bounded(&self.title_keyword, 100),
            name: bounded(&self.name, 64),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SourceMappingConfig {
    pub rules: Vec<SourceMappingRule>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PermissionConfig {
    pub request_accessibility_on_demand: bool,
    pub allow_network_access: bool,
    pub start_at_login: bool,
}

impl Default for PermissionConfig {
    fn default() -> Self {
        Self {
            request_accessibility_on_demand: true,
            allow_network_access: false,
            start_at_login: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowConfig {
    pub launch_at_startup: bool,
    pub close_to_tray: bool,
    pub single_instance: bool,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Last outer bounds of the on-demand float panel, persisted across
    /// window close/restart and clamped to the nearest work area on restore.
    pub float_panel_bounds: Option<WindowPosition>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            launch_at_startup: false,
            close_to_tray: true,
            single_instance: true,
            x: None,
            y: None,
            width: None,
            height: None,
            float_panel_bounds: None,
            extra: BTreeMap::new(),
        }
    }
}

/// Offered intervals for scheduled local encrypted backups, in hours.
pub const AUTO_BACKUP_INTERVAL_HOURS: [u32; 6] = [1, 6, 12, 24, 72, 168];
pub const AUTO_BACKUP_DEFAULT_INTERVAL_HOURS: u32 = 24;
pub const AUTO_BACKUP_MIN_KEEP_COUNT: u32 = 1;
pub const AUTO_BACKUP_MAX_KEEP_COUNT: u32 = 20;
pub const AUTO_BACKUP_DEFAULT_KEEP_COUNT: u32 = 3;
/// Mirrors `export::backup::codec::MAX_PASSWORD_BYTES`; the codec remains the
/// final authority when the backup is written.
pub const AUTO_BACKUP_MAX_PASSWORD_BYTES: usize = 1024;

/// Normalizes a stored or submitted interval to one of the offered presets.
/// Hand-edited configs fall back to the daily default instead of a tiny
/// interval that would rotate backups continuously.
pub fn normalize_auto_backup_interval_hours(value: u32) -> u32 {
    if AUTO_BACKUP_INTERVAL_HOURS.contains(&value) {
        value
    } else {
        AUTO_BACKUP_DEFAULT_INTERVAL_HOURS
    }
}

/// Scheduled local encrypted backup settings. Disabled by default; nothing
/// runs until the user sets a folder, a password and enables the schedule.
/// `password` is stored through the platform secret-store envelope (or
/// plaintext with a logged warning when no backend is available), while
/// `ConfigStore::auto_backup_config` decrypts it for in-memory use.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AutoBackupConfig {
    pub enabled: bool,
    pub interval_hours: u32,
    pub directory: Option<String>,
    pub keep_count: u32,
    pub password: Option<String>,
    /// Anchor set when the schedule is enabled; the first backup is due one
    /// interval later (or immediately when an old config has no anchor).
    pub enabled_at_ms: Option<i64>,
    pub last_run_ms: Option<i64>,
    /// `success` or `failed`; unknown values normalize to `None`.
    pub last_status: Option<String>,
    pub last_path: Option<String>,
    pub last_error: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for AutoBackupConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_hours: AUTO_BACKUP_DEFAULT_INTERVAL_HOURS,
            directory: None,
            keep_count: AUTO_BACKUP_DEFAULT_KEEP_COUNT,
            password: None,
            enabled_at_ms: None,
            last_run_ms: None,
            last_status: None,
            last_path: None,
            last_error: None,
            extra: BTreeMap::new(),
        }
    }
}

impl AutoBackupConfig {
    pub fn normalized(&self) -> Self {
        let mut normalized = self.clone();
        normalized.interval_hours = normalize_auto_backup_interval_hours(self.interval_hours);
        normalized.keep_count = self
            .keep_count
            .clamp(AUTO_BACKUP_MIN_KEEP_COUNT, AUTO_BACKUP_MAX_KEEP_COUNT);
        normalized.directory = self
            .directory
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        normalized.password = self.password.clone().filter(|value| !value.is_empty());
        normalized.last_status = self.last_status.as_deref().and_then(|status| match status {
            "success" | "failed" => Some(status.to_owned()),
            _ => None,
        });
        normalized.last_path = self
            .last_path
            .clone()
            .filter(|value| !value.trim().is_empty());
        normalized.last_error = self
            .last_error
            .clone()
            .filter(|value| !value.trim().is_empty());
        normalized
    }

    pub fn interval_ms(&self) -> i64 {
        i64::from(normalize_auto_backup_interval_hours(self.interval_hours)) * 3_600_000
    }

    /// Next scheduled attempt, or `None` while disabled. An enabled schedule
    /// without an anchor (hand-edited config) is due immediately so the first
    /// worker tick establishes one.
    pub fn next_run_ms(&self, now_ms: i64) -> Option<i64> {
        if !self.enabled {
            return None;
        }
        Some(match self.last_run_ms.or(self.enabled_at_ms) {
            Some(anchor) => anchor.saturating_add(self.interval_ms()),
            None => now_ms,
        })
    }

    pub fn is_due(&self, now_ms: i64) -> bool {
        self.next_run_ms(now_ms).is_some_and(|next| now_ms >= next)
    }

    /// Validates values a hand-edited config or a settings update could get
    /// wrong. Used both when saving settings and right before a run.
    pub fn validate(&self) -> Result<(), String> {
        let normalized = self.normalized();
        if let Some(directory) = normalized.directory.as_deref() {
            let path = std::path::Path::new(directory);
            if !path.is_absolute() {
                return Err("scheduled backup folder must be an absolute path".into());
            }
            if path.exists() && !path.is_dir() {
                return Err("scheduled backup folder is not a directory".into());
            }
        }
        if let Some(password) = normalized.password.as_deref()
            && password.len() > AUTO_BACKUP_MAX_PASSWORD_BYTES
        {
            return Err("backup password is too long".into());
        }
        if normalized.enabled {
            if normalized.directory.is_none() {
                return Err("scheduled backup folder is required".into());
            }
            if normalized.password.is_none() {
                return Err("scheduled backup password is required".into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExportConfig {
    pub auto_backup: AutoBackupConfig,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SyncConfig {
    pub provider: SyncProvider,
    pub endpoint: Option<String>,
    pub remote_path: Option<String>,
    pub s3_region: Option<String>,
    pub s3_bucket: Option<String>,
    pub s3_access_key: Option<String>,
    pub s3_secret_key: Option<String>,
    pub sync_password: Option<String>,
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

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            provider: SyncProvider::Off,
            endpoint: None,
            remote_path: Some("clipboard-sync".to_string()),
            s3_region: Some("us-east-1".to_string()),
            s3_bucket: None,
            s3_access_key: None,
            s3_secret_key: None,
            sync_password: None,
            allow_plaintext_upload: false,
            last_sync_ms: None,
            last_sync_status: None,
            last_sync_skipped_resources: 0,
            auto_sync: false,
            auto_sync_interval_secs: 300,
            segment_max_entries: 512,
            resource_gc_mode: "off".to_string(),
            max_sync_image_bytes: 5_242_880,
            max_sync_file_bytes: 10_485_760,
        }
    }
}

impl SyncConfig {
    /// Without a namespace encryption password every uploaded pack and
    /// resource is plaintext in the bucket, so a run requires the explicit
    /// persisted opt-in before it may upload anything.
    pub fn requires_plaintext_confirmation(&self) -> bool {
        self.sync_password.as_deref().is_none_or(str::is_empty) && !self.allow_plaintext_upload
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncProvider {
    S3,
    #[default]
    #[serde(other)]
    Off,
}

#[derive(Debug)]
pub struct ConfigStore {
    pub(crate) path: PathBuf,
    pub(crate) config: AppConfig,
    pub(crate) general_settings_present: bool,
    /// Exact last-loaded/saved file revision for optimistic concurrency.
    pub(crate) saved_revision: Option<[u8; 32]>,
}
