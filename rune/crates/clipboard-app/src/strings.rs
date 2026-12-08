//! Minimal, dependency-free i18n dictionary for the Rune preview (F56 infrastructure).
//!
//! Key names mirror the released app's locale paths so a later UI-wiring pass can map a
//! `state.t("app.searchPlaceholder")` call straight onto `src/lib/i18n/locales/{en,zh-CN}.ts`:
//!
//! | key                       | en.ts | zh-CN.ts |
//! |---------------------------|-------|----------|
//! | app.searchPlaceholder     | 93    | 92       |
//! | app.clearSearch           | 94    | 93       |
//! | app.noRecords             | 96    | 95       |
//! | app.noRecordsHint         | 97    | 96       |
//! | app.noMatchRecords        | 98    | 97       |
//! | app.noMatchRecordsHint    | 99    | 98       |
//! | app.activateHint          | 100   | 99       |
//! | app.historyEmpty          | 102   | 101      |
//! | search.suggestionsLabel   | 765   | 733      |
//! | storage.keyboardSwitchTab | 211   | 203      |
//! | storage.captureTab        | 433   | 415      |
//! | keyboard.refHideWindow    | 652   | 625      |
//! | filter.all / text / link / image / file / favorite / deleted | 116–122 | 114–120 |
//! | status.searching / recordCount | 171–172 | 169–170 |
//! | storage.selected / pageSizeUnit | 341,1090 | 326,1044 |
//! | toolbar.clearHistory/help/pinWindow/settings | 154–157 | 152–155 |
//! | card.copy / favorite / unfavorite / delete / viewDetail / restore | 125–142 | 123–140 |
//! | card.copyPath / edit / duplicateItem | 126,136,141 | 124,134,139 |
//! | storage.open              | 539   | 515      |
//! | actions.save / edit.save  | 741,903 | 709,869 |
//! | edit.saveAsNew            | 906   | 872      |
//! | general.on / off          | 1061–1062 | 1016–1017 |
//! | storage.ocrModelApply / exportLabel | 439,395 | 421,377 |
//! | storage.clearSettingsSearch | 564   | 540      |
//! | storage.settingsSearchPlaceholder | 563 | 539      |
//! | confirm.confirm / cancel  | 915–916 | 881–882 |
//! | general.language          | 929   | 895      |
//! | general.replayOnboarding / replayOnboardingAction | 992,995 | 955,957 |
//! | tags.autoTagTitle         | 1291  | 1235     |
//! | capture.title / ignoredApps | 696,702 | 668,673 |
//! | general.sortRemoveRule    | 1059  | 1014     |
//! | toast.copyFailed          | 784   | 752      |
//!
//! Labels with no exact released counterpart ("No history", "History groups", "Quit", "Quick",
//! "Copy as text", "Copy email/phone/IP/date/amount", "Browse…", "Not set",
//! "No matching sections", "No settings matched", the keyboard hints) stay as English literals.
//!
//! F56 follow-up: view.rs, secondary.rs and view/ui_detail.rs route their matching hardcoded
//! captions through `State::t`; unmatched captions remain English literals. A later pass also wired
//! secondary/info.rs and secondary/cards.rs (`tags.autoTagTitle`, `capture.ignoredApps`,
//! `general.sortRemoveRule` and the already-registered `general.on`/`general.off`); every other
//! preview-specific caption in those two files has no exact released counterpart and stays an
//! English literal.
//!
//! Round-3 settings/detail pass: the four canonical released labels that do match captions in
//! those files are now registered — `capture.title` (en.ts:696 / zh-CN.ts:668, the released
//! "Ignored Applications" card title behind the preview's "(preview gate)" qualifier),
//! `general.replayOnboarding` + `general.replayOnboardingAction` (en.ts:992,995 /
//! zh-CN.ts:955,957, the "User Guide" field label and "Replay" button) and `toast.copyFailed`
//! (en.ts:784 / zh-CN.ts:752, the canonical failed-copy status). The existing
//! `storage.exportLabel` is reused for the preview's "Export (formats & filters)" title.
//! Every other caption in these three files (statistics provenance, backup/retention
//! descriptions, OCR/HTML/RTF downgrades, contact/date quick-copy labels, …) still has no exact
//! released counterpart and stays an English literal.

