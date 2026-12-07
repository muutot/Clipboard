//! Detail overlay and the pane mounted inside it.
//!
//! Split out of `view.rs` (§2.3 refactor). The rich body still lives in the
//! pre-existing `ui_detail` child module; this file owns only the shell.
//!
//! Two display modes mirror `DetailPanel.svelte` / `+page.svelte:2659-2695`:
//!
//! - **overlay** (default): a right-anchored 75%-width popup above the list, with a scrim.
//! - **split**: the detail is a normal in-grid right column of `m1-main` next to the list
//!   (`grid-template-columns: minmax(0,1fr) minmax(360px,520px)`), no scrim, list stays live.

use std::cell::Cell;

use rune::tok::type_;
use rune::{Cx, El, GridTrack, Tx, col, el, row, text};

use crate::State;
use crate::palette::Palette;

use super::ui_detail;

// ---- Split-mode switch ---------------------------------------------------
//
// Debt (F16): the switch belongs in `State.detail_display_mode` (`main.rs`) and is read from the
// released `general.detailDisplayMode` config. Neither `main.rs` nor `view.rs` is owned by this
// module, so a view-local flag is the minimal self-contained switch that keeps default behaviour
// byte-identical. It follows the F58 `ONBOARDING_DISMISSED` precedent: session-only, not persisted.
// `set_detail_split` is the single write point; the headless/settings owner can replace it with a
// State field later without touching any layout code below.
thread_local! {
    static DETAIL_SPLIT: Cell<bool> = const { Cell::new(false) };
}

/// Whether split mode is requested. `false` by default, so existing overlay baselines are intact.
pub(super) fn detail_split_enabled() -> bool {
    DETAIL_SPLIT.with(Cell::get)
}

/// Flip the split switch. Kept pure (no I/O, no State) so it is unit-testable in isolation.
/// The State/settings owner is the intended production caller; until that wiring lands only the
/// unit tests call it, hence the allow (it is a deliberate public activation point, not dead code).
#[allow(dead_code)]
pub(super) fn set_detail_split(enabled: bool) {
    DETAIL_SPLIT.with(|flag| flag.set(enabled));
}

/// The detail column never goes below 360 pt or above 520 pt, matching Tauri's
/// `minmax(360px, 520px)`.
pub(super) const SPLIT_DETAIL_MIN: f32 = 360.0;
pub(super) const SPLIT_DETAIL_MAX: f32 = 520.0;
/// 42% of the window grows the column toward its 520 pt cap on wide screens; the clamp below
/// pins it to 360 pt at the released 730 pt main window, as the Tauri grid does.
const SPLIT_DETAIL_RATIO: f32 = 0.42;
/// A split list still needs a usable slice; below this the overlay is the honest fallback.
const SPLIT_MIN_LIST: f32 = 240.0;
/// `m1-main` insets: `px(11.0)` on both sides plus `gap(10.0)`.
const SPLIT_CHROME: f32 = 32.0;

/// Detail column width for a given window width, clamped to `[360, 520]`.
pub(super) fn split_detail_width(window_w: f32) -> f32 {
    (window_w * SPLIT_DETAIL_RATIO).clamp(SPLIT_DETAIL_MIN, SPLIT_DETAIL_MAX)
}

/// Whether the window is wide enough to host both columns. 520 pt (the documented detail/fixture
/// breakpoint) is far below this, so a narrow window always falls back to the overlay.
pub(super) fn split_available(window_w: f32) -> bool {
    window_w.is_finite() && window_w >= SPLIT_DETAIL_MIN + SPLIT_CHROME + SPLIT_MIN_LIST
}

/// Pure combination of the switch and the width gate — the single predicate layout code reads.
pub(super) fn split_active_for(window_w: f32, enabled: bool) -> bool {
    enabled && split_available(window_w)
}

/// Live split predicate (switch + window width).
pub(super) fn split_active(window_w: f32) -> bool {
    split_active_for(window_w, detail_split_enabled())
}

/// The two `m1-main` grid tracks for split mode.
///
/// - column 0: `GridTrack::new(0.0, 1.0)` = CSS `minmax(0, 1fr)` — the list takes the remainder.
/// - column 1: `GridTrack::fixed(...)` with a width clamped to `[360, 520]` = the effective
///   `minmax(360px, 520px)` detail column. Rune's `GridTrack` has no `max`, so the cap is resolved
///   here from the window width rather than left to the renderer.
pub(super) fn split_tracks(window_w: f32) -> [GridTrack; 2] {
    [
        GridTrack::new(0.0, 1.0),
        GridTrack::fixed(split_detail_width(window_w)),
    ]
}

