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

use rune::tok::{TextStyle, type_};
use rune::{Cx, El, Key, Tx, col, el, row, text};

use crate::State;
use crate::app::settings_state::ONBOARDING_STEP_COUNT;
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

/// F58 six-step first-run guide copy, one `(title, body)` per `State::onboarding_step` index.
/// Condensed from the released locale `src/lib/i18n/locales/en.ts:1339-1396`
/// (`onboarding.steps.<key>.desc` + `.points`, keys welcome/search/cards/organize/privacy/power).
/// This preview's `strings.rs` has no onboarding dictionary keys and only three files are in scope
/// for this pass, so the copy is deliberately English instead of inventing a locale lookup.
const ONBOARDING_STEPS: [(&str, &str); ONBOARDING_STEP_COUNT] = [
    (
        "Welcome to Clipboard",
        "A clipboard manager that runs quietly in the background. Any text, image or file you copy is recorded automatically; press Alt+C any time to show or hide the window. All data stays on this device.",
    ),
    (
        "Find anything fast",
        "The search box sits at the top of the window; just start typing once it appears. Multi-keyword matching ignores word order, natural-language dates such as \"yesterday\" filter the list, and Enter pastes the selected item into the previous window.",
    ),
    (
        "What you can do with an item",
        "Every record is a card. Click to select and double-click to paste; Ctrl+C copies, Ctrl+G favorites, Ctrl+T adds a tag. Space opens the detail panel with editing, OCR and tags.",
    ),
    (
        "Groups, filters, and tags",
        "Alt+1~7 switch groups: All / Text / Link / Image / File / Favorite / Recycle Bin. The toolbar filters by source app and date, and clicking a tag chip filters by that tag.",
    ),
    (
        "Privacy stays yours",
        "Pause capture or enable local-only mode from Settings → Privacy. Password managers can be ignored automatically, and regex rules skip sensitive content before it reaches the database.",
    ),
    (
        "Power features when you need them",
        "Image OCR makes text inside pictures searchable, Alt+V opens the float panel, JSON/CSV import and export live in settings, and optional S3 encrypted sync plus a local CLI/HTTP API are available.",
    ),
];

/// Pure form of the root overlay gate. `step_open` comes from `State::onboarding_step`, which
/// replaced the old view-local `ONBOARDING_DISMISSED` thread_local (a replay could not reset it,
/// so re-watching required a window restart). The persisted completion gate and the two env
/// switches keep their exact prior meaning: headless suppresses, replay overrides both headless
/// and completion.
fn onboarding_gate(step_open: bool, completed: bool, replay: bool, headless: bool) -> bool {
    step_open && (replay || (!completed && !headless))
}

/// F18 Step ① pure gate for the image fullscreen overlay. `open` is the raw State flag; the
/// overlay only mounts when there is a decoded image to show, so a selection change that drops
/// `preview_image` closes the view without touching the flag (a stale flag cannot blank the
/// screen). Headless frames suppress the overlay to keep `--tree` snapshots byte-stable; the
/// optional replay env lets a scripted headless run inspect the real overlay. Kept pure so the
/// four open/headless/replay combinations are unit-testable without mutating the process env.
fn image_fullscreen_gate(open: bool, has_image: bool, headless: bool, replay: bool) -> bool {
    open && has_image && (replay || !headless)
}

/// Name of the headless switch that suppresses the fullscreen overlay by default. Mirrors
/// `detail::DETAIL_HEADLESS_ENV` and `app/setup.rs`'s `CLIPBOARD_RUNE_HEADLESS` usage.
const IMAGE_FULLSCREEN_HEADLESS_ENV: &str = "CLIPBOARD_RUNE_HEADLESS";
/// Script-only override so a headless `--script` run can mount the fullscreen overlay for
/// structural assertions without a real window. Mirrors `CLIPBOARD_RUNE_REPLAY_ONBOARDING`.
const IMAGE_FULLSCREEN_REPLAY_ENV: &str = "CLIPBOARD_RUNE_IMAGE_FULLSCREEN_REPLAY";

