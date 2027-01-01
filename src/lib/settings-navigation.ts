import type { IconName } from "#lib/types/clipboard.ts";

export const SETTINGS_SECTIONS = [
  "general_search",
  "general_items",
  "general_window",
  "general_general",
  "general_api",
  "layout",
  "font",
  "theme",
  "custom_css",
  "icons",
  "capture",
  "capture_source",
  "capture_privacy",
  "capture_icons",
  "storage_paths",
  "storage_limits",
  "storage_tools",
  "sync_cloud",
  "sync_advanced",
  "sync_s3",
  "keyboard_item",
  "keyboard_quick",
  "keyboard_system",
  "keyboard_switch",
  "keyboard_float",
  "tags",
  "tags_rules",
  "ocr",
  "statistics",
  "about",
] as const;

export type SettingsSection = (typeof SETTINGS_SECTIONS)[number];

/** Cross-window event that asks an open settings window to switch sections. */
export const SETTINGS_NAVIGATE_EVENT = "settings-navigate-section";

export function isSettingsSection(value: unknown): value is SettingsSection {
  return typeof value === "string" && (SETTINGS_SECTIONS as readonly string[]).includes(value);
}

/** Reads a validated `?section=` parameter from a settings route search string. */
export function settingsSectionFromSearch(search: string): SettingsSection | undefined {
  const value = new URLSearchParams(search).get("section");
  return isSettingsSection(value) ? value : undefined;
}

export const STATISTICS_TABS = ["storage", "performance", "memory"] as const;

export type StatisticsTab = (typeof STATISTICS_TABS)[number];

export const FONT_SUBSECTIONS = ["interface", "card"] as const;

export type FontSubsection = (typeof FONT_SUBSECTIONS)[number];

export type SettingsNavGroupId =
  | "general"
  | "appearance"
  | "capture"
  | "storage"
  | "sync"
  | "keyboard"
  | "tags"
  | "ocr"
  | "statistics"
  | "about";

export interface SettingsNavTargetDefinition {
  section: SettingsSection;
  statisticsTab?: StatisticsTab;
  labelKey: string;
  titleKey?: string;
  descriptionKey?: string;
}

export interface SettingsNavGroupDefinition {
  id: SettingsNavGroupId;
  icon: IconName;
  labelKey: string;
  displayLabel?: string;
  ariaLabelKey?: string;
  preserveTabOnPrimary?: boolean;
  tabs: readonly SettingsNavTargetDefinition[];
}

