//! Window geometry validation for M4 (window-position restore).
//!
//! The released build saves outer bounds as `(x, y, width, height)` and clamps them to the work
//! area before restoring (`src-tauri/src/geometry.rs`). The preview must do the same, otherwise a
//! restored window can land off-screen after a monitor change. This module is pure: the caller
//! supplies the work areas, so it is testable without a desktop session.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// The released build's `minWidth`/`minHeight` (`src-tauri/tauri.conf.json`).
pub const MIN_WIDTH: u32 = 730;
pub const MIN_HEIGHT: u32 = 500;

/// How much of a restored window must remain on a work area to treat it as usable.
/// Mirrors the released build's "mostly visible" rule.
const MIN_VISIBLE_FRACTION: i64 = 50;

impl WindowRect {
    pub fn from_config(
        x: Option<i32>,
        y: Option<i32>,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Option<Self> {
        Some(Self {
            x: x?,
            y: y?,
            width: width?.max(MIN_WIDTH),
            height: height?.max(MIN_HEIGHT),
        })
    }

    /// Returns a bounds-safe rect. With no work areas the input is returned with only the
    /// minimum-size clamp applied; with work areas a rect that is mostly outside every area is
    /// clamped into the first area so it cannot disappear.
    pub fn clamped_to(self, areas: &[WorkArea]) -> Self {
        let mut rect = self;
        rect.width = rect.width.clamp(MIN_WIDTH, u32::MAX);
        rect.height = rect.height.clamp(MIN_HEIGHT, u32::MAX);
        // First pass: if the window is mostly visible on ANY monitor, leave it where the user put
        // it. Checking area-by-area and clamping on the first miss would drag a window that lives
        // on the second monitor back to the first — the classic multi-monitor restore bug.
        if areas.iter().any(|area| {
            area.width > 0
                && area.height > 0
                && visible_fraction(rect, *area) >= MIN_VISIBLE_FRACTION
        }) {
            return rect;
        }
        // Second pass: no usable monitor, so clamp into the one with the greatest overlap (the
        // monitor the user most likely meant) rather than blindly the first in the OS list.
        let best = areas
            .iter()
            .filter(|area| area.width > 0 && area.height > 0)
            .max_by_key(|area| visible_fraction(rect, **area));
        if let Some(area) = best {
            // Bounds-safe restore: keep the *whole* window inside the target monitor. The upper
            // bound uses the actual saved size, not MIN_WIDTH/MIN_HEIGHT — a 800x600 window on a
            // 1920x1080 area must not end up at y=580 where its bottom edge is off-screen.
            // i64 intermediates avoid overflow when an OS reports extreme coordinates; a screen
            // too small for the window falls back to the area origin.
            let max_x = area.x as i64 + (area.width as i64 - rect.width as i64).max(0);
            let max_y = area.y as i64 + (area.height as i64 - rect.height as i64).max(0);
            rect.x = (rect.x as i64).clamp(area.x as i64, max_x) as i32;
            rect.y = (rect.y as i64).clamp(area.y as i64, max_y) as i32;
        }
        rect
    }
}

/// Percentage (0–100) of `rect` that intersects `area`.
fn visible_fraction(rect: WindowRect, area: WorkArea) -> i64 {
    let left = (rect.x as i64).max(area.x as i64);
    let top = (rect.y as i64).max(area.y as i64);
    let right = (rect.x as i64 + rect.width as i64).min(area.x as i64 + area.width as i64);
    let bottom = (rect.y as i64 + rect.height as i64).min(area.y as i64 + area.height as i64);
    if right <= left || bottom <= top {
        return 0;
    }
    let visible = (right - left) * (bottom - top);
    let total = rect.width as i64 * rect.height as i64;
    if total <= 0 {
        return 0;
    }
    (visible * 100) / total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_without_all_four_values_is_not_restorable() {
        assert_eq!(
            WindowRect::from_config(Some(1), Some(2), Some(800), Some(600)),
            Some(WindowRect {
                x: 1,
                y: 2,
                width: 800,
                height: 600,
            })
        );
        assert_eq!(
            WindowRect::from_config(None, Some(2), Some(800), Some(600)),
            None
        );
        assert_eq!(WindowRect::from_config(Some(1), Some(2), None, None), None);
    }

    #[test]
    fn undersized_saved_bounds_are_raised_to_the_window_minimum() {
        let rect = WindowRect::from_config(Some(10), Some(10), Some(400), Some(200)).expect("rect");
        assert_eq!(rect.width, MIN_WIDTH);
        assert_eq!(rect.height, MIN_HEIGHT);
    }

    #[test]
    fn a_window_mostly_on_a_second_monitor_stays_there() {
        // Primary is 1920x1080 at origin; secondary is 1920x1080 to its right. A window at x=2100
        // is entirely on the second monitor. The old first-miss clamp dragged it to x=1190.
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
        let rect = WindowRect {
            x: 2100,
            y: 100,
            width: 800,
            height: 600,
        };
        assert_eq!(
            rect.clamped_to(&[primary, secondary]),
            rect,
            "the first area being a miss must not decide the result"
        );
        // Order must not matter: the same rect stays put if the OS reports the secondary first.
        assert_eq!(rect.clamped_to(&[secondary, primary]), rect);
    }

    #[test]
    fn an_offscreen_window_clamps_into_the_closest_monitor() {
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
        // Mostly on the second monitor but slightly below it: clamp into the second, not the first.
        let rect = WindowRect {
            x: 2500,
            y: 900,
            width: 800,
            height: 600,
        };
        let clamped = rect.clamped_to(&[primary, secondary]);
        assert!(
            clamped.x >= secondary.x,
            "clamped into the closer monitor: {clamped:?}"
        );
        assert!(clamped.y + clamped.height as i32 <= secondary.y + secondary.height as i32);
    }

    #[test]
    fn a_mostly_visible_rect_is_left_alone() {
        let rect = WindowRect {
            x: 100,
            y: 100,
            width: 800,
            height: 600,
        };
        let area = WorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(rect.clamped_to(&[area]), rect);
    }

    #[test]
    fn an_offscreen_rect_is_clamped_into_the_first_work_area() {
        let rect = WindowRect {
            x: 5000,
            y: 5000,
            width: 800,
            height: 600,
        };
        let area = WorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let clamped = rect.clamped_to(&[area]);
        assert!(clamped.x <= area.x + area.width as i32 - MIN_WIDTH as i32);
        assert!(clamped.y <= area.y + area.height as i32 - MIN_HEIGHT as i32);
        assert_eq!(clamped.width, 800);
        assert_eq!(clamped.height, 600);
    }

    #[test]
    fn with_no_work_areas_only_the_size_floor_applies() {
        let rect = WindowRect {
            x: -500,
            y: -500,
            width: 10,
            height: 10,
        };
        let clamped = rect.clamped_to(&[]);
        assert_eq!(clamped.x, -500);
        assert_eq!(clamped.width, MIN_WIDTH);
    }
}
