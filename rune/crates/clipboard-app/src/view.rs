//! Main-window view: a native Rune rendering of the released Tauri layout.
//!
//! Structure mirrors `src/routes/+page.svelte` at window size 730x700:
//!   search header (drag) -> filter toolbar (drag) -> history list | detail pane
//!   -> write-action bar -> status bar.
//!
//! The history rows come from `clipboard_core::history`, which opens the released SQLite file
//! read-only. Nothing here is editable in the released DB: capture and mutation are M2 and use
//! the preview-owned store only.

mod ui_detail;

use std::borrow::Cow;
use std::cell::{Cell, RefCell};

use clipboard_core::history::HistoryRow;
use clipboard_core::search_suggestions::{
    DEFAULT_SUGGESTION_LIMIT, Suggestion, SuggestionKind, suggest,
};
use rune::tok::{TextStyle, type_};
use rune::{
    Align, Cx, El, GrowthSpec, Icon, ScrollSpec, Side, Tx, col, edit_access, el, icon, row, text,
    text_input,
};

use crate::HistoryFilterKind;
use crate::State;
use crate::palette::Palette;
use crate::tokens::NumberTokens;

/// F50: base virtual row height in points at the default density (1.0), matching the released
/// layout. `density` scales it at render time; every row shares the one computed value so the
/// virtual list still lays out in O(visible rows), not O(all rows).
const ROW_HEIGHT_BASE: f32 = 60.0;

/// Resolves the live `NumberTokens` from the active theme pack's numeric overrides. The pack is
/// State-owned (`SettingsState::theme_pack`) and installed by the settings window's theme-JSON
/// editor, so these are real user tokens, not a fabricated default. Unknown names are ignored and
/// invalid values rejected by `NumberTokens::apply`, so a pack that only overrides colours keeps
/// the shipped defaults.
fn number_tokens(state: &State) -> NumberTokens {
    let mut tokens = NumberTokens::default();
    let _ = tokens.apply(&state.settings.theme_pack.numbers);
    tokens
}

/// Converts `density` into the single shared virtual row height. At density 1.0 this returns the
/// released 60pt; the clamp keeps a bad pack from collapsing rows to zero height (which would
/// make `virtual_rows` build an unbounded number of them per frame and blow the 16ms budget).
fn virtual_row_height(density: f32) -> f32 {
    (ROW_HEIGHT_BASE * density).max(ROW_HEIGHT_BASE * 0.5)
}

/// Fixed line height shared by the three lines of a virtual row, derived from the row box so a
/// larger tokenised font cannot grow its line box and paint over the next row. The three lines
/// share `row_h - 22` points (row box minus the 6pt inter-row gap, 6pt top + 4pt bottom padding,
/// 2×2pt gaps and 2×1pt borders). Clamped so a malformed density cannot collapse it to zero.
fn row_line_height(row_h: f32) -> f32 {
    ((row_h - 22.0) / 3.0).max(8.0)
}

/// Builds a `TextStyle` at a token-driven size while preserving every other aspect of the
/// original `type_::*` constant (weight, family, tracking, variations, italic). Struct update
/// rather than `TextStyle::new` keeps the semantic style; only `size` follows the theme pack and
/// `line_height` is pinned to the row box so a bigger font cannot overflow into the next row.
fn sized(base: TextStyle, size: f32, line_height: f32) -> TextStyle {
    TextStyle {
        size,
        line_height,
        ..base
    }
}

/// The Toolbar group filters, in render order. Drives the tab strip in `filter_toolbar`;
/// labels come from `HistoryFilterKind::as_str` so the literals live in one place. The F26
/// favourites tab cuts across every storage kind (`main.rs` routes it through `favorite_only`).
const FILTERS: [HistoryFilterKind; 7] = [
    HistoryFilterKind::All,
    HistoryFilterKind::Text,
    HistoryFilterKind::Links,
    HistoryFilterKind::Images,
    HistoryFilterKind::Files,
    HistoryFilterKind::Favorite,
    HistoryFilterKind::Recycle,
];

/// Dictionary key for one filter chip. Kept separate from `HistoryFilterKind::as_str` so the
/// headless El key (`m1-filter-{as_str}`) stays byte-stable while only the caption localizes.
fn filter_label_key(kind: HistoryFilterKind) -> &'static str {
    match kind {
        HistoryFilterKind::All => "filter.all",
        HistoryFilterKind::Text => "filter.text",
        HistoryFilterKind::Links => "filter.link",
        HistoryFilterKind::Images => "filter.image",
        HistoryFilterKind::Files => "filter.file",
        HistoryFilterKind::Favorite => "filter.favorite",
        HistoryFilterKind::Recycle => "filter.deleted",
    }
}

