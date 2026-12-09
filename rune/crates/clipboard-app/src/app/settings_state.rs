//! Settings-window state: text drafts, load/save, theme JSON validation/export.

use clipboard_core::auto_tag::MatchKind;
use clipboard_core::geometry::WorkArea;
use clipboard_core::ignored_apps::is_ignored;
use clipboard_core::settings::SettingsStore;
use clipboard_core::settings_search::SearchIndex;
use rune::{TextEdit, Tx, WindowPlacement};

use crate::{IGNORED_APPS_KEY, SettingsState, State, ThemePack};

/// F58: preview-owned settings-store key for persisted onboarding completion. Deliberately not
/// the inventory field `general.replay-onboarding` (`control: "custom"`, read-only in the released
/// settings UI): `SettingsInventory::validate_store` keeps unknown keys, so this dedicated key
/// survives every `load()` and never collides with a generated field id. Mirrors the released
/// camelCase `general.onboardingCompleted` without ever writing the released config (ADR-06).
pub(crate) const ONBOARDING_COMPLETED_KEY: &str = "general.onboardingCompleted";

/// F58 six-step guide: number of steps in the state-driven first-run walkthrough. The view's
/// `ONBOARDING_STEPS` copy table is length-checked against this in its unit tests, so a stray
/// extra/missing step cannot desync the step index from the visible content.
pub(crate) const ONBOARDING_STEP_COUNT: usize = 6;

/// F69: the inventory field id for "Show Secondary Text" (`settings-inventory.json:232`,
/// `control: "toggle"`, declared default `true`). Unlike the preview-owned keys below, this is a
/// real editable inventory field: the settings window writes it directly under its own id through
/// `secondary::fields::commit_value`, and `SettingsInventory::validate_store` keeps it because a
/// toggle accepts booleans. Reading it straight from the settings store therefore needs no new
/// State field and no `app::setup` wiring — the store is hydrated by `SettingsState::load`.
pub(crate) const SHOW_SECONDARY_TEXT_FIELD: &str = "general.show-secondary-text";

/// F69: the inventory field id for "Card Gap" (`settings-inventory.json:550`, `control: "slider"`,
/// declared default `2`, min `0`, max `20`). Like `show-secondary-text`, this is a real editable
/// inventory field: the settings window writes it directly under its own id through
/// `secondary::fields::commit_value`, and `SettingsInventory::validate_store` keeps it because a
/// slider accepts numbers. Reading it straight from the settings store therefore needs no State
/// snapshot field, no theme-pack token, and no `app::setup` wiring.
pub(crate) const CARD_GAP_FIELD: &str = "layout.card-gap";

/// F69 (round 104): the inventory field id for "Secondary Text Lines"
/// (`settings-inventory.json:244-254`, `control: "slider"`, declared default `3`, min `1`, max
/// `12`). Like `card-gap`, this is a real editable inventory field: the settings window writes it
/// directly under its own id through `secondary::fields::commit_value`, and
/// `SettingsInventory::validate_store` keeps numeric values because a slider accepts numbers.
/// Reading it straight from the validated store needs no new State snapshot field and no
/// `app::setup` wiring. Note that `validate_store` only *drops* ill-typed values; it does not write
/// back the clamped number it computed, so [`State::max_text_lines`] enforces the 1..=12 range
/// itself (fail-closed to the inventory default). Consumed by its focused UTs this round; the
/// render-path wiring lands in the next block, so the symbol is marked dead-code for now.
#[allow(dead_code)]
pub(crate) const MAX_TEXT_LINES_FIELD: &str = "general.max-text-lines";

/// F69 (card-padding): the inventory field ids for "Card Padding Top/Bottom"
/// (`settings-inventory.json:526/538`, `control: "slider"`, declared default `3`, min `0`, max
/// `20`). Like `card-gap`, these are real editable inventory fields: the settings window writes
/// them directly under their own ids through `secondary::fields::commit_value`, and
/// `SettingsInventory::validate_store` keeps them because a slider accepts numbers. Reading them
/// straight from the settings store needs no State snapshot field, no theme-pack token, and no
/// `app::setup` wiring. The released app feeds these to `.clip-card`'s CSS padding
/// (`ClipboardCard.svelte:811` `padding: var(--cpt) 8px var(--cpb) 8px`), i.e. the card's *internal*
/// top/bottom whitespace.
pub(crate) const CARD_PADDING_TOP_FIELD: &str = "layout.card-padding-top";
pub(crate) const CARD_PADDING_BOTTOM_FIELD: &str = "layout.card-padding-bottom";

/// F79 (float-panel click actions): the three editable inventory `select` fields
/// (`rune/assets/settings-inventory.json:1663/1675/1687`). Each declares the same six options
/// (`none`/`copy`/`copyPaste`/`favorite`/`detail`/`delete`) with left defaulting to `copy` and
/// right/middle to `none`. Like `show_secondary_text`/`card_gap`, they are real editable inventory
/// fields: the settings window writes them under their own ids through
/// `secondary::fields::commit_value`, and `SettingsInventory::validate_store` keeps them because a
/// select accepts one of the declared option strings. Reading them straight from the validated
/// settings store needs no State snapshot field and no `app::setup` wiring.
pub(crate) const FLOAT_CLICK_LEFT_FIELD: &str = "keyboard.float-click-left";
pub(crate) const FLOAT_CLICK_RIGHT_FIELD: &str = "keyboard.float-click-right";
pub(crate) const FLOAT_CLICK_MIDDLE_FIELD: &str = "keyboard.float-click-middle";

/// F79: which float-panel pointer button a click-action lookup is for. A typed selector keeps a
/// caller from mistyping a field id and silently reading the wrong default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FloatClickButton {
    Left,
    Right,
    Middle,
}

impl FloatClickButton {
    /// The inventory field id this button's action is stored under.
    pub(crate) fn field(self) -> &'static str {
        match self {
            Self::Left => FLOAT_CLICK_LEFT_FIELD,
            Self::Right => FLOAT_CLICK_RIGHT_FIELD,
            Self::Middle => FLOAT_CLICK_MIDDLE_FIELD,
        }
    }

    /// The inventory-declared default option for this button, used only as a total guard when the
    /// embedded inventory cannot be read (it is a build-time artifact and should always be valid).
    fn inventory_default_guard(self) -> &'static str {
        match self {
            Self::Left => "copy",
            Self::Right | Self::Middle => "none",
        }
    }
}

/// F79: the six actions a float-row click can dispatch, mirroring the inventory option strings
/// byte-for-byte. Kept as an enum (rather than passing the raw string around) so a float-row
/// handler can never fall through to an unknown action at dispatch time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FloatClickAction {
    None,
    Copy,
    CopyPaste,
    Favorite,
    Detail,
    Delete,
}

impl FloatClickAction {
    /// Parses one inventory option string. `None` for anything unknown; the reader then falls back
    /// to the inventory-declared default, so a hand-edited store cannot select an unhandled action.
    fn from_option(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "copy" => Some(Self::Copy),
            "copyPaste" => Some(Self::CopyPaste),
            "favorite" => Some(Self::Favorite),
            "detail" => Some(Self::Detail),
            "delete" => Some(Self::Delete),
            _ => None,
        }
    }
}

/// F79 (float-panel position memory): preview-owned settings-store key holding the float window's
/// last native placement. Deliberately a dedicated key rather than the inventory field
/// `general.float-panel-position` (`control: "select"`, default `bottomRight`): that field only
/// decides where the *released* float panel first appears ("Where the float panel first appears
/// on screen"), while this feature remembers the exact dragged position. `validate_store` keeps
/// unknown keys (it only drops known fields that fail their schema), so this stable numeric
/// format survives every `load()` and never touches the released config (ADR-06). The value is
/// encoded as a JSON object `{x, y, w, h}` in physical desktop pixels — see
/// [`encode_float_placement`] / [`decode_float_placement`].
pub(crate) const FLOAT_PLACEMENT_KEY: &str = "window.floatPlacement";

/// F79: encodes a float placement into a stable, human-readable JSON object. Physical desktop
/// pixels (no scale factor) so a saved point maps straight onto Rune's `window_placement`, which
/// restores physical pixels on Windows/X11 and logical points on macOS. Kept pure for a UT.
pub(crate) fn encode_float_placement(placement: &WindowPlacement) -> serde_json::Value {
    serde_json::json!({
        "x": placement.position.0,
        "y": placement.position.1,
        "w": placement.content_size.0,
        "h": placement.content_size.1,
    })
}

/// F79: decodes one saved placement from a preview settings-store value. `None` for a missing,
/// malformed or out-of-range value, so a hand-edited store can never feed nonsense into a window
/// restore (fail-closed). Integers only; zero or oversized sizes are rejected — `w`/`h` must fit a
/// sane desktop window (1..=16384) and `x`/`y` must fit an `i32` coordinate.
pub(crate) fn decode_float_placement(value: Option<&serde_json::Value>) -> Option<WindowPlacement> {
    const MAX_DIM: i64 = 16384;
    let object = value?.as_object()?;
    let int = |key: &str| -> Option<i64> { object.get(key)?.as_i64() };
    let x = int("x")?;
    let y = int("y")?;
    let w = int("w")?;
    let h = int("h")?;
    if !((i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&x)
        && (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&y)
        && (1..=MAX_DIM).contains(&w)
        && (1..=MAX_DIM).contains(&h))
    {
        return None;
    }
    Some(WindowPlacement {
        position: (x as i32, y as i32),
        content_size: (w as u32, h as u32),
        scale: 1.0,
        ..WindowPlacement::default()
    })
}

/// F79: the float secondary window's declared minimum (`setup.rs::build_secondary_windows`
/// `min_size: Some((240.0, 120.0))`). Used by the pure clamp below because the main window's
/// `geometry::MIN_WIDTH/MIN_HEIGHT` (730x500) would badly distort a 320x180 panel.
const FLOAT_MIN_SIZE: (i64, i64) = (240, 120);

/// Percentage (0–100) of a float rect that intersects a work area. Mirrors
/// `clipboard_core::geometry::visible_fraction` but with the float's real size, so a 320x180
/// panel is not measured as a 730x500 main window.
fn float_visible_fraction(x: i32, y: i32, width: i64, height: i64, area: &WorkArea) -> i64 {
    let left = (x as i64).max(area.x as i64);
    let top = (y as i64).max(area.y as i64);
    let right = (x as i64 + width).min(area.x as i64 + area.width as i64);
    let bottom = (y as i64 + height).min(area.y as i64 + area.height as i64);
    if right <= left || bottom <= top {
        return 0;
    }
    let total = width * height;
    if total <= 0 {
        return 0;
    }
    (((right - left) * (bottom - top)) * 100) / total
}

/// F79: clamps a decoded float placement to the available work areas, applying the same pure
/// "mostly visible, otherwise closest monitor" rule as
/// `clipboard_core::geometry::WindowRect::clamped_to` (F71's pure-function paradigm). Kept here
/// rather than calling `clamped_to` directly because that helper floors size to the *main*
/// window's 730x500 minimum: a 320x180 float panel at (-100,-80) would then read as mostly
/// visible and never be clamped, while a valid (1370,820) panel would be dragged back to
/// (1190,580). Using the float's real size (floored to its own 240x120 minimum) gives the correct
/// result for both. Returns the bounds-safe `(x, y)`; the caller restores `content_size`
/// separately.
pub(crate) fn clamp_float_placement(placement: &WindowPlacement, areas: &[WorkArea]) -> (i32, i32) {
    const MIN_VISIBLE_FRACTION: i64 = 50;
    let (x, y) = placement.position;
    let width = (placement.content_size.0 as i64).max(FLOAT_MIN_SIZE.0);
    let height = (placement.content_size.1 as i64).max(FLOAT_MIN_SIZE.1);
    // First pass: if the panel is mostly visible on ANY monitor, leave it where the user put it.
    // Checking area-by-area and clamping on the first miss would drag a second-monitor panel back
    // to the primary — the multi-monitor restore bug the main window already avoids.
    if areas.iter().any(|area| {
        area.width > 0
            && area.height > 0
            && float_visible_fraction(x, y, width, height, area) >= MIN_VISIBLE_FRACTION
    }) {
        return (x, y);
    }
    // Second pass: no usable monitor, so clamp into the one with the greatest overlap rather
    // than blindly the first in the OS list. i64 intermediates avoid overflow on extreme coords.
    let best = areas
        .iter()
        .filter(|area| area.width > 0 && area.height > 0)
        .max_by_key(|area| float_visible_fraction(x, y, width, height, area));
    if let Some(area) = best {
        let max_x = area.x as i64 + (area.width as i64 - width).max(0);
        let max_y = area.y as i64 + (area.height as i64 - height).max(0);
        (
            (x as i64).clamp(area.x as i64, max_x) as i32,
            (y as i64).clamp(area.y as i64, max_y) as i32,
        )
    } else {
        (x, y)
    }
}

/// F69 (round 104): cheap deterministic upper bound on how many preview lines a text of
/// `text_len` characters can occupy. No allocation, no text shaping — one integer division by a
/// fixed average-chars-per-line constant, rounded up. Kept pure so the line-count mapping is
/// unit-testable without a renderer. The cap at 12 mirrors the inventory range and prevents an
/// absurd `text_len` from overflowing the count. Used only by [`preview_line_count`] this round.
#[allow(dead_code)]
const PREVIEW_CHARS_PER_LINE: usize = 40;

/// F69 (round 104): number of preview lines to reserve for a history row, computed as a pure,
/// deterministic function of the validated max-lines setting, the secondary-text visibility and
/// the text length.
///
/// - `secondary_visible == false` always yields exactly `1` (the title line), matching the
///   released `showSecondaryText` gate that hides the preview entirely.
/// - otherwise `max_lines` is clamped to the inventory range `1..=12`, then capped by the cheap
///   `text_len` estimate, so a short preview never reserves more lines than it can fill.
///
/// No allocation, no I/O and no font metrics: the caller may invoke this once per row in a hot
/// path and trust that identical inputs always produce identical outputs. Consumed by its focused
/// UTs this round; render wiring lands in the next block.
#[allow(dead_code)]
pub(crate) fn preview_line_count(
    max_lines: usize,
    secondary_visible: bool,
    text_len: usize,
) -> usize {
    if !secondary_visible {
        return 1;
    }
    let capped = max_lines.clamp(1, 12);
    let estimate = text_len.div_ceil(PREVIEW_CHARS_PER_LINE).clamp(1, 12);
    capped.min(estimate)
}

/// F69 (round 104): height of a history row for a given number of preview lines. A pure arithmetic
/// helper: `base_height + (lines - 1) * line_height`, with no RNG, clock, font shaping or shared
/// state, so repeated calls with the same inputs are bit-for-bit identical (`to_bits`). This is the
/// stability property Rune's `virtual_row_heights` needs: any drift would invalidate the measured
/// height and trigger a full rekey every commit.
///
/// Invalid inputs fall back to `base_height`: `lines == 0`, `lines > 12` (outside the inventory
/// range), a negative or non-finite `line_height`, or a non-finite `base_height`. A non-finite
/// `base_height` is returned as-is — it *is* the fallback value, and the caller's estimate path
/// handles that case. Consumed by its focused UTs this round; render wiring lands in the next block.
#[allow(dead_code)]
pub(crate) fn row_height_for_lines(lines: usize, base_height: f32, line_height: f32) -> f32 {
    if lines == 0
        || lines > 12
        || !line_height.is_finite()
        || line_height < 0.0
        || !base_height.is_finite()
    {
        return base_height;
    }
    base_height + (lines - 1) as f32 * line_height
}

