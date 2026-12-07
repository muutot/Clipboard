//! Main-window view: a native Rune rendering of the released Tauri layout.
//!
//! Structure mirrors `src/routes/+page.svelte` at window size 730x700:
//!   search header (drag) -> filter toolbar (drag) -> history list | detail pane
//!   -> write-action bar -> status bar.
//!
//! The history rows come from `clipboard_core::history`, which opens the released SQLite file
//! read-only. Nothing here is editable in the released DB: capture and mutation are M2 and use
//! the preview-owned store only.
//!
//! Layout split (§2.3): search/filter/list/detail/chrome/widgets live in child modules; this
//! root keeps the entry point, the onboarding overlay and the shared pure style helpers.

mod chrome;
mod detail;
mod filter;
mod list;
mod search;
mod ui_detail;
mod widgets;

use std::cell::Cell;

use rune::tok::{TextStyle, type_};
use rune::{Cx, El, col, el, row, text};

use crate::State;
use crate::palette::Palette;
use crate::tokens::NumberTokens;

use self::list::ROW_HEIGHT_BASE;
use self::widgets::button;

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

// F58: view-local *immediate* hide for the first-run welcome overlay. Persistence now lives in
// `State::complete_onboarding` (settings_state.rs), which flips `config.general.onboarding_completed`
// and writes it to the preview-owned settings store. This per-thread flag is kept only so the
// overlay vanishes on the very next frame, before the next `State` rebuild; the persisted field is
// the authoritative gate across restarts. `CLIPBOARD_RUNE_REPLAY_ONBOARDING` forces the overlay
// back even under `CLIPBOARD_RUNE_HEADLESS`, for verification of the persisted gate / a future
// settings "Replay onboarding" entry (GUI owner: M3).
thread_local! {
    static ONBOARDING_DISMISSED: Cell<bool> = const { Cell::new(false) };
}

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let alpha = state.config.general.window_transparency as f32 / 100.0;
    let (window_w, _) = cx.window_size();
    // F16: split mode reads `State.detail_display_mode` (persisted via general.detailDisplayMode),
    // with a session/env override for headless tests. Narrow windows force the overlay fallback,
    // and — mirroring Tauri's `detailDisplayMode === "split" && detailItem != null` — the two-column
    // grid only applies while a detail is open. Default (overlay) keeps the original list + overlay.
    let split =
        detail::split_active(state, window_w) && state.detail_open && state.detail.is_some();

    col()
        .key("m1-root")
        .w_full()
        .h_full()
        .fill(palette.bg_app.alpha(alpha))
        .child(search::search_header(state, palette, window_w))
        .child(filter::filter_toolbar(state, palette, cx.system_dark()))
        .child(if split {
            // Tauri `.main-content.split-detail` (page.svelte:2687-2695): two grid columns,
            // list in column 1 (auto-placed) and the detail pane in column 2 via grid_place.
            row()
                .key("m1-main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .px(11.0)
                .py(6.0)
                .grid_columns(detail::split_tracks(window_w).as_slice())
                .child(list::history_list(state, palette))
                .child(detail::detail_split_pane(state, palette, cx))
        } else {
            // Tauri default (non-split): the list owns the full width; the detail panel is
            // an overlay popup, not a permanent split column. Byte-identical to the original.
            row()
                .key("m1-main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .px(11.0)
                .py(6.0)
                .child(list::history_list(state, palette))
        })
        .child(chrome::action_bar(state, palette))
        .child(chrome::status_bar(state, palette))
        // Tauri `DetailPanel` (non-split) is an absolutely positioned right-side popup over the
        // list: 75% width, left border, shadow, z-index 52, with an `onclose` control. Render it
        // last on the root so it paints above the normal flow; Rune's out-of-flow `pin` children
        // draw in tree order, so this layer sits over the full-window content. The list stays
        // visible under the remaining 25% on the left. Suppressed while split mode is active.
        .child(if !split && state.detail_open && state.detail.is_some() {
            detail::detail_overlay(state, palette, cx)
        } else {
            el().key("m1-detail-overlay-hidden")
        })
        // F58: first-run welcome overlay. Root-last so it paints above the detail overlay too.
        // Gate = persisted `config.general.onboarding_completed` (set by `complete_onboarding`,
        // reloaded at startup) AND the per-thread immediate-hide flag. `CLIPBOARD_RUNE_HEADLESS`
        // suppresses it for snapshot/tree baselines; `CLIPBOARD_RUNE_REPLAY_ONBOARDING` overrides
        // that suppression so headless checks can force the overlay back and verify the persisted
        // gate (a GUI "Replay onboarding" entry belongs to the M3 settings owner, not this root).
        .child(
            if (std::env::var_os("CLIPBOARD_RUNE_REPLAY_ONBOARDING").is_some()
                || (!state.onboarding_completed()
                    && std::env::var_os("CLIPBOARD_RUNE_HEADLESS").is_none()))
                && !ONBOARDING_DISMISSED.with(Cell::get)
            {
                onboarding_overlay(palette)
            } else {
                el().key("m1-onboarding-overlay-hidden")
            },
        )
}

/// F58 static first-run welcome overlay.
///
/// Mirrors `detail_overlay`'s modal + hit + pinned-panel pattern: a scrim keeps the main window
/// inert and a centered panel carries the welcome copy. Both the scrim click and the "Dismiss"
/// button call `State::complete_onboarding` (persisting the flag to the preview-owned settings
/// store) and flip the view-local `ONBOARDING_DISMISSED` flag for an immediate hide on the next
/// frame. The full six-step wizard and focus trap are deferred to the M3 settings owner.
fn onboarding_overlay(palette: Palette) -> El {
    el().key("m1-onboarding-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(palette.modal_scrim)
        .modal(true, |state: &mut State| {
            state.complete_onboarding();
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
                    text("Dismissing saves your choice on this device, so the welcome will not return.")
                        .key("m1-onboarding-note")
                        .color(palette.text_muted),
                )
                .child(
                    button(
                        "m1-onboarding-dismiss",
                        "Dismiss",
                        palette,
                        |state: &mut State, _: &mut rune::Tx| {
                            state.complete_onboarding();
                            ONBOARDING_DISMISSED.with(|flag| flag.set(true));
                        },
                    )
                    .h(28.0)
                    .px(10.0),
                ),
        )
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

#[cfg(test)]
mod tests {
    use super::{ROW_HEIGHT_BASE, row_line_height, short_data_root, sized, virtual_row_height};
    use crate::tokens::NumberTokens;
    use rune::tok::type_;

    #[test]
    fn virtual_row_height_is_uniform_and_scales_with_density() {
        // The whole virtual list shares one height: only the estimate and every row box change
        // together, so scrolling stays O(visible rows) and the 10k/16ms budget is untouched.
        assert_eq!(virtual_row_height(1.0), 60.0, "released default unchanged");
        assert_eq!(virtual_row_height(1.2), 72.0);
        assert_eq!(virtual_row_height(0.8), 48.0);
        // A malformed pack cannot collapse rows to zero and make virtual_rows build them all.
        assert_eq!(virtual_row_height(0.0), ROW_HEIGHT_BASE * 0.5);
        assert!(virtual_row_height(0.1) >= ROW_HEIGHT_BASE * 0.5);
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
