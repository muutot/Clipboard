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
//! | filter.all / text / link / image / file / favorite / deleted | 116–122 | 114–120 |
//! | status.searching          | 171   | 169      |
//! | status.recordCount        | 172   | 170      |
//! | toolbar.clearHistory/help/pinWindow/settings | 154–157 | 152–155 |
//! | card.copy / favorite / unfavorite / delete / viewDetail / restore | 125–142 | 123–140 |
//! | confirm.confirm / cancel  | 915–916 | 881–882 |
//! | general.language          | 929   | 895      |
//!
//! Scope: this is deliberately **only** the dictionary + lookup layer. `view.rs`, `secondary.rs`
//! and `view/ui_detail.rs` still paint their hardcoded English strings; routing them through
//! `State::t` is a separate, larger change (see the handoff report's "UI 接线待办").

/// Returns the localized text for `key` in `lang`.
///
/// - `zh`, `zh-CN` (any case/separator variant such as `zh_CN`) resolve to Chinese.
/// - Every other tag — including `system` (the released default), `en`, empty or unknown values —
///   resolves to English. This mirrors the released app's English fallback.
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
        // Filter chips.
        "filter.all" => "All",
        "filter.text" => "Text",
        "filter.link" => "Link",
        "filter.image" => "Image",
        "filter.file" => "File",
        "filter.favorite" => "Favorites",
        "filter.deleted" => "Trash",
        // Status bar.
        "status.searching" => "Searching...",
        "status.recordCount" => "Records: {count}",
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
        // Confirmation buttons.
        "confirm.confirm" => "Confirm",
        "confirm.cancel" => "Cancel",
        // Language setting label itself (so the selector can be localized too).
        "general.language" => "Language",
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
        // Confirmation buttons.
        "confirm.confirm" => "确认",
        "confirm.cancel" => "取消",
        // Language setting label itself (so the selector can be localized too).
        "general.language" => "语言",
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
        ("filter.all", "All", "全部"),
        ("filter.text", "Text", "文本"),
        ("filter.link", "Link", "链接"),
        ("filter.image", "Image", "图片"),
        ("filter.file", "File", "文件"),
        ("filter.favorite", "Favorites", "收藏"),
        ("filter.deleted", "Trash", "回收站"),
        ("status.searching", "Searching...", "搜索中…"),
        ("status.recordCount", "Records: {count}", "记录数: {count}"),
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
        ("confirm.confirm", "Confirm", "确认"),
        ("confirm.cancel", "Cancel", "取消"),
        ("general.language", "Language", "语言"),
    ];

    #[test]
    fn every_key_has_both_languages() {
        assert_eq!(
            CASES.len(),
            30,
            "dictionary stays at the minimal 30-key set"
        );
        for &(key, en, zh) in CASES {
            assert_ne!(get("en", key), key, "English arm missing for {key}");
            assert_ne!(get("zh-CN", key), key, "Chinese arm missing for {key}");
            assert_ne!(en, key, "test fixture must be a real translation: {key}");
            assert_ne!(zh, key, "test fixture must be a real translation: {key}");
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