/// F79: parses a float placement persisted under [`FLOAT_PLACEMENT_KEY`], falling back to `None`
/// (default placement) on a missing or malformed value. Kept pure so the persistence format is
/// tested independently of any `State` or window. `State::float_placement` is the runtime reader;
/// `build_secondary_windows` uses the disk-only [`remembered_float_placement`] before `State`
/// exists, so only tests call this free function directly.
#[allow(dead_code)]
pub(crate) fn float_placement_from_store(store: &SettingsStore) -> Option<WindowPlacement> {
    decode_float_placement(store.values.get(FLOAT_PLACEMENT_KEY))
}

/// F79: startup float placement, honouring the "Remember Window Position" toggle. `app::setup`
/// builds the window specs before `State` exists, so this reads both keys straight from the
/// preview settings file (the same file `SettingsState::load` validates later). Returns `None`
/// when remembering is off (the shipped default `false`), no placement was saved, or the value is
/// malformed — the float spec then falls back to its configured corner/default placement. A
/// collapsed ADR-06 root (path under the released dir) is treated as no placement.
pub(crate) fn remembered_float_placement(path: &std::path::Path) -> Option<WindowPlacement> {
    const REMEMBER_KEY: &str = "general.remember-window-position";
    let bytes = std::fs::read(path).ok()?;
    let store = serde_json::from_slice::<SettingsStore>(&bytes).ok()?;
    if !store
        .values
        .get(REMEMBER_KEY)
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    decode_float_placement(store.values.get(FLOAT_PLACEMENT_KEY))
}

/// F16: preview-owned settings-store key for the detail display mode. Deliberately the camelCase
/// Tauri config name rather than the inventory field `general.detail-display-mode`
/// (`control: "select"`, read-only in the released settings UI): a separate key survives
/// `SettingsInventory::validate_store`, holds the persisted value across launches, and never
/// touches the released config (ADR-06).
pub(crate) const DETAIL_DISPLAY_MODE_KEY: &str = "general.detailDisplayMode";
/// F16: Tauri default for `general.detailDisplayMode` (`settings-inventory.json:519`) — overlay.
pub(crate) const DEFAULT_DETAIL_DISPLAY_MODE: &str = "overlay";
/// F16: the split option of `general.detailDisplayMode` (`settings-inventory.json:518`).
pub(crate) const SPLIT_DETAIL_DISPLAY_MODE: &str = "split";

/// F67: preview-owned settings-store keys for the named theme-preset library. `theme.presetNames`
/// is the ordered index; each pack is stored as a JSON value under `theme.presets.<name>`. Both are
/// unknown to the 163-field inventory, which keeps unknown keys on `load()`
/// (`settings_inventory.rs:127-146`), so they survive a restart without touching the released
/// config (ADR-06).
pub(crate) const THEME_PRESET_NAMES_KEY: &str = "theme.presetNames";
pub(crate) const THEME_PRESET_PREFIX: &str = "theme.presets.";
/// F67: `SettingsState` has no free-text name draft field (`main.rs:185-202`), so presets use
/// three fixed slots. Each pair is (store name, button label).
pub(crate) static THEME_PRESET_SLOTS: [(&str, &str); 3] = [
    ("Preset 1", "Save → Preset 1"),
    ("Preset 2", "Save → Preset 2"),
    ("Preset 3", "Save → Preset 3"),
];

/// F64 UI: preview-owned settings-store keys for the loopback API's bearer token and fixed port.
/// These mirror `api.rs::TOKEN_KEY` / `api.rs::PORT_KEY` byte-for-byte (`api.rs:64-65`); that module
/// is owned by a different worker, so the literals are repeated here rather than widening its
/// private constants. Both are unknown to the 163-field inventory, which keeps unknown keys on
/// `load()` (`settings_inventory.rs:127-146`), so saving from the settings window round-trips into
/// `api::read_api_config` on the next launch. ADR-06: only this preview store is ever written.
pub(crate) const API_TOKEN_KEY: &str = "api.token";
pub(crate) const API_PORT_KEY: &str = "api.port";

/// Draft ids for the API card's single shared `SettingsState::text_draft`. Two ids let one editor
/// serve both the secret and the port without ever sharing typed text (the same per-field lesson
/// as `detail_draft` / `title_draft`).
pub(crate) const API_TOKEN_DRAFT_ID: &str = "api-settings.token";
pub(crate) const API_PORT_DRAFT_ID: &str = "api-settings.port";

/// Parse the API port draft. `0`, an empty string and `dynamic` all mean the OS-assigned
/// ephemeral bind (the historical behaviour); `1..=65535` is a fixed loopback port. Anything else
/// — negative, oversized, fractional or junk — is rejected so the raw draft can never reach the
/// settings store. Kept pure for a focused UT.
pub(crate) fn parse_api_port(raw: &str) -> Result<u16, ()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("dynamic") || trimmed == "0" {
        return Ok(0);
    }
    let value = trimmed.parse::<u32>().map_err(|_| ())?;
    if (1..=u16::MAX as u32).contains(&value) {
        Ok(value as u16)
    } else {
        Err(())
    }
}

/// Display form of a persisted port, and the inverse of [`parse_api_port`]: `0` is shown as
/// `dynamic`, every other value as its decimal number.
pub(crate) fn api_port_display(port: u16) -> String {
    if port == 0 {
        "dynamic".to_owned()
    } else {
        port.to_string()
    }
}

/// Report string for an invalid port draft. Kept pure (no `State`) so the exact user-facing
/// feedback is covered by a UT; the raw draft is quoted verbatim so the user sees what failed.
pub(crate) fn api_port_invalid_message(raw: &str) -> String {
    format!("API port invalid ({raw:?}); use 1..=65535, 0 or dynamic")
}

/// Honest rendered status line for the API card. The token value is never included — only
/// whether the preview store carries one — because `CLIPBOARD_RUNE_API_TOKEN` may still override
/// it at serve time and the card must not imply it knows the effective secret. Kept pure for a
/// focused UT.
pub(crate) fn api_settings_status_line(token_configured: bool, port: u16) -> String {
    let token = if token_configured {
        "configured (value hidden)"
    } else {
        "not set in store"
    };
    let port = if port == 0 {
        "dynamic (OS-assigned)".to_owned()
    } else {
        port.to_string()
    };
    format!("token: {token}, port: {port}")
}

fn theme_preset_key(name: &str) -> String {
    format!("{THEME_PRESET_PREFIX}{name}")
}

impl State {
    /// F58: marks the first-run welcome as seen and persists it under the preview data root.
    /// Both the in-memory `PreviewConfig.general.onboarding_completed` field (read by the root
    /// view gate) and the dedicated settings-store key are updated, so a restart that reloads
    /// either source keeps the overlay hidden. ADR-06: only the preview-owned settings store is
    /// written (via `SettingsState::save`'s atomic temp-file rename); the released
    /// `conf/conf.json` is never touched. The in-memory flag flips even if the save fails,
    /// matching the optimistic behaviour of the other settings controls; the outcome is reported
    /// through `last_action`.
    pub(crate) fn complete_onboarding(&mut self) {
        // F58 six-step: Skip / last-step Next / scrim / Escape all close the State-owned step, so
        // the root view gate hides the overlay on the next frame without a view-local thread_local
        // and without needing a window restart.
        self.onboarding_step = None;
        self.config.general.onboarding_completed = true;
        self.settings
            .values
            .set(ONBOARDING_COMPLETED_KEY, serde_json::Value::Bool(true));
        match self.settings.save() {
            Ok(()) => {
                self.last_action = Some("onboarding completed".to_owned());
            }
            Err(error) => {
                self.last_action = Some(format!("onboarding save failed: {error}"));
            }
        }
    }

    /// F58: authoritative gate for the first-run overlay. The released config is read-only and
    /// may already carry `onboardingCompleted: true`; the preview store carries the value this
    /// build wrote via `complete_onboarding`. Either source being true keeps the overlay hidden,
    /// and `SettingsState::load` restores the preview-store key on every startup, so a restart
    /// after dismissal never shows the welcome again — without writing the released config.
    pub(crate) fn onboarding_completed(&self) -> bool {
        self.config.general.onboarding_completed
            || self
                .settings
                .values
                .get(ONBOARDING_COMPLETED_KEY, &serde_json::Value::Bool(false))
                .as_bool()
                .unwrap_or(false)
    }

    /// F58 six-step: the State-owned current step (`None` = overlay closed, `Some(0..6)` = the
    /// visible guide step). The root view gate reads this instead of the old view-local
    /// `ONBOARDING_DISMISSED` thread_local, so a settings-window replay reopens the guide in the
    /// live session and Skip/finish closes it on the following frame.
    pub(crate) fn onboarding_step(&self) -> Option<usize> {
        self.onboarding_step
    }

    /// Advances one step. On the last step (`ONBOARDING_STEP_COUNT - 1`) Next finishes onboarding:
    /// persisted gate flips, the State step clears, and the overlay disappears. A closed guide is
    /// a no-op (the key layer/buttons are gone with the overlay, but defensive anyway).
    pub(crate) fn onboarding_next(&mut self) {
        match self.onboarding_step {
            Some(step) if step + 1 < ONBOARDING_STEP_COUNT => {
                self.onboarding_step = Some(step + 1);
            }
            Some(_) => self.complete_onboarding(),
            None => {}
        }
    }

    /// Steps back, clamped at the first step (mirrors the released guide's disabled Back button).
    pub(crate) fn onboarding_prev(&mut self) {
        if let Some(step) = self.onboarding_step {
            self.onboarding_step = Some(step.min(ONBOARDING_STEP_COUNT - 1).saturating_sub(1));
        }
    }

    /// Skip guide: the same terminal action as finishing — persist completion and close the step.
    pub(crate) fn onboarding_skip(&mut self) {
        self.complete_onboarding();
    }

    /// F58 follow-up: re-arm the first-run welcome from the settings window (inventory
    /// `general.replay-onboarding`, label "User Guide"). Writes the dedicated preview key back to
    /// `false` — rather than deleting it — so `validate_store` keeps it and `onboarding_completed`
    /// reads false after a reload; flips the in-memory field too; persists through the same atomic
    /// temp-file rename; and reports the outcome via `last_action`. ADR-06: the released config is
    /// never written.
    ///
    /// Re-arming also resets the State-owned `onboarding_step` to `Some(0)`: the settings window
    /// and main window share one `State`, so the guide reopens live on the next frame instead of
    /// waiting for a window restart (the old `view.rs` thread_local could not be reached here).
    pub(crate) fn replay_onboarding(&mut self) {
        self.onboarding_step = Some(0);
        self.config.general.onboarding_completed = false;
        self.settings
            .values
            .set(ONBOARDING_COMPLETED_KEY, serde_json::Value::Bool(false));
        match self.settings.save() {
            Ok(()) => {
                self.last_action = Some("onboarding replay armed".to_owned());
            }
            Err(error) => {
                self.last_action = Some(format!("onboarding replay save failed: {error}"));
            }
        }
    }

    /// F69: whether list cards show their secondary (preview) text line. Reads the editable
    /// inventory field straight from the validated settings store, falling back to the value the
    /// inventory declares when the key was never written — so a fresh install honours the shipped
    /// default (`true`) with zero hardcoded fallback of our own, and a hand-edited non-boolean value
    /// was already dropped by `validate_store` on load. Called on the render path by
    /// `view::list::history_row`; no State snapshot field is needed because the store is already
    /// the single source of truth hydrated by `SettingsState::load`.
    pub(crate) fn show_secondary_text(&self) -> bool {
        let default = self
            .settings
            .inventory
            .field(SHOW_SECONDARY_TEXT_FIELD)
            .and_then(|field| field.default.clone())
            .unwrap_or(serde_json::Value::Bool(true));
        self.settings
            .values
            .get(SHOW_SECONDARY_TEXT_FIELD, &default)
            .as_bool()
            .unwrap_or(true)
    }

    /// F69: the vertical gap in points between adjacent history cards. Reads the editable
    /// inventory field straight from the validated settings store, falling back to the value the
    /// inventory declares (2pt) when the key was never written — so a fresh install honours the
    /// shipped default (the released `general.cardGap: 2`) with zero hardcoded fallback of our own.
    /// A hand-edited non-numeric value was already dropped by `validate_store` on load, and a
    /// persisted number is already clamped to the inventory 0..=20 range there; `as_f64` is only a
    /// total guard. Called on the render path by `view::list::history_list`/`history_row`.
    pub(crate) fn card_gap(&self) -> f32 {
        const INVENTORY_DEFAULT: f64 = 2.0;
        let default = self
            .settings
            .inventory
            .field(CARD_GAP_FIELD)
            .and_then(|field| field.default.clone())
            .and_then(|value| value.as_f64())
            .unwrap_or(INVENTORY_DEFAULT);
        let gap = self
            .settings
            .values
            .get(CARD_GAP_FIELD, &serde_json::json!(default))
            .as_f64()
            .unwrap_or(default);
        gap as f32
    }

    /// F69 (round 104): maximum number of secondary-text preview lines, read straight from the
    /// validated settings store (inventory `general.max-text-lines`, declared default `3`,
    /// range `1..=12`). Mirrors [`Self::card_gap`]: no new State snapshot field and no
    /// `app::setup` wiring — `SettingsState::load` already hydrates the store.
    ///
    /// `validate_store` drops ill-typed values but *does not write back* the number it clamped, so
    /// this reader enforces the range itself: an integer (`as_i64`) or a float (`as_f64`) is
    /// accepted, a non-finite / out-of-range / non-numeric value fails closed to the inventory
    /// default (3). The result is always a `usize` in `1..=12`. Consumed by its focused UTs this
    /// round; render wiring lands in the next block.
    #[allow(dead_code)]
    pub(crate) fn max_text_lines(&self) -> usize {
        const INVENTORY_DEFAULT: usize = 3;
        let default = self
            .settings
            .inventory
            .field(MAX_TEXT_LINES_FIELD)
            .and_then(|field| field.default.clone())
            .and_then(|value| value.as_f64())
            .filter(|value| value.is_finite())
            .map(|value| value as usize)
            .unwrap_or(INVENTORY_DEFAULT)
            .clamp(1, 12);
        let stored = self
            .settings
            .values
            .get(MAX_TEXT_LINES_FIELD, &serde_json::json!(default));
        let number = stored
            .as_i64()
            .map(|value| value as f64)
            .or_else(|| stored.as_f64())
            .filter(|value| value.is_finite());
        match number {
            Some(value) if (1.0..=12.0).contains(&value) => (value as usize).clamp(1, 12),
            _ => default,
        }
    }

    /// F69 (card-padding): the card's internal top padding in points. Reads the editable inventory
    /// field straight from the validated settings store, falling back to the value the inventory
    /// declares (3pt, the released `general.cardPaddingTop`) when the key was never written — zero
    /// hardcoded fallback of our own. A hand-edited non-numeric value was already dropped by
    /// `validate_store` on load, and a persisted number is already clamped to the inventory 0..=20
    /// range there; `as_f64` is only a total guard.
    pub(crate) fn card_padding_top(&self) -> f32 {
        self.card_padding(CARD_PADDING_TOP_FIELD)
    }

