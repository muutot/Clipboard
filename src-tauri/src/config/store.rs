use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    str::FromStr,
};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::geometry::WindowPosition;
use crate::storage::StorageError;

use super::saved_searches::SavedSearch;
use super::types::*;

#[derive(Debug, Clone, PartialEq)]
pub struct RestoredPreferencesOutcome {
    pub auto_tag_rules_changed: bool,
    pub saved_searches_changed: bool,
    pub auto_tag_rules: Vec<AutoTagRule>,
}

impl ConfigStore {
    /// Read an existing policy without creating or recovering configuration.
    /// Destructive background tasks must skip unreadable policies rather than
    /// turn missing/corrupt user settings into permission to apply defaults.
    pub(crate) fn load_existing(project_directory: &Path) -> Result<Self, StorageError> {
        let path = project_directory
            .join(CONFIG_DIRECTORY_NAME)
            .join(CONFIG_FILE_NAME);
        let bytes = fs::read(&path)?;
        let (config, general_settings_present) = Self::parse_saved_config(&bytes)?;
        Ok(Self {
            path,
            config,
            general_settings_present,
            saved_revision: Some(Sha256::digest(&bytes).into()),
        })
    }

    pub fn load(project_directory: &Path) -> Result<Self, StorageError> {
        let config_directory = project_directory.join(CONFIG_DIRECTORY_NAME);
        fs::create_dir_all(&config_directory)?;
        let path = config_directory.join(CONFIG_FILE_NAME);
        // Serialize initial creation and corruption quarantine with writes from
        // every Clipboard instance. The strict background loader stays read-only.
        let _write_lock = config_write_lock(&path)?;
        let (config, general_settings_present, saved_revision) = if path.exists() {
            let bytes = fs::read(&path)?;
            match Self::parse_saved_config(&bytes) {
                Ok((config, present)) => (config, present, Some(Sha256::digest(&bytes).into())),
                Err(error) => {
                    // Preserve each damaged generation before using defaults.
                    // A failed quarantine must not silently discard paths or
                    // privacy settings, nor overwrite a prior same-second copy.
                    let quarantined = config_directory.join(format!(
                        "{CONFIG_FILE_NAME}.corrupt-{}",
                        uuid::Uuid::new_v4()
                    ));
                    fs::rename(&path, &quarantined)?;
                    crate::log_error!(
                        "[config] {} is unreadable ({error}); quarantining it as {} and starting with defaults",
                        path.display(),
                        quarantined.display()
                    );
                    (AppConfig::default(), true, None)
                }
            }
        } else {
            (AppConfig::default(), true, None)
        };
        let mut store = Self {
            path,
            config,
            general_settings_present,
            saved_revision,
        };

        if !store.path.exists() {
            store.save_locked()?;
        }

        Ok(store)
    }

    fn parse_saved_config(bytes: &[u8]) -> Result<(AppConfig, bool), StorageError> {
        let mut raw: Value = serde_json::from_slice(bytes)?;
        let general_settings_present = raw.get("general").map(Value::is_object).unwrap_or(false);

        if !general_settings_present && let Value::Object(object) = &mut raw {
            object.remove("general");
        }

        let mut config: AppConfig = serde_json::from_value(raw)?;
        let needs_default_upgrade = config.privacy.sensitive_patterns
            == crate::privacy::LEGACY_SENSITIVE_PATTERNS
            || config.privacy.sensitive_patterns == crate::privacy::PREVIOUS_SENSITIVE_PATTERNS;
        if needs_default_upgrade {
            config.privacy.sensitive_patterns = crate::privacy::DEFAULT_SENSITIVE_PATTERNS
                .iter()
                .map(|pattern| (*pattern).to_owned())
                .collect();
        }
        Ok((config, general_settings_present))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn general_settings(&self) -> &GeneralConfig {
        &self.config.general
    }

    pub fn has_general_settings(&self) -> bool {
        self.general_settings_present
    }

    pub fn set_general_settings(&mut self, settings: GeneralConfig) -> Result<(), StorageError> {
        if settings.custom_css.encode_utf16().count() > 65_536 {
            return Err(StorageError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "custom CSS exceeds 65,536 characters",
            )));
        }
        let previous_settings = self.config.general.clone();
        let previous_present = self.general_settings_present;
        self.config.general = settings;
        self.general_settings_present = true;

        if let Err(error) = self.save() {
            self.config.general = previous_settings;
            self.general_settings_present = previous_present;
            return Err(error);
        }

