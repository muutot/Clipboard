//! A read-only view of the settings the released Tauri build already persists.
//!
//! M0 does not own settings (that is M3). It only needs enough of `conf/conf.json` to open the
//! window the way the user configured the released app: size, position, theme, opacity, language
//! and the two lifecycle switches. Everything is read with `#[serde(default)]` and an unknown
//! field is ignored, so a config written by a newer released build still loads: a preview build
//! must never fail to start because it does not understand a setting.
//!
//! Nothing here writes. `config_file` under the preview root stays unused until M3, when the
//! preview gets its own settings surface.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::paths::Paths;

/// What the preview window needs from the released app's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewConfig {
    pub window: WindowSettings,
    pub general: GeneralSettings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowSettings {
    /// Open at login. Read for M4; M0 only reports it.
    pub launch_at_startup: bool,
    /// Closing the main window hides it instead of quitting.
    pub close_to_tray: bool,
    pub single_instance: bool,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneralSettings {
    /// `system`, `light`, `dark` or `custom`, as the released frontend persists it.
    pub theme: String,
    /// `system` or a locale tag such as `zh-CN` / `en`.
    pub language: String,
    /// `mono` or `system`.
    pub ui_font_family: String,
    /// Window opacity percentage, 60–100.
    pub window_transparency: u8,
    /// `off`, `acrylic` or `mica`.
    pub window_effect: String,
    pub always_on_top: bool,
    pub use_system_title_bar: bool,
    pub log_level: String,
}

impl Default for PreviewConfig {
    fn default() -> Self {
        Self {
            window: WindowSettings {
                launch_at_startup: false,
                close_to_tray: true,
                single_instance: true,
                x: None,
                y: None,
                width: None,
                height: None,
            },
            general: GeneralSettings {
                theme: "system".to_owned(),
                language: "system".to_owned(),
                ui_font_family: "mono".to_owned(),
                window_transparency: 95,
                window_effect: "off".to_owned(),
                always_on_top: false,
                use_system_title_bar: false,
                log_level: "info".to_owned(),
            },
        }
    }
}

impl PreviewConfig {
    /// Reads the released build's config, falling back to [`PreviewConfig::default`] when the
    /// file is missing, unreadable or unparsable.
    ///
    /// Every failure is reported through `warn` and is *not* fatal: a preview build that refuses
    /// to start because the released app's config is being written at that instant would be
    /// worse than one that starts with defaults.
    pub fn load(paths: &Paths, mut warn: impl FnMut(&str)) -> Self {
        let path = paths.existing_config_file();
        match Self::read(&path) {
            Ok(config) => config,
            Err(LoadError::Missing) => {
                warn(&format!(
                    "no released config at {}; starting with defaults",
                    path.display()
                ));
                Self::default()
            }
            Err(LoadError::Unreadable(reason)) => {
                warn(&format!(
                    "cannot read {} ({reason}); starting with defaults",
                    path.display()
                ));
                Self::default()
            }
        }
    }

    /// Reads one config file. Separate from [`Self::load`] so tests can point at a fixture.
    pub fn read(path: &Path) -> Result<Self, LoadError> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(LoadError::Missing);
            }
            Err(error) => return Err(LoadError::Unreadable(error.to_string())),
        };
        let file: ConfigFile = serde_json::from_slice(&bytes)
            .map_err(|error| LoadError::Unreadable(error.to_string()))?;
        Ok(Self::from_file(file))
    }

    fn from_file(file: ConfigFile) -> Self {
        let defaults = Self::default();
        Self {
            window: WindowSettings {
                launch_at_startup: file.window.launch_at_startup,
                close_to_tray: file.window.close_to_tray,
                single_instance: file.window.single_instance,
                x: file.window.x,
                y: file.window.y,
                width: file.window.width,
                height: file.window.height,
            },
            general: GeneralSettings {
                theme: file.general.theme,
                language: file.general.language,
                ui_font_family: file.general.ui_font_family,
                // The slider runs 60鈥?00; a value outside that range would make the window
                // invisible or brighter than opaque, so clamp rather than trust the file.
                window_transparency: file.general.window_transparency.clamp(60, 100),
                window_effect: file.general.window_effect,
                always_on_top: file.general.always_on_top,
                use_system_title_bar: file.general.use_system_title_bar,
                log_level: file.general.log_level,
            },
        }
        .or_defaults(defaults)
    }

    /// Keeps every field but replaces an empty string with the default, so a hand-edited config
    /// with `"theme": ""` behaves like a missing one.
    fn or_defaults(self, defaults: Self) -> Self {
        let pick = |value: String, fallback: String| {
            if value.trim().is_empty() {
                fallback
            } else {
                value
            }
        };
        Self {
            window: self.window,
            general: GeneralSettings {
                theme: pick(self.general.theme, defaults.general.theme),
                language: pick(self.general.language, defaults.general.language),
                ui_font_family: pick(self.general.ui_font_family, defaults.general.ui_font_family),
                window_transparency: self.general.window_transparency,
                window_effect: pick(self.general.window_effect, defaults.general.window_effect),
                always_on_top: self.general.always_on_top,
                use_system_title_bar: self.general.use_system_title_bar,
                log_level: pick(self.general.log_level, defaults.general.log_level),
            },
        }
    }

    /// Writes this config to the preview's own `conf/conf.json` atomically.
    ///
    /// ADR-06: this is the preview data root, never the released app's directory. The write uses
    /// a temp file + rename so a crash cannot leave a half-written JSON that would be quarantined
    /// on the next launch. Values are clamped/validated the same way as on read.
    pub fn save_atomic(&self, path: &Path) -> Result<(), SaveError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| SaveError::Io(error.to_string()))?;
        }
        let file = ConfigFile {
            window: WindowFile {
                launch_at_startup: self.window.launch_at_startup,
                close_to_tray: self.window.close_to_tray,
                single_instance: self.window.single_instance,
                x: self.window.x,
                y: self.window.y,
                width: self.window.width,
                height: self.window.height,
            },
            general: GeneralFile {
                theme: self.general.theme.clone(),
                language: self.general.language.clone(),
                ui_font_family: self.general.ui_font_family.clone(),
                window_transparency: self.general.window_transparency.clamp(60, 100),
                window_effect: self.general.window_effect.clone(),
                always_on_top: self.general.always_on_top,
                use_system_title_bar: self.general.use_system_title_bar,
                log_level: self.general.log_level.clone(),
            },
        };
        let bytes =
            serde_json::to_vec_pretty(&file).map_err(|error| SaveError::Io(error.to_string()))?;
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, &bytes).map_err(|error| SaveError::Io(error.to_string()))?;
        std::fs::rename(&temp, path).map_err(|error| SaveError::Io(error.to_string()))?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// The file does not exist: a first run, or the released build was never started.
    Missing,
    /// The file exists but could not be read or parsed.
    Unreadable(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => f.write_str("config file does not exist"),
            Self::Unreadable(reason) => write!(f, "config file is unreadable: {reason}"),
        }
    }
}