    /// F69 (card-padding): the card's internal bottom padding in points. Mirrors
    /// [`Self::card_padding_top`] for `layout.card-padding-bottom`.
    pub(crate) fn card_padding_bottom(&self) -> f32 {
        self.card_padding(CARD_PADDING_BOTTOM_FIELD)
    }

    /// Shared reader for the two card-padding fields. Both share the same declared default (3pt),
    /// range (0..=20) and store semantics, so one reader keeps them from drifting. The inventory
    /// declaration is the authoritative fallback; the constant is only a total guard if the
    /// embedded inventory were ever malformed (it is a build-time artifact).
    fn card_padding(&self, field: &str) -> f32 {
        const INVENTORY_DEFAULT: f64 = 3.0;
        let default = self
            .settings
            .inventory
            .field(field)
            .and_then(|f| f.default.clone())
            .and_then(|value| value.as_f64())
            .unwrap_or(INVENTORY_DEFAULT);
        let padding = self
            .settings
            .values
            .get(field, &serde_json::json!(default))
            .as_f64()
            .unwrap_or(default);
        padding as f32
    }

    /// F79: the action configured for one float-panel pointer button. Reads the editable inventory
    /// select straight from the validated settings store, falling back to the option the inventory
    /// declares when the key was never written — so a fresh install honours the shipped default
    /// (left `copy`, right/middle `none`) with zero hardcoded fallback of our own. A hand-edited
    /// non-string or out-of-option value was already dropped by `validate_store` on load; the
    /// `from_option` check is a total guard for the in-memory store and the embedded inventory.
    pub(crate) fn float_click_action(&self, button: FloatClickButton) -> FloatClickAction {
        let field_id = button.field();
        let default_text = self
            .settings
            .inventory
            .field(field_id)
            .and_then(|field| field.default.clone())
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| button.inventory_default_guard().to_owned());
        let stored = self
            .settings
            .values
            .get(field_id, &serde_json::Value::String(default_text.clone()))
            .as_str()
            .unwrap_or(&default_text)
            .to_owned();
        FloatClickAction::from_option(&stored)
            .or_else(|| FloatClickAction::from_option(&default_text))
            .unwrap_or(FloatClickAction::None)
    }

    /// F79: the float window's last native placement, read from the validated settings store.
    /// `None` means no valid persisted position — the float spec then uses its default placement,
    /// matching the released first-run behaviour. A malformed or out-of-range value was rejected
    /// by [`decode_float_placement`] (fail-closed), so a hand-edited store cannot move the window
    /// off-screen. The runtime restore path uses [`remembered_float_placement`] before `State`
    /// exists; this method is the post-load reader used by focused UTs.
    #[allow(dead_code)]
    pub(crate) fn float_placement(&self) -> Option<WindowPlacement> {
        float_placement_from_store(&self.settings.values)
    }

    /// F79: writes a float window placement into the validated preview settings store and saves
    /// it through the ADR-06-guarded atomic rename. `false` (an invalid/malformed value) is a
    /// no-op so a bad `on_placement` sample never corrupts a prior good position or writes
    /// nonsense. A save failure is reported via `last_action` without fabricating success.
    ///
    /// This is the same write path `on_placement` uses; keeping it a method (rather than a closure
    /// body) lets a focused UT prove the persist round-trip without a native window event.
    pub(crate) fn save_float_placement(&mut self, placement: &WindowPlacement) -> bool {
        if decode_float_placement(Some(&encode_float_placement(placement))).is_none() {
            return false;
        }
        self.settings
            .values
            .set(FLOAT_PLACEMENT_KEY, encode_float_placement(placement));
        match self.settings.save() {
            Ok(()) => true,
            Err(error) => {
                self.last_action = Some(format!("float position save failed: {error}"));
                false
            }
        }
    }

    /// F79: `on_placement` callback for the float secondary window. The `Tx::window_key()` guard
    /// keeps a placement sampled for the main or settings window from overwriting the float's
    /// saved position (all three windows share one `State`, so the hook sees every window's
    /// placement). Writes only when the "Remember Window Position" toggle is on, so the setting
    /// actually governs the feature. Returns `false` so a drag never forces a redraw (Rune's
    /// documented save-placement pattern); a no-op also returns `false`.
    pub(crate) fn on_float_placement(&mut self, placement: WindowPlacement, tx: &mut Tx) -> bool {
        if tx.window_key() == Some(crate::FLOAT_WINDOW_KEY) && self.remember_window_position() {
            self.save_float_placement(&placement);
        }
        false
    }

    /// F79: whether the "Remember Window Position" inventory toggle is on. It is a real editable
    /// inventory field (`general.remember-window-position`, `control: "toggle"`, declared default
    /// `false`); reading it from the validated store means the settings window's toggle decides
    /// whether a float drag is persisted at all. A hand-edited non-boolean was already dropped by
    /// `validate_store`; `as_bool` is only a total guard.
    pub(crate) fn remember_window_position(&self) -> bool {
        const FIELD: &str = "general.remember-window-position";
        let default = self
            .settings
            .inventory
            .field(FIELD)
            .and_then(|field| field.default.clone())
            .unwrap_or(serde_json::Value::Bool(false));
        self.settings
            .values
            .get(FIELD, &default)
            .as_bool()
            .unwrap_or(false)
    }

    /// F16: hydrate `detail_display_mode` from the validated preview settings store. A missing,
    /// non-string or unknown value normalizes to the overlay default, so a hand-edited store can
    /// never put the layout into split mode by accident. Call after `SettingsState::load`.
    pub(crate) fn load_detail_display_mode(&mut self) {
        let stored = self
            .settings
            .values
            .get(
                DETAIL_DISPLAY_MODE_KEY,
                &serde_json::json!(DEFAULT_DETAIL_DISPLAY_MODE),
            )
            .as_str()
            .unwrap_or(DEFAULT_DETAIL_DISPLAY_MODE)
            .to_owned();
        self.detail_display_mode = if stored == SPLIT_DETAIL_DISPLAY_MODE {
            SPLIT_DETAIL_DISPLAY_MODE.to_owned()
        } else {
            DEFAULT_DETAIL_DISPLAY_MODE.to_owned()
        };
    }

    /// F16: set and persist the detail display mode. Writes the dedicated camelCase key and saves
    /// through `SettingsState::save`'s atomic temp-file rename (ADR-06: preview root only, never
    /// the released config). The in-memory field updates optimistically; a save failure is
    /// reported through `last_action` without reverting it, matching the other settings controls.
    ///
    /// Called by the settings-window `general.detail-display-mode` select (see
    /// `secondary/fields.rs::advance_select`) and by tests.
    pub(crate) fn set_detail_display_mode(&mut self, mode: &str) {
        let normalized = if mode == SPLIT_DETAIL_DISPLAY_MODE {
            SPLIT_DETAIL_DISPLAY_MODE
        } else {
            DEFAULT_DETAIL_DISPLAY_MODE
        };
        self.detail_display_mode = normalized.to_owned();
        self.settings.values.set(
            DETAIL_DISPLAY_MODE_KEY,
            serde_json::Value::String(normalized.to_owned()),
        );
        if let Err(error) = self.settings.save() {
            self.last_action = Some(format!("detail display mode save failed: {error}"));
        }
    }

    // ---- F44: user-editable ignored-application patterns -------------------------------------
    //
    // The capture gate reads `self.ignored_apps` directly (`write.rs:725`), so every mutation here
    // takes effect on the very next capture without a refresh. The same list is encoded to
    // `IGNORED_APPS_KEY` in the preview settings store and rehydrated at startup (see
    // `load_ignored_apps`). The key is unknown to the 163-field inventory, so
    // `validate_store` keeps it and it survives `SettingsState::load`.

    /// Decodes an ignored-apps value from the preview settings store. `None` means the key is
    /// missing or malformed (keep the seeded defaults); `Some(list)` is the author's list, and an
    /// empty array is a deliberate "ignore nothing" choice that stays empty.
    fn decode_ignored_apps(value: Option<&serde_json::Value>) -> Option<Vec<String>> {
        let entries = value?.as_array()?;
        Some(
            entries
                .iter()
                .filter_map(|entry| entry.as_str())
                .filter(|name| !name.trim().is_empty())
                .map(str::to_owned)
                .collect(),
        )
    }

    /// Rebuilds `ignored_apps` from the in-memory settings store. Call after `SettingsState::load`.
    /// A missing or non-array value keeps the seeded password-manager defaults.
    ///
    /// Reserved for the startup wiring in `app::setup` (owned by the main thread) and for tests;
    /// `State::new` uses the disk-only [`Self::hydrate_ignored_apps_from_disk`] instead so the list
    /// is active before the full settings load without touching that file.
    #[allow(dead_code)]
    pub(crate) fn load_ignored_apps(&mut self) {
        if let Some(decoded) =
            Self::decode_ignored_apps(self.settings.values.values.get(IGNORED_APPS_KEY))
        {
            self.ignored_apps = decoded;
        }
    }

    /// Startup hydration from the settings file on disk, independent of `SettingsState::load`.
    /// Called from `State::new` so a persisted ignore list is active from the first capture even
    /// though the full settings load happens later in `app::setup`. A missing/malformed file leaves
    /// the seeded defaults in place; a non-array value is ignored rather than wiping the list.
    pub(crate) fn hydrate_ignored_apps_from_disk(&mut self) {
        let Ok(bytes) = std::fs::read(&self.settings.path) else {
            return;
        };
        let Ok(store) = serde_json::from_slice::<SettingsStore>(&bytes) else {
            return;
        };
        if let Some(decoded) = Self::decode_ignored_apps(store.values.get(IGNORED_APPS_KEY)) {
            self.ignored_apps = decoded;
        }
    }

    /// Replaces the whole ignored-app list, persists it and saves. The value is written to
    /// `self.ignored_apps` directly — the field the capture gate reads — so the new patterns are
    /// active immediately. A save failure is surfaced through `last_action` without reverting the
    /// in-memory list, matching the other settings controls' optimistic behaviour.
    #[allow(dead_code)]
    pub(crate) fn set_ignored_apps(&mut self, apps: Vec<String>) {
        self.ignored_apps = apps;
        let result = self.persist_ignored_apps();
        self.report(result);
    }

    /// Appends one app name after trimming. Rejects blank names and exact duplicates (the list is
    /// compared case-insensitively after normalization, the same key `is_ignored` uses). Returns
    /// whether a pattern was actually added; persistence errors are reported via `last_action`.
    pub(crate) fn add_ignored_app(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        // `is_ignored` applies the capture gate's exact normalization (case-folded, extension and
        // directory stripped), so a re-add that differs only in case/path is rejected as a dup.
        if trimmed.is_empty() || is_ignored(trimmed, &self.ignored_apps) {
            return false;
        }
        self.ignored_apps.push(trimmed.to_owned());
        let result = self.persist_ignored_apps();
        self.report(result);
        true
    }

    /// Removes the app at `index`. Returns `false` (no mutation) when the index is out of range.
    /// Persistence errors are reported via `last_action`.
    pub(crate) fn remove_ignored_app(&mut self, index: usize) -> bool {
        if index >= self.ignored_apps.len() {
            return false;
        }
        self.ignored_apps.remove(index);
        let result = self.persist_ignored_apps();
        self.report(result);
        true
    }

    /// Removes the first entry matching `name` under the capture gate's exact normalization
    /// (case-folded, extension and directory stripped). Returns whether an entry was removed.
    pub(crate) fn remove_ignored_app_by_name(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(index) = self
            .ignored_apps
            .iter()
            .position(|entry| is_ignored(trimmed, std::slice::from_ref(entry)))
        else {
            return false;
        };
        self.remove_ignored_app(index)
    }

    /// Serializes the current list into the preview settings store under `IGNORED_APPS_KEY` and
    /// writes through the atomic temp-file rename in `SettingsState::save`.
    pub(crate) fn persist_ignored_apps(&mut self) -> Result<(), String> {
        let entries = self
            .ignored_apps
            .iter()
            .map(|name| serde_json::Value::String(name.clone()))
            .collect::<Vec<_>>();
        self.settings
            .values
            .set(IGNORED_APPS_KEY, serde_json::Value::Array(entries));
        self.settings.save()
    }

    /// Whether the given app is ignored by the current list. Delegates to core's `is_ignored`, the
    /// exact predicate the capture gate uses, so the settings card and the gate can never disagree.
    #[allow(dead_code)]
    pub(crate) fn is_app_ignored(&self, app: &str) -> bool {
        is_ignored(app, &self.ignored_apps)
    }

    /// F64 UI: persist the loopback API bearer token into the preview-owned settings store under
    /// `api.rs::TOKEN_KEY` (ADR-06: never the released `conf/api.token`). A blank token removes the
    /// key entirely, which `api.rs::api_token_from_value` reads as no token (only `/health` is
    /// exposed). A non-blank token is stored byte-for-byte — deliberately **not** trimmed — so a
    /// spaced secret still matches what `bearer_token` extracts from the header, exactly as
    /// `api.rs::api_token_from_value` decodes it. The outcome is reported through `last_action`;
    /// an in-memory save failure does not fabricate success.
    ///
    /// The API server starts before the GUI (`app/setup.rs::run_pre_gui_exits`), so a change here
    /// takes effect only after a restart — the status string says so honestly.
    pub(crate) fn set_api_token(&mut self, token: &str) {
        if token.trim().is_empty() {
            self.settings.values.values.remove(API_TOKEN_KEY);
        } else {
            self.settings
                .values
                .set(API_TOKEN_KEY, serde_json::Value::String(token.to_owned()));
        }
        match self.settings.save() {
            Ok(()) => {
                self.last_action = Some("API token saved; restart required".to_owned());
            }
            Err(error) => {
                self.last_action = Some(format!("API token save failed: {error}"));
            }
        }
    }

    /// F64 UI: persist the loopback API fixed port under `api.rs::PORT_KEY` (ADR-06: never the
    /// released `conf/api.port`). `port == 0` removes the key, which `api.rs::api_port_from_value`
    /// reads as the OS-assigned ephemeral bind; any `1..=65535` value is stored as a JSON number.
    /// Validation from the raw draft happens in [`parse_api_port`] before this method is called;
    /// `u16` already bounds the accepted range here. The outcome is reported through
    /// `last_action`, and the status string states that a restart is required.
    pub(crate) fn set_api_port(&mut self, port: u16) {
        if port == 0 {
            self.settings.values.values.remove(API_PORT_KEY);
        } else {
            self.settings
                .values
                .set(API_PORT_KEY, serde_json::json!(port));
        }
        match self.settings.save() {
            Ok(()) => {
                self.last_action = Some("API port saved; restart required".to_owned());
            }
            Err(error) => {
                self.last_action = Some(format!("API port save failed: {error}"));
            }
        }
    }

    /// F64 UI: whether the preview store currently carries a non-blank API token. Uses the same
    /// blank rule as `api.rs::api_token_from_value`, so the card never claims a token is effective
    /// when only whitespace is stored. This is a *store* view only: `CLIPBOARD_RUNE_API_TOKEN` may
    /// still override it at serve time, which the card's description states explicitly.
    pub(crate) fn api_token_configured(&self) -> bool {
        self.settings
            .values
            .get(API_TOKEN_KEY, &serde_json::Value::Null)
            .as_str()
            .is_some_and(|token| !token.trim().is_empty())
    }

    /// F64 UI: the currently persisted fixed port, normalized through the same `0 = dynamic` rule
    /// as `api.rs::api_port_from_value`, so a hand-edited store cannot show a bogus value.
    pub(crate) fn api_port(&self) -> u16 {
        crate::api::api_port_from_value(self.settings.values.values.get(API_PORT_KEY))
    }

    /// F64 UI: start (or re-enter) a draft for the token field, seeded from the store. The editor
    /// is marked secure on every call so Rune renders bullets (no undo/copy/IME/A11Y leak) and
    /// pushes the secure flag into the state-owned `TextEdit`; re-entering the same id preserves
    /// in-progress typing, exactly like the other settings text fields.
    pub(crate) fn begin_api_token_edit(&mut self, current: &str) {
        self.settings
            .text_draft
            .begin(API_TOKEN_DRAFT_ID, current, true);
        self.settings.text_draft.editor_mut().set_secure(true);
    }

    /// F64 UI: start (or re-enter) a draft for the port field. Explicitly clears the secure flag
    /// so the port is never rendered as bullets after switching away from the token draft (the
    /// card shares one `text_draft` across both fields, keyed by draft id).
    pub(crate) fn begin_api_port_edit(&mut self, current: &str) {
        self.settings
            .text_draft
            .begin(API_PORT_DRAFT_ID, current, true);
        self.settings.text_draft.editor_mut().set_secure(false);
    }

    /// F64 UI: whether the shared draft editor is currently bound to the token field. The card
    /// uses this to render the reveal toggle only for the secret, never for the port draft.
    pub(crate) fn api_token_draft_active(&self) -> bool {
        self.settings.text_draft.active_id() == Some(API_TOKEN_DRAFT_ID)
    }

    /// F64 UI: whether the shared draft editor is currently bound to the port field.
    pub(crate) fn api_port_draft_active(&self) -> bool {
        self.settings.text_draft.active_id() == Some(API_PORT_DRAFT_ID)
    }

    /// F64 UI: abandon the active API draft. Used by the card's Cancel buttons so a typed-but-not-
    /// saved secret never lingers in the shared editor.
    pub(crate) fn cancel_api_draft(&mut self) {
        self.settings.cancel_text_edit();
    }

    /// F64 UI: whether the token draft is showing plaintext. Rune's `text_input` reads this from
    /// the bound `TextEdit` on the next render, so flipping it here changes the mask without any
    /// element-level override state.
    pub(crate) fn api_token_revealed(&self) -> bool {
        self.settings.text_draft.editor.is_revealed()
    }

    /// F64 UI: toggle the token draft's reveal flag. Other secure protections (no undo/copy/cut,
    /// no IME, redacted `Debug`, zeroized buffers) stay in force while revealed.
    pub(crate) fn toggle_api_token_reveal(&mut self) {
        let next = !self.api_token_revealed();
        self.settings.text_draft.editor.set_revealed(next);
    }

    /// F25 UI: normalized condition values from the two auto-tag drafts. Blank input means a
    /// wildcard (`None`), so an empty source/kind never creates a condition that can only match
    /// missing context. Source app is trimmed (matching the add path's `trim`); the content kind
    /// is lowercased because storage kinds are lowercase (`text`/`link`/`image`/`file`) and the
    /// codec compares them exactly (`auto_tag.rs::apply_rules_for`). Kept pure for a focused UT.
    pub(crate) fn normalize_auto_tag_condition(
        source: &str,
        kind: &str,
    ) -> (Option<String>, Option<String>) {
        let source = source.trim();
        let source = if source.is_empty() {
            None
        } else {
            Some(source.to_owned())
        };
        let kind = kind.trim();
        let kind = if kind.is_empty() {
            None
        } else {
            Some(kind.to_lowercase())
        };
        (source, kind)
    }

    /// F25 UI: seeds the condition drafts from the currently typed values, preserving in-progress
    /// typing on re-entry (`preserve_if_same_id = true`). Kept separate from `begin_text_edit` so
    /// this form never reuses the settings card's shared `text_draft`.
    pub(crate) fn set_auto_tag_condition_draft(&mut self, source: &str, kind: &str) {
        self.auto_tag_source_draft
            .begin("auto-tag-source", source, true);
        self.auto_tag_kind_draft.begin("auto-tag-kind", kind, true);
    }

    /// F25 UI: clears all four form drafts after a successful Add, so the next rule starts blank.
    /// The pattern/tag editors revert to empty; the source/kind drafts are cancelled so their
    /// active ids drop and the cycle button relabels to "any".
    pub(crate) fn clear_auto_tag_rule_drafts(&mut self) {
        for draft in [
            &mut self.auto_tag_pattern_draft,
            &mut self.auto_tag_tag_draft,
            &mut self.auto_tag_source_draft,
            &mut self.auto_tag_kind_draft,
        ] {
            draft.cancel();
        }
    }

    /// F25 UI: adds one rule built entirely from the four form drafts. Pattern/tag come from
    /// their dedicated drafts; the conditions are normalized through
    /// [`Self::normalize_auto_tag_condition`] so blank means wildcard. The match kind is `Regex`
    /// only when the user prefixes the pattern with `regex:`; otherwise `Contains` — the card
    /// states this explicitly, so there is no hidden mode switch. Returns whether a rule was
    /// written; on success the drafts are cleared.
    pub(crate) fn add_auto_tag_rule_from_drafts(&mut self) -> bool {
        let mut pattern = self.auto_tag_pattern_draft.editor.text.trim().to_owned();
        let tag = self.auto_tag_tag_draft.editor.text.trim().to_owned();
        let source = self.auto_tag_source_draft.editor.text.trim().to_owned();
        let kind = self.auto_tag_kind_draft.editor.text.trim().to_owned();
        let (source_app, content_kind) = Self::normalize_auto_tag_condition(&source, &kind);
        let match_kind = if let Some(rest) = pattern.strip_prefix("regex:") {
            pattern = rest.trim().to_owned();
            MatchKind::Regex
        } else {
            MatchKind::Contains
        };
        if self.add_auto_tag_rule_with_conditions(
            &pattern,
            &tag,
            match_kind,
            source_app,
            content_kind,
        ) {
            self.clear_auto_tag_rule_drafts();
            true
        } else {
            false
        }
    }

    /// F25 UI: appends one conditioned rule through the same store/persist/report path as
    /// `add_auto_tag_rule` (`source.rs:288-302`), but builds it with `TagRule::with_conditions`.
    /// Blank pattern/tag is refused without writing; both conditions are normalized through
    /// [`Self::normalize_auto_tag_condition`] so a blank draft stays a wildcard. Unlike the
    /// preset helper, this reports the outcome through `last_action` as well, so the card has a
    /// visible success/failure line (the preset buttons keep their existing zero-feedback path).
    pub(crate) fn add_auto_tag_rule_with_conditions(
        &mut self,
        pattern: &str,
        tag: &str,
        kind: MatchKind,
        source_app: Option<String>,
        content_kind: Option<String>,
    ) -> bool {
        let (pattern, tag) = (pattern.trim(), tag.trim());
        if pattern.is_empty() || tag.is_empty() {
            self.last_action = Some("auto-tag rule needs a pattern and tag".to_owned());
            return false;
        }
        let mut rules = self.load_auto_tag_rules();
        rules.push(clipboard_core::auto_tag::TagRule::with_conditions(
            pattern,
            tag,
            kind,
            source_app,
            content_kind,
        ));
        match self.persist_auto_tag_rules(&rules) {
            Ok(()) => {
                self.last_action = Some("auto-tag rule added".to_owned());
                true
            }
            Err(error) => {
                self.report(Err(error.clone()));
                self.last_action = Some(format!("auto-tag rule save failed: {error}"));
                false
            }
        }
    }
}