        Ok(())
    }

    /// Applies an in-memory mutation and persists it, restoring the previous
    /// config when the write fails. Setters without custom rollback should use
    /// this so a failed save cannot leave the running app on a value that was
    /// never persisted.
    fn mutate_and_save<T>(
        &mut self,
        mutate: impl FnOnce(&mut AppConfig) -> T,
    ) -> Result<T, StorageError> {
        let previous = self.config.clone();
        let value = mutate(&mut self.config);
        match self.save() {
            Ok(()) => Ok(value),
            Err(error) => {
                self.config = previous;
                Err(error)
            }
        }
    }

    pub fn storage_directory(&self) -> Option<&Path> {
        self.config.storage.data_directory.as_deref()
    }

    pub fn set_storage_directory(
        &mut self,
        data_directory: Option<PathBuf>,
    ) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.storage.data_directory = data_directory;
        })
    }

    pub fn set_resource_storage_paths(
        &mut self,
        image_storage_path: Option<PathBuf>,
        file_storage_path: Option<PathBuf>,
    ) -> Result<(), StorageError> {
        validate_resource_directory("storage.imageStoragePath", image_storage_path.as_deref())?;
        validate_resource_directory("storage.fileStoragePath", file_storage_path.as_deref())?;

        if let (Some(image), Some(file)) = (&image_storage_path, &file_storage_path) {
            let same_path = fs::canonicalize(image).unwrap_or_else(|_| image.clone())
                == fs::canonicalize(file).unwrap_or_else(|_| file.clone());
            if same_path {
                return Err(StorageError::ResourceDirectoriesMustBeDistinct);
            }
        }

        self.mutate_and_save(|config| {
            config.storage.image_storage_path = image_storage_path;
            config.storage.file_storage_path = file_storage_path;
        })
    }

    pub fn ignored_applications(&self) -> &[String] {
        &self.config.privacy.ignored_applications
    }

    pub fn set_ignored_applications(
        &mut self,
        applications: Vec<String>,
    ) -> Result<Vec<String>, StorageError> {
        let mut normalized = BTreeMap::new();
        for application in applications {
            let application = application.trim();
            if application.is_empty() {
                continue;
            }
            normalized
                .entry(application.to_lowercase())
                .or_insert_with(|| application.to_owned());
        }

        let applications = normalized.into_values().collect::<Vec<_>>();
        let stored = applications.clone();
        self.mutate_and_save(move |config| {
            config.privacy.ignored_applications = stored;
        })?;
        Ok(applications)
    }

    pub fn launch_at_startup(&self) -> bool {
        self.config.window.launch_at_startup
    }

    pub fn set_launch_at_startup(&mut self, value: bool) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.window.launch_at_startup = value;
        })
    }

    pub fn close_to_tray(&self) -> bool {
        self.config.window.close_to_tray
    }

    pub fn set_close_to_tray(&mut self, value: bool) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.window.close_to_tray = value;
        })
    }

    pub fn single_instance(&self) -> bool {
        self.config.window.single_instance
    }

    pub fn set_single_instance(&mut self, value: bool) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.window.single_instance = value;
        })
    }

    pub fn window_position(&self) -> Option<(i32, i32, u32, u32)> {
        let x = self.config.window.x?;
        let y = self.config.window.y?;
        let width = self.config.window.width?;
        let height = self.config.window.height?;
        Some((x, y, width, height))
    }

    pub fn set_window_position(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.window.x = Some(x);
            config.window.y = Some(y);
            config.window.width = Some(width);
            config.window.height = Some(height);
        })
    }

    pub fn float_panel_bounds(&self) -> Option<(i32, i32, u32, u32)> {
        let bounds = self.config.window.float_panel_bounds?;
        Some((bounds.x, bounds.y, bounds.width, bounds.height))
    }

    pub fn set_float_panel_bounds(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.window.float_panel_bounds = Some(WindowPosition {
                x,
                y,
                width,
                height,
            });
        })
    }

    pub fn privacy_paused(&self) -> bool {
        self.config.privacy.paused
    }

    pub fn privacy_pause_until_ms(&self) -> Option<u64> {
        self.config.privacy.pause_until_ms
    }

    /// Persists the paused flag and optional timed-pause deadline together so
    /// a crash cannot leave a resumed state with a stale deadline. A resumed
    /// state always clears the deadline.
    pub fn set_privacy_pause(
        &mut self,
        paused: bool,
        pause_until_ms: Option<u64>,
    ) -> Result<(), StorageError> {
        let pause_until_ms = paused.then_some(pause_until_ms).flatten();
        self.mutate_and_save(|config| {
            config.privacy.paused = paused;
            config.privacy.pause_until_ms = pause_until_ms;
        })
    }

    pub fn set_privacy_paused(&mut self, value: bool) -> Result<(), StorageError> {
        self.set_privacy_pause(value, None)
    }

    /// Clears a timed pause that expired while the app was closed, and any
    /// deadline left on an already-resumed state. Healthy active pauses stay
    /// untouched so startup does not write configuration unnecessarily.
    pub fn normalize_privacy_pause(&mut self, now_ms: u64) -> Result<bool, StorageError> {
        let paused = self.config.privacy.paused;
        let until = self.config.privacy.pause_until_ms;
        let expired = paused && until.is_some_and(|deadline| deadline <= now_ms);
        let stale = until.is_some() && (!paused || expired);
        if !stale {
            return Ok(false);
        }
        self.set_privacy_pause(false, None)?;
        Ok(true)
    }

    pub fn privacy_master_password_hash(&self) -> Option<&str> {
        self.config.privacy.master_password_hash.as_deref()
    }

    pub fn set_privacy_master_password_hash(
        &mut self,
        value: Option<String>,
    ) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.privacy.master_password_hash = value;
        })
    }

    /// When local-only mode is on, the app must not make outbound network
    /// requests on its own (update checks and similar background calls).
    pub fn privacy_local_only(&self) -> bool {
        self.config.privacy.local_only
    }

    pub fn set_privacy_local_only(&mut self, value: bool) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.privacy.local_only = value;
        })
    }

    pub fn sensitive_patterns(&self) -> &[String] {
        &self.config.privacy.sensitive_patterns
    }

    /// Minutes offered for the optional auto-clear timer; unknown stored
    /// values normalize to `0` (disabled) so a hand-edited config cannot
    /// enable an unintended interval.
    pub fn auto_clear_clipboard_minutes(&self) -> u32 {
        let minutes = self.config.privacy.auto_clear_clipboard_minutes;
        if AUTO_CLEAR_CLIPBOARD_MINUTES.contains(&minutes) {
            minutes
        } else {
            0
        }
    }

    /// Persists the auto-clear interval. Only `0` (disabled) and the offered
    /// intervals are accepted; anything else is rejected before saving.
    pub fn set_auto_clear_clipboard_minutes(&mut self, minutes: u32) -> Result<(), StorageError> {
        if minutes != 0 && !AUTO_CLEAR_CLIPBOARD_MINUTES.contains(&minutes) {
            return Err(StorageError::InvalidAutoClearMinutes(minutes));
        }
        self.mutate_and_save(|config| {
            config.privacy.auto_clear_clipboard_minutes = minutes;
        })
    }

    /// Persists the sensitive-content pattern list after trimming blanks and
    /// dropping duplicates (first occurrence wins). Invalid regexes are kept
    /// as-is here; callers validate before persisting.
    pub fn set_sensitive_patterns(
        &mut self,
        patterns: Vec<String>,
    ) -> Result<Vec<String>, StorageError> {
        let mut normalized: Vec<String> = Vec::new();
        for pattern in patterns {
            let pattern = pattern.trim();
            if pattern.is_empty() || normalized.iter().any(|existing| existing == pattern) {
                continue;
            }
            normalized.push(pattern.to_owned());
        }

        let stored = normalized.clone();
        self.mutate_and_save(move |config| {
            config.privacy.sensitive_patterns = stored;
        })?;
        Ok(normalized)
    }

    pub fn auto_tag_rules(&self) -> &[AutoTagRule] {
        &self.config.tags.auto_tag_rules
    }

    /// Maximum auto-tag rules kept; bounds config growth and per-capture cost.
    pub const MAX_AUTO_TAG_RULES: usize = 100;

    /// Merge portable-backup preferences without replacing local choices:
    /// local auto-tag rules and saved searches stay first, backup entries only
    /// fill gaps, and both lists keep their existing bounds.
    pub fn merge_restored_preferences(
        &mut self,
        auto_tag_rules: &[AutoTagRule],
        saved_searches: &[SavedSearch],
    ) -> Result<RestoredPreferencesOutcome, StorageError> {
        let current_rules = self.config.tags.auto_tag_rules.clone();
        let mut merged_rules: Vec<AutoTagRule> = Vec::new();
        for rule in current_rules
            .iter()
            .cloned()
            .chain(auto_tag_rules.iter().cloned())
        {
            if merged_rules.len() >= Self::MAX_AUTO_TAG_RULES {
                break;
            }
            let rule = rule.normalized();
            if (rule.pattern.is_empty() && rule.source_app.is_empty() && rule.kind.is_none())
                || rule.tag.is_empty()
                || merged_rules.contains(&rule)
            {
                continue;
            }
            merged_rules.push(rule);
        }
        let auto_tag_rules_changed = merged_rules != current_rules;
        let current_saved = self.config.general.saved_searches();
        let merged_saved = super::merge_saved_searches(&current_saved, saved_searches);
        let saved_searches_changed = merged_saved != current_saved;
        if auto_tag_rules_changed || saved_searches_changed {
            let rules_for_save = merged_rules.clone();
            self.mutate_and_save(|config| {
                if auto_tag_rules_changed {
                    config.tags.auto_tag_rules = rules_for_save;
                }
                if saved_searches_changed {
                    config.general.set_saved_searches(&merged_saved);
                }
            })?;
        }
        Ok(RestoredPreferencesOutcome {
            auto_tag_rules_changed,
            saved_searches_changed,
            auto_tag_rules: merged_rules,
        })
    }

    /// Persists auto-tag rules after trimming, dropping blanks/duplicates
    /// (first occurrence wins), and enforcing length caps. Invalid regexes
    /// are kept as-is here; callers validate before persisting.
    pub fn set_auto_tag_rules(
        &mut self,
        rules: Vec<AutoTagRule>,
    ) -> Result<Vec<AutoTagRule>, StorageError> {
        let mut normalized: Vec<AutoTagRule> = Vec::new();
        for rule in rules {
            if normalized.len() >= Self::MAX_AUTO_TAG_RULES {
                break;
            }
            let rule = rule.normalized();
            if (rule.pattern.is_empty() && rule.source_app.is_empty() && rule.kind.is_none())
                || rule.tag.is_empty()
                || normalized.contains(&rule)
            {
                continue;
            }
            normalized.push(rule);
        }

        let stored = normalized.clone();
        self.mutate_and_save(move |config| {
            config.tags.auto_tag_rules = stored;
        })?;
        Ok(normalized)
    }

    pub fn source_mapping_rules(&self) -> &[SourceMappingRule] {
        &self.config.source_mapping.rules
    }

    /// Maximum source-mapping rules kept; bounds config growth and lookup cost.
    pub const MAX_SOURCE_MAPPING_RULES: usize = 100;

    /// Persists source-mapping rules after trimming, dropping blank/duplicate
    /// entries (first occurrence wins), and enforcing length caps.
    pub fn set_source_mapping_rules(
        &mut self,
        rules: Vec<SourceMappingRule>,
    ) -> Result<Vec<SourceMappingRule>, StorageError> {
        let mut normalized: Vec<SourceMappingRule> = Vec::new();
        for rule in rules {
            if normalized.len() >= Self::MAX_SOURCE_MAPPING_RULES {
                break;
            }
            let rule = rule.normalized();
            if (rule.domain.is_empty() && rule.title_keyword.is_empty())
                || rule.name.is_empty()
                || normalized.contains(&rule)
            {
                continue;
            }
            normalized.push(rule);
        }

        let stored = normalized.clone();
        self.mutate_and_save(move |config| {
            config.source_mapping.rules = stored;
        })?;
        Ok(normalized)
    }

    /// Cheap worker-side view of the scheduled backup settings with the
    /// password left in its at-rest form, so the poll loop never touches the
    /// OS credential store. Use [`Self::auto_backup_config`] before a run.
    pub fn auto_backup_settings(&self) -> AutoBackupConfig {
        self.config.export.auto_backup.normalized()
    }

    /// Scheduled backup settings with the password decrypted for in-memory
    /// use. Legacy plaintext passes through; an envelope that cannot be opened
    /// on this machine/user is dropped with a warning.
    pub fn auto_backup_config(&self) -> AutoBackupConfig {
        let mut auto = self.auto_backup_settings();
        auto.password =
            decrypt_stored_secret(auto.password.as_deref(), "export.autoBackup.password");
        auto
    }

    pub fn set_auto_backup_config(
        &mut self,
        mut next: AutoBackupConfig,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        use crate::platform::secret_store::{SecretAccount, discard_secret};
        let previous = self.config.export.auto_backup.normalized();
        next = next.normalized();
        // The last-run report is owned by the worker; a settings save only
        // changes the schedule and never erases that report.
        next.enabled_at_ms = if next.enabled {
            if previous.enabled {
                previous.enabled_at_ms
            } else {
                Some(now_ms)
            }
        } else {
            None
        };
        next.last_run_ms = previous.last_run_ms;
        next.last_status = previous.last_status.clone();
        next.last_path = previous.last_path.clone();
        next.last_error = previous.last_error.clone();
        let mut prepared = Vec::new();
        next.password = protect_stored_secret(
            previous.password.as_deref(),
            next.password.as_deref(),
            SecretAccount::AutoBackupPassword,
            "export.autoBackup.password",
            &mut prepared,
        );
        self.config.export.auto_backup = next;
        if let Err(error) = self.save() {
            for stored in &prepared {
                discard_secret(stored);
            }
            self.config.export.auto_backup = previous;
            return Err(error);
        }
        Ok(())
    }

    /// Persists the outcome of a scheduled or manually triggered auto-backup
    /// run without touching the user's schedule or stored password.
    pub fn record_auto_backup_result(
        &mut self,
        run_ms: i64,
        status: &str,
        path: Option<&str>,
        error: Option<&str>,
    ) -> Result<(), StorageError> {
        if !matches!(status, "success" | "failed") {
            return Err(StorageError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid scheduled backup status",
            )));
        }
        let status = status.to_owned();
        let path = path.map(str::to_owned);
        let error = error.map(str::to_owned);
        self.mutate_and_save(move |config| {
            let auto = &mut config.export.auto_backup;
            auto.last_run_ms = Some(run_ms);
            auto.last_status = Some(status);
            auto.last_path = path;
            auto.last_error = error;
        })
    }

    pub fn ocr_engine(&self) -> &str {
        &self.config.ocr.engine
    }

    pub fn tesseract_languages(&self) -> &str {
        &self.config.ocr.tesseract_languages
    }

    pub fn models_dir(&self) -> Option<&Path> {
        self.config.ocr.models_dir.as_deref()
    }

    pub fn set_models_dir(&mut self, value: Option<PathBuf>) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.ocr.models_dir = value;
        })
    }

    pub fn det_score_threshold(&self) -> f32 {
        self.config.ocr.det_score_threshold.clamp(0.0, 1.0)
    }

    pub fn ppocr_model_variant(&self) -> &str {
        &self.config.ocr.ppocr_model_variant
    }

    /// Seconds of idle time before the ppocr session is released, normalized
    /// to the supported set (0 / 30 / 60 / 180 / 300 / 600 / never). Unknown
    /// values fall back to the 10-minute default so a hand-edited config
    /// cannot disable the release or thrash the engine.
    pub fn ocr_idle_release_secs(&self) -> u64 {
        match self.config.ocr.idle_release_secs {
            0 | 30 | 60 | 180 | 300 | 600 => self.config.ocr.idle_release_secs,
            u64::MAX => u64::MAX,
            _ => 600,
        }
    }

    pub fn set_ocr_settings(
        &mut self,
        engine: String,
        ppocr_model_variant: String,
        score_threshold: f32,
        box_threshold: f32,
        unclip_ratio: f32,
        idle_release_secs: u64,
    ) -> Result<(), StorageError> {
        // OCR thresholds feed the ONNX engine directly; an out-of-range value
        // would silently disable detection or assert inside the runtime, so
        // clamp them on write, matching the frontend sliders and the getters.
        let score_threshold = score_threshold.clamp(0.0, 1.0);
        let box_threshold = box_threshold.clamp(0.0, 1.0);
        let unclip_ratio = unclip_ratio.clamp(0.0, 10.0);
        let previous = self.config.ocr.clone();
        self.config.ocr.engine = engine;
        self.config.ocr.ppocr_model_variant = ppocr_model_variant;
        self.config.ocr.det_score_threshold = score_threshold;
        self.config.ocr.det_box_threshold = box_threshold;
        self.config.ocr.det_unclip_ratio = unclip_ratio;
        self.config.ocr.idle_release_secs = idle_release_secs;

        if let Err(error) = self.save() {
            self.config.ocr = previous;
            return Err(error);
        }

        Ok(())
    }

    pub fn page_size_limit(&self) -> u32 {
        self.config.general.page_size_limit.clamp(500, 6_000)
    }

    pub fn search_page_size_limit(&self) -> u32 {
        self.config.general.search_page_size_limit.clamp(50, 1_000)
    }

    pub fn set_page_size_limit(&mut self, value: u32) -> Result<(), StorageError> {
        let value = value.clamp(500, 6_000);
        self.mutate_and_save(|config| {
            config.general.page_size_limit = value;
        })
    }

    pub fn set_search_page_size_limit(&mut self, value: u32) -> Result<(), StorageError> {
        let value = value.clamp(50, 1_000);
        self.mutate_and_save(|config| {
            config.general.search_page_size_limit = value;
        })
    }

    pub fn search_index_sync_mode(&self) -> SearchIndexSyncMode {
        SearchIndexSyncMode::from_str(&self.config.general.search_index_sync_mode)
            .expect("SearchIndexSyncMode::from_str is infallible")
    }

    pub fn update_source(&self) -> UpdateSource {
        UpdateSource::from_str(&self.config.general.update_source)
            .expect("UpdateSource::from_str is infallible")
    }

    pub fn max_text_capture_bytes(&self) -> u64 {
        self.config
            .general
            .max_text_capture_bytes
            .clamp(10_000, 10_000_000)
    }

    pub fn log_level(&self) -> crate::logging::LogLevel {
        crate::logging::LogLevel::from_str_lossy(&self.config.general.log_level)
    }

    pub fn local_api_enabled(&self) -> bool {
        self.config.general.local_api_enabled
    }

    pub fn set_local_api_enabled(&mut self, enabled: bool) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.general.local_api_enabled = enabled;
        })
    }

    pub fn det_box_threshold(&self) -> f32 {
        self.config.ocr.det_box_threshold.clamp(0.0, 1.0)
    }

    pub fn det_unclip_ratio(&self) -> f32 {
        self.config.ocr.det_unclip_ratio.clamp(0.0, 10.0)
    }

    pub fn image_storage_path(&self) -> Option<&Path> {
        self.config.storage.image_storage_path.as_deref()
    }

    pub fn file_storage_path(&self) -> Option<&Path> {
        self.config.storage.file_storage_path.as_deref()
    }

    pub fn max_file_copy_size_bytes(&self) -> u64 {
        // The capture worker treats 0 as unlimited, so a hand-edited or
        // restored config must not bypass the setter's clamp.
        self.config
            .storage
            .max_file_copy_size_bytes
            .clamp(MIN_FILE_COPY_SIZE_BYTES, MAX_FILE_COPY_SIZE_BYTES)
    }

    pub fn max_screenshot_size_bytes(&self) -> u64 {
        // save_screenshot treats 0 as unlimited, so a hand-edited or restored
        // config must not bypass the clamp (mirrors max_file_copy_size_bytes).
        self.config
            .storage
            .max_screenshot_size_bytes
            .clamp(MIN_SCREENSHOT_SIZE_BYTES, MAX_SCREENSHOT_SIZE_BYTES)
    }

    pub fn retention_days(&self) -> u32 {
        // Cleanup uses this directly; a loaded 0 would delete the whole
        // non-favorite history on the next maintenance tick.
        self.config.history.retention_days.clamp(1, 365)
    }

    pub fn max_items(&self) -> u32 {
        // Capacity cleanup uses this directly; a loaded value below the
        // documented minimum could evict almost the entire history.
        self.config.history.max_items.clamp(100, 1_000_000)
    }

    pub fn recycle_bin_days(&self) -> u32 {
        self.config.history.recycle_bin_days.clamp(0, 365)
    }

    pub fn set_retention_days(&mut self, value: u32) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            // The settings UI declares 1-365 via input attributes only, which
            // never blocks typed values; clamp here so a stray entry cannot
            // turn the next retention cleanup into a full history wipe.
            config.history.retention_days = value.clamp(1, 365);
        })
    }

    /// Save one optional history-policy request as a single replacement. Readers
    /// must never observe mixed policies, and a failure rolls back every field.
    pub fn set_history_config(
        &mut self,
        max_items: Option<u32>,
        retention_days: Option<u32>,
        recycle_bin_days: Option<u32>,
    ) -> Result<(), StorageError> {
        if max_items.is_none() && retention_days.is_none() && recycle_bin_days.is_none() {
            return Ok(());
        }
        self.mutate_and_save(|config| {
            if let Some(value) = max_items {
                config.history.max_items = value.clamp(100, 1_000_000);
            }
            if let Some(value) = retention_days {
                config.history.retention_days = value.clamp(1, 365);
            }
            if let Some(value) = recycle_bin_days {
                config.history.recycle_bin_days = value.clamp(0, 365);
            }
        })
    }

    pub fn set_max_items(&mut self, value: u32) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.history.max_items = value.clamp(100, 1_000_000);
        })
    }

    pub fn set_recycle_bin_days(&mut self, value: u32) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.history.recycle_bin_days = value.clamp(0, 365);
        })
    }

    pub fn set_max_file_copy_size_bytes(&mut self, value: u64) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            // The capture worker treats 0 as unlimited, so an unclamped 0 would
            // silently disable the limit and copy every captured file into the
            // managed store. The settings UI declares 1 via input attributes
            // only, which never blocks typed or cleared values.
            config.storage.max_file_copy_size_bytes =
                value.clamp(MIN_FILE_COPY_SIZE_BYTES, MAX_FILE_COPY_SIZE_BYTES);
        })
    }

    pub fn sync_config(&self) -> SyncConfig {
        let mut sync = self.config.sync.clone();
        // Secrets are stored as secret-store envelopes; decrypt on read so callers
        // (S3 client, retain_secret) always work with plaintext in memory.
        sync.s3_secret_key =
            decrypt_stored_secret(sync.s3_secret_key.as_deref(), "sync.s3SecretKey");
        sync.sync_password =
            decrypt_stored_secret(sync.sync_password.as_deref(), "sync.syncPassword");
        sync
    }

    pub fn set_sync_config(&mut self, mut sync: SyncConfig) -> Result<(), StorageError> {
        // Encrypt secrets before they reach disk. When no backend can protect
        // (unreachable OS store), the previous plaintext behavior is kept and
        // logged so the fallback is visible instead of silent; legacy
        // plaintext values are upgraded on their next save.
        use crate::platform::secret_store::{SecretAccount, discard_secret};
        let previous = self.config.sync.clone();
        let mut prepared = Vec::new();
        sync.s3_secret_key = protect_stored_secret(
            previous.s3_secret_key.as_deref(),
            sync.s3_secret_key.as_deref(),
            SecretAccount::S3SecretKey,
            "sync.s3SecretKey",
            &mut prepared,
        );
        sync.sync_password = protect_stored_secret(
            previous.sync_password.as_deref(),
            sync.sync_password.as_deref(),
            SecretAccount::SyncPassword,
            "sync.syncPassword",
            &mut prepared,
        );
        self.config.sync = sync;
        if let Err(error) = self.save() {
            for stored in &prepared {
                discard_secret(stored);
            }
            self.config.sync = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn auto_sync(&self) -> bool {
        self.config.sync.auto_sync
    }

    /// Cheap worker-side check (no secret decryption): whether the stored
    /// configuration still needs the explicit plaintext upload opt-in. The
    /// run path re-checks the decrypted snapshot before any S3 I/O.
    pub fn sync_run_needs_plaintext_confirmation(&self) -> bool {
        self.config.sync.requires_plaintext_confirmation()
    }

    pub fn set_auto_sync(&mut self, enabled: bool) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.sync.auto_sync = enabled;
        })
    }

    pub fn auto_sync_interval_secs(&self) -> u64 {
        // Clamp on read as well as on write: a hand-edited `conf.json` could
        // otherwise carry a huge value that overflows the worker's millisecond
        // comparison (or turns negative and syncs every tick).
        self.config.sync.auto_sync_interval_secs.clamp(10, 86_400)
    }

    pub fn set_auto_sync_interval_secs(&mut self, value: u64) -> Result<(), StorageError> {
        let value = value.clamp(10, 86400);
        self.mutate_and_save(|config| {
            config.sync.auto_sync_interval_secs = value;
        })
    }

    pub fn max_sync_image_bytes(&self) -> u64 {
        self.config.sync.max_sync_image_bytes
    }

    pub fn set_max_sync_image_bytes(&mut self, value: u64) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.sync.max_sync_image_bytes = value;
        })
    }

    pub fn max_sync_file_bytes(&self) -> u64 {
        self.config.sync.max_sync_file_bytes
    }

    pub fn set_max_sync_file_bytes(&mut self, value: u64) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.sync.max_sync_file_bytes = value;
        })
    }

    pub fn s3_region(&self) -> String {
        self.config
            .sync
            .s3_region
            .clone()
            .unwrap_or_else(|| "us-east-1".to_string())
    }

    pub fn s3_bucket(&self) -> Option<String> {
        self.config.sync.s3_bucket.clone()
    }

    pub fn s3_access_key(&self) -> Option<String> {
        self.config.sync.s3_access_key.clone()
    }

    pub fn s3_secret_key(&self) -> Option<String> {
        self.config.sync.s3_secret_key.clone()
    }

    pub fn update_sync_status(
        &mut self,
        status: &str,
        timestamp_ms: i64,
        skipped_resources: u64,
    ) -> Result<(), StorageError> {
        self.mutate_and_save(|config| {
            config.sync.last_sync_ms = Some(timestamp_ms);
            config.sync.last_sync_status = Some(status.to_string());
            config.sync.last_sync_skipped_resources = skipped_resources;
        })
    }

    fn save(&mut self) -> Result<(), StorageError> {
        let _write_lock = config_write_lock(&self.path)?;
        self.save_locked()
    }

    /// Caller holds the shared path's exclusive OS lock through comparison and
    /// atomic replacement. Do not merge a stale complete config: its other
    /// fields may include obsolete privacy, retention or storage policies.
    fn save_locked(&mut self) -> Result<(), StorageError> {
        let current_revision = match fs::read(&self.path) {
            Ok(bytes) => Some(Sha256::digest(&bytes).into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if current_revision != self.saved_revision {
            return Err(StorageError::Io(std::io::Error::other(
                "configuration changed since this instance loaded it; restart Clipboard before saving",
            )));
        }
        let mut value = serde_json::to_value(&self.config)?;
        if !self.general_settings_present
            && let Value::Object(object) = &mut value
        {
            object.remove("general");
        }
        let contents = serde_json::to_vec_pretty(&value)?;
        let revision = Sha256::digest(&contents).into();
        atomic_write_json(&self.path, contents)?;
        self.saved_revision = Some(revision);
        Ok(())
    }
}

fn config_write_lock(path: &Path) -> Result<fs::File, StorageError> {
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock");
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(Path::new(&name))?;
    lock.lock()?;
    Ok(lock)
}

/// Replaces a plaintext secret with a protected envelope, reusing an existing
/// envelope that already stores the same value so re-saving unrelated settings
/// never rotates an unchanged credential. Returns the stored form, or the
/// plaintext unchanged when no credential backend can protect it (logged).
fn protect_stored_secret(
    previous: Option<&str>,
    candidate: Option<&str>,
    account: crate::platform::secret_store::SecretAccount,
    label: &str,
    prepared: &mut Vec<String>,
) -> Option<String> {
    use crate::platform::secret_store::{is_protected, protect_secret, unprotect_secret};
    let secret = candidate?;
    if secret.is_empty() || is_protected(secret) {
        return Some(secret.to_owned());
    }
    let retained = previous
        .filter(|stored| unprotect_secret(stored).as_deref() == Some(secret))
        .map(str::to_owned);
    match retained.or_else(|| {
        let protected = protect_secret(account, secret);
        if let Some(stored) = &protected {
            prepared.push(stored.clone());
        }
        protected
    }) {
        Some(protected) => Some(protected),
        None => {
            crate::log_warn!("[config] credential store unavailable; keeping {label} in plaintext");
            Some(secret.to_owned())
        }
    }
}

/// Decrypts one stored secret for in-memory use. Legacy plaintext values
/// pass through untouched; an envelope that cannot be decrypted on this
/// machine/user (e.g. the config was copied from another profile) is dropped
/// with a prominent log line instead of handing ciphertext to the consumer,
/// which would only surface later as a baffling authentication failure.
fn decrypt_stored_secret(stored: Option<&str>, label: &str) -> Option<String> {
    let stored = stored?;
    if crate::platform::secret_store::is_protected(stored) {
        return match crate::platform::secret_store::unprotect_secret(stored) {
            Some(plain) => Some(plain),
            None => {
                crate::log_warn!(
                    "[config] {label} is encrypted and cannot be decrypted on this machine or user profile; re-enter the credential in settings"
                );
                None
            }
        };
    }
    Some(stored.to_owned())
}

fn atomic_write_json(path: &Path, contents: Vec<u8>) -> Result<(), StorageError> {
    use std::io::Write;

    let directory = path.parent().ok_or_else(|| {
        StorageError::Io(std::io::Error::other("config file has no parent directory"))
    })?;
    let temporary_path = directory.join(format!(".clipboard-config.tmp-{}", uuid::Uuid::new_v4()));
    // Reserve this operation's own file before writing or authorizing cleanup.
    // A fixed name can follow a preexisting link and overwrite unrelated bytes.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary_path)?;

    let result = (|| -> Result<(), StorageError> {
        file.write_all(&contents)?;
        file.sync_all()?;
        drop(file);
        crate::storage::replace_file(&temporary_path, path)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temporary_path);
    }
    result
}

fn validate_resource_directory(
    field: &'static str,
    path: Option<&Path>,
) -> Result<(), StorageError> {
    if let Some(path) = path.filter(|path| !path.is_absolute()) {
        return Err(StorageError::ResourceDirectoryMustBeAbsolute {
            field,
            path: path.to_path_buf(),
        });
    }
    Ok(())
}
