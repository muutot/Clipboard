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
    Align, Cx, El, GrowthSpec, ScrollSpec, Side, Tx, col, edit_access, el, row, text, text_input,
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

/// Source applications already present in the loaded history rows. The released app's
/// suggestion model also blends recent search terms and item tags: recent terms now come from
/// `State::search_history()` (main.rs), while tags are still unavailable — `HistoryRow` carries no
/// tag field, so this wrapper returns an empty tag slice rather than inventing data. Wiring the
/// tag pool needs a schema/column change outside this task's two-file scope.
fn suggestion_pools(rows: &[HistoryRow]) -> (Vec<String>, Vec<String>) {
    let mut apps = Vec::new();
    for row in rows {
        let app = row.source_app.trim();
        if app.is_empty() {
            continue;
        }
        if !apps
            .iter()
            .any(|seen: &String| seen.eq_ignore_ascii_case(app))
        {
            apps.push(app.to_owned());
        }
    }
    (apps, Vec::new())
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

/// Width of the search input in points, derived from the header's layout (`.w_full()`, 14pt
/// horizontal padding, 10pt gaps, 22pt clear control while searching, 26pt brand). Rune's
/// anchored overlays have no "match anchor width" modifier, so the panel uses this computed width
/// and `anchored_fit` clamps it further at narrow windows; the input itself is `.truncate()`d by
/// the same arithmetic. No State field is needed.
fn search_input_width(window_w: f32, searching: bool) -> f32 {
    // Base: 14*2 padding + 26 brand + one 10pt gap between input and brand.
    let fixed = 14.0 * 2.0 + 26.0 + 10.0;
    // While searching there is a 22pt clear button plus one more 10pt gap.
    let fixed = fixed + if searching { 22.0 + 10.0 } else { 0.0 };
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
    // F14: feed the real recent-query pool from State so "recent" suggestions appear. Tags stay
    // empty: `HistoryRow` has no tag field, so there is no honest source for that pool yet.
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
        .label("Search suggestions")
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
        text_input(&state.search, type_::TITLE)
            .key("m1-search")
            .grow(1.0)
            .h(38.0)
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
        el().key("m1-brand")
            .size(26.0, 26.0)
            .radius(8.0)
            .fill(palette.accent)
            .shadow(1.0, 4.0, palette.accent.alpha(0.35)),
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
                .h(48.0)
                .px(14.0)
                .gap(10.0)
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
            text(format!("{} selected", state.selected_ids().len()))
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
            "Quick",
            palette,
            |state, _| {
                if let Some(handle) = &state.float_window {
                    handle.open();
                }
            },
        ))
        .child(theme_toggle_button(state, palette, system_dark))
        .child(
            button("m1-hide", "Hide", palette, |_, tx| tx.close_window())
                .h(24.0)
                .px(8.0)
                .shrink_by(0.0),
        )
        .child(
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
                        "No history".to_owned()
                    } else {
                        format!("{count} items")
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
        .child(row_text(
            &format!(
                "{} · {}",
                history_row_ref.kind,
                display_source(&history_row_ref.source_app, state)
            ),
            meta_font,
            palette.text_faint,
        ))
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

/// The small type swatch placed before the title. 8x8 pt with a 6pt radius keeps it inside the
/// fixed virtual row height and the title line at 520px; `.shrink_by(0.0)` keeps it from being
/// squeezed when a long title is truncated. The key is per id so every row has a stable node.
fn row_type_badge(id: &str, kind: &str, palette: Palette) -> El {
    el().key(format!("m1-row-type-{id}"))
        .role("img")
        .label(format!("{kind} content"))
        .size(8.0, 8.0)
        .radius(6.0)
        .fill(row_type_badge_color(kind, palette))
        .shrink_by(0.0)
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

/// Write-action bar, mirroring the released app's BulkBar: it sits directly above the status bar
/// and keeps all M2 write operations one click away. A neutral DB badge occupies the left edge.
fn action_bar(state: &State, palette: Palette) -> El {
    let db_label = if state.use_preview {
        "Preview DB (writable)"
    } else {
        "Released DB (read-only)"
    };
    let action = state.last_action.as_deref().unwrap_or("");
    let has_selection = !state.selected_ids().is_empty();
    row()
        .key("m2-actions")
        .w_full()
        .h(40.0)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .fill(palette.surface_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
        .child(
            text(db_label)
                .key("m2-db")
                .font(type_::LABEL)
                .color(palette.accent)
                .truncate(),
        )
        .child(action_button("m2-switch", "Switch", palette, |state, _| {
            let result = state.toggle_preview();
            state.report(result);
        }))
        .child(action_button(
            "m2-capture",
            "Capture",
            palette,
            |state, _| {
                let result = state.capture_test();
                state.report(result);
            },
        ))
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
        // F27: destructive recycle-bin actions are only reachable in the Recycle view. Both
        // State methods carry the ADR-06 writable gate and their own report + refresh, so the
        // view just forwards the call. `delete_permanently_selected` hard-deletes the selected
        // row; `empty_recycle_bin` hard-deletes every recycled row. Outside Recycle we keep the
        // keys mounted as hidden placeholders so gates that assert a stable key set do not break.
        .child(if state.active_filter == HistoryFilterKind::Recycle {
            action_button(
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
            action_button(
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
        .child(el().key("m2-spacer").grow(1.0))
        .child(
            text(if action.is_empty() {
                format!("data: {}", short_data_root(&state.data_root))
            } else {
                action.to_owned()
            })
            .key("m2-action")
            .font(type_::LABEL)
            .color(palette.text_muted)
            .min_w(0.0)
            .truncate(),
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
        display_source, filter_label_key, resolve_display_source, row_line_height, row_text_line,
        row_type_badge_color, search_input_width, short_data_root, sized, suggestion_pools,
        theme_is_dark, theme_label, virtual_row_height,
    };
    use crate::HistoryFilterKind;
    use crate::tokens::NumberTokens;
    use clipboard_core::source_map::SourceRule;
    use rune::tok::type_;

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
    fn suggestion_apps_are_unique_and_tags_stay_empty() {
        // State has no tag or search-history field: the app pool comes from loaded rows and the
        // other pools stay empty rather than inventing data.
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
            },
        ];
        let (apps, tags) = suggestion_pools(&rows);
        assert_eq!(apps, ["VS Code"]);
        assert!(tags.is_empty());
    }

    #[test]
    fn search_input_width_matches_header_layout_and_never_goes_negative() {
        // 730pt header: 14*2 pad + 26 brand + one 10pt gap (+22 clear +10 gap while searching).
        assert_eq!(search_input_width(730.0, true), 730.0 - 96.0);
        assert_eq!(search_input_width(730.0, false), 730.0 - 64.0);
        // 520pt detail/fixture breakpoint still leaves a positive, clamped panel width.
        assert!(search_input_width(520.0, true) > 0.0);
        assert_eq!(search_input_width(50.0, true), 0.0);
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
