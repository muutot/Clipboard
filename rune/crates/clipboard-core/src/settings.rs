//! Settings schema for the Rune preview (ADR-01/08/09).
//!
//! The released app persists ~28 panels of settings in `conf/conf.json`. M3 does not implement a
//! CSS engine and does not invent a second settings vocabulary: each setting is a typed value in
//! this schema, identified by a stable dotted key such as `general.theme`. A theme pack is a
//! separate map of token names (`tokens.rs` in the app crate) and never carries selectors.
//!
//! This module owns only the data model and its validation. Rendering lives in the app crate;
//! persistence uses `PreviewConfig::save_atomic` for the values M0–M2 already read and a
//! `settings` object for the rest.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A panel identifier, stable across renames of the visible label.
pub type PanelId = &'static str;

/// Top-level sections in the released settings window (`src/lib/settings-navigation.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Section {
    General,
    Appearance,
    Capture,
    Storage,
    Keyboard,
    Tags,
    Ocr,
    Sync,
    Statistics,
    About,
}

impl Section {
    pub const ALL: [Self; 10] = [
        Self::General,
        Self::Appearance,
        Self::Capture,
        Self::Storage,
        Self::Keyboard,
        Self::Tags,
        Self::Ocr,
        Self::Sync,
        Self::Statistics,
        Self::About,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Capture => "capture",
            Self::Storage => "storage",
            Self::Keyboard => "keyboard",
            Self::Tags => "tags",
            Self::Ocr => "ocr",
            Self::Sync => "sync",
            Self::Statistics => "statistics",
            Self::About => "about",
        }
    }
}

/// The control a panel uses to edit one setting. Mirrors the released settings primitives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Control {
    Toggle,
    Select,
    Slider,
    Text,
    Number,
    Path,
    Color,
    /// Read-only fact (statistics, about) with no editor.
    Info,
}

/// One setting's schema. `key` is stable and maps into the persisted JSON; `default` is a JSON
/// value so the same machinery handles booleans, numbers and strings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingDef {
    pub key: &'static str,
    pub label: &'static str,
    pub control: Control,
    pub default: serde_json::Value,
    /// Slider/select bounds; ignored by other controls.
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    /// Allowed values for `Select`.
    #[serde(default)]
    pub options: Vec<&'static str>,
}

impl SettingDef {
    pub fn toggle(key: &'static str, label: &'static str, default: bool) -> Self {
        Self {
            key,
            label,
            control: Control::Toggle,
            default: serde_json::Value::Bool(default),
            min: None,
            max: None,
            options: Vec::new(),
        }
    }

    pub fn select(
        key: &'static str,
        label: &'static str,
        default: &'static str,
        options: &[&'static str],
    ) -> Self {
        Self {
            key,
            label,
            control: Control::Select,
            default: serde_json::Value::String(default.into()),
            min: None,
            max: None,
            options: options.to_vec(),
        }
    }

    pub fn slider(
        key: &'static str,
        label: &'static str,
        default: f64,
        min: f64,
        max: f64,
    ) -> Self {
        Self {
            key,
            label,
            control: Control::Slider,
            default: serde_json::json!(default),
            min: Some(min),
            max: Some(max),
            options: Vec::new(),
        }
    }

    /// Validates a value against this definition. Returns a normalized value (clamped slider,
    /// checked select option) or an error describing why it must be rejected.
    pub fn validate(&self, value: &serde_json::Value) -> Result<serde_json::Value, String> {
        match self.control {
            Control::Toggle => match value {
                serde_json::Value::Bool(_) => Ok(value.clone()),
                _ => Err(format!("{} must be a boolean", self.key)),
            },
            Control::Select => {
                let text = value
                    .as_str()
                    .ok_or_else(|| format!("{} must be a string", self.key))?;
                if self.options.contains(&text) {
                    Ok(serde_json::Value::String(text.into()))
                } else {
                    Err(format!("{} is not one of {:?}", self.key, self.options))
                }
            }
            Control::Slider | Control::Number => {
                let number = value
                    .as_f64()
                    .ok_or_else(|| format!("{} must be a number", self.key))?;
                let min = self.min.unwrap_or(f64::NEG_INFINITY);
                let max = self.max.unwrap_or(f64::INFINITY);
                let clamped = number.clamp(min, max);
                Ok(serde_json::json!(clamped))
            }
            Control::Text | Control::Path | Control::Color => match value {
                serde_json::Value::String(_) => Ok(value.clone()),
                _ => Err(format!("{} must be a string", self.key)),
            },
            Control::Info => Err(format!("{} is read-only", self.key)),
        }
    }
}

/// One panel: a stable id, its section, a human label, and the settings it exposes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Panel {
    pub id: PanelId,
    pub section: Section,
    pub label: &'static str,
    pub settings: Vec<SettingDef>,
}

