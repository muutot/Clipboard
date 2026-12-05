//! The 29-section settings route table (M3), derived from `src/lib/settings-navigation.ts`.
//!
//! This file owns only routing: stable section ids, their top-level group and the migration
//! batch. Field-level schema comes from the generated `settings_inventory` (163 fields) — keeping
//! the two apart avoids the duplicate, hand-written setting definitions the first draft had.
//! An inventory of section ids is checked against this table in tests so the two never drift.

use crate::settings::Section;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Batch {
    GeneralAppearance,
    StorageContent,
    CapabilityInfo,
}

impl Batch {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GeneralAppearance => "general-appearance",
            Self::StorageContent => "storage-content",
            Self::CapabilityInfo => "capability-info",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionEntry {
    pub id: &'static str,
    pub section: Section,
    pub label: &'static str,
    pub batch: Batch,
}

/// All 29 sections in the order used by the Svelte settings navigation: 28 navigable plus the
/// search-only `capture_source`. Built once and shared: the settings window rebuilds on every
/// search keystroke, so re-allocating 29 route entries per render was pure overhead.
pub fn sections() -> &'static [SectionEntry] {
    static SECTIONS: std::sync::OnceLock<Vec<SectionEntry>> = std::sync::OnceLock::new();
    SECTIONS.get_or_init(build_sections)
}

fn build_sections() -> Vec<SectionEntry> {
    let mut entries = Vec::new();
    let mut add = |id, section, label, batch| {
        entries.push(SectionEntry {
            id,
            section,
            label,
            batch,
        });
    };

    // Batch 1: general / appearance (9).
    add(
        "general_general",
        Section::General,
        "General",
        Batch::GeneralAppearance,
    );
    add(
        "general_window",
        Section::General,
        "Window",
        Batch::GeneralAppearance,
    );
    add(
        "general_search",
        Section::General,
        "Search",
        Batch::GeneralAppearance,
    );
    add(
        "general_items",
        Section::General,
        "Items",
        Batch::GeneralAppearance,
    );
    add(
        "theme",
        Section::Appearance,
        "Theme",
        Batch::GeneralAppearance,
    );
    add(
        "font",
        Section::Appearance,
        "Font",
        Batch::GeneralAppearance,
    );
    add(
        "layout",
        Section::Appearance,
        "Layout",
        Batch::GeneralAppearance,
    );
    add(
        "icons",
        Section::Appearance,
        "Icons",
        Batch::GeneralAppearance,
    );
    add(
        "custom_css",
        Section::Appearance,
        "Theme tokens",
        Batch::GeneralAppearance,
    );

    // Batch 2: storage / content (9).
    add(
        "storage_paths",
        Section::Storage,
        "Storage paths",
        Batch::StorageContent,
    );
    add(
        "storage_limits",
        Section::Storage,
        "Limits",
        Batch::StorageContent,
    );
    add(
        "storage_tools",
        Section::Storage,
        "Tools",
        Batch::StorageContent,
    );
    add(
        "capture",
        Section::Capture,
        "Capture",
        Batch::StorageContent,
    );
    add(
        "capture_privacy",
        Section::Capture,
        "Privacy",
        Batch::StorageContent,
    );
    add(
        "capture_icons",
        Section::Capture,
        "Icon cache",
        Batch::StorageContent,
    );
    add(
        "capture_source",
        Section::Capture,
        "Source mapping",
        Batch::StorageContent,
    );
    add("tags", Section::Tags, "Tags", Batch::StorageContent);
    add(
        "tags_rules",
        Section::Tags,
        "Auto tags",
        Batch::StorageContent,
    );

    // Batch 3: capability / info (11).
    add(
        "sync_cloud",
        Section::Sync,
        "Cloud sync",
        Batch::CapabilityInfo,
    );
    add(
        "sync_advanced",
        Section::Sync,
        "Sync advanced",
        Batch::CapabilityInfo,
    );
    add("sync_s3", Section::Sync, "S3", Batch::CapabilityInfo);
    add(
        "keyboard_system",
        Section::Keyboard,
        "System shortcuts",
        Batch::CapabilityInfo,
    );
    add(
        "keyboard_item",
        Section::Keyboard,
        "Item shortcuts",
        Batch::CapabilityInfo,
    );
    add(
        "keyboard_quick",
        Section::Keyboard,
        "Quick copy",
        Batch::CapabilityInfo,
    );
    add(
        "keyboard_switch",
        Section::Keyboard,
        "Switch filters",
        Batch::CapabilityInfo,
    );
    add(
        "keyboard_float",
        Section::Keyboard,
        "Float panel",
        Batch::CapabilityInfo,
    );
    add("ocr", Section::Ocr, "OCR", Batch::CapabilityInfo);
    add(
        "statistics",
        Section::Statistics,
        "Statistics",
        Batch::CapabilityInfo,
    );
    add("about", Section::About, "About", Batch::CapabilityInfo);

    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_29_sections_are_unique_and_stable() {
        let entries = sections();
        assert_eq!(entries.len(), 29, "28 navigable + 1 search-only section");
        let mut ids: Vec<_> = entries.iter().map(|entry| entry.id).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "section ids must be unique route keys");
    }

    #[test]
    fn the_three_batches_match_the_design_inventory() {
        let entries = sections();
        let count = |batch| entries.iter().filter(|entry| entry.batch == batch).count();
        assert_eq!(count(Batch::GeneralAppearance), 9);
        assert_eq!(count(Batch::StorageContent), 9);
        assert_eq!(count(Batch::CapabilityInfo), 11);
    }

    #[test]
    fn capture_source_is_the_search_only_section() {
        let entry = sections()
            .iter()
            .find(|entry| entry.id == "capture_source")
            .expect("search-only section");
        assert_eq!(entry.section, Section::Capture);
        assert_eq!(entry.batch, Batch::StorageContent);
    }

    #[test]
    fn every_route_has_a_generated_inventory_section() {
        // The hand-written route table and the generated inventory must stay in lockstep; a new
        // navigation section without fields would otherwise render as an empty detail pane.
        let inventory = crate::settings_inventory::SettingsInventory::from_json(include_bytes!(
            "../../../assets/settings-inventory.json"
        ))
        .expect("embedded inventory");
        for entry in sections() {
            assert!(
                inventory.section(entry.id).is_some(),
                "section {} has no generated fields",
                entry.id
            );
        }
    }
}