impl SettingsState {
    /// Opens the shared text editor on one text setting. The inventory default is used when the
    /// field has never been overridden; the editor is bound to `TextEdit` in the view, so IME
    /// composition works without a per-field input widget.
    pub(crate) fn begin_text_edit(&mut self, id: &str, current: &str) {
        self.text_draft.begin(id, current, true);
    }

    pub(crate) fn cancel_text_edit(&mut self) {
        self.text_draft.cancel();
    }

    /// Loads the preview's own settings overrides. A missing file is normal and yields defaults.
    pub(crate) fn load(&mut self) {
        if let Ok(bytes) = std::fs::read(&self.path)
            && let Ok(store) = serde_json::from_slice::<SettingsStore>(&bytes)
        {
            let (clean, rejected) = self.inventory.validate_store(&store);
            self.values = clean;
            if !rejected.is_empty() {
                // Persist the cleaned store once, so a bad hand-edit does not produce the same
                // warning on every startup. If persistence itself fails, say so: the in-memory
                // values are safe but the next launch will warn again.
                let not_persisted = self.save().is_err();
                self.theme_status = Some(format!(
                    "{} invalid setting value(s) dropped on load{}",
                    rejected.len(),
                    if not_persisted {
                        " (not persisted)"
                    } else {
                        ""
                    }
                ));
            }
        }
        // The generated inventory is a build-time artifact in the repo; the preview reads it
        // from beside its own settings file if present, otherwise the registry fallback stays.
        let index_path = self.path.with_file_name("search-index.json");
        if let Ok(bytes) = std::fs::read(&index_path)
            && let Ok(index) = SearchIndex::load_from_json(&bytes)
            && !index.entries.is_empty()
        {
            self.index = index;
        }
    }

    /// Persists settings overrides under the preview data root (ADR-06: never the released dir).
    /// Fails closed before any file I/O when the roots collapse, matching the DB write gate
    /// (`ensure_writable`): an override pointing at the released root must not leave preview
    /// settings there. Every caller already reports the `Err`, so no fake-success status is shown.
    pub(crate) fn save(&self) -> Result<(), String> {
        if !self.writable_ok {
            return Err(
                "preview data root collapses into the released data root; refusing settings writes (ADR-06)"
                    .into(),
            );
        }
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let bytes = serde_json::to_vec_pretty(&self.values).map_err(|error| error.to_string())?;
        let temp = self.path.with_extension("json.tmp");
        std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
        std::fs::rename(&temp, &self.path).map_err(|error| error.to_string())
    }

    /// Validates the JSON in the theme editor and installs it as the active preview pack.
    /// A malformed pack is rejected without changing the current one.
    pub(crate) fn apply_theme_json(&mut self) {
        match serde_json::from_str::<ThemePack>(&self.theme_json.text) {
            Ok(pack) => {
                if pack.colors.values().any(|value| value.starts_with(".")) {
                    self.theme_status = Some("rejected: selector-like value".into());
                    return;
                }
                self.theme_pack = pack;
                self.theme_status = Some(format!("applied {}", self.theme_pack.name));
            }
            Err(error) => self.theme_status = Some(format!("invalid JSON: {error}")),
        }
    }

    pub(crate) fn export_theme_json(&mut self, tx: &mut rune::Tx) {
        let json = serde_json::to_string_pretty(&self.theme_pack).unwrap_or_else(|_| "{}".into());
        self.theme_json = TextEdit::new(json.clone());
        tx.copy_then(json, |_: &mut State, _, _| {});
        self.theme_status = Some("exported to clipboard".into());
    }