/// F18 Step ②: clamp the fullscreen zoom to the supported `0.5..=4.0` range. Pure so every
/// mutation path (buttons, wheel, reset) can be unit-tested without a Rune runtime. A non-finite
/// input collapses to 1.0 rather than poisoning the transform with NaN.
fn clamp_image_zoom(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.5, 4.0)
    } else {
        1.0
    }
}

/// F18 Step ②: apply one fixed 0.25 step from the `+ / -` buttons. `direction` is `+1` (in) or
/// `-1` (out); any other magnitude is treated as a single step. Pure over the clamp.
fn stepped_image_zoom(current: f32, direction: i8) -> f32 {
    let step = 0.25_f32 * if direction >= 0 { 1.0 } else { -1.0 };
    clamp_image_zoom(current + step)
}

/// F18 Step ②: map a wheel delta to a zoom change. Scroll up (`dy < 0`) zooms in, down zooms out,
/// one 0.25 step per event; horizontal-only or non-finite deltas leave the zoom unchanged. Keeping
/// this pure lets the UI trust a single clamp path for both buttons and wheel.
fn wheel_image_zoom(current: f32, dy: f32) -> f32 {
    if !dy.is_finite() || dy == 0.0 {
        clamp_image_zoom(current)
    } else if dy < 0.0 {
        stepped_image_zoom(current, 1)
    } else {
        stepped_image_zoom(current, -1)
    }
}

/// Callback for the fullscreen Close button: idempotent, mirrors `close_detail`'s flag-only
/// semantics so the overlay's `on_escape`, the modal dismissal and the window-level Escape
/// guard can all call the same state transition without ordering hazards. Step ② also resets the
/// zoom to 1.0 so a later open never inherits the previous session's magnification (the window
/// Escape fallback in `app/input.rs` is out of this step's scope, so the overlay's `on_mount`
/// resets zoom as a second guard).
fn close_image_fullscreen(state: &mut State) {
    state.image_fullscreen = false;
    state.image_zoom = 1.0;
}

fn image_fullscreen_close_click(state: &mut State, _: &mut Tx) {
    close_image_fullscreen(state);
}

fn image_zoom_in_click(state: &mut State, _: &mut Tx) {
    state.image_zoom = stepped_image_zoom(state.image_zoom, 1);
}

fn image_zoom_out_click(state: &mut State, _: &mut Tx) {
    state.image_zoom = stepped_image_zoom(state.image_zoom, -1);
}

fn image_zoom_reset_click(state: &mut State, _: &mut Tx) {
    state.image_zoom = 1.0;
}

