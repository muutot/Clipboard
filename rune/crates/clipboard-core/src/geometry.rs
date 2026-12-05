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
        for area in areas {
            if area.width == 0 || area.height == 0 {
                continue;
            }
            if visible_fraction(rect, *area) >= MIN_VISIBLE_FRACTION {
                return rect;
            }
            // Clamp the top-left into the area, leaving enough room for the window when the
            // monitor can hold it.
            let max_x = area.x + area.width as i32 - MIN_WIDTH as i32;
            let max_y = area.y + area.height as i32 - MIN_HEIGHT as i32;
            rect.x = rect
                .x
                .clamp(area.x, if max_x > area.x { max_x } else { area.x });
            rect.y = rect
                .y
                .clamp(area.y, if max_y > area.y { max_y } else { area.y });
            return rect;
        }
        rect
    }
}

/// Percentage (0–100) of `rect` that intersects `area`.
fn visible_fraction(rect: WindowRect, area: WorkArea) -> i64 {
    let left = rect.x.max(area.x);
    let top = rect.y.max(area.y);
    let right = (rect.x + rect.width as i32).min(area.x + area.width as i32);
    let bottom = (rect.y + rect.height as i32).min(area.y + area.height as i32);
    if right <= left || bottom <= top {
        return 0;
    }
    let visible = (right as i64 - left as i64) * (bottom as i64 - top as i64);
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
