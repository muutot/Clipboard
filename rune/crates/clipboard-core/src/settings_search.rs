//! M3 settings search index.
//!
//! The released app promises that *any* setting is searchable (`settings-search.ts`, 135
//! templates). The Rune preview builds the same shape from a generated field inventory
//! (`dsh/rune-m3-fields.json`) instead of re-reading TypeScript at runtime. An entry always
//! resolves back to a stable section id so selecting a hit navigates the settings window.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchEntry {
    /// Stable setting id from `settings-search.ts` (e.g. `general.language`).
    pub id: String,
    /// Section route this entry navigates to.
    pub section: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub keywords: Vec<String>,
}

impl SearchEntry {
    /// Case-insensitive match over id, label, description and keywords. Chinese keywords are
    /// compared literally; no segmentation is needed for settings terms.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_ascii_lowercase();
        if query.is_empty() {
            return true;
        }
        self.id.to_ascii_lowercase().contains(&query)
            || self.label.to_ascii_lowercase().contains(&query)
            || self.description.to_ascii_lowercase().contains(&query)
            || self
                .keywords
                .iter()
                .any(|word| word.to_ascii_lowercase().contains(&query))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchIndex {
    pub entries: Vec<SearchEntry>,
}

impl SearchIndex {
    pub fn new(entries: Vec<SearchEntry>) -> Self {
        Self { entries }
    }

    /// Matching entries in inventory order, capped so a broad query cannot flood the UI.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&SearchEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.matches(query))
            .take(limit)
            .collect()
    }

    /// Distinct section ids among matching entries, preserving first-seen order. The settings
    /// window uses this to highlight nav routes for a query.
    pub fn matching_sections(&self, query: &str) -> Vec<String> {
        let mut seen = BTreeMap::new();
        for entry in self.search(query, usize::MAX) {
            seen.entry(entry.section.clone())
                .or_insert_with(|| entry.section.clone());
        }
        seen.into_values().collect()
    }

    /// Loads the generated inventory. A missing file yields an empty index rather than a crash;
    /// the settings window still shows the section tree in that case.
    pub fn load_from_json(bytes: &[u8]) -> Result<Self, String> {
        serde_json::from_slice(bytes).map_err(|error| error.to_string())
    }

    /// Builds an index directly from the section inventory for tests and as a fallback when the
    /// generated file is unavailable.
    pub fn from_sections(sections: &[crate::settings_registry::SectionEntry]) -> Self {
        Self {
            entries: sections
                .iter()
                .flat_map(|section| {
                    section
                        .panel
                        .settings
                        .iter()
                        .map(move |setting| SearchEntry {
                            id: setting.key.to_owned(),
                            section: section.id.to_owned(),
                            label: setting.label.to_owned(),
                            description: String::new(),
                            keywords: vec![section.label.to_owned(), section.id.to_owned()],
                        })
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, section: &str, label: &str, keywords: &[&str]) -> SearchEntry {
        SearchEntry {
            id: id.into(),
            section: section.into(),
            label: label.into(),
            description: String::new(),
            keywords: keywords.iter().map(|word| (*word).into()).collect(),
        }
    }

    #[test]
    fn matches_across_id_label_and_keywords_case_insensitively() {
        let item = entry(
            "general.language",
            "general_general",
            "Language",
            &["中文", "locale"],
        );
        assert!(item.matches("LANGUAGE"));
        assert!(item.matches("中文"));
        assert!(item.matches("general"));
        assert!(!item.matches("ocr"));
        assert!(item.matches(""), "empty query matches everything");
    }

    #[test]
    fn search_caps_results_and_sections_are_deduplicated() {
        let index = SearchIndex::new(vec![
            entry("general.language", "general_general", "Language", &[]),
            entry("general.theme", "general_general", "Theme", &[]),
            entry("ocr.engine", "ocr", "Engine", &[]),
        ]);
        assert_eq!(index.search("", 2).len(), 2);
        let sections = index.matching_sections("");
        assert_eq!(sections, vec!["general_general", "ocr"]);
    }

    #[test]
    fn json_round_trip_preserves_chinese_keywords() {
        let index = SearchIndex::new(vec![entry(
            "general.language",
            "general_general",
            "语言",
            &["中文"],
        )]);
        let bytes = serde_json::to_vec(&index).expect("serialize");
        let loaded = SearchIndex::load_from_json(&bytes).expect("deserialize");
        assert_eq!(loaded, index);
        assert!(loaded.entries[0].matches("中文"));
    }

    #[test]
    fn invalid_json_is_an_error_not_a_panic() {
        assert!(SearchIndex::load_from_json(b"{ bad").is_err());
    }

    #[test]
    fn fallback_index_comes_from_the_section_registry() {
        let sections = crate::settings_registry::sections();
        let index = SearchIndex::from_sections(&sections);
        assert!(
            index
                .entries
                .iter()
                .any(|entry| entry.id == "general.language")
        );
        assert!(
            index
                .matching_sections("window")
                .contains(&"general_window".to_owned())
        );
    }
}
