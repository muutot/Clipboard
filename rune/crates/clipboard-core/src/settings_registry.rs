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

/// A secondary tab inside one primary settings group, mirroring the release's
/// `SettingsNavTargetDefinition` (`src/lib/settings-navigation.ts:75-301`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavTab {
    /// Stable section id; every value resolves through `sections()`.
    pub section_id: &'static str,
    /// Chinese label, taken verbatim from the release navigation spec.
    pub label: &'static str,
    /// Statistics-only sub-tab index: `0` storage / `1` performance / `2` memory. Mirrors the
    /// release's optional `statisticsTab`; `None` on every other tab.
    pub statistics_tab: Option<u8>,
}

/// One primary settings group and its ordered secondary tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavGroup {
    /// Group id; equal to `Section::as_str()` of every tab's section in this group.
    pub id: &'static str,
    /// Chinese label (`"OCR"` is the release's explicit `displayLabel`).
    pub label: &'static str,
    /// Ordered secondary tabs shown under this primary group.
    pub tabs: &'static [NavTab],
}

/// Statistics sub-tab indices shared by `NavTab::statistics_tab` and
/// `SettingsState::statistics_tab`.
pub const STATISTICS_TAB_STORAGE: u8 = 0;
pub const STATISTICS_TAB_PERFORMANCE: u8 = 1;
pub const STATISTICS_TAB_MEMORY: u8 = 2;

/// Ten primary groups / 30 tabs (28 unique sections; statistics contributes three tabs to one
/// section) from `src/lib/settings-navigation.ts:75-301`. `capture_source` is intentionally absent:
/// the release exposes it only through settings search, never in the two-level navigation.
///
/// Pure static data, independent of the 29 `SectionEntry` routes above; tests cross-check the two
/// tables so they cannot drift (every tab id resolves, group membership matches `Section`, and the
/// union of tab ids equals the 28 navigable sections).
static NAV_GROUPS: [NavGroup; 10] = [
    NavGroup {
        id: "general",
        label: "常规",
        tabs: &[
            NavTab {
                section_id: "general_general",
                label: "通用",
                statistics_tab: None,
            },
            NavTab {
                section_id: "general_window",
                label: "窗口",
                statistics_tab: None,
            },
            NavTab {
                section_id: "general_search",
                label: "搜索",
                statistics_tab: None,
            },
            NavTab {
                section_id: "general_items",
                label: "条目",
                statistics_tab: None,
            },
        ],
    },
    NavGroup {
        id: "appearance",
        label: "外观",
        tabs: &[
            NavTab {
                section_id: "theme",
                label: "主题",
                statistics_tab: None,
            },
            NavTab {
                section_id: "font",
                label: "字体",
                statistics_tab: None,
            },
            NavTab {
                section_id: "layout",
                label: "布局",
                statistics_tab: None,
            },
            NavTab {
                section_id: "icons",
                label: "图标",
                statistics_tab: None,
            },
            NavTab {
                section_id: "custom_css",
                label: "自定义 CSS",
                statistics_tab: None,
            },
        ],
    },
    NavGroup {
        id: "capture",
        label: "采集",
        tabs: &[
            NavTab {
                section_id: "capture",
                label: "忽略的应用",
                statistics_tab: None,
            },
            NavTab {
                section_id: "capture_privacy",
                label: "敏感内容过滤",
                statistics_tab: None,
            },
            NavTab {
                section_id: "capture_icons",
                label: "应用图标",
                statistics_tab: None,
            },
        ],
    },
    NavGroup {
        id: "storage",
        label: "存储",
        tabs: &[
            NavTab {
                section_id: "storage_paths",
                label: "存储路径",
                statistics_tab: None,
            },
            NavTab {
                section_id: "storage_limits",
                label: "容量与清理",
                statistics_tab: None,
            },
            NavTab {
                section_id: "storage_tools",
                label: "维护工具",
                statistics_tab: None,
            },
        ],
    },
    NavGroup {
        id: "sync",
        label: "云端",
        tabs: &[
            NavTab {
                section_id: "sync_cloud",
                label: "云端",
                statistics_tab: None,
            },
            NavTab {
                section_id: "sync_advanced",
                label: "高级设置",
                statistics_tab: None,
            },
            NavTab {
                section_id: "sync_s3",
                label: "S3",
                statistics_tab: None,
            },
        ],
    },
    NavGroup {
        id: "keyboard",
        label: "快捷键",
        tabs: &[
            NavTab {
                section_id: "keyboard_system",
                label: "全局",
                statistics_tab: None,
            },
            NavTab {
                section_id: "keyboard_item",
                label: "条目操作",
                statistics_tab: None,
            },
            NavTab {
                section_id: "keyboard_quick",
                label: "快速复制",
                statistics_tab: None,
            },
            NavTab {
                section_id: "keyboard_switch",
                label: "切换",
                statistics_tab: None,
            },
            NavTab {
                section_id: "keyboard_float",
                label: "悬浮面板",
                statistics_tab: None,
            },
        ],
    },
    NavGroup {
        id: "tags",
        label: "标签",
        tabs: &[
            NavTab {
                section_id: "tags",
                label: "管理标签",
                statistics_tab: None,
            },
            NavTab {
                section_id: "tags_rules",
                label: "自动标签规则",
                statistics_tab: None,
            },
        ],
    },
    NavGroup {
        id: "ocr",
        label: "OCR",
        tabs: &[NavTab {
            section_id: "ocr",
            label: "文字识别",
            statistics_tab: None,
        }],
    },
    NavGroup {
        id: "statistics",
        label: "统计",
        tabs: &[
            NavTab {
                section_id: "statistics",
                label: "存储分布",
                statistics_tab: Some(STATISTICS_TAB_STORAGE),
            },
            NavTab {
                section_id: "statistics",
                label: "性能",
                statistics_tab: Some(STATISTICS_TAB_PERFORMANCE),
            },
            NavTab {
                section_id: "statistics",
                label: "内存分析",
                statistics_tab: Some(STATISTICS_TAB_MEMORY),
            },
        ],
    },
    NavGroup {
        id: "about",
        label: "关于",
        tabs: &[NavTab {
            section_id: "about",
            label: "关于",
            statistics_tab: None,
        }],
    },
];

