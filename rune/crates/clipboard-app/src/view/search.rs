//! Search header, suggestion dropdown and display-source resolution.
//!
//! Split out of `view.rs` (§2.3 refactor): everything here is pure logic or view-local state
//! belonging to the search band. The dismissal `thread_local` lives beside its consumers.

use std::cell::RefCell;

use clipboard_core::history::HistoryRow;
use clipboard_core::search_suggestions::{
    DEFAULT_SUGGESTION_LIMIT, Suggestion, SuggestionKind, suggest,
};
use rune::tok::{TextStyle, type_};
use rune::{Align, El, Icon, Side, Tx, col, edit_access, el, icon, row, text, text_input};

use crate::State;
use crate::palette::Palette;

/// Static clipboard brand glyph for the search header. Copied from the released
/// `AppIcon.svelte` body and painted at the same 28pt box as `app-icon.png`.
pub static BRAND_ICON: Icon = Icon::svg(
    "brand-clipboard",
    r##"<svg viewBox="0 0 24 24"><rect x="5" y="4" width="14" height="17" rx="2" fill="currentColor"/><path d="M9 4.5V3h6v1.5" fill="none" stroke="currentColor" stroke-width="1.6"/><path d="M9 9h6M9 13h6M9 17h4" stroke="#ffffff" stroke-width="1.3" stroke-linecap="round"/></svg>"##,
);