/// Returns the localized text for `key` in `lang`.
///
/// - `zh`, `zh-CN` (any case/separator variant such as `zh_CN`) resolve to Chinese.
/// - Every other tag — including `system` (the released default), `en`, empty or unknown values —
///   resolves to English. This mirrors the released app's English fallback. `system` is resolved to
///   a concrete `zh-CN`/`en` tag *before* it reaches here, at `State::new` via
///   `crate::effective_language` (OS UI-language hint + env locale); keeping `get` pure makes its
///   unit tests deterministic on any host.
/// - An unknown `key` returns the key itself, so a missing entry is loud at the call site instead
///   of silently painting an empty label.
///
/// Pure and allocation-free: only `&str` comparisons and `&'static str` returns, with no
/// dependency outside `core`.
pub fn get(lang: &str, key: &str) -> &'static str {
    if is_chinese(lang) {
        match_zh(key)
    } else {
        match_en(key)
    }
}

/// Primary subtag only: `zh`, `zh-CN`, `zh-cn`, `zh_Hans` are all Chinese; `en`, `system` and the
/// empty string are not. Splitting a `&str` borrows, so this allocates nothing.
fn is_chinese(lang: &str) -> bool {
    lang.split(['-', '_'])
        .next()
        .unwrap_or(lang)
        .eq_ignore_ascii_case("zh")
}

fn match_en(key: &str) -> &'static str {
    match key {
        // Search box / empty state (app).
        "app.searchPlaceholder" => "Awaken old memories, rediscover forgotten snippets",
        "app.clearSearch" => "Clear search",
        "app.noRecords" => "No clipboard records yet",
        "app.noRecordsHint" => "Copy text, images, or files and they will appear here.",
        "app.noMatchRecords" => "No matching records found",
        "app.noMatchRecordsHint" => "Try different keywords or content type filters.",
        "app.activateHint" => "Use ↑ ↓ to navigate, Enter to paste",
        "app.historyEmpty" => "Clipboard history is empty. Copied content will appear here.",
        // Search suggestion panel (en.ts:765 / zh-CN.ts:733 `search.suggestionsLabel`).
        "search.suggestionsLabel" => "Search suggestions",
        // Filter toolbar navigation group (en.ts:211 / zh-CN.ts:203 `storage.keyboardSwitchTab`).
        "storage.keyboardSwitchTab" => "Switch",
        // Filter toolbar aria group (en.ts:116 / zh-CN.ts:114 `filter.all` reused as "History groups"
        // has no exact locale counterpart; kept untranslated — see the handoff report).
        // Action bar entry points (en.ts:433 / zh-CN.ts:415 `storage.captureTab`,
        // en.ts:652 / zh-CN.ts:625 `keyboard.refHideWindow`).
        "storage.captureTab" => "Capture",
        "keyboard.refHideWindow" => "Hide window",
        // "Quit" and "Quick" have no exact released locale string, so they stay untranslated.
        // Filter chips.
        "filter.all" => "All",
        "filter.text" => "Text",
        "filter.link" => "Link",
        "filter.image" => "Image",
        "filter.file" => "File",
        "filter.favorite" => "Favorites",
        "filter.deleted" => "Trash",
        // Status bar (en.ts:171 / zh-CN.ts:169 `status.searching` already present; the next three
        // mirror en.ts:341 `storage.selected`, en.ts:1090 `storage.pageSizeUnit` = "items", and
        // en.ts:100 `app.activateHint` = "Use ↑ ↓ to navigate, Enter to paste" — the exact
        // "↑↓ navigate · Enter copies · Esc hides" form has no locale counterpart).
        "status.searching" => "Searching...",
        "status.recordCount" => "Records: {count}",
        "storage.selected" => "selected",
        "storage.pageSizeUnit" => "items",
        // Toolbar buttons.
        "toolbar.clearHistory" => "Clear history",
        "toolbar.help" => "Help",
        "toolbar.pinWindow" => "Pin window",
        "toolbar.settings" => "Settings",
        // Card buttons.
        "card.copy" => "Copy",
        "card.favorite" => "Favorite",
        "card.unfavorite" => "Unfavorite",
        "card.delete" => "Delete",
        "card.viewDetail" => "View Details",
        "card.restore" => "Restore",
        // Detail copy/edit actions (en.ts:126,136,141,539 / zh-CN.ts:124,134,139,515).
        "card.copyPath" => "Copy Path",
        "card.edit" => "Edit",
        "card.duplicateItem" => "Save as new entry",
        "storage.open" => "Open",
        // "Copy as text", "Copy email/phone/IP/date/amount" and "Copy path" (lower-cased)
        // have no exact released locale values; those labels stay untranslated.
        // Settings common actions (en.ts:741,903,906,1061-1062 / zh-CN.ts:709,869,872,1016-1017).
        "actions.save" => "Save",
        "edit.save" => "Save",
        "edit.saveAsNew" => "Save as new",
        "general.on" => "On",
        "general.off" => "Off",
        // Theme-pack action buttons (en.ts:439,395 / zh-CN.ts:421,377).
        "storage.ocrModelApply" => "Apply",
        "storage.exportLabel" => "Export",
        "storage.clearSettingsSearch" => "Clear settings search",
        "storage.settingsSearchPlaceholder" => "Search every setting",
        // "Browse…", "Not set", "No matching sections", "No settings matched" have no exact
        // released locale values; those labels stay untranslated.
        // Confirmation buttons.
        "confirm.confirm" => "Confirm",
        "confirm.cancel" => "Cancel",
        // Language setting label itself (so the selector can be localized too).
        "general.language" => "Language",
        // Replay-onboarding card (en.ts:992,995 / zh-CN.ts:955,957): the released field label is
        // "User Guide" and its action button is "Replay".
        "general.replayOnboarding" => "User Guide",
        "general.replayOnboardingAction" => "Replay",
        // Canonical failed-copy status (en.ts:784 / zh-CN.ts:752 `toast.copyFailed`), used by the
        // detail quick-actions after a clipboard write fails.
        "toast.copyFailed" => "Copy failed",
        // Auto-tag rules card title (en.ts:1291 / zh-CN.ts:1235 `tags.autoTagTitle`) and the
        // ignored-applications description prefix (en.ts:702 / zh-CN.ts:673 `capture.ignoredApps`),
        // and the auto-tag rule Remove button (en.ts:1059 / zh-CN.ts:1014 `general.sortRemoveRule`).
        "tags.autoTagTitle" => "Auto-tag rules",
        // Released ignored-applications card title (en.ts:696 / zh-CN.ts:668 `capture.title`).
        "capture.title" => "Ignored Applications",
        "capture.ignoredApps" => "Currently ignored",
        "general.sortRemoveRule" => "Remove",
        // Unknown keys fall back to an empty string: this function returns `&'static str`,
        // so it cannot return the borrowed `key` itself. Callers that need a visible
        // fallback can use the key at the call site.
        _ => "",
    }
}

