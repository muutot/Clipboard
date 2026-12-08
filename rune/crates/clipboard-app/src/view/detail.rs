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
use rune::{Curve, Cx, Easing, El, GridTrack, Transition, Tx, col, el, row, text};

use crate::State;
use crate::palette::Palette;

use super::ui_detail;

// ---- Split-mode switch ---------------------------------------------------
//
// F16: the authoritative switch now lives in `State.detail_display_mode`, hydrated from the
// dedicated preview settings-store key `general.detailDisplayMode` (Tauri parity: options
// `overlay`/`split`, default `overlay`; see `settings_state.rs`). The thread-local below is no
// longer the production source: it degrades to a session-only headless override (via
// `set_detail_split`) and the `CLIPBOARD_RUNE_DETAIL_SPLIT=1` env flag, so the split layout can be
// verified without a settings-window control. Both overrides can only turn split ON; with neither
// present the persisted State value decides, so the default overlay stays byte-identical.
thread_local! {
    /// Session-only headless override. Tests set it through `set_detail_split`; never persisted.
    static DETAIL_SPLIT: Cell<bool> = const { Cell::new(false) };
}

/// Env flag that forces split mode for headless verification, independent of the persisted mode.
pub(super) const DETAIL_SPLIT_ENV: &str = "CLIPBOARD_RUNE_DETAIL_SPLIT";

/// Tauri's `.detail-panel` plays `animation: slide-in 220ms ease-out` from
/// `translateX(100%)` to `translateX(0)` (`DetailPanel.svelte:803,819-826`). Rune pins 10feeb1
/// expresses the same as `Transition::offset(x, y)` plus a timed `Curve::tween` on the presence
/// track (`el/motion.rs:247-271`; `rune-motion/transition.rs:239`).
const DETAIL_SLIDE_ENTER_SECONDS: f32 = 0.22;
/// Matching exit: the released panel has no exit keyframes, so a slightly shorter slide-out keeps
/// dismissing the detail responsive. Purely additive; the entrance is the parity-critical part.
const DETAIL_SLIDE_EXIT_SECONDS: f32 = 0.16;
/// Rune's headless verifier (`--tree` / `--snap`) sets this env flag. Presence animation is
/// suppressed there so the first frame lands at its final geometry and tree/snapshot assertions
/// stay byte-stable.
pub(super) const DETAIL_HEADLESS_ENV: &str = "CLIPBOARD_RUNE_HEADLESS";

/// Pure, testable description of the overlay's slide-in parameters. Rune's `Transition` keeps its
/// curves private, so the values are asserted here rather than through the rendered element.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DetailSlide {
    offset_x: f32,
    offset_y: f32,
    enter_seconds: f32,
    exit_seconds: f32,
}

/// Resolve the slide-in parameters for a right-anchored panel of `panel_w` points.
///
/// `None` disables the presence animation — used in headless frames, where the first frame must
/// keep its final geometry so existing headless tree assertions never see a translated panel.
/// `Some` mirrors CSS `translateX(100%) -> 0` (one panel width on X, no Y shift) with the
/// released `220ms ease-out` entrance and a shorter matching exit.
fn detail_slide(panel_w: f32, headless: bool) -> Option<DetailSlide> {
    if headless {
        return None;
    }
    Some(DetailSlide {
        offset_x: if panel_w.is_finite() { panel_w } else { 0.0 },
        offset_y: 0.0,
        enter_seconds: DETAIL_SLIDE_ENTER_SECONDS,
        exit_seconds: DETAIL_SLIDE_EXIT_SECONDS,
    })
}

/// Attach the resolved slide-in to an element via pinned Rune's presence API
/// (`El::transition` + `El::transition_motion`, `el/motion.rs:247-274`). Kept as a helper so the
/// parameters come only from the pure `detail_slide` above.
fn with_detail_slide(panel: El, slide: Option<DetailSlide>) -> El {
    match slide {
        Some(s) => panel
            .transition(Transition::offset(s.offset_x, s.offset_y))
            .transition_motion(
                Curve::tween(s.enter_seconds, Easing::EASE_OUT),
                Curve::tween(s.exit_seconds, Easing::EASE_OUT),
            ),
        None => panel,
    }
}

/// Whether this process is a headless verification frame (env flag present).
fn headless_frame() -> bool {
    std::env::var_os(DETAIL_HEADLESS_ENV).is_some()
}

/// Whether the session-only headless override is armed (`false` by default).
pub(super) fn detail_split_enabled() -> bool {
    DETAIL_SPLIT.with(Cell::get)
}

/// Flip the session-only headless override. Kept pure (no I/O, no persistence) so it is
/// unit-testable in isolation; production callers should set `State.detail_display_mode` through
/// `State::set_detail_display_mode` instead.
#[allow(dead_code)]
pub(super) fn set_detail_split(enabled: bool) {
    DETAIL_SPLIT.with(|flag| flag.set(enabled));
}

/// True when the headless env flag requests split mode (`CLIPBOARD_RUNE_DETAIL_SPLIT=1`).
fn env_split_requested() -> bool {
    std::env::var(DETAIL_SPLIT_ENV).as_deref() == Ok("1")
}

