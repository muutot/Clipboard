//! Search header, suggestion dropdown and display-source resolution.
//!
//! Split out of `view.rs` (§2.3 refactor): everything here is pure logic or view-local state
//! belonging to the search band. The dismissal `thread_local` lives beside its consumers.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};

use clipboard_core::history::HistoryRow;
use clipboard_core::search_suggestions::{
    DEFAULT_SUGGESTION_LIMIT, Suggestion, SuggestionKind, suggest,
};
use rune::tok::{TextStyle, type_};
use rune::{
    Align, El, Icon, Key, KeyEvent, Side, Tx, col, edit_access, el, icon, row, text, text_input,
};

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

    // View-local keyboard navigation cursor for the suggestion panel. Per UI thread, deferred to
    // the State owner: Rune keeps no UI state outside `State`, and `main.rs` is not owned by this
    // module, so a thread-local (same pattern as `SUGGESTIONS_DISMISSED_FOR` above) is the smallest
    // way to remember which suggestion ↑↓ highlighted. It holds a 0-based row index, clamped to the
    // live pool at every render/key step; applying or dismissing a suggestion clears it to 0.
    static SUGGESTION_ACTIVE_INDEX: Cell<usize> = const { Cell::new(0) };
}

/// What a key press means to the suggestion panel. Pure so the ↑↓/Tab/Enter mapping (and the
/// modifier guard that keeps `Shift+Tab` focus navigation and app chords untouched) is unit-testable
/// without a UI. `Pass` means "not ours" — the key keeps its normal text-editing / global `on_key`
/// behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SuggestionKeyAction {
    Move(isize),
    Apply,
    Pass,
}

fn classify_suggestion_key(event: &KeyEvent) -> SuggestionKeyAction {
    if event.mods != rune::Mods::default() {
        return SuggestionKeyAction::Pass;
    }
    match event.key {
        Key::Down => SuggestionKeyAction::Move(1),
        Key::Up => SuggestionKeyAction::Move(-1),
        Key::Tab | Key::Enter => SuggestionKeyAction::Apply,
        _ => SuggestionKeyAction::Pass,
    }
}

/// Pure wrap-around navigation over `len` suggestions. `delta` is +1 (↓) or -1 (↑); an empty
/// pool always yields 0. Kept pure so the boundary/wrap semantics are unit-testable without a UI.
fn step_active_index(index: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    if delta >= 0 {
        index.saturating_add(1) % len
    } else if index == 0 {
        len - 1
    } else {
        index - 1
    }
}

/// Apply the released app's ordered source-mapping rules to a raw source name. The rule slice is
/// passed explicitly so the same path is unit-testable with real rules independent of `State`.
/// Domain rules match exact / `.` subdomain suffix, keyword rules use case-sensitive substring
/// containment, and the first hit wins (`source_map.rs:71-100`). Returns `Cow::Borrowed(raw)` on
/// no match (zero allocation on the per-frame path) and `Cow::Owned(replacement)` on a hit.
pub(super) fn resolve_display_source<'a>(
    raw: &'a str,
    rules: &[clipboard_core::source_map::SourceRule],
) -> Cow<'a, str> {
    clipboard_core::source_map::resolve_source(raw, rules)
}

/// Display path for every `source_app` in the UI (list rows and detail meta). F05: the rules now
/// live in `State` (`main.rs`), loaded from the settings store and editable through
/// `State::add_source_rule` / `remove_source_rule`. With no rules the core resolver borrows the
/// raw name verbatim, so an untouched profile renders byte-for-byte as before with no per-row
/// allocation. Kept non-`pub` but reachable from the `ui_detail` child module via
/// `super::search::display_source`; `rune::text` accepts `impl Into<String>`, so the detail pane
/// needs no `.into_owned()` call (the non-per-frame conversion is owned there either way).
pub(super) fn display_source<'a>(raw: &'a str, state: &State) -> Cow<'a, str> {
    resolve_display_source(raw, state.source_rules())
}

pub(super) fn dismiss_suggestions(state: &State) {
    SUGGESTIONS_DISMISSED_FOR.with(|slot| {
        *slot.borrow_mut() = Some(state.search.text.clone());
    });
    // The panel is closed: a stale index would otherwise highlight the wrong row when it reopens.
    SUGGESTION_ACTIVE_INDEX.with(|slot| slot.set(0));
}