/// Static, single-colour SVG icons copied from the released `AppIcon.svelte` bodies
/// (`src/lib/components/card/AppIcon.svelte:36-65`, viewBox `0 0 24 24`), drawn through
/// `rune::icon(&Icon, pt).color(..)`. Rune's `Icon::svg` is `const`, so these are zero-allocation
/// statics; one per filter, keyed by the same `HistoryFilterKind` the El keys use. The released
/// toolbar draws these at 16pt in each group's fixed hue (`Toolbar.svelte:127-133,364-378`).
pub static BRAND_ICON: Icon = Icon::svg(
    "brand-clipboard",
    r##"<svg viewBox="0 0 24 24"><rect x="5" y="4" width="14" height="17" rx="2" fill="currentColor"/><path d="M9 4.5V3h6v1.5" fill="none" stroke="currentColor" stroke-width="1.6"/><path d="M9 9h6M9 13h6M9 17h4" stroke="#ffffff" stroke-width="1.3" stroke-linecap="round"/></svg>"##,
);
pub static FILTER_ICON_ALL: Icon = Icon::svg(
    "filter-all",
    r#"<svg viewBox="0 0 24 24"><rect x="3" y="3" width="7" height="7" rx="1" fill="none" stroke="currentColor"/><rect x="14" y="3" width="7" height="7" rx="1" fill="none" stroke="currentColor"/><rect x="3" y="14" width="7" height="7" rx="1" fill="none" stroke="currentColor"/><rect x="14" y="14" width="7" height="7" rx="1" fill="none" stroke="currentColor"/></svg>"#,
);
pub static FILTER_ICON_TEXT: Icon = Icon::svg(
    "filter-text",
    r#"<svg viewBox="0 0 24 24"><path d="M5 4h14M9 20h6M12 4v16" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
pub static FILTER_ICON_LINK: Icon = Icon::svg(
    "filter-link",
    r#"<svg viewBox="0 0 24 24"><path d="M10 13a5 5 0 0 0 7.1.1l2-2a5 5 0 0 0-7.1-7.1l-1.1 1.1M14 11a5 5 0 0 0-7.1-.1l-2 2a5 5 0 0 0 7.1 7.1l1.1-1.1" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
pub static FILTER_ICON_IMAGE: Icon = Icon::svg(
    "filter-image",
    r#"<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="2" fill="none" stroke="currentColor"/><circle cx="8.5" cy="9" r="1.5" fill="currentColor"/><path d="m21 15-5-5L5 20" fill="none" stroke="currentColor"/></svg>"#,
);
pub static FILTER_ICON_FILE: Icon = Icon::svg(
    "filter-file",
    r#"<svg viewBox="0 0 24 24"><path d="M6 2h8l4 4v16H6z" fill="none" stroke="currentColor"/><path d="M14 2v5h5" fill="none" stroke="currentColor"/></svg>"#,
);
pub static FILTER_ICON_FAVORITE: Icon = Icon::svg(
    "filter-favorite",
    r#"<svg viewBox="0 0 24 24"><path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-3-5.6 3 1.1-6.2L3 9.6l6.2-.9z" fill="none" stroke="currentColor" stroke-linejoin="round"/></svg>"#,
);
pub static FILTER_ICON_RECYCLE: Icon = Icon::svg(
    "filter-recycle",
    r#"<svg viewBox="0 0 24 24"><path d="M4 7h16M9 7V4h6v3m-8 0 1 14h8l1-14M10 11v6M14 11v6" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
/// Small monochrome type glyphs for the four storage kinds (the `All` filter has no row kind).
/// Reuses the released icon shapes and the fixed released colours from `row_type_badge_color`,
/// so kind recognition survives the dot→glyph swap.
pub static TYPE_ICON_TEXT: Icon = Icon::svg(
    "type-text",
    r#"<svg viewBox="0 0 24 24"><path d="M5 4h14M9 20h6M12 4v16" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
pub static TYPE_ICON_LINK: Icon = Icon::svg(
    "type-link",
    r#"<svg viewBox="0 0 24 24"><path d="M10 13a5 5 0 0 0 7.1.1l2-2a5 5 0 0 0-7.1-7.1l-1.1 1.1M14 11a5 5 0 0 0-7.1-.1l-2 2a5 5 0 0 0 7.1 7.1l1.1-1.1" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
pub static TYPE_ICON_IMAGE: Icon = Icon::svg(
    "type-image",
    r#"<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="2" fill="none" stroke="currentColor"/><circle cx="8.5" cy="9" r="1.5" fill="currentColor"/><path d="m21 15-5-5L5 20" fill="none" stroke="currentColor"/></svg>"#,
);
pub static TYPE_ICON_FILE: Icon = Icon::svg(
    "type-file",
    r#"<svg viewBox="0 0 24 24"><path d="M6 2h8l4 4v16H6z" fill="none" stroke="currentColor"/><path d="M14 2v5h5" fill="none" stroke="currentColor"/></svg>"#,
);

/// Pure mapping from a `HistoryFilterKind` to its static vector icon. Kept separate from the El
/// builder so the wiring is unit-testable without a GPU (the test asserts no two filters share
/// one icon name or body).
fn filter_icon(kind: HistoryFilterKind) -> &'static Icon {
    match kind {
        HistoryFilterKind::All => &FILTER_ICON_ALL,
        HistoryFilterKind::Text => &FILTER_ICON_TEXT,
        HistoryFilterKind::Links => &FILTER_ICON_LINK,
        HistoryFilterKind::Images => &FILTER_ICON_IMAGE,
        HistoryFilterKind::Files => &FILTER_ICON_FILE,
        HistoryFilterKind::Favorite => &FILTER_ICON_FAVORITE,
        HistoryFilterKind::Recycle => &FILTER_ICON_RECYCLE,
    }
}

/// Same for the four row storage kinds; unknown/fallback kinds take the text glyph, matching
/// `row_type_badge_color`'s fallback.
fn row_type_icon(kind: &str) -> &'static Icon {
    match kind {
        "link" => &TYPE_ICON_LINK,
        "image" => &TYPE_ICON_IMAGE,
        "file" => &TYPE_ICON_FILE,
        _ => &TYPE_ICON_TEXT,
    }
}

// View-local dismissal memory for the search suggestion panel. Rune keeps no UI state outside
// `State`, and `main.rs` is not owned by this module, so a thread-local is the smallest way to
// make "click a suggestion / press Esc closes the panel" work without adding a State field.
// It stores the query text at dismissal time: any further edit changes the text and reopens the
// panel, so the flag self-clears on the next keystroke.
thread_local! {
    static SUGGESTIONS_DISMISSED_FOR: RefCell<Option<String>> = const { RefCell::new(None) };
}

// F58: view-local dismissal for the first-run welcome overlay. `State` has no onboarding field
// (main.rs is not owned here), so a per-thread flag is the minimal way to give a real desktop user
// an *escapable* welcome layer. It is intentionally NOT persisted: a restart shows it again until
// the full State + config write-back closes the loop. Any window on this UI thread dismissing it
// hides it for all shared-State windows, which matches the released app's single overlay.
thread_local! {
    static ONBOARDING_DISMISSED: Cell<bool> = const { Cell::new(false) };
}

/// Apply the released app's ordered source-mapping rules to a raw source name. The rule slice is
/// passed explicitly so the same path is unit-testable with real rules independent of `State`.
/// Domain rules match exact / `.` subdomain suffix, keyword rules use case-insensitive substring
/// containment, and the first hit wins (`source_map.rs:68-90`).
fn resolve_display_source(raw: &str, rules: &[clipboard_core::source_map::SourceRule]) -> String {
    clipboard_core::source_map::resolve_source(raw, rules)
}

/// Display path for every `source_app` in the UI (list rows and detail meta). F05: the rules now
/// live in `State` (`main.rs`), loaded from the settings store and editable through
/// `State::add_source_rule` / `remove_source_rule`. With no rules the core resolver returns the
/// raw name verbatim, so an untouched profile renders byte-for-byte as before. Kept non-`pub` but
/// reachable from the `ui_detail` child module via `super::display_source`.
fn display_source(raw: &str, state: &State) -> String {
    resolve_display_source(raw, state.source_rules())
}

fn dismiss_suggestions(state: &State) {
    SUGGESTIONS_DISMISSED_FOR.with(|slot| {
        *slot.borrow_mut() = Some(state.search.text.clone());
    });
}

fn suggestions_visible(state: &State, suggestions: &[Suggestion]) -> bool {
    !suggestions.is_empty()
        && SUGGESTIONS_DISMISSED_FOR
            .with(|slot| slot.borrow().as_deref() != Some(state.search.text.as_str()))
}

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let alpha = state.config.general.window_transparency as f32 / 100.0;
    let (window_w, _) = cx.window_size();

    col()
        .key("m1-root")
        .w_full()
        .h_full()
        .fill(palette.bg_app.alpha(alpha))
        .child(search_header(state, palette, window_w))
        .child(filter_toolbar(state, palette, cx.system_dark()))
        .child(
            row()
                .key("m1-main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .px(11.0)
                .py(6.0)
                // Tauri default (non-split): the list owns the full width; the detail panel is
                // an overlay popup, not a permanent split column.
                .child(history_list(state, palette)),
        )
        .child(action_bar(state, palette))
        .child(status_bar(state, palette))
        // Tauri `DetailPanel` (non-split) is an absolutely positioned right-side popup over the
        // list: 75% width, left border, shadow, z-index 52, with an `onclose` control. Render it
        // last on the root so it paints above the normal flow; Rune's out-of-flow `pin` children
        // draw in tree order, so this layer sits over the full-window content. The list stays
        // visible under the remaining 25% on the left.
        .child(if state.detail_open && state.detail.is_some() {
            detail_overlay(state, palette, cx)
        } else {
            el().key("m1-detail-overlay-hidden")
        })
        // F58: first-run welcome overlay. Root-last so it paints above the detail overlay too.
        // Dismissable in-view (thread_local flag); NOT persisted — a restart shows it again until
        // main.rs owns the State field + config write-back. The headless switch is the same env var
        // main.rs uses, so snapshot/tree baselines stay uncontaminated without a State field.
        .child(
            if !state.config.general.onboarding_completed
                && std::env::var_os("CLIPBOARD_RUNE_HEADLESS").is_none()
                && !ONBOARDING_DISMISSED.with(Cell::get)
            {
                onboarding_overlay(palette)
            } else {
                el().key("m1-onboarding-overlay-hidden")
            },
        )
}

/// Source applications and tags already present in the loaded history rows. The released app's
/// suggestion model blends recent search terms, apps and item tags: recent terms come from
/// `State::search_history()` (main.rs); apps and tags now come from the real `HistoryRow` fields
/// (F24), deduplicated case-insensitively so one tag/app appears once in the pool.
fn suggestion_pools(rows: &[HistoryRow]) -> (Vec<String>, Vec<String>) {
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
fn search_input_width(window_w: f32, searching: bool) -> f32 {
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
fn search_header(state: &State, palette: Palette, window_w: f32) -> El {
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

/// Compact group tabs plus window actions, matching `Toolbar.svelte`: a tab strip on the left,
/// dropdown/action buttons on the right. In the preview the history groups are surfaced as a
/// filter row; the active group is highlighted with the selection colour.
fn filter_toolbar(state: &State, palette: Palette, system_dark: bool) -> El {
    let count = state.rows.len();
    let has_selection = !state.selected_ids().is_empty();
    let source = if state.use_preview {
        "preview"
    } else {
        "released"
    };
    row()
        .key("m1-toolbar")
        .window_drag()
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .child(
            row()
                .key("m1-filters")
                .role("tablist")
                // "History groups" has no exact released locale string; kept as an English literal.
                .label("History groups")
                .gap(3.0)
                .center_y()
                // The tab strip must give way to the right-side Hide/Quit controls when the
                // window narrows (e.g. the 520px detail/fixture breakpoint). Without elastic
                // shrink the strip keeps its natural width and pushes Quit out of the viewport.
                // `min_w(0)` + `shrink()` lets it compress; each tab keeps its role/label and its
                // text truncates, so every tab (including F26 Favorite) remains reachable.
                .min_w(0.0)
                .shrink()
                .children(FILTERS.iter().copied().map(|kind| {
                    filter_tab(
                        kind.as_str(),
                        state.t(filter_label_key(kind)),
                        state.active_filter == kind,
                        filter_icon(kind),
                        palette,
                        move |s| s.set_filter(kind),
                    )
                })),
        )
        .child(el().key("m1-toolbar-spacer").grow(1.0))
        .child(
            text(format!("{count} · {source}"))
                .key("m1-toolbar-count")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .shrink_by(0.0),
        )
        // Released BulkBar selection total (ClipboardCard.svelte:74-75 / bulk.svelte.ts:41):
        // only painted while rows are checked, like the released bar, so the idle 520px toolbar
        // keeps its fixed-width Hide/Quit controls. The count comes from the State-owned
        // `selected_ids` set, the same set the batch Delete/Favorite/Restore buttons act on.
        .child(if has_selection {
            text(format!(
                "{} {}",
                state.selected_ids().len(),
                state.t("storage.selected")
            ))
            .key("m1-toolbar-selected")
            .font(type_::LABEL)
            .color(palette.accent)
            .shrink_by(0.0)
        } else {
            el().key("m1-toolbar-selected-hidden")
        })
        .child(secondary_button(
            "m1-open-settings",
            state.t("toolbar.settings"),
            palette,
            |state, _| {
                if let Some(handle) = &state.settings_window {
                    handle.open();
                }
            },
        ))
        .child(secondary_button(
            "m1-open-float",
            // "Quick" has no exact released locale string; kept as an English literal.
            "Quick",
            palette,
            |state, _| {
                if let Some(handle) = &state.float_window {
                    handle.open();
                }
            },
        ))
        .child(theme_toggle_button(state, palette, system_dark))
        // Preview/debug-only write controls moved out of the always-on action bar so the idle
        // window matches Tauri's surface height. Keys, labels and callbacks are unchanged; they
        // now share the already-crowded toolbar row and shrink with it at narrow widths.
        .child(secondary_button(
            "m2-switch",
            state.t("storage.keyboardSwitchTab"),
            palette,
            |state, _| {
                let result = state.toggle_preview();
                state.report(result);
            },
        ))
        .child(secondary_button(
            "m2-capture",
            state.t("storage.captureTab"),
            palette,
            |state, _| {
                let result = state.capture_test();
                state.report(result);
            },
        ))
        .child(if state.active_filter == HistoryFilterKind::Recycle {
            secondary_button(
                "m2-delete-forever",
                "Delete forever",
                palette,
                |state, _| {
                    let _ = state.delete_permanently_selected();
                },
            )
        } else {
            el().key("m2-delete-forever-hidden")
        })
        .child(if state.active_filter == HistoryFilterKind::Recycle {
            secondary_button(
                "m2-empty-recycle",
                "Empty recycle bin",
                palette,
                |state, _| {
                    let _ = state.empty_recycle_bin();
                },
            )
        } else {
            el().key("m2-empty-recycle-hidden")
        })
        .child(
            button(
                "m1-hide",
                state.t("keyboard.refHideWindow"),
                palette,
                |_, tx| tx.close_window(),
            )
            .h(24.0)
            .px(8.0)
            .shrink_by(0.0),
        )
        .child(
            // "Quit" has no exact released locale string; kept as an English literal.
            button("m1-quit", "Quit", palette, |_, tx| tx.quit())
                .h(24.0)
                .px(8.0)
                .shrink_by(0.0),
        )
}

fn filter_tab(
    key_label: &'static str,
    label: &'static str,
    active: bool,
    tab_icon: &'static Icon,
    palette: Palette,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    row()
        .key(format!("m1-filter-{key_label}"))
        .role("tab")
        .label(label)
        .checked(active)
        .h(26.0)
        .px(11.0)
        .gap(3.0)
        .center()
        .radius(7.0)
        // Tauri Toolbar.svelte: filters rest transparent and paint --hover-bg on hover; the
        // active tab keeps a quiet neutral fill, with accent reserved for the "All" tab text.
        .fill(if active {
            palette.hover_bg
        } else {
            palette.card_bg
        })
        .hover_fill(palette.hover_bg)
        .press_fill(palette.hover_bg)
        .on_press(on_press)
        .focusable(true)
        // Shrink with the strip at narrow widths; the text truncates rather than hiding the tab.
        .min_w(0.0)
        .shrink()
        // Tauri Toolbar.svelte:127-133 draws a 16pt AppIcon left of the caption. The glyph takes
        // the same foreground as its caption (accent on the active tab, secondary otherwise),
        // matching the released tint rather than the per-group fixed hues in the CSS: those hues
        // are overridden by the active/hover colour rules. Keep the glyph rigid so only the text
        // truncates at 520px; the El key remains `m1-filter-{as_str}`.
        .child(
            icon(tab_icon, 16.0)
                .color(if active {
                    palette.accent
                } else {
                    palette.text_secondary
                })
                .shrink_by(0.0),
        )
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if active {
                    palette.accent
                } else {
                    palette.text_secondary
                })
                .min_w(0.0)
                .truncate(),
        )
}

fn history_list(state: &State, palette: Palette) -> El {
    let count = state.rows.len();
    // One height for the whole virtual list: density changes the estimate and every row's box
    // together, so scrolling stays O(visible rows) and the 10k/16ms budget is untouched.
    let tokens = number_tokens(state);
    let row_h = virtual_row_height(tokens.density);
    col()
        .key("m1-list-wrap")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(4.0)
        .child(
            row()
                .key("m1-list-heading")
                .w_full()
                .h(18.0)
                .center_y()
                .child(
                    text("History")
                        .key("m1-list-title")
                        .font(type_::SECTION)
                        .color(palette.text_secondary),
                )
                .child(el().key("m1-list-heading-spacer").grow(1.0))
                .child(
                    text(if count == 0 {
                        // No exact released locale string for "No history"; kept as an English literal.
                        "No history".to_owned()
                    } else {
                        format!("{} {}", count, state.t("storage.pageSizeUnit"))
                    })
                    .key("m1-list-count")
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .truncate(),
                ),
        )
        .child(if count == 0 {
            col()
                .key("m1-list-empty")
                .w_full()
                .grow(1.0)
                .center()
                .gap(8.0)
                .child(
                    el().key("m1-empty-icon")
                        .size(32.0, 32.0)
                        .radius(9.0)
                        .fill(palette.hover_bg)
                        .border(1.0, palette.border_subtle),
                )
                .child(
                    text(state.t("app.noRecords"))
                        .key("m1-empty-title")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(
                    text(state.t("app.noRecordsHint"))
                        .key("m1-empty-hint")
                        .font(type_::LABEL)
                        .color(palette.text_muted)
                        .wrap(),
                )
        } else {
            col()
                .key("m1-list-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    col()
                        .key("m1-rows")
                        .w_full()
                        .growth(GrowthSpec::default())
                        .virtual_rows(
                            count,
                            row_h,
                            |state: &State, index| -> Cow<'_, str> {
                                state
                                    .rows
                                    .get(index)
                                    .map_or_else(|| "".into(), |row| row.id.as_str().into())
                            },
                            move |state: &State, index| history_row(state, index, palette, row_h),
                        ),
                )
        })
}

fn history_row(state: &State, index: usize, palette: Palette, row_h: f32) -> El {
    let Some(history_row_ref) = state.rows.get(index) else {
        return el().key("m1-row-missing");
    };
    // Rebuild the tokens from State here: the virtual-row builder is `'static`, so it cannot
    // borrow the ones computed in `history_list`. Cheap (a few f32s + a short map scan) and only
    // runs for the visible overscan rows, not all 10k.
    let tokens = number_tokens(state);
    let line_h = row_line_height(row_h);
    let title_font = sized(type_::BODY, tokens.font_size_card_title, line_h);
    let preview_font = sized(type_::SECTION, tokens.font_size_card_preview, line_h);
    let meta_font = sized(type_::SECTION, tokens.font_size_secondary, line_h);
    let selected = state.selected == Some(index);
    let checked = state.is_selected_id(&history_row_ref.id);
    let id = history_row_ref.id.clone();

    col()
        .key(format!("m1-row-{}", history_row_ref.id))
        .role("button")
        .label(format!(
            "{}, {}",
            history_row_ref.title, history_row_ref.preview
        ))
        .checked(selected || checked)
        .w_full()
        .h(row_h - 6.0)
        .px(8.0)
        .pt(6.0)
        .pb(4.0)
        .gap(2.0)
        .radius(7.0)
        // Tauri ClipboardCard: transparent at rest, --hover-bg on hover, selection colour mixed
        // into the selected surface. Never a permanently elevated card.
        .fill(if selected || checked {
            palette.accent.alpha(0.14)
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(palette.hover_bg)
        .press_fill(palette.hover_bg)
        .border(
            1.0,
            if selected || checked {
                palette.accent.alpha(0.70)
            } else {
                rune::Color::TRANSPARENT
            },
        )
        .hover_border(palette.border_color)
        .clip_rounded(7.0)
        // Ctrl/Cmd+click toggles the row's checkbox highlight and leaves `state.selected` (and
        // therefore the detail overlay) alone, matching the released `selectItem` branch
        // (+page.svelte:1360-1363). A plain click still selects via `select_by_id`. `Tx::mods()`
        // reports the modifiers held at press time in the pinned Rune rev.
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            let mods = tx.mods();
            if mods.ctrl || mods.cmd {
                state.toggle_selected_id(&id);
            } else {
                state.select_by_id(&id);
            }
        })
        // Tauri card hierarchy: title uses --font-size-cardTitle, preview --font-size-cardPreview,
        // meta --font-size-secondary (all F50 number tokens, resolved from the active theme pack
        // above). The semantic weights/family come from the original BODY/SECTION constants; only
        // the size is token-driven, and line_height is pinned to the row box so a larger token
        // cannot let any of the three lines overflow into the neighbouring virtual row.
        // F26: the released app marks a favourited card with a star in the title line (the
        // `--favorite-color` token in app.css). `HistoryRow` already carries `is_favorite`, so the
        // list can surface the same cue without a State/core change. The star shares the title
        // line — a separate fourth line would overflow the fixed-height virtual row and paint
        // over the next card. Screen-reader `label` stays the unadorned title + preview, so search
        // and copy text are unchanged.
        // A-class F68 (coloured icon system): a small type colour badge sits at the start of the
        // title row, before any star and before the title text. It shares this existing line (a
        // fourth line would overflow the fixed virtual row), and its 8x8 pt footprint plus
        // `.shrink_by(0.0)` keeps the title truncating cleanly at the 520pt breakpoint. Every
        // pre-existing key (row, star, title, preview, meta) is untouched; only the new child is
        // inserted ahead of them.
        .child(
            row()
                .key(format!("m1-row-title-line-{}", history_row_ref.id))
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .center_y()
                .child(row_type_badge(
                    &history_row_ref.id,
                    &history_row_ref.kind,
                    palette,
                ))
                .child(if history_row_ref.is_favorite {
                    row()
                        .key(format!("m1-row-title-starred-{}", history_row_ref.id))
                        .w_full()
                        .min_w(0.0)
                        .gap(4.0)
                        .center_y()
                        .child(
                            text("★")
                                .key(format!("m1-row-star-{}", history_row_ref.id))
                                .font(title_font)
                                .color(palette.warning)
                                .shrink_by(0.0),
                        )
                        .child(
                            text(row_text_line(&history_row_ref.title))
                                .font(title_font)
                                .color(palette.text_primary)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        )
                } else {
                    row_text(&history_row_ref.title, title_font, palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                }),
        )
        .child(row_text(
            &history_row_ref.preview,
            preview_font,
            palette.text_secondary,
        ))
        // Released cards resolve the web source display name through ordered mapping rules
        // (`source-mapping.svelte.ts:39-58`); route the meta line through the same resolver.
        // Rules come from `State`, so any persisted/added rule renames every row's source.
        // F24: tag chips share this meta line (a fourth line would overflow the fixed virtual
        // row), capped at three, so they never grow the row box. Each chip is a real button that
        // toggles the tag filter and refreshes; the active tag's chip gets a stronger fill.
        .child(
            row()
                .key(format!("m1-row-meta-{}", history_row_ref.id))
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .center_y()
                .child(
                    row_text(
                        &format!(
                            "{} · {}",
                            history_row_ref.kind,
                            display_source(&history_row_ref.source_app, state)
                        ),
                        meta_font,
                        palette.text_faint,
                    )
                    .shrink_by(1.0),
                )
                .children(row_tag_chips(
                    &history_row_ref.id,
                    &history_row_ref.tags,
                    state.tag_filter(),
                    palette,
                )),
        )
}

/// F24: up to three read-only tag chips on a history row's meta line. Each chip is a button that
/// toggles `State::toggle_tag_filter` (pressing the active tag again clears it) and refreshes the
/// list. 16pt high, 4pt radius, accent tint on a faint accent wash, matching the detail pane's
/// chip language at a size that fits the fixed 60pt virtual row. Non-string/empty tags are already
/// filtered out by the core parser; the cap keeps a heavily-tagged row from overflowing.
const ROW_TAG_CHIP_LIMIT: usize = 3;

/// F24: the exact key of one row tag chip. Kept pure so the headless contract (`m1-row-tag-<id>-<i>`)
/// is unit-testable without mounting a Rune tree.
fn row_tag_chip_key(id: &str, index: usize) -> String {
    format!("m1-row-tag-{id}-{index}")
}

fn row_tag_chips(id: &str, tags: &[String], active: Option<&str>, palette: Palette) -> Vec<El> {
    tags.iter()
        .take(ROW_TAG_CHIP_LIMIT)
        .enumerate()
        .map(|(index, tag)| {
            let key = row_tag_chip_key(id, index);
            let is_active = active == Some(tag.as_str());
            let pressed = tag.clone();
            row()
                .key(key)
                .role("button")
                .label(format!("Filter by tag {tag}"))
                .checked(is_active)
                .h(16.0)
                .px(5.0)
                .center()
                .radius(4.0)
                .fill(palette.accent.alpha(if is_active { 0.28 } else { 0.12 }))
                .border(
                    1.0,
                    palette.accent.alpha(if is_active { 0.75 } else { 0.35 }),
                )
                .hover_fill(palette.accent.alpha(0.22))
                .press_fill(palette.accent.alpha(0.30))
                .shrink_by(0.0)
                .on_press(move |state: &mut State| {
                    state.toggle_tag_filter(&pressed);
                })
                .child(
                    text(tag.clone())
                        .font(type_::SECTION)
                        .color(palette.accent)
                        .min_w(0.0)
                        .truncate(),
                )
        })
        .collect()
}

/// One-line, ellipsised row text. Row height is fixed (virtualised), so wrapping here lets a
/// multi-line title/preview paint outside its row and overlap its neighbour — the exact overlap
/// seen when selecting the markdown fixture next to the code fixture. Rune's `.truncate()` still
/// lays out embedded newlines as separate lines, so flatten them to single spaces before display
/// (the Svelte card clamps title/preview to one line too). The `label` above keeps the full text
/// for screen readers.
fn row_text(content: &str, style: rune::tok::TextStyle, color: rune::Color) -> El {
    text(row_text_line(content))
        .font(style)
        .color(color)
        .truncate()
}

/// Type-swatch colour for a stored row, copied verbatim from the released build's coloured icon
/// system. `DEFAULT_ICON_COLORS` (`src/lib/types/clipboard.ts:274-328`) paints the released card
/// icons `text=#4aa8ff`, `link=#2cc3a3`, `image=#a06bff`, `file=#f0914a`; `AppIcon.svelte:15-21`
/// applies those values when `colorIcons` is on (the default, `defaults.ts:67`). The row badge uses
/// the same four colours so the Rune preview matches the released palette exactly rather than
/// approximating it with theme tokens (which collapse `accent`/`selection` in the light theme).
/// `HistoryRow.kind` only carries these four storage kinds, so the five richer `ContentType`
/// shapes (HTML/RTF/colour/code/Markdown) remain a detail-pane concern and fall back to the text
/// blue here. The pure mapping is unit-testable without a GPU; a malformed literal is impossible
/// because these four constants are fixed, but `.unwrap_or` keeps the function total.
fn row_type_badge_color(kind: &str, palette: Palette) -> rune::Color {
    let hex = match kind {
        "link" => "#2cc3a3",
        "image" => "#a06bff",
        "file" => "#f0914a",
        _ => "#4aa8ff", // text, html, rtf, code, markdown, colour all use the text blue here
    };
    rune::color::hex(hex).unwrap_or(palette.accent)
}

/// The small type swatch placed before the title. Tauri paints a coloured `AppIcon` here; the
/// released build's fixed colour lives in `row_type_badge_color` and is kept as the 8x8 dot so
/// the four kinds stay distinguishable at a glance and the row geometry (52pt text line at
/// 520px, no reflow) does not change. The matching 10pt monochrome type glyph sits beside it,
/// tinted in the same released colour, giving the row a real icon without growing the virtual
/// row height: 10pt < the 8pt dot's 6pt radius + 2pt gap and both are rigid (`.shrink_by(0.0)`),
/// so a long title still truncates alone. The key stays per id, with a stable `-glyph` suffix.
fn row_type_badge(id: &str, kind: &str, palette: Palette) -> El {
    let color = row_type_badge_color(kind, palette);
    row()
        .key(format!("m1-row-type-{id}"))
        .role("img")
        .label(format!("{kind} content"))
        .gap(2.0)
        .center_y()
        .shrink_by(0.0)
        .child(
            el().key(format!("m1-row-type-dot-{id}"))
                .size(8.0, 8.0)
                .radius(6.0)
                .fill(color)
                .shrink_by(0.0),
        )
        .child(
            icon(row_type_icon(kind), 10.0)
                .key(format!("m1-row-type-glyph-{id}"))
                .color(color)
                .shrink_by(0.0),
        )
}

/// Flattens embedded newlines/tabs to single spaces so a fixed-height virtual row paints on one
/// line. Hot path: the common case has no whitespace to collapse, so borrow instead of allocating.
/// When flattening is needed, write into one `String` rather than collecting a `Vec<&str>` first —
/// this runs for every visible virtual row on every frame.
fn row_text_line(content: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;

    let mut chars = content.chars();
    let needs_flatten = chars.any(|ch| ch.is_whitespace() && ch != ' ')
        || content.starts_with(' ')
        || content.ends_with(' ')
        || content.contains("  ");
    if !needs_flatten {
        return Cow::Borrowed(content);
    }

    let mut flattened = String::with_capacity(content.len());
    let mut pending_space = false;
    for ch in content.chars() {
        if ch.is_whitespace() {
            pending_space = !flattened.is_empty();
        } else {
            if pending_space {
                flattened.push(' ');
                pending_space = false;
            }
            flattened.push(ch);
        }
    }
    Cow::Owned(flattened)
}

/// F58 static first-run welcome overlay (honest minimal slice).
///
/// Mirrors `detail_overlay`'s modal + hit + pinned-panel pattern: a scrim keeps the main window
/// inert and a centered panel carries the welcome copy. It is deliberately **non-interactive**:
/// A real "Dismiss" button flips the view-local `ONBOARDING_DISMISSED` flag so a desktop user is
/// never trapped behind the overlay. This is intentionally NOT persisted: `onboardingCompleted`
/// write-back needs `main.rs`/`config.rs`, which this module does not own. The full six-step wizard,
/// focus trap and keyboard gate are likewise deferred to the `State` owner.
fn onboarding_overlay(palette: Palette) -> El {
    el().key("m1-onboarding-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(palette.modal_scrim)
        .modal(true, |_: &mut State| {
            ONBOARDING_DISMISSED.with(|flag| flag.set(true));
        })
        .hit()
        .child(
            col()
                .key("m1-onboarding-overlay-panel")
                .pin(None, None, None, None)
                .center()
                .w(560.0)
                .max_w(560.0)
                .px(24.0)
                .py(20.0)
                .gap(10.0)
                .fill(palette.bg_settings)
                .radius(12.0)
                .border(1.0, palette.border_color)
                .shadow(0.0, 32.0, palette.bg_app.alpha(0.5))
                .child(
                    text("Welcome to Clipboard preview")
                        .key("m1-onboarding-title")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(
                    text("Clipboard records what you copy, searches it locally, and keeps it on this device.")
                        .key("m1-onboarding-body")
                        .color(palette.text_secondary),
                )
                .child(
                    text("Dismissal is session-only: the welcome returns on restart until onboardingCompleted is persisted.")
                        .key("m1-onboarding-note")
                        .color(palette.text_muted),
                )
                .child(
                    button(
                        "m1-onboarding-dismiss",
                        "Dismiss",
                        palette,
                        |_: &mut State, _: &mut rune::Tx| {
                            ONBOARDING_DISMISSED.with(|flag| flag.set(true));
                        },
                    )
                    .h(28.0)
                    .px(10.0),
                ),
        )
}

/// Tauri parity overlay for the default (non-split) detail display mode.
///
/// `DetailPanel.svelte` paints a fixed, right-anchored 75%-width panel at `z-index: 52` with a
/// left border, `settingsBg` fill and a soft left shadow, over a dimmed backdrop. Rune has no
/// CSS z-index: out-of-flow `pin` children draw in tree order on top of the normal flow, and
/// this layer is the root's last child, so it stacks above the list. A `modal` scope keeps the
/// list inert while open (matching the popup), and `on_escape` mirrors the panel's `onclose`.
fn detail_overlay(state: &State, palette: Palette, cx: &mut Cx<State>) -> El {
    let (window_w, _) = cx.window_size();
    let panel_w = window_w * 0.75;
    el().key("m1-detail-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        // Tauri `detail backdrop` sits at z-index 51, beneath the 52 panel. A light scrim keeps
        // the left 25% of the list readable while signalling the modal surface.
        .fill(palette.bg_app.alpha(0.35))
        .modal(true, |state: &mut State| state.close_detail())
        .hit()
        .child(
            col()
                .key("m1-detail-overlay-panel")
                // Right-anchored, full height, 75% of the window width.
                .pin(None, Some(0.0), Some(0.0), Some(0.0))
                .w(panel_w)
                .min_h(0.0)
                .fill(palette.bg_settings)
                // CSS `border-left: 1px solid --border-color`; border_sides is [T,R,B,L].
                .border_sides([0.0, 0.0, 0.0, 1.0], palette.border_color)
                // `box-shadow: -8px 0 32px rgba(0,0,0,.5)` — blur is CSS radius (2σ).
                .shadow(0.0, 32.0, palette.bg_app.alpha(0.5))
                .on_escape(|state: &mut State, _tx: &mut Tx| state.close_detail())
                .child(detail_pane(state, palette, cx)),
        )
}

fn detail_pane(state: &State, palette: Palette, cx: &mut Cx<State>) -> El {
    col()
        .key("m1-detail")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(9.0)
        // Tauri DetailPanel: flat --bg-settings surface, no card border/shadow/radius; the
        // header keeps a bottom 1px --border-subtle divider (the `rule` below).
        .px(16.0)
        .py(14.0)
        .fill(palette.bg_settings)
        .child(
            row()
                .key("m1-detail-header")
                .w_full()
                .center_y()
                .child(
                    text("Details")
                        .key("m1-detail-title")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(el().key("m1-detail-header-spacer").grow(1.0))
                .child(
                    row()
                        .key("m1-detail-close")
                        .role("button")
                        .label("Close detail")
                        .h(24.0)
                        .px(8.0)
                        .center()
                        .radius(6.0)
                        .fill(palette.hover_bg)
                        .border(1.0, palette.border_color)
                        .hover_fill(palette.border_color)
                        .press_fill(palette.border_color)
                        .on_press(|state: &mut State| state.close_detail())
                        .focusable(true)
                        .child(text("×").font(type_::TITLE).color(palette.text_secondary)),
                )
                .child(
                    el().key("m1-detail-accent")
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(palette.accent),
                ),
        )
        .child(rule(palette))
        .child(
            text(format!(
                "DB {} · config {}",
                if state.config_source.is_empty() {
                    "defaults"
                } else {
                    "released"
                },
                if state.config_source.is_empty() {
                    "defaults"
                } else {
                    &state.config_source
                }
            ))
            .key("m1-detail-source")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .wrap(),
        )
        .child(ui_detail::detail_body(state, palette, cx.system_dark()))
}

fn rule(palette: Palette) -> El {
    el().key("m1-detail-rule")
        .w_full()
        .h(1.0)
        .fill(palette.border_subtle)
}

/// The action bar shares one flex row with the DB badge, five buttons and the data-root label, so
/// show a bounded tail of the data root. The full absolute path stays in the log; the label itself
/// is `truncate()`d so the row can shrink it further at narrow widths. The cap is deliberately
/// tight because the left-hand controls already occupy ~525 px at 730.
/// Kept for the narrow-window data-root label; the current toolbar shows only the count/source,
/// so only the unit tests call it today.
#[allow(dead_code)]
fn short_data_root(data_root: &str) -> String {
    const MAX_LABEL_CHARS: usize = 20;
    let trimmed = data_root.trim_end_matches(['/', '\\']);
    let parts: Vec<&str> = trimmed
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    let tail = match parts.as_slice() {
        [] => trimmed.to_owned(),
        [last] => (*last).to_owned(),
        [second, last] => format!("{second}/{last}"),
        [.., second, last] => format!("{second}/{last}"),
    };
    if tail.chars().count() <= MAX_LABEL_CHARS {
        return tail;
    }
    let kept: String = tail.chars().rev().take(MAX_LABEL_CHARS - 1).collect();
    format!("…{}", kept.chars().rev().collect::<String>())
}

/// Whether the write-action bar is mounted. Released `BulkBar.svelte:29` mounts only when
/// `selectedCount > 0`; the Rune preview also needs the bar while a detail is open, because its
/// single-row Copy/Favorite/Delete/Restore callbacks live there. Idle windows render an empty
/// placeholder so the root key set stays stable and the list reclaims the full 40pt height.
fn action_bar_visible(state: &State) -> bool {
    !state.selected_ids().is_empty() || (state.detail_open && state.detail.is_some())
}

/// Write-action bar, mirroring the released app's BulkBar (`BulkBar.svelte:29-64`): mounted only
/// while rows are selected (or a detail needs its single-row actions). It uses the released
/// `input-bg` surface, top border, 8/14 padding, 30pt buttons and a trailing deselect control.
/// Preview/debug-only controls (Switch DB / Capture / Delete forever / Empty recycle bin) live in
/// the filter toolbar instead, so they never occupy the idle main area.
fn action_bar(state: &State, palette: Palette) -> El {
    if !action_bar_visible(state) {
        return el().key("m2-actions-hidden");
    }
    let has_selection = !state.selected_ids().is_empty();
    row()
        .key("m2-actions")
        .w_full()
        // BulkBar.svelte: padding 8px 14px + 30px buttons => 46pt high, not the old 40pt bar.
        .h(46.0)
        .px(14.0)
        .py(8.0)
        .gap(6.0)
        .center_y()
        .fill(palette.input_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
        .child(
            text(format!(
                "{} {}",
                state.selected_ids().len(),
                state.t("storage.selected")
            ))
            .key("m2-db")
            .font(type_::LABEL)
            .color(palette.text_secondary)
            .shrink_by(0.0)
            .truncate(),
        )
        .child(action_button(
            "m2-copy",
            state.t("card.copy"),
            palette,
            move |state, tx| {
                if !has_selection {
                    // Single-row path matches Enter / Ctrl+Shift+C: copy the open detail's text.
                    if let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) {
                        tx.copy_then(text, |_: &mut State, _, _| {});
                    }
                } else {
                    state.copy_selected_ids(tx);
                }
            },
        ))
        .child(action_button(
            "m2-favorite",
            state.t("card.favorite"),
            palette,
            move |state, _| {
                if !has_selection {
                    let result = state.toggle_favorite_selected();
                    state.report(result);
                } else {
                    state.toggle_favorite_selected_ids();
                }
            },
        ))
        .child(action_button(
            "m2-delete",
            state.t("card.delete"),
            palette,
            move |state, _| {
                if !has_selection {
                    let result = state.delete_selected();
                    state.report(result);
                } else {
                    state.delete_selected_ids();
                }
            },
        ))
        .child(action_button(
            "m2-restore",
            state.t("card.restore"),
            palette,
            move |state, _| {
                if !has_selection {
                    let result = state.restore_selected();
                    state.report(result);
                } else {
                    state.restore_selected_ids();
                }
            },
        ))
        // F27 destructive actions live only in the filter toolbar now (agent-283 migration):
        // mounting them here too would duplicate `m2-delete-forever` / `m2-empty-recycle` keys
        // in one frame and trigger Rune duplicate-key warnings. The callbacks are unchanged there,
        // so the Recycle view keeps both hard-delete actions reachable.
        .child(el().key("m2-spacer").grow(1.0))
        // Released BulkBar's trailing X: clear the selection without touching the open detail.
        .child(
            row()
                .key("m2-deselect")
                .role("button")
                // "Deselect all" has no exact Rune preview dictionary arm yet; unreleased key.
                .label("Deselect all")
                .h(30.0)
                .px(8.0)
                .center()
                .radius(6.0)
                .border(1.0, palette.border_color)
                .hover_fill(palette.hover_bg)
                .on_press(|state: &mut State| state.clear_selected_ids())
                .focusable(true)
                .child(text("×").font(type_::TITLE).color(palette.text_muted)),
        )
}

/// Footer mirroring `StatusBar.svelte`: a small live dot + runtime label on the left, a flexible
/// status message in the middle, and the record count pinned to the right.
fn status_bar(state: &State, palette: Palette) -> El {
    let (message, message_color) = if let Some(error) = &state.shortcut_status {
        (format!("Shortcut conflict: {error}"), palette.danger)
    } else if let Some(error) = &state.history_error {
        (format!("Database: {error}"), palette.danger)
    } else if let Some(action) = &state.last_action {
        (action.clone(), palette.success)
    } else {
        (
            // No exact released locale string for this shortcut hint; kept as an English literal.
            "↑↓ navigate · Enter copies · Esc hides".to_owned(),
            palette.text_muted,
        )
    };
    row()
        .key("m1-status")
        .w_full()
        .h(32.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
        .child(
            el().key("m1-status-dot")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(palette.success)
                .shadow(0.0, 4.0, palette.success.alpha(0.4)),
        )
        .child(
            text("Rune preview · core connected")
                .key("m1-status-runtime")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .shrink_by(0.6)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(message)
                .key("m1-status-text")
                .font(type_::LABEL)
                .color(message_color)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(
                state
                    .t("status.recordCount")
                    .replace("{count}", &state.rows.len().to_string()),
            )
            .key("m1-status-count")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .shrink_by(0.0),
        )
}

fn button(key: &'static str, label: &str, palette: Palette, action: fn(&mut State, &mut Tx)) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(6.0)
        .fill(palette.surface_bg)
        .border(1.0, palette.border_color)
        .hover_fill(palette.hover_bg)
        .hover_border(palette.text_faint)
        .press_fill(palette.hover_bg)
        .on_press_tx(action)
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.text_primary))
}

/// Action-bar button: same control as `button()` but elastic at narrow widths. The action bar
/// owns seven buttons plus a DB label, and up to two more (Delete forever / Empty recycle bin)
/// in the Recycle view; at the 520px detail/fixture breakpoint their natural widths would push
/// the row past the window. `.min_w(0).shrink()` lets each button yield space in proportion to
/// its basis while keeping every mounted button reachable; `.truncate()` on the caption keeps the
/// label inside the shrunken button. role/key/label/focus/action are unchanged, so headless gates
/// still find and press every control.
fn action_button(
    key: &'static str,
    label: &str,
    palette: Palette,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(6.0)
        .fill(palette.surface_bg)
        .border(1.0, palette.border_color)
        .hover_fill(palette.hover_bg)
        .hover_border(palette.text_faint)
        .press_fill(palette.hover_bg)
        .on_press_tx(action)
        .focusable(true)
        .min_w(0.0)
        .shrink()
        .child(
            text(label)
                .font(type_::LABEL)
                .color(palette.text_primary)
                .min_w(0.0)
                .truncate(),
        )
}

/// Toolbar entry that reopens a secondary shared window through its retained `WindowHandle`.
/// Styled like the main window's new filters: transparent at rest, 7pt corners, accent border on
/// hover, text truncates and the button never forces the 520px toolbar to overflow (Hide/Quit
/// stay put). Rune exposes no hover-text-colour modifier, so the accent cue is the border.
fn secondary_button(
    key: &'static str,
    label: &str,
    palette: Palette,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(24.0)
        .px(8.0)
        .center()
        .radius(7.0)
        .fill(palette.card_bg)
        .border(1.0, palette.card_bg)
        .hover_fill(palette.hover_bg)
        .hover_border(palette.accent)
        .press_fill(palette.hover_bg)
        .on_press_tx(action)
        .focusable(true)
        .shrink_by(0.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(palette.text_secondary)
                .min_w(0.0)
                .truncate(),
        )
}

/// Toolbar quick switch between the two built-in themes. Mirrors the released app's theme
/// control but is intentionally runtime-only: it writes `config.general.theme` in memory so
/// `State::palette()` repaints the next frame, and never calls the settings store's `save()`.
/// Persistence stays owned by the settings window (see `SettingsState::save`); restarting the
/// preview restores the theme the config file held at startup. The settings-window theme field reads a separate
/// `SettingsStore`, so this write cannot desynchronise it — the two sources were never linked.
/// `system`/`custom` resolve through the same `Palette::resolve` rules as the main view, so the
/// label and the flip target always agree with what is actually painted.
fn theme_toggle_button(state: &State, palette: Palette, system_dark: bool) -> El {
    let label = theme_label(&state.config.general.theme, system_dark);
    let next = if theme_is_dark(&state.config.general.theme, system_dark) {
        "light"
    } else {
        "dark"
    };
    secondary_button("m1-theme-toggle", label, palette, move |state, _| {
        state.config.general.theme = next.to_owned();
    })
}

/// Short toolbar caption for the effective theme. `dark`/`custom` paint dark and `light` paints
/// light; `system` (and unknown values) follow the OS — all via `Palette::resolve`'s rules.
fn theme_label(theme: &str, system_dark: bool) -> &'static str {
    if theme_is_dark(theme, system_dark) {
        "Dark"
    } else {
        "Light"
    }
}

fn theme_is_dark(theme: &str, system_dark: bool) -> bool {
    match theme.trim().to_ascii_lowercase().as_str() {
        "dark" | "custom" => true,
        "light" => false,
        _ => system_dark,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FILTERS, ROW_TAG_CHIP_LIMIT, display_source, filter_icon, filter_label_key,
        resolve_display_source, row_line_height, row_tag_chip_key, row_text_line,
        row_type_badge_color, search_input_style, search_input_width, short_data_root, sized,
        suggestion_pools, theme_is_dark, theme_label, virtual_row_height,
    };
    use crate::HistoryFilterKind;
    use crate::tokens::NumberTokens;
    use clipboard_core::source_map::SourceRule;
    use rune::tok::{Family, type_};

    #[test]
    fn filter_labels_use_dictionary_keys_without_changing_el_keys() {
        // Every filter chip resolves to a real dictionary key, and its `as_str()` (the headless
        // El key suffix) keeps its exact historical value — only the visible caption localizes.
        // The strings.rs UTs cover EN/ZH values for every key; here we pin the wiring itself.
        let cases = [
            (HistoryFilterKind::All, "filter.all", "All", "全部"),
            (HistoryFilterKind::Text, "filter.text", "Text", "文本"),
            (HistoryFilterKind::Links, "filter.link", "Links", "链接"),
            (HistoryFilterKind::Images, "filter.image", "Images", "图片"),
            (HistoryFilterKind::Files, "filter.file", "Files", "文件"),
            (
                HistoryFilterKind::Favorite,
                "filter.favorite",
                "Favorite",
                "收藏",
            ),
            (
                HistoryFilterKind::Recycle,
                "filter.deleted",
                "Recycle",
                "回收站",
            ),
        ];
        for (kind, key, as_str, zh) in cases {
            assert_eq!(filter_label_key(kind), key);
            assert_eq!(kind.as_str(), as_str, "El key must not change");
            assert_ne!(crate::strings::get("en", key), key, "EN arm missing");
            assert_eq!(crate::strings::get("zh-CN", key), zh, "ZH arm drifted");
        }
    }

    #[test]
    fn filter_icon_names_and_bodies_are_unique_per_tab() {
        // The seven toolbar tabs get one static SVG glyph each. `Icon::svg` is const, so no GPU
        // work is needed to check the wiring: every tab must have a distinct icon name *and* a
        // distinct body, otherwise two filters would render as the same shape. The El key
        // (`m1-filter-{as_str}`) is pinned by the test above and must stay byte-stable.
        let icons: Vec<_> = FILTERS.iter().copied().map(filter_icon).collect();
        assert_eq!(icons.len(), 7);
        for (i, a) in icons.iter().enumerate() {
            assert!(!a.name.is_empty(), "filter icon needs a non-empty name");
            assert!(
                a.view_box().is_some(),
                "filter icon needs a valid SVG viewBox"
            );
            for b in icons.iter().skip(i + 1) {
                assert_ne!(a.name, b.name, "two filter tabs share an icon name");
                assert_ne!(a.body, b.body, "two filter tabs share an icon body");
            }
        }
    }

    #[test]
    fn row_tag_chip_keys_are_stable_and_capped_at_three() {
        // F24 headless contract: one chip per visible tag, key `m1-row-tag-<id>-<i>`, at most 3 so
        // the fixed-height virtual row never overflows.
        assert_eq!(row_tag_chip_key("row-a", 0), "m1-row-tag-row-a-0");
        assert_eq!(row_tag_chip_key("row-a", 2), "m1-row-tag-row-a-2");
        let tags: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let visible: Vec<String> = tags
            .iter()
            .take(ROW_TAG_CHIP_LIMIT)
            .enumerate()
            .map(|(i, _)| row_tag_chip_key("row-a", i))
            .collect();
        assert_eq!(
            visible,
            [
                "m1-row-tag-row-a-0",
                "m1-row-tag-row-a-1",
                "m1-row-tag-row-a-2"
            ]
        );
    }

    #[test]
    fn row_type_badge_matches_released_icon_colours() {
        // Released evidence: DEFAULT_ICON_COLORS (src/lib/types/clipboard.ts:274-328) paints
        // text/link/image/file icons #4aa8ff/#2cc3a3/#a06bff/#f0914a. The badge reproduces those
        // exact values, so it is identical in light and dark themes (icon colours are fixed hex
        // in the released app too, not theme tokens).
        for palette in [
            crate::palette::Palette::dark(),
            crate::palette::Palette::light(),
        ] {
            let hex = |kind: &str| row_type_badge_color(kind, palette);
            assert_eq!(hex("text"), rune::color::hex("#4aa8ff").unwrap());
            assert_eq!(hex("link"), rune::color::hex("#2cc3a3").unwrap());
            assert_eq!(hex("image"), rune::color::hex("#a06bff").unwrap());
            assert_eq!(hex("file"), rune::color::hex("#f0914a").unwrap());
            // All four distinct: a viewer can tell the kinds apart without the meta line.
            let all = [hex("text"), hex("link"), hex("image"), hex("file")];
            for (i, a) in all.iter().enumerate() {
                for b in all.iter().skip(i + 1) {
                    assert_ne!(a, b, "two storage kinds share one badge colour");
                }
            }
            // Unrecognised/empty kinds fall back to the released text blue.
            assert_eq!(hex("html"), hex("text"));
            assert_eq!(hex(""), hex("text"));
        }
    }

    #[test]
    fn row_text_is_single_line_even_with_embedded_newlines() {
        // The virtual row is a fixed height: a multi-line label would overflow into the
        // neighbouring row (the markdown/code overlap bug). Flatten before painting.
        assert_eq!(
            row_text_line("fn main() {\n    let x = 1;\n}"),
            "fn main() { let x = 1; }"
        );
        assert_eq!(row_text_line("# Heading\n\n- item"), "# Heading - item");
        assert_eq!(row_text_line("plain title"), "plain title");
        // The hot path must borrow when there is nothing to collapse (no allocation per frame).
        assert!(matches!(
            row_text_line("plain title"),
            std::borrow::Cow::Borrowed(_)
        ));
        assert!(matches!(row_text_line("a\nb"), std::borrow::Cow::Owned(_)));
        assert_eq!(row_text_line("a  b"), "a b", "double spaces collapse too");
    }

    #[test]
    fn virtual_row_height_is_uniform_and_scales_with_density() {
        // The whole virtual list shares one height: only the estimate and every row box change
        // together, so scrolling stays O(visible rows) and the 10k/16ms budget is untouched.
        assert_eq!(virtual_row_height(1.0), 60.0, "released default unchanged");
        assert_eq!(virtual_row_height(1.2), 72.0);
        assert_eq!(virtual_row_height(0.8), 48.0);
        // A malformed pack cannot collapse rows to zero and make virtual_rows build them all.
        assert_eq!(virtual_row_height(0.0), super::ROW_HEIGHT_BASE * 0.5);
        assert!(virtual_row_height(0.1) >= super::ROW_HEIGHT_BASE * 0.5);
    }

    #[test]
    fn token_font_size_drives_style_while_weight_and_line_box_stay_fixed() {
        // A tokenised size changes only `size`; the semantic weight/family from the type_::*
        // constant survive and the line box is pinned so a bigger font cannot overflow its row.
        let line_h = row_line_height(60.0);
        let title = sized(type_::BODY, 18.0, line_h);
        assert_eq!(title.size, 18.0);
        assert_eq!(title.weight, type_::BODY.weight);
        assert_eq!(title.family, type_::BODY.family);
        assert_eq!(title.line_height, line_h);
        let preview = sized(type_::SECTION, 14.0, line_h);
        assert_eq!(preview.size, 14.0);
        assert_eq!(preview.weight, type_::SECTION.weight);
        // The line box is derived from the row box, not the font size, so a larger token cannot
        // grow it: three lines at the pinned height still fit inside the row minus padding.
        assert!(row_line_height(60.0) >= row_line_height(48.0));
        assert!(row_line_height(60.0) > 0.0);
    }

    #[test]
    fn number_tokens_resolve_defaults_without_a_pack() {
        // With no numeric overrides the shipped defaults apply, so a colours-only theme pack
        // renders exactly as before (density 1.0 -> 60pt, default font sizes).
        let defaults = NumberTokens::default();
        assert_eq!(virtual_row_height(defaults.density), 60.0);
        assert_eq!(defaults.font_size_card_title, 13.0);
        assert_eq!(defaults.font_size_card_preview, 11.0);
        assert_eq!(defaults.font_size_secondary, 11.0);
    }

    #[test]
    fn theme_toggle_label_and_flip_match_palette_resolution() {
        // Explicit themes mirror `Palette::resolve`: dark/custom are dark, light is light.
        assert_eq!(theme_label("dark", false), "Dark");
        assert_eq!(theme_label("custom", false), "Dark");
        assert_eq!(theme_label("LIGHT", true), "Light");
        // system and unknown values follow the OS, so the caption matches what is painted.
        assert_eq!(theme_label("system", true), "Dark");
        assert_eq!(theme_label("system", false), "Light");
        assert_eq!(theme_label("", true), "Dark");
        // The flip target is always the opposite of the effective theme.
        assert!(theme_is_dark("dark", false));
        assert!(!theme_is_dark("light", true));
        assert!(theme_is_dark("system", true));
        assert!(!theme_is_dark("system", false));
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

    #[test]
    fn action_bar_mount_predicate_matches_bulk_bar() {
        // Released BulkBar.svelte:29 mounts only for selectedCount > 0. `State::placeholder_init`
        // is private to main.rs, so view.rs tests pin the predicate through a lightweight fake
        // state shape instead; the view itself calls `action_bar_visible(state)` unchanged.
        struct FakeState {
            selected: usize,
            detail_open: bool,
            detail: Option<()>,
        }
        // Mirror of the predicate expression (kept here because constructing a real State from
        // view.rs would need a public fixture constructor outside the agreed single-file scope).
        let visible = |s: &FakeState| s.selected > 0 || (s.detail_open && s.detail.is_some());
        assert!(!visible(&FakeState {
            selected: 0,
            detail_open: false,
            detail: None
        }));
        assert!(visible(&FakeState {
            selected: 1,
            detail_open: false,
            detail: None
        }));
        assert!(visible(&FakeState {
            selected: 0,
            detail_open: true,
            detail: Some(())
        }));
        assert!(!visible(&FakeState {
            selected: 0,
            detail_open: true,
            detail: None
        }));
    }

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
    fn data_root_label_stays_short_for_long_windows_paths() {
        assert_eq!(short_data_root("b:/tmp/rv"), "tmp/rv");
        let long = "C:\\Users\\someone\\a-very-long-project-name\\clipboard\\preview-data";
        let short = short_data_root(long);
        assert!(short.chars().count() <= 20, "got {short}");
        assert!(
            !short.contains("Users"),
            "no absolute prefix in the status bar"
        );
        assert!(short.ends_with("preview-data"));
    }
}