/// The release-parity two-level settings navigation: primary groups in display order, each with
/// its secondary tabs. Read-only static data; pair it with `SettingsState`'s group/tab indices.
pub fn nav_groups() -> &'static [NavGroup] {
    &NAV_GROUPS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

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

    /// The ten groups, their Chinese labels and their ordered section ids must match the release's
    /// `SETTINGS_NAV_GROUP_DEFINITIONS` item by item (agent-567 spec).
    #[test]
    fn nav_groups_match_the_release_structure() {
        let groups = nav_groups();
        assert_eq!(groups.len(), 10, "10 primary groups");
        let expected: [(&str, &str, &[&str]); 10] = [
            (
                "general",
                "常规",
                &[
                    "general_general",
                    "general_window",
                    "general_search",
                    "general_items",
                ],
            ),
            (
                "appearance",
                "外观",
                &["theme", "font", "layout", "icons", "custom_css"],
            ),
            (
                "capture",
                "采集",
                &["capture", "capture_privacy", "capture_icons"],
            ),
            (
                "storage",
                "存储",
                &["storage_paths", "storage_limits", "storage_tools"],
            ),
            ("sync", "云端", &["sync_cloud", "sync_advanced", "sync_s3"]),
            (
                "keyboard",
                "快捷键",
                &[
                    "keyboard_system",
                    "keyboard_item",
                    "keyboard_quick",
                    "keyboard_switch",
                    "keyboard_float",
                ],
            ),
            ("tags", "标签", &["tags", "tags_rules"]),
            ("ocr", "OCR", &["ocr"]),
            (
                "statistics",
                "统计",
                &["statistics", "statistics", "statistics"],
            ),
            ("about", "关于", &["about"]),
        ];
        for (group, (id, label, tab_ids)) in groups.iter().zip(expected) {
            assert_eq!(group.id, id);
            assert_eq!(group.label, label);
            let actual: Vec<_> = group.tabs.iter().map(|tab| tab.section_id).collect();
            assert_eq!(actual, tab_ids, "secondary tabs of group {id}");
        }
        assert_eq!(
            groups.iter().map(|group| group.tabs.len()).sum::<usize>(),
            30,
            "30 tabs: 28 unique sections + 2 extra statistics tabs"
        );
    }

    /// Every tab section exists in the 29-entry route table, and lives under the group whose id it
    /// matches. This is the cross-check that keeps the navigation table and the section registry
    /// from drifting apart (capture_source is search-only and never appears here).
    #[test]
    fn nav_tabs_resolve_to_registry_sections_of_the_same_group() {
        for group in nav_groups() {
            for tab in group.tabs {
                let entry = sections()
                    .iter()
                    .find(|entry| entry.id == tab.section_id)
                    .unwrap_or_else(|| {
                        panic!("nav tab {} is not in the section registry", tab.section_id)
                    });
                assert_eq!(
                    entry.section.as_str(),
                    group.id,
                    "nav tab {} is under group {} but its registry section is {}",
                    tab.section_id,
                    group.id,
                    entry.section.as_str()
                );
            }
        }
    }

    /// The union of all tab section ids is exactly the navigable 28 (all 29 minus search-only
    /// `capture_source`), with `statistics` repeated for its three sub-tabs.
    #[test]
    fn nav_covers_exactly_the_navigable_sections() {
        let tabbed: BTreeSet<_> = nav_groups()
            .iter()
            .flat_map(|group| group.tabs.iter().map(|tab| tab.section_id))
            .collect();
        let navigable: BTreeSet<_> = sections()
            .iter()
            .map(|entry| entry.id)
            .filter(|id| *id != "capture_source")
            .collect();
        assert_eq!(
            tabbed, navigable,
            "navigation must cover every navigable section once"
        );
        assert_eq!(tabbed.len(), 28);
    }

    /// Only the statistics group carries `statisticsTab`, and its three tabs are `0/1/2` in that
    /// order — the same values `SettingsState::statistics_tab` uses.
    #[test]
    fn only_statistics_tabs_carry_a_statistics_tab_index() {
        let mut statistics_tabs = 0;
        for group in nav_groups() {
            for tab in group.tabs {
                if group.id == "statistics" {
                    assert_eq!(tab.section_id, "statistics");
                    assert_eq!(tab.statistics_tab, Some(statistics_tabs));
                    statistics_tabs += 1;
                } else {
                    assert_eq!(
                        tab.statistics_tab, None,
                        "tab {} is not statistics",
                        tab.section_id
                    );
                }
            }
        }
        assert_eq!(statistics_tabs, 3);
        assert_eq!(STATISTICS_TAB_STORAGE, 0);
        assert_eq!(STATISTICS_TAB_PERFORMANCE, 1);
        assert_eq!(STATISTICS_TAB_MEMORY, 2);
    }
}
