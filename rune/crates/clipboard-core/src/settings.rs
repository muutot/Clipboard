//! Settings vocabulary shared by the preview's windows.
//!
//! The field schema itself lives in `settings_inventory` (generated from the released Svelte
//! settings system); this module keeps only the stable top-level sections and the user's override
//! store. Keeping these separate avoids the two-track model the first draft had — one hand-written
//! `SettingDef` set that could never match the generated 163 fields.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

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

/// The preview's settings store: default values plus user overrides, keyed by stable setting id.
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

    /// Applies a value. Validation is the caller's job (`FieldDef::validate`); unknown keys are
    /// accepted so a newer release's config can be read without discarding settings we don't know.
    pub fn set(&mut self, key: impl Into<String>, value: serde_json::Value) {
        self.values.insert(key.into(), value);
    }

    /// Starts from the inventory's declared defaults rather than an empty map, so export/reset
    /// have one source of truth (`SettingsInventory::defaults()`).
    pub fn with_defaults(defaults: BTreeMap<String, serde_json::Value>) -> Self {
        Self { values: defaults }
    }

    /// Keys whose values differ from the inventory defaults.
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