/// Pure resolution of the split request. The persisted `mode` is authoritative; the session
/// override and env flag are verification aids that can only turn split on. Keeping this pure
/// avoids mutating the process environment in unit tests (racy under parallel execution).
fn split_requested(mode: &str, session_override: bool, env_override: bool) -> bool {
    mode == "split" || session_override || env_override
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

/// Pure combination of the State-backed switch and the width gate — the single predicate the
/// layout reads. `State.detail_display_mode` wins (`"split"` → on); the thread-local/env overrides
/// can only force it on. Narrow windows still fall back to overlay regardless of the mode.
pub(super) fn split_active_for(state: &State, window_w: f32) -> bool {
    split_available(window_w)
        && split_requested(
            &state.detail_display_mode,
            detail_split_enabled(),
            env_split_requested(),
        )
}

/// Live split predicate (State mode + headless override + window width).
pub(super) fn split_active(state: &State, window_w: f32) -> bool {
    split_active_for(state, window_w)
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
    // Parity with the released `slide-in` animation. Headless frames disable it so the first-frame
    // geometry stays final and existing tree/snapshot assertions remain byte-stable.
    let slide = detail_slide(panel_w, headless_frame());
    el().key("m1-detail-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        // Tauri `detail backdrop` sits at z-index 51, beneath the 52 panel. A light scrim keeps
        // the left 25% of the list readable while signalling the modal surface.
        .fill(palette.bg_app.alpha(0.35))
        .modal(true, |state: &mut State| state.close_detail())
        .hit()
        .child(with_detail_slide(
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
            slide,
        ))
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
        DETAIL_SLIDE_ENTER_SECONDS, DETAIL_SLIDE_EXIT_SECONDS, DetailSlide, SPLIT_DETAIL_MAX,
        SPLIT_DETAIL_MIN, detail_slide, detail_split_enabled, set_detail_split, split_active,
        split_active_for, split_available, split_detail_width, split_requested, split_tracks,
    };
    use crate::State;
    use clipboard_core::{Paths, PreviewConfig};
    use std::path::PathBuf;

    /// A State with no persisted overrides: `detail_display_mode` starts at the overlay default.
    fn fresh_state() -> State {
        State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        )
    }

    #[test]
    fn split_switch_defaults_off_and_is_pure_state() {
        // The headless override is session-only: it flips via the single write point and never
        // persists to disk. It no longer decides production mode — State does.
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
    fn narrow_window_forces_overlay_fallback_even_when_state_requests_split() {
        // 520 pt (the documented detail/fixture breakpoint) falls back to overlay; the 730 pt
        // native main window clears the 632 pt threshold and can host both columns — but only
        // when the State-persisted mode actually asks for split.
        let mut state = fresh_state();
        assert_eq!(state.detail_display_mode, "overlay");
        state.detail_display_mode = "split".to_owned();
        set_detail_split(false);
        assert!(!split_available(520.0));
        assert!(
            !split_active_for(&state, 520.0),
            "narrow falls back to overlay"
        );
        assert!(split_available(730.0));
        assert!(
            split_active_for(&state, 730.0),
            "wide + split mode activates"
        );
        assert!(!split_active_for(&state, f32::NAN));
        assert!(!split_active_for(&state, f32::INFINITY));

        state.detail_display_mode = "overlay".to_owned();
        assert!(
            !split_active_for(&state, 730.0),
            "default overlay mode stays single-column"
        );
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
    fn live_split_predicate_follows_state_then_headless_override() {
        let mut state = fresh_state();
        set_detail_split(false);
        state.detail_display_mode = "overlay".to_owned();
        assert!(!split_active(&state, 730.0), "default overlay");

        state.detail_display_mode = "split".to_owned();
        assert!(split_active(&state, 730.0), "persisted split wins");
        assert!(
            !split_active(&state, 520.0),
            "narrow window still falls back"
        );

        set_detail_split(true);
        state.detail_display_mode = "overlay".to_owned();
        assert!(
            split_active(&state, 730.0),
            "headless override forces split without persisting"
        );
        assert_eq!(
            state.detail_display_mode, "overlay",
            "override left State untouched"
        );
        set_detail_split(false);
    }

    #[test]
    fn split_requested_resolves_mode_session_and_env_priority() {
        // Pure resolution: State mode is authoritative and both overrides only widen it. Testing
        // the pure fn avoids mutating the process env (racy under parallel test execution).
        assert!(!split_requested("overlay", false, false));
        assert!(!split_requested("unknown", false, false));
        assert!(split_requested("split", false, false));
        assert!(split_requested("overlay", true, false));
        assert!(split_requested("overlay", false, true));
        assert!(split_requested("anything", false, true));
    }

    #[test]
    fn detail_slide_mirrors_released_220ms_ease_out_from_right() {
        // The overlay panel is 75% of the window; `translateX(100%)` starts one panel width to
        // the right (positive X, no Y shift), matching DetailPanel.svelte:803,819-826.
        let panel_w = 730.0_f32 * 0.75;
        let slide = detail_slide(panel_w, false).expect("live frames animate");
        assert_eq!(
            slide,
            DetailSlide {
                offset_x: panel_w,
                offset_y: 0.0,
                enter_seconds: DETAIL_SLIDE_ENTER_SECONDS,
                exit_seconds: DETAIL_SLIDE_EXIT_SECONDS,
            }
        );
        assert_eq!(DETAIL_SLIDE_ENTER_SECONDS, 0.22, "released 220ms");
        const {
            assert!(DETAIL_SLIDE_EXIT_SECONDS > 0.0 && DETAIL_SLIDE_EXIT_SECONDS < 0.22);
        }
    }

    #[test]
    fn detail_slide_disabled_in_headless_and_on_non_finite_width() {
        // Headless tree/snapshot gates pin first-frame geometry, so presence motion must be off.
        assert_eq!(detail_slide(547.5, true), None);
        // A non-finite window width must not feed NaN/Infinity into the transition offset.
        let slide = detail_slide(f32::NAN, false).expect("still animates");
        assert_eq!(slide.offset_x, 0.0);
        assert_eq!(slide.offset_y, 0.0);
        let slide = detail_slide(f32::INFINITY, false).expect("still animates");
        assert_eq!(slide.offset_x, 0.0);
    }
}