/// The preview's settings store: defaults plus user overrides, keyed by stable setting key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsStore {
    #[serde(default)]
    pub values: BTreeMap<String, serde_json::Value>,
}

impl SettingsStore {
    pub fn get(&self, key: &str, default: &serde_json::Value) -> serde_json::Value {
        self.values
            .get(key)
            .cloned()
            .unwrap_or_else(|| default.clone())
    }

    /// Applies a validated value. Unknown keys are accepted so a preview build can read a config
    /// written by a newer release without discarding settings it does not understand yet.
    pub fn set(&mut self, key: impl Into<String>, value: serde_json::Value) {
        self.values.insert(key.into(), value);
    }

    /// Starts from the inventory's declared defaults rather than an empty map, so export/reset
    /// have one source of truth (`SettingsInventory::defaults()`) and a field is never read as a
    /// bare `null` just because the user never touched it.
    pub fn with_defaults(defaults: BTreeMap<String, serde_json::Value>) -> Self {
        Self { values: defaults }
    }

    /// Returns the keys whose values differ from the inventory defaults. Useful for export and
    /// for showing which settings the preview has actually overridden.
    pub fn overrides(
        &self,
        defaults: &BTreeMap<String, serde_json::Value>,
    ) -> BTreeMap<String, serde_json::Value> {
        self.values
            .iter()
            .filter(|(key, value)| defaults.get(*key) != Some(*value))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ten_sections_match_the_released_navigation() {
        assert_eq!(Section::ALL.len(), 10);
        let names: Vec<_> = Section::ALL
            .iter()
            .map(|section| section.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "general",
                "appearance",
                "capture",
                "storage",
                "keyboard",
                "tags",
                "ocr",
                "sync",
                "statistics",
                "about"
            ]
        );
    }

    #[test]
    fn slider_values_are_clamped_and_selects_are_checked() {
        let slider = SettingDef::slider("general.windowTransparency", "Opacity", 95.0, 60.0, 100.0);
        assert_eq!(
            slider.validate(&serde_json::json!(3)).expect("clamp"),
            serde_json::json!(60.0)
        );
        let select = SettingDef::select(
            "general.theme",
            "Theme",
            "system",
            &["system", "dark", "light"],
        );
        assert_eq!(
            select
                .validate(&serde_json::Value::String("dark".into()))
                .expect("valid"),
            serde_json::Value::String("dark".into())
        );
        assert!(
            select
                .validate(&serde_json::Value::String("neon".into()))
                .is_err()
        );
    }

    #[test]
    fn a_toggle_rejects_a_string_and_info_settings_are_read_only() {
        let toggle = SettingDef::toggle("general.alwaysOnTop", "Always on top", false);
        assert!(
            toggle
                .validate(&serde_json::Value::String("true".into()))
                .is_err()
        );
        let info = SettingDef {
            key: "about.version",
            label: "Version",
            control: Control::Info,
            default: serde_json::Value::Null,
            min: None,
            max: None,
            options: Vec::new(),
        };
        assert!(info.validate(&serde_json::json!("2.0")).is_err());
    }

    #[test]
    fn defaults_and_overrides_have_one_source_of_truth() {
        let defaults = BTreeMap::from([
            ("general.theme".to_owned(), serde_json::json!("system")),
            ("general.language".to_owned(), serde_json::json!("system")),
        ]);
        let mut store = SettingsStore::with_defaults(defaults.clone());
        assert_eq!(
            store.get("general.theme", &serde_json::json!("light")),
            serde_json::json!("system")
        );
        assert!(
            store.overrides(&defaults).is_empty(),
            "untouched fields are not overrides"
        );

        store.set("general.theme", serde_json::json!("dark"));
        let overrides = store.overrides(&defaults);
        assert_eq!(overrides.len(), 1);
        assert_eq!(
            overrides.get("general.theme"),
            Some(&serde_json::json!("dark"))
        );
    }

    #[test]
    fn settings_store_round_trips_through_json() {
        let mut store = SettingsStore::default();
        store.set("general.theme", serde_json::json!("dark"));
        let bytes = serde_json::to_vec(&store).expect("serialize");
        let loaded: SettingsStore = serde_json::from_slice(&bytes).expect("deserialize");
        assert_eq!(
            loaded.get("general.theme", &serde_json::json!("system")),
            serde_json::json!("dark")
        );
        assert_eq!(
            loaded.get("general.language", &serde_json::json!("system")),
            serde_json::json!("system")
        );
    }
}
