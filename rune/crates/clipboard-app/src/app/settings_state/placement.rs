//! Pure float-panel placement domain: storage codec, work-area clamp and persistence readers.
//!
//! Mechanically extracted from `super::settings_state` (zero behaviour change).
//! The parent module re-exports every item so existing call sites stay untouched.

use clipboard_core::geometry::WorkArea;
use clipboard_core::settings::SettingsStore;
use rune::WindowPlacement;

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
