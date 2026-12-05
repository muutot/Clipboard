//! Generated, owned settings inventory (M3).
//!
//! `dsh/rune-m3-fields.json` is extracted from the released Svelte settings system (29 sections,
//! 163 settings, 135 search templates) with source line evidence for every field. The Rune
//! preview embeds a compact JSON projection at compile time; unlike the hand-written registry
//! (`settings_registry.rs`, `&'static str` route keys), these types are owned so the full inventory
//! can drive the settings detail pane without leaking `'static` borrows.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldDef {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    /// toggle / select / slider / text / number / path / color / info / custom
    #[serde(default = "default_control")]
    pub control: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
    #[serde(default)]
    pub keywords: Vec<String>,
}

fn default_control() -> String {
    "info".into()
}

impl FieldDef {
    pub fn is_editable(&self) -> bool {
        !matches!(self.control.as_str(), "info" | "custom")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InventorySection {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub settings: Vec<FieldDef>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsInventory {
    pub sections: Vec<InventorySection>,
}

impl SettingsInventory {
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        serde_json::from_slice(bytes).map_err(|error| error.to_string())
    }

    pub fn section(&self, id: &str) -> Option<&InventorySection> {
        self.sections.iter().find(|section| section.id == id)
    }

    /// Builds the search index projection used by the settings window. Includes every field, so
    /// sections whose fields came from panel source (sync_cloud/advanced/s3) are searchable too.
    pub fn search_entries(&self) -> Vec<crate::settings_search::SearchEntry> {
        self.sections
            .iter()
            .flat_map(|section| {
                section
                    .settings
                    .iter()
                    .map(move |field| crate::settings_search::SearchEntry {
                        id: field.id.clone(),
                        section: section.id.clone(),
                        label: field.label.clone(),
                        description: field.description.clone(),
                        keywords: field.keywords.clone(),
                    })
            })
            .collect()
    }

    /// Groups settings by section for value persistence lookups.
    pub fn defaults(&self) -> BTreeMap<String, serde_json::Value> {
        self.sections
            .iter()
            .flat_map(|section| section.settings.iter())
            .filter_map(|field| field.default.clone().map(|value| (field.id.clone(), value)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{
        "sections": [{
            "id": "general_general", "label": "General", "group": "general",
            "settings": [
                {"id": "general.language", "label": "Language", "control": "select",
                 "options": ["system", "en", "zh-CN"], "default": "system",
                 "keywords": ["中文", "locale"]},
                {"id": "about.version", "label": "Version", "control": "info"}
            ]
        }]
    }"#;

    #[test]
    fn parses_owned_inventory_and_marks_readonly_fields() {
        let inventory = SettingsInventory::from_json(FIXTURE.as_bytes()).expect("parse");
        let section = inventory.section("general_general").expect("section");
        assert_eq!(section.settings.len(), 2);
        assert!(section.settings[0].is_editable());
        assert!(!section.settings[1].is_editable());
        assert_eq!(section.settings[0].options, vec!["system", "en", "zh-CN"]);
    }

    #[test]
    fn search_entries_and_defaults_come_from_the_same_inventory() {
        let inventory = SettingsInventory::from_json(FIXTURE.as_bytes()).expect("parse");
        let entries = inventory.search_entries();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].matches("中文"));
        assert_eq!(entries[0].section, "general_general");
        let defaults = inventory.defaults();
        assert_eq!(
            defaults.get("general.language"),
            Some(&serde_json::json!("system"))
        );
        assert!(!defaults.contains_key("about.version"));
    }

    #[test]
    fn malformed_json_is_an_error() {
        assert!(SettingsInventory::from_json(b"{ bad").is_err());
    }
}