    /// F67: reads the ordered index defensively. A non-array index, non-string entries and blank
    /// names are skipped so a hand-edited store cannot inject invalid slot names.
    fn theme_preset_names(&self) -> Vec<String> {
        self.values
            .get(THEME_PRESET_NAMES_KEY, &serde_json::json!([]))
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| entry.as_str())
                    .filter(|name| !name.trim().is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// F67: saves (or overwrites) a named preset from a `ThemePack` and persists it through the
    /// same atomic settings save as the other preview-owned keys. Selector-like colour values are
    /// rejected exactly like `apply_theme_json`; failures are reported via `theme_status`.
    pub(crate) fn save_theme_preset(&mut self, name: &str, pack: &ThemePack) -> bool {
        if name.trim().is_empty() {
            self.theme_status = Some("preset name cannot be empty".into());
            return false;
        }
        if pack.colors.values().any(|value| value.starts_with(".")) {
            self.theme_status = Some("rejected: selector-like value".into());
            return false;
        }
        let Ok(value) = serde_json::to_value(pack) else {
            self.theme_status = Some("preset rejected: non-finite number".into());
            return false;
        };
        let mut names = self.theme_preset_names();
        if !names.iter().any(|existing| existing == name) {
            names.insert(0, name.to_owned());
        }
        self.values
            .set(THEME_PRESET_NAMES_KEY, serde_json::json!(names));
        self.values.set(theme_preset_key(name), value);
        match self.save() {
            Ok(()) => {
                self.theme_status = Some(format!("saved preset {name}"));
                true
            }
            Err(error) => {
                self.theme_status = Some(format!("preset save failed: {error}"));
                false
            }
        }
    }

    /// F67: saves the active pack into a fixed slot. The UI has no free-text name field, so this
    /// is the entry point used by the preset Save buttons.
    pub(crate) fn save_current_theme_preset(&mut self, name: &str) -> bool {
        let pack = self.theme_pack.clone();
        self.save_theme_preset(name, &pack)
    }

    /// F67: reads a named preset without touching state. Missing, corrupt or selector-like packs
    /// resolve to `None` (fail-closed), so a bad value can never reach the renderer.
    pub(crate) fn load_theme_preset(&self, name: &str) -> Option<ThemePack> {
        if name.trim().is_empty() {
            return None;
        }
        let value = self.values.values.get(&theme_preset_key(name))?;
        let pack: ThemePack = serde_json::from_value(value.clone()).ok()?;
        if pack.colors.values().any(|value| value.starts_with(".")) {
            return None;
        }
        Some(pack)
    }

    /// F67: names of stored presets with a valid pack. The ordered index is read first, then any
    /// `theme.presets.*` key missing from it is appended, so a partially hand-edited index stays
    /// usable. Bad index entries and bad packs are skipped rather than offered to the user.
    pub(crate) fn list_theme_presets(&self) -> Vec<String> {
        let mut names = self.theme_preset_names();
        for key in self.values.values.keys() {
            if let Some(name) = key.strip_prefix(THEME_PRESET_PREFIX)
                && !name.trim().is_empty()
                && !names.iter().any(|existing| existing == name)
            {
                names.push(name.to_owned());
            }
        }
        names.retain(|name| self.load_theme_preset(name).is_some());
        names
    }

    /// F67: installs a named preset as the active pack and refreshes the JSON editor from it, so
    /// the visible editor matches what `State::palette` will paint on the next frame.
    pub(crate) fn apply_theme_preset(&mut self, name: &str) -> bool {
        match self.load_theme_preset(name) {
            Some(pack) => {
                let json = serde_json::to_string_pretty(&pack).unwrap_or_else(|_| "{}".into());
                self.theme_json = TextEdit::new(json);
                self.theme_pack = pack;
                self.theme_status = Some(format!("applied preset {name}"));
                true
            }
            None => {
                self.theme_status = Some(format!("preset {name} missing or invalid"));
                false
            }
        }
    }

    /// F67: removes a preset from both its dedicated key and the index, then persists. Deleting a
    /// missing name is a no-op on the values but still saves and reports the outcome.
    pub(crate) fn delete_theme_preset(&mut self, name: &str) -> bool {
        let remaining: Vec<String> = self
            .theme_preset_names()
            .into_iter()
            .filter(|existing| existing != name)
            .collect();
        if remaining.is_empty() {
            self.values.values.remove(THEME_PRESET_NAMES_KEY);
        } else {
            self.values
                .set(THEME_PRESET_NAMES_KEY, serde_json::json!(remaining));
        }
        self.values.values.remove(&theme_preset_key(name));
        match self.save() {
            Ok(()) => {
                self.theme_status = Some(format!("deleted preset {name}"));
                true
            }
            Err(error) => {
                self.theme_status = Some(format!("preset delete failed: {error}"));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        API_PORT_KEY, API_TOKEN_KEY, DEFAULT_DETAIL_DISPLAY_MODE, DETAIL_DISPLAY_MODE_KEY,
        FLOAT_CLICK_LEFT_FIELD, FLOAT_CLICK_MIDDLE_FIELD, FLOAT_CLICK_RIGHT_FIELD,
        FLOAT_PLACEMENT_KEY, FloatClickAction, FloatClickButton, IGNORED_APPS_KEY,
        MAX_TEXT_LINES_FIELD, ONBOARDING_COMPLETED_KEY, ONBOARDING_STEP_COUNT,
        SPLIT_DETAIL_DISPLAY_MODE, THEME_PRESET_NAMES_KEY, THEME_PRESET_SLOTS, api_port_display,
        api_port_invalid_message, api_settings_status_line, clamp_float_placement,
        decode_float_placement, encode_float_placement, parse_api_port, preview_line_count,
        remembered_float_placement, row_height_for_lines, theme_preset_key,
    };
    use crate::{FLOAT_WINDOW_KEY, State, ThemePack};
    use clipboard_core::auto_tag::MatchKind;
    use clipboard_core::geometry::WorkArea;
    use clipboard_core::{Paths, PreviewConfig};
    use rune::{Env, Runtime, TextEdit, WindowPlacement};
    use std::path::PathBuf;

    fn preset_state(scratch: &std::path::Path) -> (State, Paths) {
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        (
            State::new(PreviewConfig::default(), String::new(), data_root, &paths),
            paths,
        )
    }

    fn sample_pack(name: &str) -> ThemePack {
        ThemePack {
            name: name.to_owned(),
            colors: [("bg".to_owned(), "#112233".to_owned())]
                .into_iter()
                .collect(),
            ..ThemePack::default()
        }
    }

    /// F79: encode → decode round-trips the four physical-pixel fields a float drag produces.
    /// The dedicated key is a plain object of integers, so a hand-edit cannot smuggle a scale or
    /// a maximized flag into the restore path.
    #[test]
    fn float_placement_codec_round_trips_position_and_size() {
        let placement = WindowPlacement {
            position: (1370, 820),
            content_size: (320, 180),
            scale: 1.0,
            ..WindowPlacement::default()
        };
        let value = encode_float_placement(&placement);
        assert_eq!(value["x"], 1370);
        assert_eq!(value["y"], 820);
        assert_eq!(value["w"], 320);
        assert_eq!(value["h"], 180);
        assert_eq!(value.as_object().map_or(0, |o| o.len()), 4);
        let decoded = decode_float_placement(Some(&value)).expect("round-trip");
        assert_eq!(decoded.position, placement.position);
        assert_eq!(decoded.content_size, placement.content_size);
        assert_eq!(decoded.scale, 1.0);
    }

    /// F79: malformed / out-of-range stored values fail closed. A hand-edited store cannot feed
    /// a NaN, a fractional coordinate, a zero/oversized size, or a value outside i32 into a
    /// window restore, so a bad value falls back to the default placement instead of moving the
    /// float window somewhere unexpected.
    #[test]
    fn float_placement_decode_fails_closed_on_bad_values() {
        let bad = [
            serde_json::Value::Null,
            serde_json::json!("1370,820,320,180"),
            serde_json::json!([1370, 820, 320, 180]),
            serde_json::json!({"x": 1370.5, "y": 820, "w": 320, "h": 180}),
            serde_json::json!({"x": 1370, "y": 820, "w": 0, "h": 180}),
            serde_json::json!({"x": 1370, "y": 820, "w": 320, "h": 20000}),
            serde_json::json!({"x": 3_000_000_000i64, "y": 820, "w": 320, "h": 180}),
            serde_json::json!({"x": 1370, "y": "820", "w": 320, "h": 180}),
            serde_json::json!({"x": 1370, "y": 820, "w": 320}),
        ];
        for value in &bad {
            assert!(
                decode_float_placement(Some(value)).is_none(),
                "bad value {value} must fail closed"
            );
        }
        assert!(decode_float_placement(None).is_none());
    }

    /// F79 A/B cross-process: a save through `State::save_float_placement` persists into the
    /// preview settings file, and a fresh `State` (process B, after `SettingsState::load`)
    /// reads the same clamped position back. The unknown `window.floatPlacement` key survives
    /// `validate_store`, so the mechanism works without touching the released config (ADR-06).
    #[test]
    fn float_placement_round_trips_across_processes() {
        let scratch = crate::test_support::scratch("float-position-ab");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let placement = WindowPlacement {
            position: (1370, 820),
            content_size: (320, 180),
            scale: 1.0,
            ..WindowPlacement::default()
        };
        {
            let mut writer = State::new(
                PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            assert!(writer.save_float_placement(&placement));
            assert!(
                std::fs::read_to_string(scratch.join("conf").join("settings.json"))
                    .expect("settings file written")
                    .contains(FLOAT_PLACEMENT_KEY),
                "dedicated key persisted under the preview root"
            );
        }
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        reloaded.settings.load();
        assert!(
            reloaded
                .settings
                .values
                .values
                .contains_key(FLOAT_PLACEMENT_KEY),
            "validate_store keeps the unknown key"
        );
        let restored = reloaded
            .float_placement()
            .expect("saved placement reloaded");
        assert_eq!(restored.position, placement.position);
        assert_eq!(restored.content_size, placement.content_size);
        // Clamp through the same pure geometry path the window spec uses: a mostly-visible
        // 320x180 panel on a 1920x1080 monitor is left untouched.
        let area = WorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(
            clamp_float_placement(&restored, &[area]),
            placement.position,
            "a visible restored position is unchanged"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F79: a fresh install with no saved placement falls back to "no memory" — the float spec
    /// uses its default placement. A hand-edited bad value is dropped at load and likewise leaves
    /// no placement, so neither path can fabricate a position.
    #[test]
    fn float_placement_defaults_to_none_and_bad_value_fails_closed() {
        let scratch = crate::test_support::scratch("float-position-default");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        assert!(state.float_placement().is_none());
        assert!(
            !state.remember_window_position(),
            "remember toggle defaults to false"
        );

        // Hand-edit a bad placement into the file; the `State` reader still fails closed.
        let conf = scratch.join("conf").join("settings.json");
        std::fs::create_dir_all(conf.parent().expect("conf parent")).expect("create conf dir");
        std::fs::write(
            &conf,
            serde_json::json!({"window.floatPlacement": {"x": -1, "y": 0, "w": 320, "h": 180}})
                .to_string(),
        )
        .expect("write bad settings");
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        reloaded.settings.load();
        assert!(
            reloaded.float_placement().is_none(),
            "a negative-x placement is rejected (fail-closed)"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F79: the startup disk reader honours "Remember Window Position". It returns the saved
    /// placement only when the toggle is on, and `None` when the toggle is off (the shipped
    /// default) or the value is invalid — so turning the setting off disables memory.
    #[test]
    fn remembered_float_placement_respects_remember_toggle() {
        let scratch = crate::test_support::scratch("float-position-remember");
        let conf = scratch.join("conf").join("settings.json");
        std::fs::create_dir_all(conf.parent().expect("conf parent")).expect("create conf dir");
        let saved = serde_json::json!({"x": 100, "y": 120, "w": 320, "h": 180});
        let remember = "general.remember-window-position";

        // Toggle off (or missing): no memory. The on-disk format is a SettingsStore:
        // `{"values": {...}}` (see `SettingsState::save`).
        for remember_value in [serde_json::Value::Bool(false), serde_json::Value::Null] {
            let mut map = serde_json::Map::new();
            map.insert(FLOAT_PLACEMENT_KEY.to_owned(), saved.clone());
            if !remember_value.is_null() {
                map.insert(remember.to_owned(), remember_value);
            }
            std::fs::write(&conf, serde_json::json!({"values": map}).to_string())
                .expect("write settings");
            assert!(remembered_float_placement(&conf).is_none());
        }
        // Toggle on: memory restored.
        let map = serde_json::json!({
            "values": {
                FLOAT_PLACEMENT_KEY: saved,
                remember: true,
            }
        });
        std::fs::write(&conf, map.to_string()).expect("write settings");
        let restored = remembered_float_placement(&conf).expect("remembered placement");
        assert_eq!(restored.position, (100, 120));

        // A missing file is normal on a fresh install.
        let missing = scratch.join("missing").join("settings.json");
        assert!(remembered_float_placement(&missing).is_none());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F79: out-of-bounds saved positions are clamped into the closest work area by the same pure
    /// geometry helper the main window uses. A panel saved off-screen or on a disconnected
    /// second monitor cannot land where the user cannot reach it.
    #[test]
    fn float_placement_clamps_out_of_bounds_and_multi_monitor() {
        let primary = WorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let secondary = WorkArea {
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let offscreen = WindowPlacement {
            position: (5000, 5000),
            content_size: (320, 180),
            scale: 1.0,
            ..WindowPlacement::default()
        };
        let (x, y) = clamp_float_placement(&offscreen, &[primary]);
        assert!(
            x >= primary.x
                && x + offscreen.content_size.0 as i32 <= primary.x + primary.width as i32,
            "off-screen panel clamped inside the primary: ({x},{y})"
        );
        assert!(
            y >= primary.y
                && y + offscreen.content_size.1 as i32 <= primary.y + primary.height as i32,
            "off-screen panel clamped inside the primary: ({x},{y})"
        );

        let negative = WindowPlacement {
            position: (-100, -80),
            ..offscreen
        };
        let (nx, ny) = clamp_float_placement(&negative, &[primary]);
        assert!(
            nx >= primary.x && ny >= primary.y,
            "negative coords clamped: ({nx},{ny})"
        );

        // A panel mostly on the second monitor stays there (no first-miss drag-back).
        let on_second = WindowPlacement {
            position: (2100, 100),
            ..offscreen
        };
        assert_eq!(
            clamp_float_placement(&on_second, &[primary, secondary]),
            on_second.position,
            "multi-monitor: a saved second-monitor position is preserved"
        );
    }

    /// F79: the `on_float_placement` hook writes a real sampled placement into the store and
    /// persists it, driven through a headless `Tx` so no native window event is fabricated. A
    /// placement carrying another window's key is ignored, and returning `false` keeps a drag
    /// from forcing a redraw (Rune's documented save-placement pattern).
    #[test]
    fn on_float_placement_persists_only_float_window_placements() {
        let scratch = crate::test_support::scratch("float-position-hook");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        // The feature is gated by the "Remember Window Position" toggle.
        state.settings.values.set(
            "general.remember-window-position",
            serde_json::Value::Bool(true),
        );

        let placement = WindowPlacement {
            position: (900, 640),
            content_size: (320, 180),
            scale: 1.0,
            ..WindowPlacement::default()
        };
        let mut runtime = Runtime::new(
            state,
            crate::secondary::float_view,
            (320.0, 180.0),
            Env::new(true, 1.0),
        );

        // Wrong window (main) — must not touch the float's saved key.
        runtime.set_window_key(Some("main"));
        runtime.update(|state, tx| {
            assert!(!state.on_float_placement(placement, tx));
        });
        runtime.frame(1.0 / 60.0);
        assert!(runtime.state.float_placement().is_none());

        // Float window — writes and saves through the same ADR-06-guarded path.
        runtime.set_window_key(Some(FLOAT_WINDOW_KEY));
        runtime.update(|state, tx| {
            assert!(!state.on_float_placement(placement, tx));
        });
        runtime.frame(1.0 / 60.0);
        let saved = runtime
            .state
            .float_placement()
            .expect("float placement saved");
        assert_eq!(saved.position, placement.position);
        assert_eq!(saved.content_size, placement.content_size);

        // Process B reads the same placement back from disk.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        reloaded.settings.load();
        assert_eq!(
            reloaded.float_placement().map(|p| p.position),
            Some(placement.position)
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F79: an invalid sampled placement never overwrites a previously good one (fail-closed).
    #[test]
    fn float_placement_save_rejects_invalid_samples() {
        let scratch = crate::test_support::scratch("float-position-invalid-save");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        let bad = WindowPlacement {
            position: (i32::MAX, i32::MAX),
            content_size: (0, 0), // zero size is rejected by the codec
            scale: 1.0,
            ..WindowPlacement::default()
        };
        assert!(!state.save_float_placement(&bad));
        assert!(state.float_placement().is_none());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F79: a fresh install (no float-click key written at all) resolves each button to the
    /// inventory-declared default — left `copy`, right/middle `none` — with zero fallback of our
    /// own. This pins the released zero-regression behaviour before any settings write.
    #[test]
    fn float_click_defaults_come_from_inventory_with_no_key_injected() {
        let scratch = crate::test_support::scratch("float-click-defaults");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        for field in [
            FLOAT_CLICK_LEFT_FIELD,
            FLOAT_CLICK_RIGHT_FIELD,
            FLOAT_CLICK_MIDDLE_FIELD,
        ] {
            assert!(
                !state.settings.values.values.contains_key(field),
                "no {field} key was injected"
            );
            let declared = state
                .settings
                .inventory
                .field(field)
                .and_then(|f| f.default.clone())
                .and_then(|v| v.as_str().map(str::to_owned))
                .expect("inventory declares a default");
            assert!(
                state.settings.inventory.field(field).is_some_and(|f| {
                    f.options == ["none", "copy", "copyPaste", "favorite", "detail", "delete"]
                }),
                "{field} declares the six F79 options"
            );
            assert!(
                declared == "copy" && field == FLOAT_CLICK_LEFT_FIELD
                    || declared == "none"
                        && (field == FLOAT_CLICK_RIGHT_FIELD || field == FLOAT_CLICK_MIDDLE_FIELD),
                "{field} default is {declared}"
            );
        }
        assert_eq!(
            state.float_click_action(FloatClickButton::Left),
            FloatClickAction::Copy
        );
        assert_eq!(
            state.float_click_action(FloatClickButton::Right),
            FloatClickAction::None
        );
        assert_eq!(
            state.float_click_action(FloatClickButton::Middle),
            FloatClickAction::None
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F79: all six options survive a settings-store round trip into a fresh State (the
    /// settings-window → window process boundary), and an invalid persisted value is dropped by
    /// `validate_store` so the reader falls back to the inventory default rather than selecting an
    /// unhandled action.
    #[test]
    fn float_click_reader_round_trips_all_options_and_rejects_invalid() {
        let scratch = crate::test_support::scratch("float-click-reader");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let options = [
            ("none", FloatClickAction::None),
            ("copy", FloatClickAction::Copy),
            ("copyPaste", FloatClickAction::CopyPaste),
            ("favorite", FloatClickAction::Favorite),
            ("detail", FloatClickAction::Detail),
            ("delete", FloatClickAction::Delete),
        ];
        for (text, expected) in options {
            {
                let mut writer = State::new(
                    PreviewConfig::default(),
                    String::new(),
                    scratch.clone(),
                    &paths,
                );
                writer.settings.values.set(
                    FLOAT_CLICK_RIGHT_FIELD,
                    serde_json::Value::String(text.to_owned()),
                );
                writer.settings.save().expect("persist float-click option");
            }
            let mut reloaded = State::new(
                PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            reloaded.settings.load();
            assert_eq!(
                reloaded.float_click_action(FloatClickButton::Right),
                expected,
                "option {text} survived the settings-store round trip"
            );
        }
        // A hand-edited unknown option is dropped on load and falls back to the right-button
        // inventory default (`none`) rather than dispatching a ghost action.
        {
            let mut writer = State::new(
                PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            writer.settings.values.set(
                FLOAT_CLICK_RIGHT_FIELD,
                serde_json::Value::String("explode".to_owned()),
            );
            writer.settings.save().expect("persist bad option");
        }
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        reloaded.settings.load();
        assert_eq!(
            reloaded.float_click_action(FloatClickButton::Right),
            FloatClickAction::None,
            "invalid option falls back to the inventory default"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn text_editor_is_reused_and_cleared_between_fields() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        assert!(state.settings.text_draft.active_id().is_none());

        state
            .settings
            .begin_text_edit("capture.sensitive-patterns", "first");
        assert_eq!(
            state.settings.text_draft.active_id(),
            Some("capture.sensitive-patterns")
        );
        assert_eq!(state.settings.text_draft.editor.text, "first");

        // Re-entering the same field must not discard in-progress typing.
        state.settings.text_draft.editor = TextEdit::new("typing in progress");
        state
            .settings
            .begin_text_edit("capture.sensitive-patterns", "first");
        assert_eq!(state.settings.text_draft.editor.text, "typing in progress");

        state.settings.begin_text_edit("another.field", "second");
        assert_eq!(state.settings.text_draft.active_id(), Some("another.field"));
        assert_eq!(state.settings.text_draft.editor.text, "second");

        state.settings.cancel_text_edit();
        assert!(state.settings.text_draft.active_id().is_none());
        assert!(state.settings.text_draft.editor.text.is_empty());
    }

    /// F69 (card-padding): a persisted non-numeric value for either padding field is dropped by
    /// `validate_store` on load and both accessors fall back to the inventory-declared 3pt — never
    /// to an invented number of our own. Also pins the fixed card-gap default as an untouched
    /// invariant: writing bad padding values must not perturb the sibling field.
    #[test]
    fn card_padding_bad_values_fall_back_to_inventory_default() {
        use super::{CARD_GAP_FIELD, CARD_PADDING_BOTTOM_FIELD, CARD_PADDING_TOP_FIELD};

        let scratch = crate::test_support::scratch("card-padding-bad-values");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state
            .settings
            .values
            .set(CARD_PADDING_TOP_FIELD, serde_json::json!("not-a-number"));
        state
            .settings
            .values
            .set(CARD_PADDING_BOTTOM_FIELD, serde_json::Value::Bool(true));
        state
            .settings
            .values
            .set(CARD_GAP_FIELD, serde_json::json!(7));
        state.settings.save().expect("persist bad values");

        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        reloaded.settings.load();
        assert_eq!(reloaded.card_padding_top(), 3.0);
        assert_eq!(reloaded.card_padding_bottom(), 3.0);
        assert!(
            !reloaded
                .settings
                .values
                .values
                .contains_key(CARD_PADDING_TOP_FIELD)
                && !reloaded
                    .settings
                    .values
                    .values
                    .contains_key(CARD_PADDING_BOTTOM_FIELD),
            "validate_store dropped the bad padding keys"
        );
        assert_eq!(reloaded.card_gap(), 7.0, "card-gap value is untouched");
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F69 (round 104): a fresh install with no `general.max-text-lines` key falls back to the
    /// inventory-declared default (3), and no key is injected into the store by the reader.
    #[test]
    fn max_text_lines_defaults_to_inventory_three() {
        let scratch = crate::test_support::scratch("max-text-lines-default");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        assert!(
            !state
                .settings
                .values
                .values
                .contains_key(MAX_TEXT_LINES_FIELD),
            "no max-text-lines key was injected"
        );
        let declared = state
            .settings
            .inventory
            .field(MAX_TEXT_LINES_FIELD)
            .and_then(|field| field.default.clone())
            .and_then(|value| value.as_f64())
            .expect("inventory declares a numeric default");
        assert_eq!(declared, 3.0, "inventory default is 3");
        assert_eq!(state.max_text_lines(), 3);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F69 (round 104) A/B cross-process: writing `general.max-text-lines` = 1/5/12 into the
    /// preview settings file and reloading into a fresh `State` reads the same value back. Both
    /// integer and float JSON numbers are accepted; the inventory field is real/editable so
    /// `validate_store` keeps it.
    #[test]
    fn max_text_lines_round_trips_across_processes() {
        let scratch = crate::test_support::scratch("max-text-lines-ab");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        for (value, expected) in [
            (serde_json::json!(1), 1usize),
            (serde_json::json!(5), 5usize),
            (serde_json::json!(12), 12usize),
            (serde_json::json!(7.0), 7usize), // float number also accepted
        ] {
            {
                let mut writer = State::new(
                    PreviewConfig::default(),
                    String::new(),
                    scratch.clone(),
                    &paths,
                );
                writer
                    .settings
                    .values
                    .set(MAX_TEXT_LINES_FIELD, value.clone());
                writer.settings.save().expect("persist max-text-lines");
            }
            let mut reloaded = State::new(
                PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            reloaded.settings.load();
            assert_eq!(
                reloaded.max_text_lines(),
                expected,
                "value {value} survived the settings-store round trip"
            );
        }
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F69 (round 104): invalid values fail closed to 3. Out-of-range numbers (0, 13, negatives)
    /// are kept by `validate_store` (it only drops ill-typed values), so the reader clamps/falls
    /// back; NaN/infinity/strings/bools are either dropped on load or rejected by `as_f64`.
    #[test]
    fn max_text_lines_invalid_values_fall_back_to_three() {
        let scratch = crate::test_support::scratch("max-text-lines-invalid");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let bad: [serde_json::Value; 7] = [
            serde_json::json!(0),
            serde_json::json!(13),
            serde_json::json!(-1),
            serde_json::json!(-100),
            serde_json::Value::Null,
            serde_json::json!("5"),
            serde_json::json!(true),
        ];
        for value in bad {
            {
                let mut writer = State::new(
                    PreviewConfig::default(),
                    String::new(),
                    scratch.clone(),
                    &paths,
                );
                writer
                    .settings
                    .values
                    .set(MAX_TEXT_LINES_FIELD, value.clone());
                writer.settings.save().expect("persist bad max-text-lines");
            }
            let mut reloaded = State::new(
                PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            reloaded.settings.load();
            assert_eq!(
                reloaded.max_text_lines(),
                3,
                "bad value {value} must fall back to 3"
            );
        }
        // A non-finite number cannot survive JSON serialization (serde_json rejects NaN/inf),
        // so it is tested directly on an in-memory store value, bypassing save/load.
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        for nan in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            state
                .settings
                .values
                .set(MAX_TEXT_LINES_FIELD, serde_json::json!(nan));
            // serde_json::json!(NaN) produces Null; the reader still fails closed.
            assert_eq!(
                state.max_text_lines(),
                3,
                "non-finite value must fall back to 3"
            );
        }
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F69 (round 104): `preview_line_count` is a pure mapping. Secondary hidden → exactly one
    /// line; otherwise `max_lines` is clamped to 1..=12 and capped by the cheap `text_len`
    /// estimate. Deterministic and allocation-free by construction.
    #[test]
    fn preview_line_count_mapping_is_pure_and_bounded() {
        // Secondary hidden always yields one, regardless of max_lines or text length.
        for (max_lines, text_len) in [(0, 0), (1, 100_000), (12, 10), (usize::MAX, usize::MAX)] {
            assert_eq!(
                preview_line_count(max_lines, false, text_len),
                1,
                "secondary hidden always reserves exactly one line"
            );
        }
        // With a long text, the clamp dominates.
        assert_eq!(preview_line_count(1, true, 100_000), 1);
        assert_eq!(preview_line_count(5, true, 100_000), 5);
        assert_eq!(preview_line_count(12, true, 100_000), 12);
        assert_eq!(preview_line_count(0, true, 100_000), 1, "clamped up to 1");
        assert_eq!(
            preview_line_count(13, true, 100_000),
            12,
            "clamped down to 12"
        );
        assert_eq!(preview_line_count(usize::MAX, true, 100_000), 12);
        // With a short text, the `text_len` estimate caps the count.
        assert_eq!(
            preview_line_count(12, true, 0),
            1,
            "empty text still one line"
        );
        assert_eq!(preview_line_count(12, true, 10), 1);
        assert_eq!(preview_line_count(12, true, 41), 2);
        assert_eq!(preview_line_count(12, true, 80), 2);
        assert_eq!(preview_line_count(12, true, 81), 3);
        // min(clamp(max_lines), estimate): with a 2-line estimate and max_lines=5 → 2.
        assert_eq!(preview_line_count(5, true, 41), 2);
        assert_eq!(preview_line_count(1, true, 41), 1);
    }

    /// F69 (round 104): `row_height_for_lines` is deterministic arithmetic and bit-for-bit stable
    /// across repeated calls with the same inputs. Invalid inputs fall back to `base_height`.
    #[test]
    fn row_height_for_lines_arithmetic_and_bit_stability() {
        let base = 60.0f32;
        let line_h = 12.5f32;
        // 1/3/12 lines: base + (lines-1)*line_h.
        assert_eq!(row_height_for_lines(1, base, line_h), 60.0);
        assert_eq!(row_height_for_lines(3, base, line_h), 85.0); // 60 + 2*12.5
        assert_eq!(row_height_for_lines(12, base, line_h), 197.5); // 60 + 11*12.5
        // Bit-level stability: same inputs → identical f32 bits, twice in a row and interleaved.
        let a = row_height_for_lines(7, 58.5, 9.25).to_bits();
        let b = row_height_for_lines(7, 58.5, 9.25).to_bits();
        let _ = row_height_for_lines(12, base, line_h);
        let c = row_height_for_lines(7, 58.5, 9.25).to_bits();
        assert_eq!(a, b);
        assert_eq!(a, c);
        // Invalid inputs fall back to base_height.
        for (lines, line_h) in [(0usize, 10.0f32), (13, 10.0), (3, -1.0), (3, f32::NAN)] {
            assert_eq!(row_height_for_lines(lines, base, line_h), base);
        }
        // A non-finite base_height is returned as-is (it is the fallback itself).
        assert!(row_height_for_lines(3, f32::NAN, 10.0).is_nan());
    }

    /// F58: dismissing onboarding must flip the in-memory gate, persist under the preview root
    /// (atomic settings save + dedicated key), report the outcome, and keep the released config
    /// byte-for-byte untouched (ADR-06).
    #[test]
    fn complete_onboarding_persists_under_preview_root_without_touching_released_config() {
        let scratch = crate::test_support::scratch("onboarding-complete");
        // Pin both roots inside scratch so the "released config" fixture is a safe local file,
        // never the real AppData config (Paths::resolve with no exe dir would use that path).
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        assert!(
            !state.onboarding_completed(),
            "first run must show the overlay"
        );
        assert_eq!(
            state.onboarding_step(),
            Some(0),
            "first run opens the guide at step 0"
        );

        // Seed a released config so the "not written" assertion is meaningful rather than
        // comparing two missing files.
        let released_conf = paths.existing_config_file();
        std::fs::create_dir_all(released_conf.parent().unwrap()).expect("create released conf dir");
        let released_bytes = br#"{ "general": { "theme": "dark" } }"#;
        std::fs::write(&released_conf, released_bytes).expect("write released conf");

        state.complete_onboarding();

        assert_eq!(
            state.onboarding_step(),
            None,
            "State step closed immediately"
        );
        assert!(
            state.config.general.onboarding_completed,
            "in-memory field flipped"
        );
        assert!(state.onboarding_completed(), "gate now hides the overlay");
        assert_eq!(
            state.last_action.as_deref(),
            Some("onboarding completed"),
            "outcome reported through the shared status surface"
        );
        assert_eq!(
            state
                .settings
                .values
                .get(ONBOARDING_COMPLETED_KEY, &serde_json::json!(false)),
            serde_json::json!(true),
            "persisted under the dedicated settings-store key"
        );
        let settings_path = paths.data_root().join("conf").join("settings.json");
        assert!(
            settings_path.is_file(),
            "atomic save landed under the preview root"
        );
        assert!(
            !settings_path.with_extension("json.tmp").exists(),
            "no temp file left"
        );
        assert_eq!(
            std::fs::read(&released_conf).expect("read released conf"),
            released_bytes,
            "ADR-06: the released config was not written"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F58: a fresh State starting from a first-run config must hide the overlay after reloading
    /// the persisted preview-store key — the restart never shows the welcome again.
    #[test]
    fn onboarding_gate_stays_hidden_after_reload() {
        let scratch = crate::test_support::scratch("onboarding-reload");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        state.complete_onboarding();

        // Simulate a restart: a fresh State with the same first-run config (field still false)
        // and the persisted settings store on disk.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        assert!(
            !reloaded.config.general.onboarding_completed,
            "released config still says first run"
        );
        assert!(
            reloaded.onboarding_completed(),
            "persisted preview-store key keeps the overlay hidden after restart"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F58 follow-up: replay must flip the gate back to first-run, clear the persisted preview
    /// key, save under the preview root, report the outcome, and leave the released config
    /// byte-for-byte untouched (ADR-06). A fresh State reloading that store must see gate=false.
    #[test]
    fn replay_onboarding_clears_key_and_gate_without_touching_released_config() {
        let scratch = crate::test_support::scratch("onboarding-replay");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        // Start from the dismissed state so "replay" is meaningful.
        state.complete_onboarding();
        assert!(state.onboarding_completed(), "seeded as dismissed");
        assert_eq!(state.onboarding_step(), None, "seeded with the step closed");

        // Seed a released config carrying onboardingCompleted: true so the "gate now false" and
        // "not written" assertions are meaningful: that file must neither keep the overlay hidden
        // nor be modified by replay.
        let released_conf = paths.existing_config_file();
        std::fs::create_dir_all(released_conf.parent().unwrap()).expect("create released conf dir");
        let released_bytes = br#"{ "general": { "theme": "dark", "onboardingCompleted": true } }"#;
        std::fs::write(&released_conf, released_bytes).expect("write released conf");

        state.replay_onboarding();

        assert_eq!(
            state.onboarding_step(),
            Some(0),
            "replay reopens at step 0 in the live shared State (no window restart)"
        );
        assert!(
            !state.config.general.onboarding_completed,
            "in-memory field cleared back to first run"
        );
        assert!(!state.onboarding_completed(), "gate now shows the overlay");
        assert_eq!(
            state
                .settings
                .values
                .get(ONBOARDING_COMPLETED_KEY, &serde_json::json!(true)),
            serde_json::json!(false),
            "dedicated key exists and is false (default true here proves the write landed)"
        );
        assert_eq!(
            state.last_action.as_deref(),
            Some("onboarding replay armed"),
            "outcome reported through the shared status surface"
        );
        let settings_path = paths.data_root().join("conf").join("settings.json");
        assert!(
            settings_path.is_file(),
            "atomic save landed under the preview root"
        );
        assert!(
            !settings_path.with_extension("json.tmp").exists(),
            "no temp file left"
        );
        assert_eq!(
            std::fs::read(&released_conf).expect("read released conf"),
            released_bytes,
            "ADR-06: the released config was not written"
        );

        // Simulate a window restart: a fresh State reloading the persisted preview-store key.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        assert!(
            !reloaded.config.general.onboarding_completed,
            "in-memory config starts first-run; the released file is never read into it"
        );
        assert!(
            !reloaded.onboarding_completed(),
            "reloaded gate is false — welcome returns after restart"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F58 six-step: the State-owned step advances one at a time, Back clamps at step 0, the last
    /// Next finishes onboarding (clear the step + persist the gate), and Skip is the same terminal
    /// action from any intermediate step.
    #[test]
    fn onboarding_steps_advance_back_clamp_finish_and_skip() {
        let scratch = crate::test_support::scratch("onboarding-steps");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        state.replay_onboarding();
        assert_eq!(state.onboarding_step(), Some(0));

        state.onboarding_prev();
        assert_eq!(
            state.onboarding_step(),
            Some(0),
            "Back clamps at the first step"
        );

        for expected in 1..ONBOARDING_STEP_COUNT {
            state.onboarding_next();
            assert_eq!(
                state.onboarding_step(),
                Some(expected),
                "Next advances exactly one step"
            );
        }

        // The last Next is Finish: it clears the State step and persists the gate.
        state.onboarding_next();
        assert_eq!(state.onboarding_step(), None, "finish closes the overlay");
        assert!(state.onboarding_completed(), "finish persists the gate");
        assert_eq!(state.last_action.as_deref(), Some("onboarding completed"));

        // Skip from an intermediate step closes with the same terminal state.
        state.replay_onboarding();
        state.onboarding_next();
        assert_eq!(state.onboarding_step(), Some(1));
        state.onboarding_skip();
        assert_eq!(state.onboarding_step(), None, "Skip closes the overlay");
        assert!(state.onboarding_completed(), "Skip persists the gate");
        assert_eq!(state.last_action.as_deref(), Some("onboarding completed"));
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F16: a first-run store has no `general.detailDisplayMode` key, so hydration must keep the
    /// overlay default; an unknown hand-edited value must normalize to overlay too (never split).
    #[test]
    fn detail_display_mode_defaults_to_overlay() {
        let scratch = crate::test_support::scratch("detail-mode-default");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), data_root, &paths);
        state.settings.load();
        state.load_detail_display_mode();
        assert_eq!(
            state.detail_display_mode, DEFAULT_DETAIL_DISPLAY_MODE,
            "missing key keeps the Tauri overlay default"
        );

        // A non-string or unknown stored value is normalized on the next load.
        state.settings.values.set(
            DETAIL_DISPLAY_MODE_KEY,
            serde_json::json!("unexpected-mode"),
        );
        state.load_detail_display_mode();
        assert_eq!(
            state.detail_display_mode, DEFAULT_DETAIL_DISPLAY_MODE,
            "unknown mode falls back to overlay"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F16: setting split must flip the State field, persist the dedicated key, and survive a
    /// restart (`settings.load()` + `load_detail_display_mode()`), while leaving the released
    /// config byte-for-byte untouched (ADR-06).
    #[test]
    fn detail_display_mode_split_persists_and_hydrates_after_reload() {
        let scratch = crate::test_support::scratch("detail-mode-persist");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        state.settings.load();
        state.load_detail_display_mode();
        assert_eq!(state.detail_display_mode, DEFAULT_DETAIL_DISPLAY_MODE);

        // Seed a released config so the "not written" assertion is meaningful.
        let released_conf = paths.existing_config_file();
        std::fs::create_dir_all(released_conf.parent().unwrap()).expect("create released conf dir");
        let released_bytes = br#"{ "general": { "theme": "dark" } }"#;
        std::fs::write(&released_conf, released_bytes).expect("write released conf");

        state.set_detail_display_mode(SPLIT_DETAIL_DISPLAY_MODE);
        assert_eq!(
            state.detail_display_mode, SPLIT_DETAIL_DISPLAY_MODE,
            "in-memory field flipped"
        );
        assert_eq!(
            state
                .settings
                .values
                .get(DETAIL_DISPLAY_MODE_KEY, &serde_json::json!("")),
            serde_json::json!(SPLIT_DETAIL_DISPLAY_MODE),
            "persisted under the dedicated camelCase key"
        );
        let settings_path = paths.data_root().join("conf").join("settings.json");
        assert!(
            settings_path.is_file(),
            "atomic save landed under preview root"
        );
        assert!(
            !settings_path.with_extension("json.tmp").exists(),
            "no temp file left"
        );

        // Simulate a restart: a fresh State reading back the validated store.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_detail_display_mode();
        assert_eq!(
            reloaded.detail_display_mode, SPLIT_DETAIL_DISPLAY_MODE,
            "split mode survives a restart"
        );
        assert_eq!(
            std::fs::read(&released_conf).expect("read released conf"),
            released_bytes,
            "ADR-06: the released config was not written"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F67: named presets save/overwrite in order, load back intact, and Apply installs the pack
    /// and refreshes the JSON editor so the editor matches what the next frame will paint.
    #[test]
    fn theme_presets_save_load_list_and_apply() {
        let scratch = crate::test_support::scratch("preset-save-load");
        let (mut state, _paths) = preset_state(&scratch);
        assert_eq!(
            THEME_PRESET_SLOTS.map(|(name, _)| name),
            ["Preset 1", "Preset 2", "Preset 3"],
            "fixed slot names are the UI contract"
        );
        assert!(state.settings.list_theme_presets().is_empty());

        let first = sample_pack("first");
        let second = sample_pack("second");
        assert!(state.settings.save_theme_preset("Preset 1", &first));
        assert!(state.settings.save_theme_preset("Preset 2", &second));
        assert_eq!(
            state.settings.list_theme_presets(),
            vec!["Preset 2".to_owned(), "Preset 1".to_owned()],
            "newest slot first"
        );
        assert_eq!(
            state.settings.load_theme_preset("Preset 1"),
            Some(first.clone())
        );

        let mut edited = first.clone();
        edited.name = "edited".to_owned();
        assert!(state.settings.save_theme_preset("Preset 1", &edited));
        assert_eq!(
            state.settings.list_theme_presets(),
            vec!["Preset 2".to_owned(), "Preset 1".to_owned()],
            "overwriting a slot must not duplicate it"
        );
        assert_eq!(
            state.settings.load_theme_preset("Preset 1"),
            Some(edited.clone())
        );

        assert!(state.settings.apply_theme_preset("Preset 1"));
        assert_eq!(state.settings.theme_pack, edited);
        assert!(
            state.settings.theme_json.text.contains("edited"),
            "JSON editor refreshed from the applied preset"
        );
        assert_eq!(
            state.settings.theme_status.as_deref(),
            Some("applied preset Preset 1")
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F67: presets survive a restart and unknown keys do not trigger validate_store warnings.
    #[test]
    fn theme_presets_survive_reload_without_validation_warnings() {
        let scratch = crate::test_support::scratch("preset-reload");
        let (mut state, paths) = preset_state(&scratch);
        let pack = sample_pack("kept");
        assert!(state.settings.save_theme_preset("Preset 3", &pack));

        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        assert_eq!(
            reloaded.settings.list_theme_presets(),
            vec!["Preset 3".to_owned()]
        );
        assert_eq!(reloaded.settings.load_theme_preset("Preset 3"), Some(pack));
        assert!(
            reloaded.settings.theme_status.is_none(),
            "unknown preset keys are kept by validate_store, so no drop warning"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F67: bad index entries, corrupt packs, selector-like packs and orphaned keys are all
    /// skipped; only valid presets are listed and applied.
    #[test]
    fn theme_presets_skip_bad_index_entries_and_bad_packs() {
        let scratch = crate::test_support::scratch("preset-bad-values");
        let (mut state, _paths) = preset_state(&scratch);
        let valid = sample_pack("valid");
        assert!(state.settings.save_theme_preset("Preset 1", &valid));

        state.settings.values.set(
            THEME_PRESET_NAMES_KEY,
            serde_json::json!(["Preset 1", 42, "Preset 2", "Preset 3"]),
        );
        state.settings.values.set(
            theme_preset_key("Preset 2"),
            serde_json::json!({ "name": "bad", "colors": 7 }),
        );
        state.settings.values.set(
            theme_preset_key("Preset 3"),
            serde_json::json!("not a pack"),
        );
        let mut selector = valid.clone();
        selector.colors.insert("bg".to_owned(), ".cls".to_owned());
        state.settings.values.set(
            theme_preset_key("Preset 4"),
            serde_json::to_value(&selector).expect("serialize selector pack"),
        );
        let orphan = sample_pack("orphan");
        state.settings.values.set(
            theme_preset_key("Preset 5"),
            serde_json::to_value(&orphan).expect("serialize orphan pack"),
        );

        assert_eq!(
            state.settings.list_theme_presets(),
            vec!["Preset 1".to_owned(), "Preset 5".to_owned()],
            "index order first, then prefix orphans; invalid packs excluded"
        );
        assert_eq!(state.settings.load_theme_preset("Preset 2"), None);
        assert_eq!(state.settings.load_theme_preset("Preset 3"), None);
        assert_eq!(state.settings.load_theme_preset("Preset 4"), None);
        assert!(!state.settings.apply_theme_preset("Preset 2"));
        assert_eq!(
            state.settings.theme_status.as_deref(),
            Some("preset Preset 2 missing or invalid")
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F67: deleting a preset removes both the dedicated key and the index entry, persists across
    /// a restart, and invalid save input (blank name / selector-like colour) never reaches the
    /// store.
    #[test]
    fn theme_presets_delete_persists_and_save_rejects_invalid_input() {
        let scratch = crate::test_support::scratch("preset-delete");
        let (mut state, paths) = preset_state(&scratch);
        assert!(
            state
                .settings
                .save_theme_preset("Preset 1", &sample_pack("kept"))
        );
        assert!(
            state
                .settings
                .save_theme_preset("Preset 2", &sample_pack("other"))
        );

        assert!(state.settings.delete_theme_preset("Preset 1"));
        assert_eq!(
            state.settings.list_theme_presets(),
            vec!["Preset 2".to_owned()]
        );
        assert_eq!(state.settings.load_theme_preset("Preset 1"), None);
        assert!(
            !state
                .settings
                .values
                .values
                .contains_key(&theme_preset_key("Preset 1"))
        );
        assert_eq!(
            state
                .settings
                .values
                .get(THEME_PRESET_NAMES_KEY, &serde_json::json!([])),
            serde_json::json!(["Preset 2"])
        );

        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        assert_eq!(
            reloaded.settings.list_theme_presets(),
            vec!["Preset 2".to_owned()],
            "a restart must not resurrect the deleted slot"
        );

        let mut bad = sample_pack("bad");
        bad.colors.insert("bg".to_owned(), ".selector".to_owned());
        assert!(!state.settings.save_theme_preset("   ", &sample_pack("x")));
        assert!(!state.settings.save_theme_preset("Preset 3", &bad));
        assert_eq!(
            state.settings.list_theme_presets(),
            vec!["Preset 2".to_owned()],
            "rejected saves leave the library unchanged"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F64 UI: the port draft parser accepts the dynamic spellings and the full `1..=65535`
    /// range, and rejects everything else before it can reach the settings store.
    #[test]
    fn api_port_draft_parses_dynamic_and_full_range_only() {
        // Dynamic spellings all map to 0 (OS-assigned), matching api.rs::api_port_from_value.
        for raw in ["", "   ", "dynamic", "DYNAMIC", "  Dynamic  ", "0", " 0 "] {
            assert_eq!(parse_api_port(raw), Ok(0), "dynamic draft {raw:?}");
        }
        assert_eq!(parse_api_port("1"), Ok(1));
        assert_eq!(parse_api_port("8080"), Ok(8080));
        assert_eq!(parse_api_port("65535"), Ok(u16::MAX));
        for raw in [
            "65536",
            "70000",
            "999999999999999999999",
            "-1",
            "1.5",
            "12abc",
            "abc",
            "0x50",
        ] {
            assert_eq!(parse_api_port(raw), Err(()), "invalid draft {raw:?}");
        }
        // The display form is the exact inverse of the accepted values.
        assert_eq!(api_port_display(0), "dynamic");
        assert_eq!(api_port_display(8080), "8080");
        assert_eq!(parse_api_port(&api_port_display(65535)), Ok(65535));
    }

    /// F64 UI: the status line reflects only the *store* view of the token (never its value) and
    /// the normalized port, so it cannot leak a secret or imply the env override is known.
    #[test]
    fn api_settings_status_line_never_leaks_the_token_value() {
        assert_eq!(
            api_settings_status_line(true, 8080),
            "token: configured (value hidden), port: 8080"
        );
        assert_eq!(
            api_settings_status_line(false, 0),
            "token: not set in store, port: dynamic (OS-assigned)"
        );
        // No branch includes a token string — the function takes only a bool.
        assert!(!api_settings_status_line(true, 1).contains("secret"));
        assert_eq!(
            api_port_invalid_message("70000"),
            "API port invalid (\"70000\"); use 1..=65535, 0 or dynamic"
        );
    }

    /// F64 UI: the token setter writes the dedicated camelCase key byte-for-byte under the
    /// preview root, and a blank draft removes the key entirely. The released config is never
    /// touched (ADR-06), and the outcome is reported through `last_action`.
    #[test]
    fn set_api_token_persists_under_preview_root_and_blank_clears() {
        let scratch = crate::test_support::scratch("api-token-state");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = clipboard_core::Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );

        let released_conf = paths.existing_config_file();
        std::fs::create_dir_all(released_conf.parent().unwrap()).expect("create released conf dir");
        let released_bytes = br#"{ "general": { "theme": "dark" } }"#;
        std::fs::write(&released_conf, released_bytes).expect("write released conf");

        // A spaced secret is stored byte-for-byte, not trimmed (bearer_token decodes it the same).
        state.set_api_token("  spaced-secret  ");
        assert!(state.api_token_configured());
        assert_eq!(
            state
                .settings
                .values
                .get(API_TOKEN_KEY, &serde_json::Value::Null),
            serde_json::json!("  spaced-secret  ")
        );
        assert_eq!(
            state.last_action.as_deref(),
            Some("API token saved; restart required")
        );
        let settings_path = paths.data_root().join("conf").join("settings.json");
        assert!(settings_path.is_file(), "atomic save under preview root");
        assert!(!settings_path.with_extension("json.tmp").exists());
        assert_eq!(
            std::fs::read(&released_conf).expect("read released conf"),
            released_bytes,
            "ADR-06: the released config was not written"
        );

        // Blank clears the key and reports the same restart-required outcome.
        state.set_api_token("   ");
        assert!(!state.api_token_configured());
        assert!(
            !state.settings.values.values.contains_key(API_TOKEN_KEY),
            "blank removes the dedicated key"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F64 UI: the port setter persists `1..=65535` as a JSON number, removes the key on `0`
    /// (dynamic), round-trips through a fresh State reload, and never touches the released config.
    #[test]
    fn set_api_port_persists_valid_and_dynamic_clears_across_reload() {
        let scratch = crate::test_support::scratch("api-port-state");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = clipboard_core::Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );

        let released_conf = paths.existing_config_file();
        std::fs::create_dir_all(released_conf.parent().unwrap()).expect("create released conf dir");
        let released_bytes = br#"{ "general": { "theme": "dark" } }"#;
        std::fs::write(&released_conf, released_bytes).expect("write released conf");

        state.set_api_port(8080);
        assert_eq!(state.api_port(), 8080);
        assert_eq!(
            state
                .settings
                .values
                .get(API_PORT_KEY, &serde_json::json!(0)),
            serde_json::json!(8080)
        );
        assert_eq!(
            state.last_action.as_deref(),
            Some("API port saved; restart required")
        );

        // Simulate a restart: a fresh State re-reading the validated preview store.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        assert_eq!(reloaded.api_port(), 8080, "fixed port survives a restart");

        // Dynamic removes the key; a reload sees 0 (OS-assigned).
        reloaded.set_api_port(0);
        assert_eq!(reloaded.api_port(), 0);
        assert!(
            !reloaded.settings.values.values.contains_key(API_PORT_KEY),
            "dynamic removes the dedicated port key"
        );
        let mut again = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        again.settings.load();
        assert_eq!(again.api_port(), 0, "dynamic survives a restart");
        assert_eq!(
            std::fs::read(&released_conf).expect("read released conf"),
            released_bytes,
            "ADR-06: the released config was not written"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F25 UI: the four form drafts start empty, the condition setter seeds source/kind without
    /// touching pattern/tag, re-entry preserves typing, and clear resets every draft.
    #[test]
    fn auto_tag_rule_drafts_start_empty_seed_and_clear() {
        let mut state = State::placeholder_init();
        for draft in [
            &state.auto_tag_pattern_draft,
            &state.auto_tag_tag_draft,
            &state.auto_tag_source_draft,
            &state.auto_tag_kind_draft,
        ] {
            assert!(draft.active_id().is_none(), "draft starts closed");
            assert!(draft.editor.text.is_empty(), "draft starts empty");
        }

        state.set_auto_tag_condition_draft("Notepad", "text");
        assert_eq!(state.auto_tag_source_draft.editor.text, "Notepad");
        assert_eq!(state.auto_tag_kind_draft.editor.text, "text");
        assert_eq!(
            state.auto_tag_source_draft.active_id(),
            Some("auto-tag-source")
        );
        assert_eq!(state.auto_tag_kind_draft.active_id(), Some("auto-tag-kind"));
        assert!(state.auto_tag_pattern_draft.editor.text.is_empty());

        // Re-entry preserves in-progress typing (`preserve_if_same_id = true`).
        state.auto_tag_source_draft.editor = TextEdit::new("Notepad++");
        state.set_auto_tag_condition_draft("Notepad", "text");
        assert_eq!(state.auto_tag_source_draft.editor.text, "Notepad++");

        state.clear_auto_tag_rule_drafts();
        for draft in [
            &state.auto_tag_pattern_draft,
            &state.auto_tag_tag_draft,
            &state.auto_tag_source_draft,
            &state.auto_tag_kind_draft,
        ] {
            assert!(draft.active_id().is_none(), "draft closed after clear");
            assert!(draft.editor.text.is_empty(), "draft emptied after clear");
        }
    }

    /// F25 UI: normalization maps blank source/kind to wildcards, trims source and lowercases kind
    /// (storage kinds are lowercase in the codec), and keeps a non-blank source verbatim.
    #[test]
    fn auto_tag_condition_normalization_blank_is_wildcard() {
        assert_eq!(
            State::normalize_auto_tag_condition("  ", "  "),
            (None, None)
        );
        assert_eq!(
            State::normalize_auto_tag_condition("  NotePad  ", " TEXT "),
            (Some("NotePad".to_owned()), Some("text".to_owned()))
        );
        assert_eq!(
            State::normalize_auto_tag_condition("Chrome", ""),
            (Some("Chrome".to_owned()), None)
        );
    }

    /// F25 UI: conditioned rule round-trips through the release-shaped key and the preview mirror,
    /// survives a reload, and keeps both conditions. A blank-condition rule stays a three-key
    /// object in the JSON (backward compatible with saved settings).
    #[test]
    fn auto_tag_rule_with_conditions_round_trips_through_codec() {
        let scratch = crate::test_support::scratch("auto-tag-ui-conditions");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );

        assert!(state.add_auto_tag_rule_with_conditions(
            "TODO",
            "notepad-task",
            MatchKind::Contains,
            Some("Notepad".to_owned()),
            Some("text".to_owned()),
        ));
        assert_eq!(state.last_action.as_deref(), Some("auto-tag rule added"));
        let rules = state.load_auto_tag_rules();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].source_app.as_deref(), Some("Notepad"));
        assert_eq!(rules[0].content_kind.as_deref(), Some("text"));

        // Both keys carry the full five-field shape.
        for key in ["tags.autoTagRules", "tags.autoTagRulesPreview"] {
            let value = state.settings.values.values.get(key).expect("key written");
            assert_eq!(value[0]["sourceApp"], serde_json::json!("Notepad"));
            assert_eq!(value[0]["contentKind"], serde_json::json!("text"));
        }

        // Reload from disk: the preview mirror survives validate_store.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        let reloaded_rules = reloaded.load_auto_tag_rules();
        assert_eq!(reloaded_rules, rules, "conditions survive a restart");

        // A wildcard rule emits only the original three keys.
        assert!(state.add_auto_tag_rule_with_conditions(
            "https://",
            "link",
            MatchKind::Contains,
            None,
            None
        ));
        let value = state
            .settings
            .values
            .values
            .get("tags.autoTagRulesPreview")
            .expect("mirror key");
        assert_eq!(
            value[1].as_object().expect("rule object").len(),
            3,
            "wildcard rule keeps the original three-key shape"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F25 UI: the Add-from-drafts path builds the rule from the four drafts, honours the
    /// `regex:` pattern prefix, rejects blank pattern/tag without writing, and clears on success.
    #[test]
    fn auto_tag_rule_from_drafts_adds_and_clears() {
        let scratch = crate::test_support::scratch("auto-tag-ui-drafts");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );

        // Blank drafts are refused with no write.
        assert!(!state.add_auto_tag_rule_from_drafts());
        assert!(state.load_auto_tag_rules().is_empty());
        assert_eq!(
            state.last_action.as_deref(),
            Some("auto-tag rule needs a pattern and tag")
        );

        state.auto_tag_pattern_draft.editor = TextEdit::new("  regex:TODO|FIXME  ");
        state.auto_tag_tag_draft.editor = TextEdit::new("  urgent  ");
        state.set_auto_tag_condition_draft(" Notepad ", "TEXT");

        assert!(state.add_auto_tag_rule_from_drafts());
        let rules = state.load_auto_tag_rules();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].pattern, "TODO|FIXME");
        assert_eq!(rules[0].tag, "urgent");
        assert_eq!(rules[0].kind, MatchKind::Regex);
        assert_eq!(rules[0].source_app.as_deref(), Some("Notepad"));
        assert_eq!(rules[0].content_kind.as_deref(), Some("text"));
        // Drafts cleared after success.
        assert!(state.auto_tag_pattern_draft.editor.text.is_empty());
        assert!(state.auto_tag_source_draft.active_id().is_none());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F44: the setter writes the same field the capture gate reads (`write.rs:725`) and persists
    /// under a dedicated key that survives `validate_store`. A fresh state over the same root sees
    /// the added pattern on the very first capture, without any extra load call.
    #[test]
    fn ignored_apps_setter_round_trips_and_persists_across_restart() {
        use crate::test_support;
        let scratch = test_support::scratch("ignored-apps-persist");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );

        let default_count = state.ignored_apps().len();
        assert_eq!(default_count, 9, "seeded password-manager defaults");
        assert!(state.is_app_ignored("1Password"));
        assert!(!state.is_app_ignored("Notepad"));

        // Add through the setter funnel; the in-memory list and the store both change.
        assert!(state.add_ignored_app("  MyPasswordVault  "));
        assert_eq!(state.ignored_apps().len(), default_count + 1);
        assert_eq!(state.ignored_apps().last().unwrap(), "MyPasswordVault");
        assert!(state.is_app_ignored("MyPasswordVault"));
        assert!(state.is_app_ignored(r"C:\Tools\MyPasswordVault.exe"));
        assert!(
            state.settings.values.values.contains_key(IGNORED_APPS_KEY),
            "dedicated key written"
        );

        // Blank and duplicate (case/path-normalized) additions are inert.
        assert!(!state.add_ignored_app("   "));
        assert!(!state.add_ignored_app("mypasswordvault.exe"));
        assert_eq!(state.ignored_apps().len(), default_count + 1);

        // A fresh State hydrates the list from disk at construction — no explicit load needed.
        let reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        assert_eq!(reloaded.ignored_apps().len(), default_count + 1);
        assert!(
            reloaded
                .ignored_apps()
                .iter()
                .any(|app| app == "MyPasswordVault")
        );
        assert!(reloaded.is_app_ignored("MyPasswordVault"));

        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F44: a whole-list replace (`set_ignored_apps`) and a name-based removal both persist and
    /// immediately affect the capture gate's predicate.
    #[test]
    fn ignored_apps_set_and_remove_round_trip() {
        use crate::test_support;
        let scratch = test_support::scratch("ignored-apps-set-remove");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );

        // Whole-list replace: an explicit "ignore nothing" list is a valid user choice.
        state.set_ignored_apps(Vec::new());
        assert!(state.ignored_apps().is_empty());
        assert!(!state.is_app_ignored("1Password"));
        assert_eq!(
            state.settings.values.values.get(IGNORED_APPS_KEY),
            Some(&serde_json::Value::Array(Vec::new()))
        );

        state.set_ignored_apps(vec!["OnlyApp".to_owned()]);
        assert_eq!(state.ignored_apps(), &["OnlyApp".to_owned()]);
        assert!(state.is_app_ignored("onlyapp.exe"));
        assert!(!state.is_app_ignored("1Password"));

        assert!(state.remove_ignored_app_by_name(" onlyapp.exe "));
        assert!(state.ignored_apps().is_empty());
        assert!(!state.remove_ignored_app(0), "out-of-range index is inert");
        assert!(!state.remove_ignored_app_by_name("OnlyApp"), "already gone");

        // Non-array stored value is a corrupt hand-edit and must not wipe the seeded defaults.
        state
            .settings
            .values
            .set(IGNORED_APPS_KEY, serde_json::json!("corrupt"));
        state.load_ignored_apps();
        assert!(
            state.ignored_apps().is_empty(),
            "non-array value is ignored; list stays as last authored"
        );

        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F44: startup hydration reads the settings file directly, so a persisted list is active
    /// before `SettingsState::load` runs in `app::setup`.
    #[test]
    fn ignored_apps_hydrate_from_disk_at_startup() {
        use crate::test_support;
        let scratch = test_support::scratch("ignored-apps-hydrate");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        assert!(state.add_ignored_app("VaultOne"));
        assert!(state.add_ignored_app("VaultTwo"));

        // `State::new` on the same root hydrates from disk without a settings.load() call.
        let fresh = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        assert_eq!(fresh.ignored_apps().len(), 11);
        assert!(fresh.is_app_ignored("VaultOne"));
        assert!(fresh.is_app_ignored("VaultTwo"));

        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F44: adding a pattern through the setter makes the capture gate reject that exact source,
    /// proving the edit UI is wired to the real filter rather than a decorative list.
    #[test]
    fn capture_filter_honours_user_added_ignored_app() {
        use crate::test_support;
        let scratch = test_support::scratch("ignored-apps-capture-filter");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.use_preview = true;
        state.refresh();
        assert!(state.rows.is_empty(), "preview store starts empty");

        // Before the addition the source is captured.
        state
            .run_capture_with_source("VaultApp")
            .expect("not ignored yet");
        assert_eq!(state.rows.len(), 1);
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured"))
        );

        // Add the pattern via the same funnel the UI's Add button calls.
        assert!(state.add_ignored_app("VaultApp"));
        state
            .run_capture_with_source("VaultApp")
            .expect("ignored source is not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: VaultApp")
        );
        assert_eq!(state.rows.len(), 1, "ignored capture wrote nothing");

        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// ADR-06: an explicit override collapsing the preview root onto the released root must make
    /// every settings write fail closed — before `create_dir_all` or any temp-file write — so no
    /// `<released root>/conf/settings.json` (or `.json.tmp`) is left behind. Mirrors the round-86
    /// DB write gate; the fixture uses an isolated scratch root, never the real released dir.
    #[test]
    fn collapsed_root_refuses_settings_save_and_creates_no_file() {
        use crate::test_support;
        let scratch = test_support::scratch("collapsed-root-settings-save");
        // Both roots resolve to the same directory: `writable_ok()` is false.
        let collapsed = Paths::resolve(Some(scratch.clone()), Some(scratch.clone()));
        assert!(
            !collapsed.writable_ok(),
            "roots must collapse in this fixture"
        );
        let state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &collapsed,
        );
        assert!(
            !state.settings.writable_ok,
            "SettingsState inherited the collapse decision"
        );
        // The settings path would resolve under the released root if the gate were missed.
        let settings_path = scratch.join("conf").join("settings.json");
        assert!(
            !settings_path.exists(),
            "fixture starts with no settings file"
        );

        let error = state.settings.save().expect_err("save must fail closed");
        assert_eq!(
            error,
            "preview data root collapses into the released data root; refusing settings writes (ADR-06)",
            "error string matches the round-86 data-write gate"
        );
        assert!(
            !settings_path.exists() && !settings_path.with_extension("json.tmp").exists(),
            "no settings file or temp file was created under the collapsed root"
        );
        assert!(
            !scratch.join("conf").exists(),
            "no conf directory was created either"
        );

        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// ADR-06 zero regression: a legitimately distinct preview root keeps settings writes working
    /// exactly as before — the gate only refuses a collapse, it does not change normal persistence.
    #[test]
    fn distinct_root_still_saves_settings_without_regression() {
        use crate::test_support;
        let scratch = test_support::scratch("distinct-root-settings-save");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        assert!(
            paths.writable_ok(),
            "roots must be distinct in this fixture"
        );
        let state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        assert!(state.settings.writable_ok, "SettingsState is writable");

        state.settings.save().expect("normal-root save succeeds");
        let settings_path = data_root.join("conf").join("settings.json");
        assert!(
            settings_path.is_file(),
            "settings file landed under preview root"
        );
        assert!(
            !settings_path.with_extension("json.tmp").exists(),
            "no temp file left"
        );

        let _ = std::fs::remove_dir_all(&scratch);
    }
}