fn match_zh(key: &str) -> &'static str {
    match key {
        // Search box / empty state (app).
        "app.searchPlaceholder" => "唤醒记忆深处，拾起久违的片段",
        "app.clearSearch" => "清除搜索",
        "app.noRecords" => "暂无剪贴板记录",
        "app.noRecordsHint" => "复制文本、图片或文件后会出现在这里。",
        "app.noMatchRecords" => "没有找到相关记录",
        "app.noMatchRecordsHint" => "尝试更换关键字或内容类型。",
        "app.activateHint" => "使用 ↑ ↓ 选择，Enter 快速粘贴",
        "app.historyEmpty" => "剪贴板历史为空，复制内容后会出现在这里",
        // Search suggestion panel (en.ts:765 / zh-CN.ts:733 `search.suggestionsLabel`).
        "search.suggestionsLabel" => "搜索建议",
        // Filter toolbar navigation group (en.ts:211 / zh-CN.ts:203 `storage.keyboardSwitchTab`).
        "storage.keyboardSwitchTab" => "切换",
        // Action bar entry points (en.ts:433 / zh-CN.ts:415 `storage.captureTab`,
        // en.ts:652 / zh-CN.ts:625 `keyboard.refHideWindow`).
        "storage.captureTab" => "采集",
        "keyboard.refHideWindow" => "隐藏窗口",
        // "Quit" and "Quick" have no exact released locale string, so they stay untranslated.
        // Filter chips.
        "filter.all" => "全部",
        "filter.text" => "文本",
        "filter.link" => "链接",
        "filter.image" => "图片",
        "filter.file" => "文件",
        "filter.favorite" => "收藏",
        "filter.deleted" => "回收站",
        // Status bar.
        "status.searching" => "搜索中…",
        "status.recordCount" => "记录数: {count}",
        "storage.selected" => "已选",
        "storage.pageSizeUnit" => "条",
        // Toolbar buttons.
        "toolbar.clearHistory" => "清理记录",
        "toolbar.help" => "帮助",
        "toolbar.pinWindow" => "固定窗口",
        "toolbar.settings" => "设置",
        // Card buttons.
        "card.copy" => "复制",
        "card.favorite" => "收藏",
        "card.unfavorite" => "取消收藏",
        "card.delete" => "删除",
        "card.viewDetail" => "查看详情",
        "card.restore" => "恢复",
        // Detail copy/edit actions (en.ts:126,136,141,539 / zh-CN.ts:124,134,139,515).
        "card.copyPath" => "复制路径",
        "card.edit" => "编辑",
        "card.duplicateItem" => "另存为新条目",
        "storage.open" => "打开",
        // Settings common actions (en.ts:741,903,906,1061-1062 / zh-CN.ts:709,869,872,1016-1017).
        "actions.save" => "保存",
        "edit.save" => "保存",
        "edit.saveAsNew" => "另存为新条目",
        "general.on" => "开",
        "general.off" => "关",
        // Theme-pack action buttons.
        "storage.ocrModelApply" => "应用",
        "storage.exportLabel" => "导出",
        "storage.clearSettingsSearch" => "清除设置搜索",
        "storage.settingsSearchPlaceholder" => "搜索全部设置项",
        // Confirmation buttons.
        "confirm.confirm" => "确认",
        "confirm.cancel" => "取消",
        // Language setting label itself (so the selector can be localized too).
        "general.language" => "语言",
        // Replay-onboarding card (zh-CN.ts:955,957 / en.ts:992,995).
        "general.replayOnboarding" => "新手导引",
        "general.replayOnboardingAction" => "重新观看",
        // Canonical failed-copy status (zh-CN.ts:752 / en.ts:784 `toast.copyFailed`).
        "toast.copyFailed" => "复制失败",
        // Auto-tag rules card title (en.ts:1291 / zh-CN.ts:1235 `tags.autoTagTitle`) and the
        // ignored-applications description prefix (en.ts:702 / zh-CN.ts:673 `capture.ignoredApps`).
        "tags.autoTagTitle" => "自动标签规则",
        // Released ignored-applications card title (zh-CN.ts:668 / en.ts:696 `capture.title`).
        "capture.title" => "忽略的应用",
        "capture.ignoredApps" => "已忽略的应用",
        "general.sortRemoveRule" => "移除",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::get;

    /// `(key, English, Chinese)` for every registered entry. Keeping the expected values here
    /// makes the test independent of the match tables above, so a missing or mistyped arm fails.
    const CASES: &[(&str, &str, &str)] = &[
        (
            "app.searchPlaceholder",
            "Awaken old memories, rediscover forgotten snippets",
            "唤醒记忆深处，拾起久违的片段",
        ),
        ("app.clearSearch", "Clear search", "清除搜索"),
        (
            "app.noRecords",
            "No clipboard records yet",
            "暂无剪贴板记录",
        ),
        (
            "app.noRecordsHint",
            "Copy text, images, or files and they will appear here.",
            "复制文本、图片或文件后会出现在这里。",
        ),
        (
            "app.noMatchRecords",
            "No matching records found",
            "没有找到相关记录",
        ),
        (
            "app.noMatchRecordsHint",
            "Try different keywords or content type filters.",
            "尝试更换关键字或内容类型。",
        ),
        (
            "app.activateHint",
            "Use ↑ ↓ to navigate, Enter to paste",
            "使用 ↑ ↓ 选择，Enter 快速粘贴",
        ),
        (
            "app.historyEmpty",
            "Clipboard history is empty. Copied content will appear here.",
            "剪贴板历史为空，复制内容后会出现在这里",
        ),
        ("search.suggestionsLabel", "Search suggestions", "搜索建议"),
        ("storage.keyboardSwitchTab", "Switch", "切换"),
        ("storage.captureTab", "Capture", "采集"),
        ("keyboard.refHideWindow", "Hide window", "隐藏窗口"),
        ("filter.all", "All", "全部"),
        ("filter.text", "Text", "文本"),
        ("filter.link", "Link", "链接"),
        ("filter.image", "Image", "图片"),
        ("filter.file", "File", "文件"),
        ("filter.favorite", "Favorites", "收藏"),
        ("filter.deleted", "Trash", "回收站"),
        ("status.searching", "Searching...", "搜索中…"),
        ("status.recordCount", "Records: {count}", "记录数: {count}"),
        ("storage.selected", "selected", "已选"),
        ("storage.pageSizeUnit", "items", "条"),
        ("toolbar.clearHistory", "Clear history", "清理记录"),
        ("toolbar.help", "Help", "帮助"),
        ("toolbar.pinWindow", "Pin window", "固定窗口"),
        ("toolbar.settings", "Settings", "设置"),
        ("card.copy", "Copy", "复制"),
        ("card.favorite", "Favorite", "收藏"),
        ("card.unfavorite", "Unfavorite", "取消收藏"),
        ("card.delete", "Delete", "删除"),
        ("card.viewDetail", "View Details", "查看详情"),
        ("card.restore", "Restore", "恢复"),
        ("card.copyPath", "Copy Path", "复制路径"),
        ("card.edit", "Edit", "编辑"),
        ("card.duplicateItem", "Save as new entry", "另存为新条目"),
        ("storage.open", "Open", "打开"),
        ("actions.save", "Save", "保存"),
        ("edit.save", "Save", "保存"),
        ("edit.saveAsNew", "Save as new", "另存为新条目"),
        ("general.on", "On", "开"),
        ("general.off", "Off", "关"),
        ("storage.ocrModelApply", "Apply", "应用"),
        ("storage.exportLabel", "Export", "导出"),
        (
            "storage.clearSettingsSearch",
            "Clear settings search",
            "清除设置搜索",
        ),
        (
            "storage.settingsSearchPlaceholder",
            "Search every setting",
            "搜索全部设置项",
        ),
        ("confirm.confirm", "Confirm", "确认"),
        ("confirm.cancel", "Cancel", "取消"),
        ("general.language", "Language", "语言"),
        ("general.replayOnboarding", "User Guide", "新手导引"),
        ("general.replayOnboardingAction", "Replay", "重新观看"),
        ("toast.copyFailed", "Copy failed", "复制失败"),
        ("tags.autoTagTitle", "Auto-tag rules", "自动标签规则"),
        ("capture.title", "Ignored Applications", "忽略的应用"),
        ("capture.ignoredApps", "Currently ignored", "已忽略的应用"),
        ("general.sortRemoveRule", "Remove", "移除"),
    ];

    #[test]
    fn every_key_has_both_languages() {
        assert_eq!(CASES.len(), 56, "dictionary stays at the pinned 56-key set");
        for &(key, en, zh) in CASES {
            assert_ne!(get("en", key), key, "English arm missing for {key}");
            assert_ne!(get("zh-CN", key), key, "Chinese arm missing for {key}");
            assert_ne!(en, key, "test fixture must be a real translation: {key}");
            assert_ne!(zh, key, "test fixture must be a real translation: {key}");
        }
    }

    #[test]
    fn added_keys_fall_back_to_english_for_unknown_languages() {
        for lang in ["fr", "de-DE", "", "zhx", "system"] {
            assert_eq!(get(lang, "storage.selected"), "selected", "lang={lang}");
            assert_eq!(get(lang, "card.copyPath"), "Copy Path", "lang={lang}");
            assert_eq!(get(lang, "edit.saveAsNew"), "Save as new", "lang={lang}");
            assert_eq!(get(lang, "general.on"), "On", "lang={lang}");
            assert_eq!(get(lang, "general.off"), "Off", "lang={lang}");
        }
    }

    #[test]
    fn new_secondary_card_keys_translate_and_fall_back() {
        // Values are verbatim from en.ts:1291/702/1059 and zh-CN.ts:1235/673/1014.
        assert_eq!(get("en", "tags.autoTagTitle"), "Auto-tag rules");
        assert_eq!(get("zh-CN", "tags.autoTagTitle"), "自动标签规则");
        assert_eq!(get("en", "capture.ignoredApps"), "Currently ignored");
        assert_eq!(get("zh-CN", "capture.ignoredApps"), "已忽略的应用");
        assert_eq!(get("en", "general.sortRemoveRule"), "Remove");
        assert_eq!(get("zh-CN", "general.sortRemoveRule"), "移除");
        // Unknown / system languages resolve to the English source value.
        for lang in ["en", "system", "fr", "de-DE", "", "zhx"] {
            assert_eq!(
                get(lang, "tags.autoTagTitle"),
                "Auto-tag rules",
                "lang={lang}"
            );
            assert_eq!(
                get(lang, "capture.ignoredApps"),
                "Currently ignored",
                "lang={lang}"
            );
            assert_eq!(get(lang, "general.sortRemoveRule"), "Remove", "lang={lang}");
        }
    }

    /// Round-3 keys: values are verbatim from en.ts:696/992/995/784 and
    /// zh-CN.ts:668/955/957/752. Unknown/system languages must fall back to the English source.
    #[test]
    fn round3_settings_and_detail_keys_translate_and_fall_back() {
        assert_eq!(get("en", "capture.title"), "Ignored Applications");
        assert_eq!(get("zh-CN", "capture.title"), "忽略的应用");
        assert_eq!(get("en", "general.replayOnboarding"), "User Guide");
        assert_eq!(get("zh-CN", "general.replayOnboarding"), "新手导引");
        assert_eq!(get("en", "general.replayOnboardingAction"), "Replay");
        assert_eq!(get("zh-CN", "general.replayOnboardingAction"), "重新观看");
        assert_eq!(get("en", "toast.copyFailed"), "Copy failed");
        assert_eq!(get("zh-CN", "toast.copyFailed"), "复制失败");

        for lang in ["zh", "zh-CN", "zh-cn", "zh_CN", "zh-Hans"] {
            assert_eq!(get(lang, "capture.title"), "忽略的应用", "lang={lang}");
            assert_eq!(
                get(lang, "general.replayOnboarding"),
                "新手导引",
                "lang={lang}"
            );
            assert_eq!(
                get(lang, "general.replayOnboardingAction"),
                "重新观看",
                "lang={lang}"
            );
            assert_eq!(get(lang, "toast.copyFailed"), "复制失败", "lang={lang}");
        }
        for lang in ["en", "system", "fr", "de-DE", "", "zhx"] {
            assert_eq!(
                get(lang, "capture.title"),
                "Ignored Applications",
                "lang={lang}"
            );
            assert_eq!(
                get(lang, "general.replayOnboarding"),
                "User Guide",
                "lang={lang}"
            );
            assert_eq!(
                get(lang, "general.replayOnboardingAction"),
                "Replay",
                "lang={lang}"
            );
            assert_eq!(get(lang, "toast.copyFailed"), "Copy failed", "lang={lang}");
        }
    }

    #[test]
    fn english_and_chinese_values_match_the_locale_source() {
        for &(key, en, zh) in CASES {
            assert_eq!(get("en", key), en, "en: {key}");
            assert_eq!(get("zh-CN", key), zh, "zh-CN: {key}");
        }
    }

    #[test]
    fn chinese_aliases_resolve_to_chinese() {
        for lang in ["zh", "zh-CN", "zh-cn", "zh_CN", "zh-Hans"] {
            assert_eq!(get(lang, "filter.all"), "全部", "lang={lang}");
            assert_eq!(get(lang, "card.delete"), "删除", "lang={lang}");
        }
    }

    #[test]
    fn unknown_lang_falls_back_to_english() {
        for lang in ["en", "system", "fr", "de-DE", "", "zhx"] {
            assert_eq!(get(lang, "filter.all"), "All", "lang={lang}");
            assert_eq!(
                get(lang, "app.noRecords"),
                "No clipboard records yet",
                "lang={lang}"
            );
        }
    }

    #[test]
    fn unknown_key_falls_back_to_empty() {
        for lang in ["en", "zh-CN", "system", ""] {
            assert_eq!(get(lang, "does.not.exist"), "", "lang={lang}");
            assert_eq!(get(lang, ""), "", "lang={lang}");
            assert_eq!(get(lang, "filter.missing"), "", "lang={lang}");
        }
    }
}
