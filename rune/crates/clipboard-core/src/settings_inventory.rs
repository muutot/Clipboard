//! Generated, owned settings inventory (M3).
//!
//! `dsh/rune-m3-fields.json` is extracted from the released Svelte settings system (29 sections,
//! 163 settings, 135 search templates) with source line evidence for every field. The Rune
//! preview embeds a compact JSON projection at compile time; unlike the hand-written registry
//! (`settings_registry.rs`, `&'static str` route keys), these types are owned so the full inventory
//! can drive the settings detail pane without leaking `'static` borrows.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// Numeric bounds and step, parsed from the panel source when explicitly present. `None`
    /// means the released panel did not state a range; the UI must not invent one silently.
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
}

fn default_control() -> String {
    "info".into()
}

impl FieldDef {
    pub fn is_editable(&self) -> bool {
        !matches!(self.control.as_str(), "info" | "custom")
    }

    /// Validates a candidate value against this field's control, allowed options and numeric
    /// bounds. This is the single validation contract for the preview: the normalized value is
    /// returned on success (sliders/numbers clamped to `min`/`max` when the panel declared them),
    /// an error describing the rejection otherwise. `info`/`custom` are read-only.
    pub fn validate(&self, value: &serde_json::Value) -> Result<serde_json::Value, String> {
        match self.control.as_str() {
            "toggle" => match value {
                serde_json::Value::Bool(_) => Ok(value.clone()),
                _ => Err(format!("{} must be a boolean", self.id)),
            },
            "select" => {
                let text = value
                    .as_str()
                    .ok_or_else(|| format!("{} must be a string", self.id))?;
                // An empty option list means the backend owns the enum (e.g. the generated
                // inventory cannot enumerate remote provider values), so the client must not
                // narrow arbitrary non-empty strings to a default and silently lose data.
                if self.options.is_empty() {
                    if text.is_empty() {
                        Err(format!("{} must be a non-empty string", self.id))
                    } else {
                        Ok(serde_json::Value::String(text.into()))
                    }
                } else if self.options.iter().any(|option| option == text) {
                    Ok(serde_json::Value::String(text.into()))
                } else {
                    Err(format!("{} is not one of {:?}", self.id, self.options))
                }
            }
            "slider" | "number" => {
                let number = value
                    .as_f64()
                    .ok_or_else(|| format!("{} must be a number", self.id))?;
                let min = self.min.unwrap_or(f64::NEG_INFINITY);
                let max = self.max.unwrap_or(f64::INFINITY);
                Ok(serde_json::json!(number.clamp(min, max)))
            }
            "text" | "path" | "color" => match value {
                serde_json::Value::String(_) => Ok(value.clone()),
                _ => Err(format!("{} must be a string", self.id)),
            },
            "info" | "custom" => Err(format!("{} is read-only", self.id)),
            other => Err(format!("{} has unknown control '{other}'", self.id)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InventorySection {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub settings: Vec<FieldDef>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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

    pub fn field(&self, id: &str) -> Option<&FieldDef> {
        self.sections
            .iter()
            .flat_map(|section| section.settings.iter())
            .find(|field| field.id == id)
    }

    /// Sanitizes a persisted store against the generated schema. Unknown keys are kept (a newer
    /// release may have written values this build does not know yet), but a known field whose
    /// stored value fails `FieldDef::validate` is dropped so it falls back to its declared default
    /// instead of reaching a control that cannot render it. Returns the reasons for the drops.
    pub fn validate_store(
        &self,
        store: &crate::settings::SettingsStore,
    ) -> (crate::settings::SettingsStore, Vec<String>) {
        let mut clean = store.clone();
        let mut reasons = Vec::new();
        let known: Vec<String> = clean.values.keys().cloned().collect();
        for id in known {
            if let Some(field) = self.field(&id)
                && let Err(error) = field.validate(&clean.values[&id])
            {
                clean.values.remove(&id);
                reasons.push(error);
            }
        }
        (clean, reasons)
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
    fn numeric_bounds_from_panel_source_are_preserved() {
        let inventory = SettingsInventory::from_json(FIXTURE.as_bytes()).expect("parse");
        let field = &inventory
            .section("general_general")
            .expect("section")
            .settings[0];
        assert_eq!(field.control, "select");
        assert!(field.min.is_none(), "a select has no numeric range");

        let ranged = r#"{"sections":[{"id":"s","label":"S","settings":[
            {"id":"n","label":"N","control":"slider","default":95,"min":60,"max":100,"step":5}
        ]}]}"#;
        let inventory = SettingsInventory::from_json(ranged.as_bytes()).expect("parse ranged");
        let field = &inventory.sections[0].settings[0];
        assert_eq!(
            (field.min, field.max, field.step),
            (Some(60.0), Some(100.0), Some(5.0))
        );
    }

    #[test]
    fn a_loaded_store_drops_invalid_known_values_but_keeps_unknown_keys() {
        let inventory = SettingsInventory::from_json(FIXTURE.as_bytes()).expect("parse");
        let mut store = crate::settings::SettingsStore::default();
        store.set("general.language", serde_json::json!("zh-CN")); // valid select
        store.set("general.toggle", serde_json::json!("yes")); // unknown key, keep as-is
        let (clean, reasons) = inventory.validate_store(&store);
        assert!(reasons.is_empty(), "unknown keys are not validated");
        assert_eq!(clean.values.len(), 2);

        let mut store = crate::settings::SettingsStore::default();
        store.set("general.language", serde_json::json!(42)); // invalid select value
        let (clean, reasons) = inventory.validate_store(&store);
        assert!(!reasons.is_empty(), "invalid value is reported");
        assert!(
            !clean.values.contains_key("general.language"),
            "invalid value is dropped"
        );
    }

    #[test]
    fn empty_options_select_keeps_backend_owned_values_on_load() {
        let inventory = SettingsInventory::from_json(
            r#"{"sections":[{"id":"sync","label":"Sync","settings":[
                {"id":"sync.provider","label":"Provider","control":"select",
                 "options":[],"default":"off"}
            ]}]}"#
                .as_bytes(),
        )
        .expect("parse");
        let field = inventory.field("sync.provider").expect("field");
        let legacy = serde_json::Value::String("lru".into());
        assert_eq!(field.validate(&legacy).expect("validate"), legacy);
        assert!(
            field
                .validate(&serde_json::Value::String(String::new()))
                .is_err()
        );

        let mut store = crate::settings::SettingsStore::default();
        store.set("sync.provider", legacy.clone());
        let (clean, reasons) = inventory.validate_store(&store);
        assert!(reasons.is_empty(), "backend-owned value is valid");
        assert_eq!(clean.values.get("sync.provider"), Some(&legacy));
    }

    #[test]
    fn malformed_json_is_an_error() {
        assert!(SettingsInventory::from_json(b"{ bad").is_err());
    }

    fn field(control: &str) -> FieldDef {
        FieldDef {
            id: "field.test".into(),
            label: "Test".into(),
            description: String::new(),
            control: control.into(),
            options: vec!["a".into(), "b".into()],
            default: None,
            keywords: Vec::new(),
            min: None,
            max: None,
            step: None,
        }
    }

    #[test]
    fn validate_accepts_well_typed_values_and_checks_selects() {
        assert_eq!(
            field("toggle")
                .validate(&serde_json::json!(true))
                .expect("toggle"),
            serde_json::json!(true)
        );
        assert!(
            field("toggle")
                .validate(&serde_json::Value::String("true".into()))
                .is_err()
        );
        assert_eq!(
            field("select")
                .validate(&serde_json::Value::String("b".into()))
                .expect("select"),
            serde_json::Value::String("b".into())
        );
        assert!(
            field("select")
                .validate(&serde_json::Value::String("neon".into()))
                .is_err()
        );
        for control in ["text", "path", "color"] {
            assert!(
                field(control)
                    .validate(&serde_json::Value::String("value".into()))
                    .is_ok(),
                "{control} accepts strings"
            );
            assert!(field(control).validate(&serde_json::json!(1)).is_err());
        }
    }

    #[test]
    fn validate_clamps_numbers_to_declared_bounds() {
        let mut numeric = field("slider");
        numeric.min = Some(60.0);
        numeric.max = Some(100.0);
        assert_eq!(
            numeric.validate(&serde_json::json!(3)).expect("clamp low"),
            serde_json::json!(60.0)
        );
        assert_eq!(
            numeric
                .validate(&serde_json::json!(500))
                .expect("clamp high"),
            serde_json::json!(100.0)
        );
        assert_eq!(
            numeric.validate(&serde_json::json!(95)).expect("in range"),
            serde_json::json!(95.0)
        );
        assert!(numeric.validate(&serde_json::json!("95")).is_err());
        let unbounded = field("number");
        assert!(
            unbounded.validate(&serde_json::json!(-1_000_000)).is_ok(),
            "no declared bound means no invented range"
        );
    }

    #[test]
    fn validate_rejects_read_only_fields() {
        for control in ["info", "custom"] {
            assert!(
                field(control)
                    .validate(&serde_json::json!("anything"))
                    .is_err(),
                "{control} is read-only"
            );
        }
    }
}
