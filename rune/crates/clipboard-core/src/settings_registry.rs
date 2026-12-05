//! The 29-section settings registry (M3), derived from the Svelte navigation/search index.
//!
//! Source of truth for the ids is `src/lib/settings-navigation.ts` (28 navigable sections plus
//! the search-only `capture_source`); the batch split follows `dsh/rune-m3-ui-design.md` §1.2.
//! Keeping ids stable matters: they are the route keys for the Rune settings window and the keys
//! used by settings search. Panel *content* is filled in incrementally; a section with no typed
//! settings yet is still a real route, not a stub that pretends to be implemented.

use crate::settings::{Panel, Section, SettingDef};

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

#[derive(Debug, Clone, PartialEq)]
pub struct SectionEntry {
    pub id: &'static str,
    pub section: Section,
    pub label: &'static str,
    pub batch: Batch,
    pub panel: Panel,
}

/// All 29 sections, in the order used by the Svelte settings navigation.
pub fn sections() -> Vec<SectionEntry> {
    let mut entries = Vec::new();
    let mut add = |id, section, label, batch, settings: Vec<SettingDef>| {
        entries.push(SectionEntry {
            id,
            section,
            label,
            batch,
            panel: Panel {
                id,
                section,
                label,
                settings,
            },
        });
    };

    // Batch 1: general / appearance (9).
    add(
        "general_general",
        Section::General,
        "General",
        Batch::GeneralAppearance,
        vec![
            SettingDef::select(
                "general.language",
                "Language",
                "system",
                &["system", "en", "zh-CN"],
            ),
            SettingDef::toggle("general.pinCopiedToTop", "Pin copied to top", true),
            SettingDef::toggle("general.useRecycleBin", "Use recycle bin", true),
        ],
    );
    add(
        "general_window",
        Section::General,
        "Window",
        Batch::GeneralAppearance,
        vec![
            SettingDef::slider("general.windowTransparency", "Opacity", 95.0, 60.0, 100.0),
            SettingDef::select(
                "general.windowEffect",
                "Effect",
                "off",
                &["off", "acrylic", "mica"],
            ),
            SettingDef::toggle("general.alwaysOnTop", "Always on top", false),
            SettingDef::toggle("window.closeToTray", "Close to tray", true),
        ],
    );
    add(
        "general_search",
        Section::General,
        "Search",
        Batch::GeneralAppearance,
        vec![
            SettingDef::select(
                "general.searchSuggestionMode",
                "Suggestions",
                "off",
                &["off", "history"],
            ),
            SettingDef::toggle("general.searchHistoryEnabled", "Remember searches", false),
            SettingDef::slider(
                "general.searchPageSizeLimit",
                "Page size",
                500.0,
                10.0,
                1000.0,
            ),
        ],
    );
    add(
        "general_items",
        Section::General,
        "Items",
        Batch::GeneralAppearance,
        vec![
            SettingDef::slider("general.pageSizeLimit", "Page size", 500.0, 10.0, 1000.0),
            SettingDef::toggle(
                "general.showToastNotifications",
                "Toast notifications",
                true,
            ),
        ],
    );
    add(
        "theme",
        Section::Appearance,
        "Theme",
        Batch::GeneralAppearance,
        vec![SettingDef::select(
            "general.theme",
            "Theme",
            "system",
            &["system", "light", "dark", "custom"],
        )],
    );
    add(
        "font",
        Section::Appearance,
        "Font",
        Batch::GeneralAppearance,
        vec![SettingDef::select(
            "general.uiFontFamily",
            "UI font",
            "mono",
            &["mono", "system"],
        )],
    );
    add(
        "layout",
        Section::Appearance,
        "Layout",
        Batch::GeneralAppearance,
        vec![
            SettingDef::toggle("general.useSystemTitleBar", "System title bar", false),
            SettingDef::toggle("general.rememberWindowPosition", "Remember position", false),
        ],
    );
    add(
        "icons",
        Section::Appearance,
        "Icons",
        Batch::GeneralAppearance,
        vec![],
    );
    add(
        "custom_css",
        Section::Appearance,
        "Theme tokens",
        Batch::GeneralAppearance,
        vec![SettingDef::toggle(
            "general.customCssEnabled",
            "Legacy custom CSS",
            false,
        )],
    );

    // Batch 2: storage / content (9).
    add(
        "storage_paths",
        Section::Storage,
        "Storage paths",
        Batch::StorageContent,
        vec![],
    );
    add(
        "storage_limits",
        Section::Storage,
        "Limits",
        Batch::StorageContent,
        vec![SettingDef::slider(
            "general.maxTextCaptureBytes",
            "Max text bytes",
            500000.0,
            1000.0,
            5000000.0,
        )],
    );
    add(
        "storage_tools",
        Section::Storage,
        "Tools",
        Batch::StorageContent,
        vec![],
    );
    add(
        "capture",
        Section::Capture,
        "Capture",
        Batch::StorageContent,
        vec![],
    );
    add(
        "capture_privacy",
        Section::Capture,
        "Privacy",
        Batch::StorageContent,
        vec![],
    );
    add(
        "capture_icons",
        Section::Capture,
        "Icon cache",
        Batch::StorageContent,
        vec![],
    );
    add(
        "capture_source",
        Section::Capture,
        "Source mapping",
        Batch::StorageContent,
        vec![],
    );
    add("tags", Section::Tags, "Tags", Batch::StorageContent, vec![]);
    add(
        "tags_rules",
        Section::Tags,
        "Auto tags",
        Batch::StorageContent,
        vec![],
    );

    // Batch 3: capability / info (11).
    add(
        "sync_cloud",
        Section::Sync,
        "Cloud sync",
        Batch::CapabilityInfo,
        vec![],
    );
    add(
        "sync_advanced",
        Section::Sync,
        "Sync advanced",
        Batch::CapabilityInfo,
        vec![],
    );
    add(
        "sync_s3",
        Section::Sync,
        "S3",
        Batch::CapabilityInfo,
        vec![],
    );
    add(
        "keyboard_system",
        Section::Keyboard,
        "System shortcuts",
        Batch::CapabilityInfo,
        vec![],
    );
    add(
        "keyboard_item",
        Section::Keyboard,
        "Item shortcuts",
        Batch::CapabilityInfo,
        vec![],
    );
    add(
        "keyboard_quick",
        Section::Keyboard,
        "Quick copy",
        Batch::CapabilityInfo,
        vec![],
    );
    add(
        "keyboard_switch",
        Section::Keyboard,
        "Switch filters",
        Batch::CapabilityInfo,
        vec![],
    );
    add(
        "keyboard_float",
        Section::Keyboard,
        "Float panel",
        Batch::CapabilityInfo,
        vec![],
    );
    add("ocr", Section::Ocr, "OCR", Batch::CapabilityInfo, vec![]);
    add(
        "statistics",
        Section::Statistics,
        "Statistics",
        Batch::CapabilityInfo,
        vec![],
    );
    add(
        "about",
        Section::About,
        "About",
        Batch::CapabilityInfo,
        vec![],
    );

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
            .into_iter()
            .find(|entry| entry.id == "capture_source")
            .expect("search-only section");
        assert_eq!(entry.section, Section::Capture);
        assert_eq!(entry.batch, Batch::StorageContent);
    }

    #[test]
    fn each_section_route_exposes_a_panel() {
        for entry in sections() {
            assert_eq!(entry.panel.id, entry.id);
            assert_eq!(entry.panel.section, entry.section);
        }
    }
}