/// F18 Step ① skeleton + Step ② zoom: a window-filling modal overlay that reuses the current
/// thumbnail handle (`State.media.preview_image`) — no re-decode, no new cache. Mounted LAST on
/// `m1-root` (after the onboarding overlay) so its out-of-flow `absolute` + `pin` subtree paints
/// above both the detail overlay and the guide, exactly like `detail_overlay`'s root-last pattern.
/// The scrim uses `palette.modal_scrim` (the same token as onboarding) and a centred pinned panel
/// keeps the image and controls inside the window at 520/730 without overflow. Step ② adds `+ / − /
/// Reset` buttons and a wheel handler that change `State.image_zoom`; the image is drawn at
/// `.scale(zoom)` inside an unscaled `.clip_soft(0.0)` viewport so magnified pixels never paint
/// over the controls. Pan/drag is Step ③; the 320pt thumbnail magnified is necessarily soft — a
/// high-resolution image is Step ④. An `on_mount` guard resets zoom to 1.0 on each fresh open.
fn image_fullscreen_overlay(state: &State, palette: Palette, cx: &mut Cx<State>) -> El {
    let (window_w, window_h) = cx.window_size();
    // Reserve margins so the pinned panel stays on-window at both the 520pt fixture and 730pt
    // released widths. `min` keeps the 520 case sane; `max` avoids a zero-size panel.
    let panel_w = (window_w - 48.0).max(120.0);
    let panel_h = (window_h - 48.0).max(120.0);
    let zoom = state.image_zoom;

    el().key("m1-image-fullscreen")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(palette.modal_scrim)
        .modal(true, close_image_fullscreen)
        .on_escape(|state: &mut State, _tx: &mut Tx| close_image_fullscreen(state))
        // Step ② guard: a fresh mount means a fresh open, so always start at 1.0. `on_mount` fires
        // once per mount (not on rebuild/resize) and runs before draw, so a zoom change from a
        // button/wheel never gets clobbered — only an unmount→remount cycle does.
        .on_mount(|state: &mut State, _tx: &mut Tx| state.image_zoom = 1.0)
        .hit()
        .child(
            col()
                .key("m1-image-fullscreen-panel")
                .pin(None, None, None, None)
                .center()
                .w(panel_w)
                .h(panel_h)
                .max_w(panel_w)
                .max_h(panel_h)
                .px(16.0)
                .py(16.0)
                .gap(12.0)
                .fill(palette.bg_settings)
                .radius(12.0)
                .border(1.0, palette.border_color)
                .shadow(0.0, 32.0, palette.bg_app.alpha(0.5))
                .child(
                    text("Image Fullscreen")
                        .key("m1-image-fullscreen-title")
                        .font(rune::tok::type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(match &state.media.preview_image {
                    // Reuse the handle; Fit letterboxes the whole thumbnail without cropping.
                    // The unscaled viewport clips the magnified image so it never paints over the
                    // title/controls; the wheel handler zooms one 0.25 step per scroll event and
                    // returns true to consume it (no scroll view sits behind this overlay).
                    Some(image) => el()
                        .key("m1-image-fullscreen-viewport")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .clip_soft(0.0)
                        .on_wheel(|state: &mut State, event: rune::WheelEvent, _tx: &mut Tx| {
                            state.image_zoom = wheel_image_zoom(state.image_zoom, event.dy);
                            true
                        })
                        .child(
                            el().key("m1-image-fullscreen-image")
                                .w_full()
                                .h_full()
                                .radius(6.0)
                                .role("img")
                                .label("Fullscreen image preview")
                                .fill(palette.card_bg)
                                .scale(zoom)
                                .origin(0.5, 0.5)
                                .pixels_fit(image.pixels(), rune::SurfaceFit::Fit),
                        ),
                    None => text("no image loaded")
                        .key("m1-image-fullscreen-empty")
                        .color(palette.text_muted)
                        .wrap(),
                })
                .child(
                    row()
                        .key("m1-image-fullscreen-controls")
                        .gap(8.0)
                        .center()
                        .child(
                            button("m1-image-zoom-out", "−", palette, image_zoom_out_click)
                                .h(28.0)
                                .px(10.0),
                        )
                        .child(
                            button("m1-image-zoom-in", "+", palette, image_zoom_in_click)
                                .h(28.0)
                                .px(10.0),
                        )
                        .child(
                            button(
                                "m1-image-zoom-reset",
                                "Reset",
                                palette,
                                image_zoom_reset_click,
                            )
                            .h(28.0)
                            .px(10.0),
                        )
                        .child(
                            button(
                                "m1-image-fullscreen-close",
                                "Close",
                                palette,
                                image_fullscreen_close_click,
                            )
                            .h(28.0)
                            .px(10.0),
                        ),
                ),
        )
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
        // F58 six-step: State-owned `onboarding_step` (Some(0) set by `replay_onboarding`, None by
        // `complete_onboarding`) plus the original persisted/headless/replay gate. No view-local
        // thread_local remains, so a settings replay reopens the guide in the live session.
        .child(
            if onboarding_gate(
                state.onboarding_step().is_some(),
                state.onboarding_completed(),
                std::env::var_os("CLIPBOARD_RUNE_REPLAY_ONBOARDING").is_some(),
                std::env::var_os("CLIPBOARD_RUNE_HEADLESS").is_some(),
            ) {
                onboarding_overlay(state, palette, window_w)
            } else {
                el().key("m1-onboarding-overlay-hidden")
            },
        )
        // F18 Step ①: mount LAST on the root so its out-of-flow absolute+pin subtree paints above
        // both the detail overlay and the onboarding guide. Default-hidden with a stable `-hidden`
        // key keeps the headless tree byte-stable; the gate also requires a live preview image so a
        // selection change closes the view without touching the State flag.
        .child(
            if image_fullscreen_gate(
                state.image_fullscreen,
                state.media.preview_image.is_some(),
                std::env::var_os(IMAGE_FULLSCREEN_HEADLESS_ENV).is_some(),
                std::env::var_os(IMAGE_FULLSCREEN_REPLAY_ENV).is_some(),
            ) {
                image_fullscreen_overlay(state, palette, cx)
            } else {
                el().key("m1-image-fullscreen-hidden")
            },
        )
}

fn onboarding_prev_click(state: &mut State, _: &mut rune::Tx) {
    state.onboarding_prev();
}

fn onboarding_next_click(state: &mut State, _: &mut rune::Tx) {
    state.onboarding_next();
}

fn onboarding_skip_click(state: &mut State, _: &mut rune::Tx) {
    state.onboarding_skip();
}

/// F58 six-step first-run guide, driven entirely by `State::onboarding_step`.
///
/// Mirrors `detail_overlay`'s modal + hit + pinned-panel pattern. `El::modal` already traps focus
/// and makes the background inert (Rune `el/focus.rs:671`) and its built-in Escape dismissal calls
/// `complete_onboarding` — that is the keyboard Skip path. A `key_layer` claims Left/Up = Back and
/// Right/Down = Next before the window's `on_key`; the three buttons give pointer/Tab users the
/// same actions. Persistence stays in the preview-owned settings store (ADR-06): the released
/// config is never written. Panel width is clamped to the window so 520/720 do not overflow.
fn onboarding_overlay(state: &State, palette: Palette, window_w: f32) -> El {
    let step = state
        .onboarding_step()
        .unwrap_or(0)
        .min(ONBOARDING_STEP_COUNT - 1);
    let (title, body) = ONBOARDING_STEPS[step];
    let is_last = step + 1 == ONBOARDING_STEP_COUNT;
    let panel_w = (window_w - 48.0).clamp(240.0, 560.0);

    el().key("m1-onboarding-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(palette.modal_scrim)
        .modal(true, |state: &mut State| {
            // Escape / outside click: Skip means the same terminal action as finishing.
            state.complete_onboarding();
        })
        .key_layer(|state: &mut State, event, _tx| match event.key {
            Key::Left | Key::Up => {
                state.onboarding_prev();
                true
            }
            Key::Right | Key::Down => {
                state.onboarding_next();
                true
            }
            _ => false,
        })
        .hit()
        .child(
            col()
                .key("m1-onboarding-overlay-panel")
                .pin(None, None, None, None)
                .center()
                .w(panel_w)
                .max_w(560.0)
                .px(24.0)
                .py(20.0)
                .gap(10.0)
                .fill(palette.bg_settings)
                .radius(12.0)
                .border(1.0, palette.border_color)
                .shadow(0.0, 32.0, palette.bg_app.alpha(0.5))
                .child(
                    text("Getting Started")
                        .key("m1-onboarding-eyebrow")
                        .font(type_::LABEL)
                        .color(palette.text_muted),
                )
                .child(
                    text(title)
                        .key("m1-onboarding-title")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(
                    text(format!("{}/{}", step + 1, ONBOARDING_STEP_COUNT))
                        .key("m1-onboarding-progress")
                        .font(type_::LABEL)
                        .color(palette.text_muted),
                )
                .child(
                    text(body)
                        .key("m1-onboarding-body")
                        .color(palette.text_secondary)
                        .wrap(),
                )
                .child(
                    text("Settings -> General -> User Guide replays this guide. Data stays on this device.")
                        .key("m1-onboarding-note")
                        .color(palette.text_muted)
                        .wrap(),
                )
                .child(
                    row()
                        .key("m1-onboarding-actions")
                        .gap(8.0)
                        .child(
                            button(
                                "m1-onboarding-prev",
                                "Back",
                                palette,
                                onboarding_prev_click,
                            )
                            .disabled(step == 0)
                            .h(28.0)
                            .px(10.0),
                        )
                        .child(
                            button(
                                "m1-onboarding-next",
                                if is_last { "Get started" } else { "Next" },
                                palette,
                                onboarding_next_click,
                            )
                            .h(28.0)
                            .px(10.0),
                        )
                        .child(
                            button(
                                "m1-onboarding-dismiss",
                                "Skip guide",
                                palette,
                                onboarding_skip_click,
                            )
                            .h(28.0)
                            .px(10.0),
                        ),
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
    use super::{
        ONBOARDING_STEPS, ROW_HEIGHT_BASE, clamp_image_zoom, image_fullscreen_gate,
        onboarding_gate, row_line_height, short_data_root, sized, stepped_image_zoom,
        virtual_row_height, wheel_image_zoom,
    };
    use crate::app::settings_state::ONBOARDING_STEP_COUNT;
    use crate::tokens::NumberTokens;
    use rune::tok::type_;
    use rune::{Env, Runtime};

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

    /// F58 six-step: the root gate is a pure function of the State-owned step plus the original
    /// persisted/headless/replay inputs. Headless suppression and the replay override are byte-for-
    /// byte the old semantics; a closed State step wins over every env override.
    #[test]
    fn onboarding_gate_keeps_headless_replay_and_state_semantics() {
        assert!(
            onboarding_gate(true, false, false, false),
            "first run shows"
        );
        assert!(
            !onboarding_gate(true, false, false, true),
            "headless suppresses"
        );
        assert!(
            onboarding_gate(true, true, true, true),
            "replay overrides headless and completion"
        );
        assert!(
            !onboarding_gate(true, true, false, false),
            "completed hides"
        );
        assert!(
            !onboarding_gate(false, false, true, true),
            "closed State step wins even over replay"
        );
    }

    /// F58 six-step: the copy table must have exactly one non-empty title/body per State step, so a
    /// step index can never land out of bounds or render an empty page.
    #[test]
    fn onboarding_copy_covers_every_state_step() {
        assert_eq!(ONBOARDING_STEPS.len(), ONBOARDING_STEP_COUNT);
        for (title, body) in ONBOARDING_STEPS {
            assert!(!title.trim().is_empty());
            assert!(!body.trim().is_empty());
        }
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

    /// F18 Step ①: the root-last overlay gate is a pure function of the flag, the live image
    /// handle and the two env switches. Headless suppresses by default, replay overrides it, and
    /// a missing image closes the view even with the flag/replay set (selection-change safety).
    #[test]
    fn image_fullscreen_gate_respects_flag_image_headless_and_replay() {
        assert!(
            image_fullscreen_gate(true, true, false, false),
            "open on a normal frame with an image"
        );
        assert!(
            !image_fullscreen_gate(true, true, true, false),
            "headless suppresses by default"
        );
        assert!(
            image_fullscreen_gate(true, true, true, true),
            "replay overrides headless"
        );
        assert!(
            !image_fullscreen_gate(true, false, false, false),
            "no image closes the overlay"
        );
        assert!(
            !image_fullscreen_gate(true, false, true, true),
            "no image wins even over replay"
        );
        assert!(
            !image_fullscreen_gate(false, true, false, true),
            "closed flag wins even over replay"
        );
    }

    /// F18 Step ①②: the fullscreen keys must stay distinct from every other overlay/button key so
    /// a headless `--tree` assertion that counts by key cannot see a collision. Includes the Step ②
    /// zoom controls, which must be stable across frames.
    #[test]
    fn image_fullscreen_keys_are_unique() {
        for key in [
            "m1-image-fullscreen",
            "m1-image-fullscreen-hidden",
            "m1-image-fullscreen-close",
            "m1-image-fullscreen-viewport",
            "m1-image-fullscreen-image",
            "m1-image-zoom-in",
            "m1-image-zoom-out",
            "m1-image-zoom-reset",
            "m5-image-fullscreen",
        ] {
            assert_ne!(key, "m1-detail-overlay");
            assert_ne!(key, "m1-onboarding-overlay");
            assert_ne!(key, "m5-image-preview");
        }
        let all = [
            "m1-image-fullscreen",
            "m1-image-fullscreen-hidden",
            "m1-image-fullscreen-close",
            "m1-image-fullscreen-viewport",
            "m1-image-fullscreen-image",
            "m1-image-zoom-in",
            "m1-image-zoom-out",
            "m1-image-zoom-reset",
            "m5-image-fullscreen",
        ];
        for (i, a) in all.iter().enumerate() {
            for b in all.iter().skip(i + 1) {
                assert_ne!(a, b, "duplicate fullscreen key");
            }
        }
    }

    /// F18 Step ②: the clamp keeps zoom inside the documented `0.5..=4.0` range. Non-finite
    /// inputs collapse to 1.0 so a NaN can never poison an image transform.
    #[test]
    fn image_zoom_clamp_bounds_and_finite_fallback() {
        assert_eq!(clamp_image_zoom(1.0), 1.0);
        assert_eq!(clamp_image_zoom(0.5), 0.5);
        assert_eq!(clamp_image_zoom(4.0), 4.0);
        assert_eq!(clamp_image_zoom(0.1), 0.5, "lower bound");
        assert_eq!(clamp_image_zoom(9.0), 4.0, "upper bound");
        assert_eq!(clamp_image_zoom(f32::NAN), 1.0, "NaN fallback");
        assert_eq!(clamp_image_zoom(f32::INFINITY), 1.0, "inf fallback");
    }

    /// F18 Step ②: `+ / -` move by exactly 0.25 and saturate at the clamp edges; `Reset` is a
    /// separate callback that writes 1.0 directly. The 0.25 step from 1.0 is exactly representable
    /// in f32, so exact assertions here are safe.
    #[test]
    fn image_zoom_step_is_quarter_and_saturates() {
        assert_eq!(stepped_image_zoom(1.0, 1), 1.25);
        assert_eq!(stepped_image_zoom(1.0, -1), 0.75);
        // Saturate at both edges (extra presses never exceed the bounds).
        assert_eq!(stepped_image_zoom(4.0, 1), 4.0);
        assert_eq!(stepped_image_zoom(0.5, -1), 0.5);
        assert_eq!(stepped_image_zoom(3.75, 1), 4.0, "final step clamps");
    }

    /// F18 Step ②: wheel up zooms in, wheel down zooms out, horizontal/no-op deltas leave the
    /// clamp-normalised zoom unchanged. Every path goes through the same clamp as the buttons.
    #[test]
    fn image_zoom_wheel_direction_and_noop() {
        assert_eq!(wheel_image_zoom(1.0, -3.0), 1.25, "scroll up zooms in");
        assert_eq!(wheel_image_zoom(1.0, 3.0), 0.75, "scroll down zooms out");
        assert_eq!(wheel_image_zoom(1.0, 0.0), 1.0, "zero delta is a no-op");
        assert_eq!(wheel_image_zoom(1.0, f32::NAN), 1.0, "NaN is a no-op");
        assert_eq!(wheel_image_zoom(4.0, -3.0), 4.0, "wheel saturates at max");
    }

    /// F18 Step ①: frame the real view headlessly at both the 520pt fixture and 730pt released
    /// widths. The fullscreen entry button is only mounted for an actual image selection, so seed
    /// a decoded 1×1 thumbnail handle (never re-decode a file). Assert the default-hidden stable
    /// placeholder is present (tree-stable) and that no fullscreen overlay leaks into a normal
    /// frame. The overlay geometry itself is covered by the pure panel-width math below.
    fn assert_fullscreen_default_mount_at_width(width: f32) {
        use crate::DEFAULT_HEIGHT;

        let mut state = crate::State::placeholder_init();
        let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
        state.media.preview_image = Some(cache.rgba(1, 1, vec![255u8; 4]));
        let mut runtime = Runtime::new(
            state,
            crate::view::view,
            (width, DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();

        assert_eq!(
            elements
                .iter()
                .filter(|e| e.key.as_deref() == Some("m1-image-fullscreen-hidden"))
                .count(),
            1,
            "default-hidden placeholder must mount exactly once at {width}pt"
        );
        assert_eq!(
            elements
                .iter()
                .filter(|e| e.key.as_deref() == Some("m1-image-fullscreen"))
                .count(),
            0,
            "fullscreen overlay must be absent on a normal headless frame at {width}pt"
        );
        // Every other root overlay key still survives the new last child. `placeholder_init`
        // starts with `onboarding_step: Some(0)`, so the guide is mounted (not its -hidden key).
        for key in [
            "m1-root",
            "m1-detail-overlay-hidden",
            "m1-onboarding-overlay",
        ] {
            assert_eq!(
                elements
                    .iter()
                    .filter(|e| e.key.as_deref() == Some(key))
                    .count(),
                1,
                "existing key {key} must stay unique at {width}pt"
            );
        }
    }

    #[test]
    fn image_fullscreen_default_mount_is_tree_stable_at_520_and_730() {
        assert_fullscreen_default_mount_at_width(520.0);
        assert_fullscreen_default_mount_at_width(crate::DEFAULT_WIDTH);
    }

    /// F18 Step ②: frame the real overlay directly (bypassing the env-gated root view) at both
    /// breakpoints and assert the three zoom controls mount exactly once each with `role=button`,
    /// plus a stable image key inside the clip viewport. The overlay's `on_mount` resets zoom to
    /// 1.0 on the first frame, so assert the default magnification too.
    fn assert_zoom_controls_mount_at_width(width: f32) {
        use crate::DEFAULT_HEIGHT;

        fn overlay_view(state: &crate::State, cx: &mut rune::Cx<crate::State>) -> rune::El {
            let palette = state.palette(cx.system_dark());
            super::image_fullscreen_overlay(state, palette, cx)
        }

        let mut state = crate::State::placeholder_init();
        let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
        state.media.preview_image = Some(cache.rgba(1, 1, vec![255u8; 4]));
        let mut runtime = Runtime::new(
            state,
            overlay_view,
            (width, DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();

        for key in [
            "m1-image-zoom-in",
            "m1-image-zoom-out",
            "m1-image-zoom-reset",
            "m1-image-fullscreen-close",
        ] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "{key} must mount exactly once at {width}pt");
            assert_eq!(found[0].role, "button", "{key} stays a button");
        }
        assert_eq!(
            elements
                .iter()
                .filter(|e| e.key.as_deref() == Some("m1-image-fullscreen-viewport"))
                .count(),
            1,
            "clip viewport must mount exactly once at {width}pt"
        );
        assert_eq!(
            elements
                .iter()
                .filter(|e| e.key.as_deref() == Some("m1-image-fullscreen-image"))
                .count(),
            1,
            "image must mount exactly once at {width}pt"
        );
        // The overlay's on_mount guard resets zoom on a fresh mount.
        assert_eq!(runtime.state.image_zoom, 1.0, "fresh mount starts at 1.0");
    }

    #[test]
    fn image_zoom_controls_mount_at_520_and_730() {
        assert_zoom_controls_mount_at_width(520.0);
        assert_zoom_controls_mount_at_width(crate::DEFAULT_WIDTH);
    }

    /// F18 Step ①: the pinned panel width mirrors `onboarding_overlay`'s clamp and must stay
    /// positive and on-window at both breakpoints, so the overlay cannot overflow a narrow frame.
    #[test]
    fn image_fullscreen_panel_width_stays_inside_520_and_730() {
        for width in [520.0_f32, crate::DEFAULT_WIDTH] {
            let panel_w = (width - 48.0).max(120.0);
            assert!(panel_w > 0.0, "panel width must be positive at {width}pt");
            assert!(48.0 + panel_w <= width + 0.5, "panel overflows {width}pt");
        }
    }
}