// View-local dismissal memory for the search suggestion panel. Rune keeps no UI state outside
// `State`, and `main.rs` is not owned by this module, so a thread-local is the smallest way to
// make "click a suggestion / press Esc closes the panel" work without adding a State field.
// It stores the query text at dismissal time: any further edit changes the text and reopens the
// panel, so the flag self-clears on the next keystroke.
thread_local! {
    static SUGGESTIONS_DISMISSED_FOR: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Apply the released app's ordered source-mapping rules to a raw source name. The rule slice is
/// passed explicitly so the same path is unit-testable with real rules independent of `State`.
/// Domain rules match exact / `.` subdomain suffix, keyword rules use case-insensitive substring
/// containment, and the first hit wins (`source_map.rs:68-90`).
pub(super) fn resolve_display_source(
    raw: &str,
    rules: &[clipboard_core::source_map::SourceRule],
) -> String {
    clipboard_core::source_map::resolve_source(raw, rules)
}

/// Display path for every `source_app` in the UI (list rows and detail meta). F05: the rules now
/// live in `State` (`main.rs`), loaded from the settings store and editable through
/// `State::add_source_rule` / `remove_source_rule`. With no rules the core resolver returns the
/// raw name verbatim, so an untouched profile renders byte-for-byte as before. Kept non-`pub`
/// but reachable from the `ui_detail` child module via `super::search::display_source`.
pub(super) fn display_source(raw: &str, state: &State) -> String {
    resolve_display_source(raw, state.source_rules())
}

pub(super) fn dismiss_suggestions(state: &State) {
    SUGGESTIONS_DISMISSED_FOR.with(|slot| {
        *slot.borrow_mut() = Some(state.search.text.clone());
    });
}

pub(super) fn suggestions_visible(state: &State, suggestions: &[Suggestion]) -> bool {
    !suggestions.is_empty()
        && SUGGESTIONS_DISMISSED_FOR
            .with(|slot| slot.borrow().as_deref() != Some(state.search.text.as_str()))
}

/// Source applications and tags already present in the loaded history rows. The released app's
/// suggestion model blends recent search terms, apps and item tags: recent terms come from
/// `State::search_history()` (main.rs); apps and tags now come from the real `HistoryRow` fields
/// (F24), deduplicated case-insensitively so one tag/app appears once in the pool.
pub(super) fn suggestion_pools(rows: &[HistoryRow]) -> (Vec<String>, Vec<String>) {
    let mut apps = Vec::new();
    let mut tags = Vec::new();
    for row in rows {
        let app = row.source_app.trim();
        if !app.is_empty()
            && !apps
                .iter()
                .any(|seen: &String| seen.eq_ignore_ascii_case(app))
        {
            apps.push(app.to_owned());
        }
        for tag in &row.tags {
            let tag = tag.trim();
            if !tag.is_empty()
                && !tags
                    .iter()
                    .any(|seen: &String| seen.eq_ignore_ascii_case(tag))
            {
                tags.push(tag.to_owned());
            }
        }
    }
    (apps, tags)
}

/// One suggestion row: value text plus a small kind badge. Badges use the accent as a quiet tint
/// so the panel reads as one accent-washed surface, matching the released dropdown's chip row.
fn suggestion_row(suggestion: &Suggestion, palette: Palette) -> El {
    let (badge, badge_color) = match suggestion.kind {
        SuggestionKind::History => ("recent", palette.text_secondary),
        SuggestionKind::App => ("app", palette.accent),
        SuggestionKind::Tag => ("tag", palette.warning),
    };
    let value = suggestion.value.clone();
    // Separate owned clone for the `'static` press handler; `value` stays for the visible label.
    let applied = value.clone();
    row()
        .key(format!("m1-suggestion-{}", suggestion.value))
        .role("button")
        .label(format!("{value}, {badge}"))
        .w_full()
        .min_w(0.0)
        .h(28.0)
        .px(9.0)
        .gap(7.0)
        .center_y()
        .radius(6.0)
        .hover_fill(palette.hover_bg)
        .press_fill(palette.hover_bg)
        .on_press(move |state: &mut State| {
            state.search.replace_text(applied.clone());
            // Dismiss against the replacement text: the next frame must keep the panel closed
            // even though `suggest(value, …)` can still find other apps containing that value.
            dismiss_suggestions(state);
        })
        .child(
            text(value)
                .font(type_::BODY)
                .color(palette.text_primary)
                .min_w(0.0)
                .truncate(),
        )
        .child(el().key("m1-suggestion-spacer").grow(1.0).min_w(0.0))
        .child(
            text(badge)
                .font(type_::SECTION)
                .color(badge_color)
                .shrink_by(0.0),
        )
}

/// Search-field style. Released `SearchHeader.svelte` sets a 20px / weight 350
/// `Cascadia Code` input (letter-spacing -0.4px) in a 38px band; previously the
/// Rune header reused `type_::TITLE` (13pt / 600). Struct update keeps the rest of
/// the semantic TITLE style (line height, variations, features, optical sizing).
/// Kept as a pure function so the exact numbers are unit-testable.
fn search_input_style() -> TextStyle {
    TextStyle {
        size: 20.0,
        weight: 350.0,
        family: rune::tok::Family::Named("Cascadia Code"),
        tracking: -0.4,
        ..type_::TITLE
    }
}

/// Width of the search input in points, derived from the header's layout (`.w_full()`, 8pt
/// horizontal padding, 6pt gaps, 22pt clear control while searching, 28pt brand). Rune's
/// anchored overlays have no "match anchor width" modifier, so the panel uses this computed width
/// and `anchored_fit` clamps it further at narrow windows; the input itself is `.truncate()`d by
/// the same arithmetic. No State field is needed.
pub(super) fn search_input_width(window_w: f32, searching: bool) -> f32 {
    // Base: 8*2 padding + 28 brand + one 6pt gap between input and brand.
    let fixed = 8.0 * 2.0 + 28.0 + 6.0;
    // While searching there is a 22pt clear button plus one more 6pt gap.
    let fixed = fixed + if searching { 22.0 + 6.0 } else { 0.0 };
    (window_w - fixed).max(0.0)
}

/// Search suggestion dropdown. Mounted as an out-of-flow, window-clamped overlay so it can paint
/// over the toolbar/list below the drag band; `anchored_fit` keeps it inside the window at 520px
/// and flips above the field if there is not enough room below. `on_escape` mirrors the released
/// `handleSearchInputKeydown` light-dismiss behaviour without stealing focus from the text field.
fn suggestion_panel(state: &State, palette: Palette, width: f32) -> El {
    let query = state.search.text.trim();
    // Guard the empty query ourselves. `suggest`'s code emits every pool on an empty query (its
    // doc claims history-only, but the `!query_lower.is_empty()` test inside `push` makes an empty
    // query accept all candidates); the released app shows no content suggestions until there is
    // text (`+page.svelte:2357`). With our empty history pool this would otherwise list 8 apps.
    if query.is_empty() {
        // Clear the dismissal memory so retyping a previously chosen term shows suggestions again.
        SUGGESTIONS_DISMISSED_FOR.with(|slot| *slot.borrow_mut() = None);
        return el().key("m1-search-suggestions-hidden");
    }
    let (apps, tags) = suggestion_pools(&state.rows);
    // F14: feed the real recent-query pool from State, plus the real app/tag pools from the
    // loaded rows (`HistoryRow.tags` was added in F24).
    let suggestions = suggest(
        query,
        state.search_history(),
        &apps,
        &tags,
        DEFAULT_SUGGESTION_LIMIT,
    );
    let visible = suggestions_visible(state, &suggestions);
    if !visible {
        return el().key("m1-search-suggestions-hidden");
    }
    col()
        .key("m1-search-suggestions")
        .role("listbox")
        .label(state.t("search.suggestionsLabel"))
        .w(width)
        .max_w(width)
        .min_w(0.0)
        .py(4.0)
        .gap(1.0)
        .radius(6.0)
        // Accent-tinted surface, echoing the released dropdown's soft accent background.
        .fill(palette.accent.alpha(0.12))
        .border(1.0, palette.accent.alpha(0.35))
        .shadow(1.0, 10.0, palette.bg_app.alpha(0.45))
        .clip_rounded(6.0)
        .anchored_fit("m1-search", Side::Bottom, Align::Start, 4.0)
        .raise()
        .on_escape(|state: &mut State, _: &mut Tx| dismiss_suggestions(state))
        .children(
            suggestions
                .iter()
                .map(|suggestion| suggestion_row(suggestion, palette)),
        )
}

/// Top drag band: one large, borderless search input plus the window brand, matching
/// `SearchHeader.svelte` (input on the left, app icon on the right, no visible border).
pub(super) fn search_header(state: &State, palette: Palette, window_w: f32) -> El {
    let searching = !state.search.text.is_empty();
    let input_width = search_input_width(window_w, searching);
    let mut children = vec![
        text_input(&state.search, search_input_style())
            .key("m1-search")
            .grow(1.0)
            .h(30.0)
            .px(4.0)
            .color(palette.text_primary)
            .label(if searching {
                state.t("app.searchPlaceholder")
            } else {
                "Search"
            })
            .on_edit(edit_access(|state: &mut State| &mut state.search)),
    ];
    if searching {
        children.push(
            row()
                .key("m1-search-clear")
                .role("button")
                .label(state.t("app.clearSearch"))
                .size(22.0, 22.0)
                .center()
                .radius(11.0)
                .fill(palette.hover_bg)
                .hover_fill(palette.border_color)
                .on_press(|state: &mut State| state.search.clear())
                .child(text("×").font(type_::TITLE).color(palette.text_muted)),
        );
    }
    children.push(
        // Tauri SearchHeader.svelte:146-153 paints the 28x28 app-icon.png here. The view has no
        // ImageCache handle (only main.rs owns one, for the detail preview), so a real PNG would
        // need a State field + waker outside this module. `Icon::svg` gives a self-contained,
        // zero-allocation clipboard glyph at the same 28pt box, tinted with the same accent.
        icon(&BRAND_ICON, 28.0)
            .key("m1-brand")
            .color(palette.accent)
            .shrink_by(0.0),
    );
    col()
        .key("m1-search-header-wrap")
        .w_full()
        // Relative: the search row is the containing block for nothing here, but the anchored
        // overlay is mounted at the root and resolved by key, so it can escape this subtree's
        // bounds and still paint above every later sibling.
        .child(suggestion_panel(state, palette, input_width))
        .child(
            row()
                .key("m1-search-header")
                .window_drag()
                .w_full()
                .h(38.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .children(children),
        )
}

#[cfg(test)]
mod tests {
    use super::{
        display_source, resolve_display_source, search_input_style, search_input_width,
        suggestion_pools,
    };
    use clipboard_core::source_map::SourceRule;
    use rune::tok::{Family, type_};

    /// Builds a headless State carrying real rules, so the display path is tested with the same
    /// State the view renders (not a fabricated view-local set).
    fn state_with_source_rules(rules: Vec<SourceRule>) -> crate::State {
        let mut state = crate::State::placeholder_init();
        state.source_rules = rules;
        state
    }

    #[test]
    fn preview_display_source_is_raw_with_empty_rules() {
        // A profile with no persisted rules is a byte-for-byte pass-through of `source_app`.
        let state = state_with_source_rules(Vec::new());
        assert_eq!(display_source("VS Code", &state), "VS Code");
        assert_eq!(
            display_source("docs.example.com", &state),
            "docs.example.com"
        );
        assert_eq!(display_source("", &state), "");
    }

    #[test]
    fn display_source_applies_rules_loaded_from_state() {
        // F05: the list/detail display path reads State's ordered rules, first hit wins.
        let state = state_with_source_rules(vec![
            SourceRule::domain("example.com", "Example"),
            SourceRule::keyword("pull request", "GH PRs"),
        ]);
        assert_eq!(display_source("docs.example.com", &state), "Example");
        assert_eq!(display_source("notexample.com", &state), "notexample.com");
        assert_eq!(display_source("Fix a PULL REQUEST", &state), "GH PRs");
        assert_eq!(display_source("mozilla.org", &state), "mozilla.org");
    }

    #[test]
    fn display_source_resolver_applies_first_matching_rule() {
        // The same function the row/detail path uses honours the released app's ordered,
        // first-hit-wins semantics when a rule set is supplied (domain + keyword kinds).
        let rules = [
            SourceRule::domain("example.com", "Example"),
            SourceRule::keyword("pull request", "GH PRs"),
        ];
        assert_eq!(
            resolve_display_source("docs.example.com", &rules),
            "Example"
        );
        assert_eq!(
            resolve_display_source("notexample.com", &rules),
            "notexample.com"
        );
        assert_eq!(
            resolve_display_source("Fix a PULL REQUEST", &rules),
            "GH PRs"
        );
        assert_eq!(resolve_display_source("mozilla.org", &rules), "mozilla.org");
    }

    #[test]
    fn suggestion_apps_and_tags_are_deduplicated_from_rows() {
        // F24: `HistoryRow.tags` now feeds the suggestion tag pool; apps stay case-insensitively
        // unique as before. Blank names are skipped rather than suggested.
        let rows = [
            clipboard_core::history::HistoryRow {
                id: "1".into(),
                kind: "text".into(),
                title: "a".into(),
                preview: "".into(),
                source_app: "VS Code".into(),
                is_favorite: false,
                created_at_ms: 0,
                last_used_at_ms: 0,
                size_bytes: 0,
                tags: vec!["work".into(), "urgent".into()],
            },
            clipboard_core::history::HistoryRow {
                id: "2".into(),
                kind: "text".into(),
                title: "b".into(),
                preview: "".into(),
                source_app: "vs code ".into(),
                is_favorite: false,
                created_at_ms: 0,
                last_used_at_ms: 0,
                size_bytes: 0,
                tags: vec!["WORK".into(), "  ".into()],
            },
            clipboard_core::history::HistoryRow {
                id: "3".into(),
                kind: "text".into(),
                title: "c".into(),
                preview: "".into(),
                source_app: "  ".into(),
                is_favorite: false,
                created_at_ms: 0,
                last_used_at_ms: 0,
                size_bytes: 0,
                tags: Vec::new(),
            },
        ];
        let (apps, tags) = suggestion_pools(&rows);
        assert_eq!(apps, ["VS Code"]);
        assert_eq!(tags, ["work", "urgent"], "tags dedup case-insensitively");
    }

    #[test]
    fn search_input_width_matches_header_layout_and_never_goes_negative() {
        // 730pt header (agent-283 layout): 8*2 pad + 28 brand + 6 gap, plus 22 clear + 6 gap
        // while searching — mirrors `search_input_width`'s fixed-cost arithmetic.
        assert_eq!(search_input_width(730.0, true), 730.0 - 78.0);
        assert_eq!(search_input_width(730.0, false), 730.0 - 50.0);
        // 520pt detail/fixture breakpoint still leaves a positive, clamped panel width.
        assert!(search_input_width(520.0, true) > 0.0);
        assert_eq!(search_input_width(50.0, true), 0.0);
    }

    #[test]
    fn search_input_style_matches_released_search_header() {
        // SearchHeader.svelte paints 20px / weight 350 Cascadia Code with -0.4px tracking.
        // Pin the exact numbers here; struct update must preserve TITLE's other fields.
        let style = search_input_style();
        assert_eq!(style.size, 20.0);
        assert_eq!(style.weight, 350.0);
        assert_eq!(style.family, Family::Named("Cascadia Code"));
        assert_eq!(style.tracking, -0.4);
        assert_eq!(style.variations, type_::TITLE.variations);
        assert_eq!(style.italic, type_::TITLE.italic);
        assert_eq!(style.optical_size, type_::TITLE.optical_size);
        // The compact 38pt band uses an 8pt padding, 6pt gaps, 28pt brand (no longer 14/10/26).
        assert_eq!(search_input_width(730.0, false), 730.0 - 50.0);
        assert_eq!(search_input_width(730.0, true), 730.0 - 78.0);
    }
}