/// The detail as the second in-grid child of `m1-main` when split mode is active.
///
/// It is deliberately a plain grid child (no `absolute`, no `pin`, no modal scrim): the list in
/// column 0 stays interactive, matching `+page.svelte:2687-2695`. Header, close button, source
/// line and `m5-*` body come from `detail_pane` unchanged, so every key/callback survives.
pub(super) fn detail_split_pane(state: &State, palette: Palette, cx: &mut Cx<State>) -> El {
    col()
        .key("m1-detail-split-pane")
        .grid_place(1, 1, 0, 1)
        .w_full()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(palette.bg_settings)
        // CSS `border-left: 1px solid --border-color`; [T,R,B,L] as in the overlay panel.
        .border_sides([0.0, 0.0, 0.0, 1.0], palette.border_color)
        .child(detail_pane(state, palette, cx))
}

/// Tauri parity overlay for the default (non-split) detail display mode.
///
/// `DetailPanel.svelte` paints a fixed, right-anchored 75%-width panel at `z-index: 52` with a
/// left border, `settingsBg` fill and a soft left shadow, over a dimmed backdrop. Rune has no
/// CSS z-index: out-of-flow `pin` children draw in tree order on top of the normal flow, and
/// this layer is the root's last child, so it stacks above the list. A `modal` scope keeps the
/// list inert while open (matching the popup), and `on_escape` mirrors the panel's `onclose`.
pub(super) fn detail_overlay(state: &State, palette: Palette, cx: &mut Cx<State>) -> El {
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

#[cfg(test)]
mod tests {
    use super::{
        SPLIT_DETAIL_MAX, SPLIT_DETAIL_MIN, detail_split_enabled, set_detail_split, split_active,
        split_active_for, split_available, split_detail_width, split_tracks,
    };

    #[test]
    fn split_switch_defaults_off_and_is_pure_state() {
        // Default is overlay mode; the flag flips only via the single write point and never
        // persists to disk (view-local debt, mirroring F58).
        set_detail_split(false);
        assert!(!detail_split_enabled());
        set_detail_split(true);
        assert!(detail_split_enabled());
        set_detail_split(false);
        assert!(!detail_split_enabled());
    }

    #[test]
    fn split_detail_width_is_clamped_to_tauri_bounds() {
        // At the released 730 pt main window 730*0.42=306.6 clamps up to the 360 pt minimum.
        assert_eq!(split_detail_width(0.0), SPLIT_DETAIL_MIN);
        assert_eq!(split_detail_width(730.0), SPLIT_DETAIL_MIN);
        assert_eq!(split_detail_width(1000.0), 420.0);
        assert_eq!(split_detail_width(5000.0), SPLIT_DETAIL_MAX);
        assert!(split_detail_width(800.0) >= SPLIT_DETAIL_MIN);
        assert!(split_detail_width(800.0) <= SPLIT_DETAIL_MAX);
    }

    #[test]
    fn narrow_window_never_splits() {
        // 520 pt (the documented detail/fixture breakpoint) falls back to overlay; the 730 pt
        // native main window clears the 632 pt threshold and can host both columns.
        assert!(!split_available(520.0));
        assert!(!split_active_for(520.0, true));
        assert!(split_available(730.0));
        assert!(split_active_for(730.0, true));
        assert!(!split_active_for(730.0, false));
        assert!(!split_active_for(f32::NAN, true));
        assert!(!split_active_for(f32::INFINITY, true));
    }

    #[test]
    fn split_tracks_match_minmax_zero_one_fr_and_fixed_detail() {
        // Column 0 is minmax(0,1fr): min 0, share 1. Column 1 is the clamped detail width as a
        // fixed track (Rune's GridTrack has no max, so the cap is applied in split_detail_width).
        let tracks = split_tracks(730.0);
        assert_eq!(tracks[0].min, 0.0);
        assert_eq!(tracks[0].share, 1.0);
        assert_eq!(tracks[1].min, SPLIT_DETAIL_MIN);
        assert_eq!(tracks[1].share, 0.0);

        let wide = split_tracks(5000.0);
        assert_eq!(wide[1].min, SPLIT_DETAIL_MAX);
        assert_eq!(wide[1].share, 0.0);
    }

    #[test]
    fn live_split_predicate_follows_the_thread_local() {
        set_detail_split(false);
        assert!(!split_active(730.0));
        set_detail_split(true);
        assert!(split_active(730.0));
        assert!(!split_active(520.0));
        set_detail_split(false);
    }
}