export const SETTINGS_NAV_GROUP_DEFINITIONS: readonly SettingsNavGroupDefinition[] = [
  {
    id: "general",
    icon: "sliders",
    labelKey: "storage.generalTab",
    tabs: [
      {
        section: "general_general",
        labelKey: "storage.generalGeneralTab",
        descriptionKey: "storage.generalGeneralDescription",
      },
      {
        section: "general_window",
        labelKey: "storage.generalWindowTab",
        descriptionKey: "storage.generalWindowDescription",
      },
      {
        section: "general_search",
        labelKey: "storage.generalSearchTab",
        descriptionKey: "storage.generalSearchDescription",
      },
      {
        section: "general_items",
        labelKey: "storage.generalItemsTab",
        descriptionKey: "storage.generalItemsDescription",
      },
      {
        section: "general_api",
        labelKey: "localApi.tabLabel",
        descriptionKey: "localApi.description",
      },
    ],
  },
  {
    id: "appearance",
    icon: "palette",
    labelKey: "storage.appearanceTab",
    tabs: [
      {
        section: "theme",
        labelKey: "storage.themeTab",
        descriptionKey: "theme.themeModeDescription",
      },
      {
        section: "font",
        labelKey: "storage.fontTab",
        descriptionKey: "general.fontSizeDescription",
      },
      {
        section: "layout",
        labelKey: "storage.layoutTab",
        descriptionKey: "layout.description",
      },
      {
        section: "icons",
        labelKey: "storage.iconsTab",
        descriptionKey: "general.iconColorsDescription",
      },
      {
        section: "custom_css",
        labelKey: "customCss.title",
        descriptionKey: "customCss.description",
      },
    ],
  },
  {
    id: "capture",
    icon: "filter",
    labelKey: "storage.captureTab",
    tabs: [
      {
        section: "capture",
        labelKey: "capture.title",
        descriptionKey: "capture.description",
      },
      {
        section: "capture_source",
        labelKey: "sourceMapping.tabLabel",
        descriptionKey: "sourceMapping.description",
      },
      {
        section: "capture_privacy",
        labelKey: "capture.sensitiveContentTitle",
        descriptionKey: "capture.sensitiveSectionDescription",
      },
      {
        section: "capture_icons",
        labelKey: "storage.iconCacheTitle",
        descriptionKey: "storage.iconCacheDesc",
      },
    ],
  },
  {
    id: "storage",
    icon: "file",
    labelKey: "storage.storageTab",
    tabs: [
      {
        section: "storage_paths",
        labelKey: "storage.storagePathsTab",
        descriptionKey: "storage.storagePathsDescription",
      },
      {
        section: "storage_limits",
        labelKey: "storage.storageLimitsTab",
        descriptionKey: "storage.storageLimitsDescription",
      },
      {
        section: "storage_tools",
        labelKey: "storage.storageToolsTab",
        descriptionKey: "storage.storageToolsDescription",
      },
    ],
  },
  {
    id: "sync",
    icon: "cloud",
    labelKey: "storage.syncTab",
    tabs: [
      {
        section: "sync_cloud",
        labelKey: "storage.syncCloudTab",
        titleKey: "storage.syncTitle",
        descriptionKey: "storage.syncDescription",
      },
      {
        section: "sync_advanced",
        labelKey: "storage.syncAdvancedTab",
        descriptionKey: "storage.syncAdvancedDesc",
      },
      {
        section: "sync_s3",
        labelKey: "storage.syncS3Tab",
      },
    ],
  },
  {
    id: "keyboard",
    icon: "keyboard",
    labelKey: "storage.keyboardTab",
    tabs: [
      {
        section: "keyboard_system",
        labelKey: "storage.keyboardSystemTab",
        titleKey: "keyboard.title",
        descriptionKey: "storage.keyboardSystemDescription",
      },
      {
        section: "keyboard_item",
        labelKey: "storage.keyboardItemTab",
        titleKey: "keyboard.title",
        descriptionKey: "storage.keyboardItemDescription",
      },
      {
        section: "keyboard_quick",
        labelKey: "storage.keyboardQuickTab",
        titleKey: "keyboard.title",
        descriptionKey: "storage.keyboardQuickDescription",
      },
      {
        section: "keyboard_switch",
        labelKey: "storage.keyboardSwitchTab",
        titleKey: "keyboard.title",
        descriptionKey: "storage.keyboardSwitchDescription",
      },
      {
        section: "keyboard_float",
        labelKey: "storage.keyboardFloatTab",
        titleKey: "keyboard.title",
        descriptionKey: "storage.keyboardFloatDescription",
      },
    ],
  },
  {
    id: "tags",
    icon: "tag",
    labelKey: "storage.tagsTab",
    tabs: [
      {
        section: "tags",
        labelKey: "storage.tagsManageTab",
        descriptionKey: "storage.tagsDescription",
      },
      {
        section: "tags_rules",
        labelKey: "tags.autoTagTitle",
        descriptionKey: "tags.autoTagDescription",
      },
    ],
  },
  {
    id: "ocr",
    icon: "eye",
    labelKey: "storage.ocrTitle",
    displayLabel: "OCR",
    tabs: [
      {
        section: "ocr",
        labelKey: "storage.ocrTitle",
        descriptionKey: "storage.ocrDescription",
      },
    ],
  },
  {
    id: "statistics",
    icon: "bar-chart",
    labelKey: "storage.statisticsTab",
    ariaLabelKey: "statistics.title",
    preserveTabOnPrimary: true,
    tabs: [
      {
        section: "statistics",
        statisticsTab: "storage",
        labelKey: "statistics.storageTab",
        descriptionKey: "statistics.storageDescription",
      },
      {
        section: "statistics",
        statisticsTab: "performance",
        labelKey: "statistics.performanceTab",
        descriptionKey: "statistics.performanceDescription",
      },
      {
        section: "statistics",
        statisticsTab: "memory",
        labelKey: "statistics.memoryTab",
        descriptionKey: "statistics.memoryDescription",
      },
    ],
  },
  {
    id: "about",
    icon: "info",
    labelKey: "about.tabLabel",
    tabs: [{ section: "about", labelKey: "about.sectionTitle" }],
  },
];

export type SettingsNavigationTranslate = (key: string) => string;

export function resolveSettingsNavPath(
  translate: SettingsNavigationTranslate,
  section: SettingsSection,
  statisticsTab?: StatisticsTab,
): string[] {
  for (const group of SETTINGS_NAV_GROUP_DEFINITIONS) {
    const tab = group.tabs.find(
      (candidate) =>
        candidate.section === section &&
        (candidate.statisticsTab === undefined ||
          candidate.statisticsTab === (statisticsTab ?? "storage")),
    );
    if (!tab) continue;

    const groupLabel = group.displayLabel ?? translate(group.labelKey);
    // Canonical two-level crumb: every multi-tab group shows 组 / 页签;
    // single-tab groups collapse to the group label alone.
    return group.tabs.length > 1 ? [groupLabel, translate(tab.labelKey)] : [groupLabel];
  }

  return [section];
}