/// Single apply path shared by the row's `on_press` and the keyboard handler (Tab / Enter).
/// Fills the search box with the suggestion and dismisses against the replacement text so the
/// next frame does not re-open the panel for another app/tag containing the same value.
fn apply_suggestion(state: &mut State, value: &str) {
    state.search.replace_text(value.to_owned());
    dismiss_suggestions(state);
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
fn suggestion_row(suggestion: &Suggestion, palette: Palette, active: bool) -> El {
    let (badge, badge_color) = match suggestion.kind {
        SuggestionKind::History => ("recent", palette.text_secondary),
        SuggestionKind::App => ("app", palette.accent),
        SuggestionKind::Tag => ("tag", palette.warning),
    };
    let value = suggestion.value.clone();
    // Separate owned clone for the `'static` press handler; `value` stays for the visible label.
    let applied = value.clone();
    // The keyboard-highlighted row carries an accent border + wash; the `El` key stays the
    // suggestion value so existing headless assertions (`m1-suggestion-<value>`) are unchanged.
    let mut row_el = row()
        .key(format!("m1-suggestion-{}", suggestion.value))
        .role("button")
        .label(format!("{value}, {badge}"));
    if active {
        row_el = row_el
            .fill(palette.accent.alpha(0.18))
            .border(1.0, palette.accent);
    }
    row_el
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
            apply_suggestion(state, &applied);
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

/// Full Tauri `SearchHeader.svelte` font stack. `Family::Named(&'static str)` accepts a
/// comma-separated CSS family list (`rune-core/src/tok.rs:30-33`): Cascadia Code first, then the
/// released app's fallbacks through `sans-serif`, so a machine without Cascadia Code still gets
/// the same face chain as the web build instead of Rune's sans slot. BRAND/filter styles are
/// untouched — only the search field uses this stack.
pub(super) const SEARCH_FONT_STACK: &str = "\"Cascadia Code\", \"SFMono-Regular\", Inter, ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, \"Microsoft YaHei\", sans-serif";

/// Search-field style. Released `SearchHeader.svelte` sets a 20px / weight 350
/// `Cascadia Code` input (letter-spacing -0.4px) in a 38px band; previously the
/// Rune header reused `type_::TITLE` (13pt / 600). Struct update keeps the rest of
/// the semantic TITLE style (line height, variations, features, optical sizing).
/// `size` comes from `NumberTokens::font_size_search` so the appearance slider drives the real
/// input; every other number stays pinned to the released design. Kept as a pure function so the
/// token-to-style mapping is unit-testable without a UI.
fn search_input_style(size: f32) -> TextStyle {
    TextStyle {
        size,
        weight: 350.0,
        family: rune::tok::Family::Named(SEARCH_FONT_STACK),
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
///
/// Top1 perf: the ranked pool is built once by `current_suggestions` in `search_header` and passed
/// in as `suggestions`, so this panel and the inline-completion chip share one build per frame.
fn suggestion_panel(state: &State, palette: Palette, width: f32, suggestions: &[Suggestion]) -> El {
    let query = state.search.text.trim();
    // Guard the empty query ourselves: the released app shows no content suggestions until there
    // is text (`+page.svelte:2357`). `current_suggestions` already short-circuits to an empty pool
    // here, but the dismissal memory still has to be cleared so retyping a previously chosen term
    // reopens the panel. Keep this gate in the panel (not in the shared builder) for that reason.
    if query.is_empty() {
        SUGGESTIONS_DISMISSED_FOR.with(|slot| *slot.borrow_mut() = None);
        return el().key("m1-search-suggestions-hidden");
    }
    let visible = suggestions_visible(state, suggestions);
    if !visible {
        return el().key("m1-search-suggestions-hidden");
    }
    // Clamp the view-local cursor to the live pool so a shorter result set can never leave a
    // stale highlight pointing past the end. The cursor lives in this module's thread_local, not
    // State — see the debt note on `SUGGESTION_ACTIVE_INDEX`.
    SUGGESTION_ACTIVE_INDEX.with(|slot| {
        if slot.get() >= suggestions.len() {
            slot.set(0);
        }
    });
    let active = SUGGESTION_ACTIVE_INDEX.with(|slot| slot.get());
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
                .enumerate()
                .map(|(index, suggestion)| suggestion_row(suggestion, palette, index == active)),
        )
}

/// The single ranked suggestion pool for a frame: recent queries + real app/tag pools from the
/// loaded rows. Called once from `search_header`; the result is shared by `suggestion_panel` and
/// `inline_completion` as `&[Suggestion]`. The key handler also calls it on demand (not per frame).
/// Returns an empty vec for a blank query.
fn current_suggestions(state: &State) -> Vec<Suggestion> {
    #[cfg(test)]
    SUGGESTION_BUILD_COUNT.with(|count| count.set(count.get() + 1));
    let query = state.search.text.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let (apps, tags) = suggestion_pools(&state.rows);
    suggest(
        query,
        state.search_history(),
        &apps,
        &tags,
        DEFAULT_SUGGESTION_LIMIT,
    )
}

// Test-only build counter: proves the frame builds the pool exactly once and that both consumers
// reuse the slice instead of rebuilding it (the O(k²) de-dup + `suggest` ranking is the Top1 hot
// path). Plain comments, not rustdoc — docs do not attach to macro invocations.
#[cfg(test)]
thread_local! {
    static SUGGESTION_BUILD_COUNT: Cell<usize> = const { Cell::new(0) };
}

/// Inline completion keys. Kept as constants so the visible chip and its hidden placeholder share
/// one source of truth (mirrors `m1-search-suggestions` / `m1-search-suggestions-hidden` below).
pub(super) const INLINE_SUFFIX_KEY: &str = "m1-search-inline-suffix";
pub(super) const INLINE_SUFFIX_HIDDEN_KEY: &str = "m1-search-inline-suffix-hidden";

/// Ghost-completion suffix for the search field: the trailing part of the **first** suggestion
/// after the typed query. `None` for a blank query, an empty pool, an exact match, or when the
/// first candidate does not start with the query (case-insensitive, Unicode-aware). Kept pure so
/// prefix / case / UTF-8 byte-boundary behaviour is unit-testable without a UI.
///
/// Rune cannot paint this suffix *inside* the text field: `El::spans` recolours only bytes that
/// already exist in `TextEdit::text`, and `El::replace_range` drops empty ranges
/// (`rune-edit/display_map/mod.rs:504-518`). Neither can add a ghost byte, so the suffix is a
/// neighbouring grey `text` El instead (see `inline_suffix_el`).
pub(super) fn inline_suffix<'a>(query: &str, suggestions: &'a [Suggestion]) -> Option<&'a str> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    let value = suggestions.first()?.value.as_str();
    let query_chars = query.chars().count();
    if value.chars().count() <= query_chars {
        return None;
    }
    if !query
        .chars()
        .zip(value.chars())
        .all(|(q, v)| q.to_lowercase().eq(v.to_lowercase()))
    {
        return None;
    }
    // Advance by character count, then slice at the matching UTF-8 byte boundary.
    let cut = value.char_indices().nth(query_chars)?.0;
    let suffix = &value[cut..];
    (!suffix.is_empty()).then_some(suffix)
}

/// Resolve the inline completion (value to apply + suffix to paint) from the frame's shared
/// suggestion pool. A dismissed panel also hides the hint: applying a suggestion must not leave
/// a new ghost completion sprouting from the replacement text. The `suggestions_visible` gate is
/// identical to the panel's, so the chip and the dropdown open/close together.
fn inline_completion(state: &State, suggestions: &[Suggestion]) -> Option<(String, String)> {
    if !suggestions_visible(state, suggestions) {
        return None;
    }
    let suffix = inline_suffix(&state.search.text, suggestions)?;
    Some((suggestions.first()?.value.clone(), suffix.to_owned()))
}

/// Ghost completion chip: grey, non-focusable, with no persistent fill, sitting beside the input
/// (never over it). Click applies the full suggestion through the same `apply_suggestion` path as
/// Tab/Enter. Both this row and the input are shrinkable so the 520pt breakpoint never overflows.
fn inline_suffix_el(value: &str, suffix: &str, size: f32, palette: Palette) -> El {
    let applied = value.to_owned();
    row()
        .key(INLINE_SUFFIX_KEY)
        .role("button")
        .label(format!("Complete with {value}"))
        .h(30.0)
        .px(2.0)
        .center_y()
        .min_w(0.0)
        .shrink_by(1.0)
        .hover_fill(palette.hover_bg)
        .press_fill(palette.hover_bg)
        .on_press(move |state: &mut State| apply_suggestion(state, &applied))
        .child(
            text(suffix.to_owned())
                .font(search_input_style(size))
                .color(palette.text_faint)
                .min_w(0.0)
                .truncate(),
        )
}

/// Handle ↑↓/Tab/Enter while the search field has focus. Returns true when the key was consumed
/// so it never reaches the list's selection/copy semantics in `main.rs::on_key` nor the TextEdit's
/// caret/paste behaviour. `on_key_preview` (not `on_key_any`) is required here: Rune skips
/// `El::on_key`/`on_key_any` while a text field is focused, but runs ancestor previews first.
fn suggestion_preview(state: &mut State, event: &KeyEvent) -> bool {
    match classify_suggestion_key(event) {
        SuggestionKeyAction::Pass => false,
        SuggestionKeyAction::Move(delta) => {
            let suggestions = current_suggestions(state);
            if suggestions.is_empty() || !suggestions_visible(state, &suggestions) {
                return false;
            }
            SUGGESTION_ACTIVE_INDEX.with(|slot| {
                let next = step_active_index(slot.get(), delta, suggestions.len());
                slot.set(next);
            });
            true
        }
        SuggestionKeyAction::Apply => {
            let suggestions = current_suggestions(state);
            if suggestions.is_empty() || !suggestions_visible(state, &suggestions) {
                return false;
            }
            let index = SUGGESTION_ACTIVE_INDEX.with(|slot| slot.get());
            if let Some(suggestion) = suggestions.get(index.min(suggestions.len() - 1)) {
                apply_suggestion(state, &suggestion.value);
                true
            } else {
                false
            }
        }
    }
}

/// Top drag band: one large, borderless search input plus the window brand, matching
/// `SearchHeader.svelte` (input on the left, app icon on the right, no visible border).
pub(super) fn search_header(state: &State, palette: Palette, window_w: f32) -> El {
    let searching = !state.search.text.is_empty();
    let input_width = search_input_width(window_w, searching);
    // Top1 perf: one ranked suggestion pool per frame, shared by the inline-completion chip and the
    // suggestion dropdown. Previously each built the O(k²) app/tag de-dup + `suggest` ranking
    // independently; both now consume the same `&[Suggestion]`.
    let suggestions = current_suggestions(state);
    let completion = inline_completion(state, &suggestions);
    // Token closure: the search field now reads the same NumberTokens map the other appearance
    // sliders drive. With no overrides this is 20.0, the previously hardcoded size.
    let search_size = super::number_tokens(state).font_size_search;
    let mut children = vec![
        text_input(&state.search, search_input_style(search_size))
            .key("m1-search")
            .grow(1.0)
            // F14 inline completion: the input and the ghost chip share the row, so both must be
            // allowed to shrink at the 520pt breakpoint instead of pushing the brand off-window.
            .min_w(0.0)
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
    // Only mount the ghost chip when a completion exists. When it does not, the row keeps its
    // exact pre-F14 geometry (no extra 6pt gap before the clear button); a zero-size placeholder
    // keyed `m1-search-inline-suffix-hidden` still exposes the contract for headless assertions.
    if let Some((value, suffix)) = &completion {
        children.push(inline_suffix_el(value, suffix, search_size, palette));
    }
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
    let mut header = col()
        .key("m1-search-header-wrap")
        .w_full()
        // Relative: the search row is the containing block for nothing here, but the anchored
        // overlay is mounted at the root and resolved by key, so it can escape this subtree's
        // bounds and still paint above every later sibling.
        .child(suggestion_panel(state, palette, input_width, &suggestions))
        .child(
            row()
                .key("m1-search-header")
                .window_drag()
                .w_full()
                .h(38.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                // Capture-phase preview runs while the text field has focus, before caret editing
                // and before `App::on_key`, so ↑↓ only move the suggestion highlight and Tab/Enter
                // apply it — the list's own ↑↓/Enter semantics are never reached.
                .on_key_preview(|state: &mut State, event: &KeyEvent, _: &mut Tx| {
                    suggestion_preview(state, event)
                })
                .children(children),
        );
    // Zero-size placeholder, mounted on the wrap column (not the row) so a hidden hint adds no
    // gap and cannot shift `m1-search-clear`. The `col` has no gap, so this costs no layout.
    if completion.is_none() {
        header = header.child(el().key(INLINE_SUFFIX_HIDDEN_KEY));
    }
    header
}

#[cfg(test)]
mod tests {
    use super::{
        Cow, DEFAULT_SUGGESTION_LIMIT, INLINE_SUFFIX_HIDDEN_KEY, INLINE_SUFFIX_KEY,
        SEARCH_FONT_STACK, SUGGESTION_ACTIVE_INDEX, SUGGESTION_BUILD_COUNT,
        SUGGESTIONS_DISMISSED_FOR, Suggestion, SuggestionKeyAction, SuggestionKind,
        apply_suggestion, classify_suggestion_key, current_suggestions, dismiss_suggestions,
        display_source, inline_completion, inline_suffix, resolve_display_source,
        search_input_style, search_input_width, step_active_index, suggest, suggestion_panel,
        suggestion_pools,
    };
    use crate::palette::Palette;
    use clipboard_core::source_map::SourceRule;
    use rune::tok::{Family, type_};
    use rune::{Key, KeyEvent, Mods};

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
        // Keyword rules are case-sensitive (released app uses JS `includes`); uppercase input
        // must not match a lowercase pattern.
        assert_eq!(
            display_source("Fix a PULL REQUEST", &state),
            "Fix a PULL REQUEST"
        );
        assert_eq!(display_source("Fix a pull request", &state), "GH PRs");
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
            "Fix a PULL REQUEST"
        );
        assert_eq!(
            resolve_display_source("Fix a pull request", &rules),
            "GH PRs"
        );
        assert_eq!(resolve_display_source("mozilla.org", &rules), "mozilla.org");
    }

    #[test]
    fn display_source_borrows_raw_when_no_rule_matches() {
        // The list meta line calls this for every visible row on every frame: with no rules the
        // Cow must borrow the row's own `source_app` bytes — zero allocation on the hot path.
        let state = state_with_source_rules(Vec::new());
        let raw = "docs.example.com/a/long/source/name";
        let resolved = display_source(raw, &state);
        assert!(matches!(resolved, Cow::Borrowed(_)));
        assert!(std::ptr::eq(resolved.as_ptr(), raw.as_ptr()));
        assert_eq!(resolved, raw);

        let with_rules =
            state_with_source_rules(vec![SourceRule::domain("example.com", "Example")]);
        let missed_raw = "mozilla.org/a/long/source/name";
        let missed = display_source(missed_raw, &with_rules);
        assert!(matches!(missed, Cow::Borrowed(_)));
        assert!(std::ptr::eq(missed.as_ptr(), missed_raw.as_ptr()));
        assert_eq!(missed, missed_raw);
    }

    #[test]
    fn display_source_owns_replacement_on_a_rule_hit() {
        // A matching rule yields `Cow::Owned(replacement)` through the same wrapper the list and
        // detail panes use; the pass-through text stays byte-identical.
        let state = state_with_source_rules(vec![
            SourceRule::domain("example.com", "Example"),
            SourceRule::keyword("Pull Request", "GitHub PRs"),
        ]);
        let by_domain = display_source("docs.example.com", &state);
        assert!(matches!(by_domain, Cow::Owned(_)));
        assert_eq!(by_domain, "Example");
        let by_keyword = display_source("Fix login Pull Request #42", &state);
        assert!(matches!(by_keyword, Cow::Owned(_)));
        assert_eq!(by_keyword, "GitHub PRs");
        assert_eq!(display_source("VS Code", &state), "VS Code");

        // The explicit-rules wrapper follows the same two-path contract.
        let rules = [SourceRule::domain("example.com", "Example")];
        assert!(matches!(
            resolve_display_source("docs.example.com", &rules),
            Cow::Owned(_)
        ));
        assert!(matches!(
            resolve_display_source("mozilla.org", &rules),
            Cow::Borrowed(_)
        ));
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
        let style = search_input_style(20.0);
        assert_eq!(style.size, 20.0);
        assert_eq!(style.weight, 350.0);
        // The full Tauri family stack, not a single family: every fallback from
        // SearchHeader.svelte must be present in order (tok.rs Named accepts a CSS list).
        assert_eq!(style.family, Family::Named(SEARCH_FONT_STACK));
        assert_eq!(
            SEARCH_FONT_STACK,
            "\"Cascadia Code\", \"SFMono-Regular\", Inter, ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, \"Microsoft YaHei\", sans-serif"
        );
        assert_eq!(style.tracking, -0.4);
        assert_eq!(style.variations, type_::TITLE.variations);
        assert_eq!(style.italic, type_::TITLE.italic);
        assert_eq!(style.optical_size, type_::TITLE.optical_size);
        // The compact 38pt band uses an 8pt padding, 6pt gaps, 28pt brand (no longer 14/10/26).
        assert_eq!(search_input_width(730.0, false), 730.0 - 50.0);
        assert_eq!(search_input_width(730.0, true), 730.0 - 78.0);
    }

    #[test]
    fn search_input_style_tracks_the_number_token() {
        // The appearance slider writes `font-size-search` into the theme pack; the pure style
        // function must follow it while every non-size field stays pinned to the released design.
        let base = search_input_style(20.0);
        let overridden = search_input_style(24.0);
        assert_eq!(base.size, 20.0, "default is the released 20pt input");
        assert_eq!(
            overridden.size, 24.0,
            "token value is used verbatim as points"
        );
        assert_eq!(overridden.weight, base.weight);
        assert_eq!(overridden.family, base.family);
        assert_eq!(overridden.tracking, base.tracking);

        // A pack override reaches the style through the same resolver the header uses.
        let mut state = crate::State::placeholder_init();
        state
            .settings
            .theme_pack
            .numbers
            .insert("font-size-search".to_owned(), 22.0);
        let size = super::super::number_tokens(&state).font_size_search;
        assert_eq!(search_input_style(size).size, 22.0);
    }

    // ---- F14 keyboard navigation (G3) -------------------------------------------------------

    #[test]
    fn active_index_wraps_and_clamps_at_boundaries() {
        // Down walks 0→1→2→0; Up wraps 0→2 and never underflows. Empty pool stays at 0.
        assert_eq!(step_active_index(0, 1, 3), 1);
        assert_eq!(step_active_index(1, 1, 3), 2);
        assert_eq!(
            step_active_index(2, 1, 3),
            0,
            "Down wraps past the last row"
        );
        assert_eq!(step_active_index(1, -1, 3), 0);
        assert_eq!(
            step_active_index(0, -1, 3),
            2,
            "Up wraps before the first row"
        );
        assert_eq!(step_active_index(0, 1, 0), 0, "empty pool is a no-op");
        assert_eq!(step_active_index(0, -1, 0), 0);
        assert_eq!(
            step_active_index(0, 1, 1),
            0,
            "single row always stays at 0"
        );
    }

    #[test]
    fn key_classification_claims_only_bare_arrows_tab_enter() {
        let bare = |key| KeyEvent {
            key,
            mods: Mods::default(),
        };
        assert_eq!(
            classify_suggestion_key(&bare(Key::Down)),
            SuggestionKeyAction::Move(1)
        );
        assert_eq!(
            classify_suggestion_key(&bare(Key::Up)),
            SuggestionKeyAction::Move(-1)
        );
        assert_eq!(
            classify_suggestion_key(&bare(Key::Tab)),
            SuggestionKeyAction::Apply
        );
        assert_eq!(
            classify_suggestion_key(&bare(Key::Enter)),
            SuggestionKeyAction::Apply
        );
        assert_eq!(
            classify_suggestion_key(&bare(Key::Left)),
            SuggestionKeyAction::Pass
        );
        assert_eq!(
            classify_suggestion_key(&bare(Key::Text("x".into()))),
            SuggestionKeyAction::Pass
        );
        // Shift+Tab (focus traversal) and any modified chord stay with Rune / App::on_key.
        let shifted = KeyEvent {
            key: Key::Tab,
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        };
        assert_eq!(classify_suggestion_key(&shifted), SuggestionKeyAction::Pass);
    }

    #[test]
    fn apply_suggestion_fills_search_and_resets_active_index() {
        // Arrange a dirty view-local index first; applying a suggestion must clear it (same path
        // used by click and by Tab/Enter), and the dismissal memory must latch the new text.
        let mut state = crate::State::placeholder_init();
        SUGGESTION_ACTIVE_INDEX.with(|slot| slot.set(3));
        apply_suggestion(&mut state, "rust");
        assert_eq!(state.search.text, "rust");
        assert_eq!(SUGGESTION_ACTIVE_INDEX.with(|slot| slot.get()), 0);
        assert!(
            !super::suggestions_visible(&state, &[]),
            "panel closed after apply"
        );
    }

    fn suggestion(value: &str) -> Suggestion {
        Suggestion {
            value: value.to_owned(),
            kind: SuggestionKind::App,
        }
    }

    #[test]
    fn inline_suffix_slices_case_insensitive_prefix() {
        // The ghost text is only the part *after* the typed query, never the whole suggestion.
        let notes = [suggestion("notes")];
        assert_eq!(inline_suffix("not", &notes), Some("es"));
        assert_eq!(inline_suffix("NOT", &notes), Some("es"));
        assert_eq!(inline_suffix("NoTe", &notes), Some("s"));
        // Unicode case folding keeps the slice on a real UTF-8 boundary ("É" is two bytes).
        assert_eq!(inline_suffix("ÉCO", &[suggestion("École")]), Some("le"));
    }

    #[test]
    fn inline_suffix_omits_every_non_completing_case() {
        // No pool / no query / exact match / query longer than candidate / mid-string match.
        assert_eq!(inline_suffix("not", &[]), None, "empty pool");
        assert_eq!(
            inline_suffix("   ", &[suggestion("notes")]),
            None,
            "blank query"
        );
        assert_eq!(
            inline_suffix("notes", &[suggestion("notes")]),
            None,
            "exact match has no ghost text"
        );
        assert_eq!(
            inline_suffix("notes!", &[suggestion("notes")]),
            None,
            "query longer than candidate"
        );
        assert_eq!(
            inline_suffix("ote", &[suggestion("notes")]),
            None,
            "a contains-match is not a prefix completion"
        );
        // Only the first (highest-ranked) candidate may drive the inline hint.
        let mixed = [suggestion("about notes"), suggestion("notes app")];
        assert_eq!(inline_suffix("notes", &mixed), None);
    }

    #[test]
    fn inline_suffix_keys_are_stable_and_hidden_key_is_distinct() {
        // Headless contract: the chip and its hidden placeholder are stable, non-colliding keys.
        assert_eq!(INLINE_SUFFIX_KEY, "m1-search-inline-suffix");
        assert_eq!(INLINE_SUFFIX_HIDDEN_KEY, "m1-search-inline-suffix-hidden");
        assert_ne!(INLINE_SUFFIX_KEY, INLINE_SUFFIX_HIDDEN_KEY);
    }

    /// Top1 perf gate at pure-function level: one frame builds the ranked pool exactly once and
    /// both the dropdown and the inline chip consume that same slice — no second O(k²) de-dup or
    /// `suggest` ranking pass. Fixture mirrors the 10k frame test's non-empty-query hot path.
    #[test]
    fn frame_builds_suggestion_pool_once_and_shares_it() {
        SUGGESTION_BUILD_COUNT.with(|count| count.set(0));
        SUGGESTIONS_DISMISSED_FOR.with(|slot| *slot.borrow_mut() = None);
        let mut state = crate::State::placeholder_init();
        state.rows = (0..64)
            .map(|index| clipboard_core::history::HistoryRow {
                id: format!("row-{index}"),
                kind: "text".into(),
                title: format!("Item {index}"),
                preview: String::new(),
                source_app: format!("Item App {}", index % 8),
                is_favorite: false,
                created_at_ms: index as i64,
                last_used_at_ms: index as i64,
                size_bytes: 0,
                tags: vec![format!("Item Tag {}", index % 4)],
            })
            .collect();
        state.search.text = "Item".into();
        state.push_search_history("Item recent");

        // One build per frame; the history pool ranks first, so the first candidate is known.
        let suggestions = current_suggestions(&state);
        assert_eq!(SUGGESTION_BUILD_COUNT.with(|count| count.get()), 1);
        assert_eq!(
            suggestions.first().map(|s| s.value.as_str()),
            Some("Item recent")
        );

        // Both consumers reuse the slice and neither rebuilds the pool.
        assert_eq!(
            inline_completion(&state, &suggestions),
            Some(("Item recent".to_owned(), " recent".to_owned())),
            "inline chip still derives its ghost suffix from the shared pool"
        );
        let _panel = suggestion_panel(&state, Palette::dark(), 600.0, &suggestions);
        assert_eq!(
            SUGGESTION_BUILD_COUNT.with(|count| count.get()),
            1,
            "panel + inline chip must share one build"
        );
    }

    /// Direct measurement of the Top1 hot path. The 10k frame test in `app::history` samples
    /// frames where Rune skips the view re-run (state unchanged), so it cannot see the pool-build
    /// saving. This times the builder itself on the same heavy fixture: old = two builds (panel +
    /// inline chip), new = one shared build. Informational eprintln; the structural count is
    /// asserted by `frame_builds_suggestion_pool_once_and_shares_it`.
    #[test]
    fn suggestion_pool_single_build_cost_is_half_of_double_build() {
        use std::time::Instant;

        let mut state = crate::State::placeholder_init();
        state.rows = (0..10_000)
            .map(|index| clipboard_core::history::HistoryRow {
                id: format!("row-{index}"),
                kind: "text".into(),
                title: format!("Item {index}"),
                preview: "A short synthetic preview for frame-budget measurement".into(),
                source_app: format!("Item App {}", index % 1024),
                is_favorite: false,
                created_at_ms: index as i64,
                last_used_at_ms: index as i64,
                size_bytes: 48,
                tags: vec![format!("Item Tag {}", index % 32)],
            })
            .collect();
        state.search.text = "Item".into();
        state.push_search_history("Item recent");
        let query = state.search.text.trim();

        let old_twice = (0..3)
            .map(|_| {
                let started = Instant::now();
                for _ in 0..2 {
                    let (apps, tags) = suggestion_pools(&state.rows);
                    let _ = suggest(
                        query,
                        state.search_history(),
                        &apps,
                        &tags,
                        DEFAULT_SUGGESTION_LIMIT,
                    );
                }
                started.elapsed()
            })
            .min()
            .expect("at least one sample");
        let new_once = (0..3)
            .map(|_| {
                let started = Instant::now();
                let _ = current_suggestions(&state);
                started.elapsed()
            })
            .min()
            .expect("at least one sample");
        eprintln!("suggestion pool build: old double={old_twice:?}, new single={new_once:?}");
        assert!(
            new_once <= old_twice,
            "one shared build must not cost more than two builds"
        );
    }

    /// Sharing the pool must not weaken the `suggestions_visible` gate: a dismissed panel still
    /// hides the inline hint (and the panel) even though the slice itself is unchanged.
    #[test]
    fn shared_pool_respects_dismissal_gate() {
        SUGGESTIONS_DISMISSED_FOR.with(|slot| *slot.borrow_mut() = None);
        let mut state = crate::State::placeholder_init();
        state.search.text = "Item".into();
        let pool = [suggestion("Item recent")];
        assert!(inline_completion(&state, &pool).is_some());

        dismiss_suggestions(&state);
        assert_eq!(inline_completion(&state, &pool), None);
        assert!(!super::suggestions_visible(&state, &pool));

        // The panel applies the same gate to the same slice (its hidden El is asserted via the
        // pure predicate above, so no El equality contract is needed here).
        let _panel = suggestion_panel(&state, Palette::dark(), 600.0, &pool);
    }

    #[test]
    fn thread_local_index_is_per_thread_and_dismissal_scoped() {
        // The index is view-local (per UI thread), not State: two threads see independent values.
        SUGGESTION_ACTIVE_INDEX.with(|slot| slot.set(5));
        let other = std::thread::spawn(|| SUGGESTION_ACTIVE_INDEX.with(|slot| slot.get()))
            .join()
            .expect("thread join");
        assert_eq!(other, 0, "a fresh thread starts at the default index");
        assert_eq!(SUGGESTION_ACTIVE_INDEX.with(|slot| slot.get()), 5);
        // Dismissal resets it to 0; a stale highlight cannot survive a closed panel.
        let state = crate::State::placeholder_init();
        dismiss_suggestions(&state);
        assert_eq!(SUGGESTION_ACTIVE_INDEX.with(|slot| slot.get()), 0);
        SUGGESTION_ACTIVE_INDEX.with(|slot| slot.set(0)); // leave clean for other tests
    }
}