impl std::error::Error for LoadError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    Io(String),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(reason) => write!(f, "config write failed: {reason}"),
        }
    }
}

impl std::error::Error for SaveError {}

// The persisted shape. Only the fields M0 reads; `serde` ignores the rest.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ConfigFile {
    window: WindowFile,
    general: GeneralFile,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WindowFile {
    launch_at_startup: bool,
    close_to_tray: bool,
    single_instance: bool,
    x: Option<i32>,
    y: Option<i32>,
    width: Option<u32>,
    height: Option<u32>,
}

impl Default for WindowFile {
    fn default() -> Self {
        Self {
            launch_at_startup: false,
            close_to_tray: true,
            single_instance: true,
            x: None,
            y: None,
            width: None,
            height: None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct GeneralFile {
    theme: String,
    language: String,
    ui_font_family: String,
    window_transparency: u8,
    window_effect: String,
    always_on_top: bool,
    use_system_title_bar: bool,
    log_level: String,
}

impl Default for GeneralFile {
    fn default() -> Self {
        let defaults = PreviewConfig::default();
        Self {
            theme: defaults.general.theme,
            language: defaults.general.language,
            ui_font_family: defaults.general.ui_font_family,
            window_transparency: defaults.general.window_transparency,
            window_effect: defaults.general.window_effect,
            always_on_top: defaults.general.always_on_top,
            use_system_title_bar: defaults.general.use_system_title_bar,
            log_level: defaults.general.log_level,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        crate::test_support::scratch(tag)
    }

    #[test]
    fn reads_the_settings_the_released_build_persists() {
        let directory = temp_dir("full");
        let path = directory.join("conf.json");
        std::fs::write(
            &path,
            r#"{
                "window": { "launchAtStartup": true, "closeToTray": false, "singleInstance": false,
                            "x": 120, "y": 64, "width": 900, "height": 620 },
                "general": { "theme": "dark", "language": "zh-CN", "uiFontFamily": "system",
                             "windowTransparency": 88, "windowEffect": "mica",
                             "alwaysOnTop": true, "useSystemTitleBar": true, "logLevel": "debug" }
            }"#,
        )
        .expect("write fixture");

        let config = PreviewConfig::read(&path).expect("parse fixture");

        assert_eq!(config.window.x, Some(120));
        assert_eq!(config.window.width, Some(900));
        assert!(!config.window.close_to_tray);
        assert!(!config.window.single_instance);
        assert!(config.window.launch_at_startup);
        assert_eq!(config.general.theme, "dark");
        assert_eq!(config.general.language, "zh-CN");
        assert_eq!(config.general.window_transparency, 88);
        assert_eq!(config.general.window_effect, "mica");
        assert_eq!(config.general.log_level, "debug");
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn unknown_and_missing_fields_fall_back_to_defaults() {
        let directory = temp_dir("partial");
        let path = directory.join("conf.json");
        // A newer released build wrote fields this preview does not know, and omitted others.
        std::fs::write(
            &path,
            r#"{ "general": { "theme": "light", "someFutureSetting": { "nested": [1, 2] } },
                 "storage": { "customRoot": "D:/clips" } }"#,
        )
        .expect("write fixture");

        let config = PreviewConfig::read(&path).expect("parse fixture");
        let defaults = PreviewConfig::default();

        assert_eq!(config.general.theme, "light");
        assert_eq!(config.general.language, defaults.general.language);
        assert_eq!(config.window, defaults.window);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_missing_file_is_reported_as_missing_not_as_corruption() {
        let directory = temp_dir("missing");
        let error = PreviewConfig::read(&directory.join("conf.json")).expect_err("no file");
        assert!(matches!(error, LoadError::Missing));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn malformed_json_is_an_error_rather_than_silent_defaults() {
        let directory = temp_dir("malformed");
        let path = directory.join("conf.json");
        std::fs::write(&path, b"{ not json").expect("write fixture");
        assert!(matches!(
            PreviewConfig::read(&path),
            Err(LoadError::Unreadable(_))
        ));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn load_reports_the_failure_and_still_returns_defaults() {
        let directory = temp_dir("load");
        let paths = Paths::resolve(Some(directory.clone()), None);
        let mut warned = Vec::new();

        let config = PreviewConfig::load(&paths, |message| warned.push(message.to_owned()));

        assert_eq!(config, PreviewConfig::default());
        assert_eq!(warned.len(), 1, "a missing config must be reported once");
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn an_out_of_range_opacity_is_clamped_instead_of_hiding_the_window() {
        let directory = temp_dir("opacity");
        let path = directory.join("conf.json");
        std::fs::write(&path, r#"{ "general": { "windowTransparency": 3 } }"#)
            .expect("write fixture");
        let config = PreviewConfig::read(&path).expect("parse fixture");
        assert_eq!(config.general.window_transparency, 60);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn blank_strings_behave_like_absent_ones() {
        let directory = temp_dir("blank");
        let path = directory.join("conf.json");
        std::fs::write(
            &path,
            r#"{ "general": { "theme": "", "language": "   " } }"#,
        )
        .expect("write fixture");
        let config = PreviewConfig::read(&path).expect("parse fixture");
        let defaults = PreviewConfig::default();
        assert_eq!(config.general.theme, defaults.general.theme);
        assert_eq!(config.general.language, defaults.general.language);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn save_atomic_round_trips_into_the_preview_root() {
        let directory = temp_dir("save");
        let path = directory.join("conf.json");
        let mut config = PreviewConfig::default();
        config.general.theme = "dark".into();
        config.general.window_transparency = 70;
        config.window.close_to_tray = false;
        config.save_atomic(&path).expect("save");

        let loaded = PreviewConfig::read(&path).expect("read back");
        assert_eq!(loaded.general.theme, "dark");
        assert_eq!(loaded.general.window_transparency, 70);
        assert!(!loaded.window.close_to_tray);

        // No temp file is left behind by a successful atomic write.
        assert!(!directory.join("conf.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn the_config_file_name_matches_the_released_build() {
        let directory = temp_dir("names");
        let paths = Paths::resolve(Some(directory.clone()), None);
        assert_eq!(
            paths.existing_config_file().file_name().unwrap(),
            "conf.json"
        );
        assert_eq!(
            paths
                .existing_config_file()
                .parent()
                .unwrap()
                .file_name()
                .unwrap(),
            "conf",
            "the released build reads conf/conf.json"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
