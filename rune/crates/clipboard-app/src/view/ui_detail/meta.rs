//! Shared formatting helpers for the detail pane.

use rune::{El, Tx, col, el};

use crate::State;
use crate::palette::Palette;

use super::presentation::action_button;

/// Image preview plus the F18 fullscreen entry. The 180pt preview box keeps its exact
/// `m5-image-preview` key; the new button lives in a sibling row so no existing headless
/// assertion changes. `action_button` shares the detail-pane chip language and its
/// `min_w(0)+shrink()+truncate()` keeps the 520pt pane inside the window.
pub(super) fn image_preview(state: &State, palette: Palette) -> El {
    let image = match &state.media.preview_image {
        Some(image) => image,
        None => return el().key("m5-image-empty"),
    };
    col()
        .key("m5-image-preview-wrap")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(
            el().key("m5-image-preview")
                .w_full()
                .h(180.0)
                .radius(6.0)
                .role("img")
                .label("Image preview")
                .fill(palette.card_bg)
                .border(1.0, palette.border_subtle)
                .pixels_fit(image.pixels(), rune::SurfaceFit::Fit),
        )
        .child(action_button(
            "m5-image-fullscreen",
            "Fullscreen",
            palette,
            |state: &mut State, _: &mut Tx| {
                if state.media.preview_image.is_some() {
                    state.image_fullscreen = true;
                }
            },
        ))
}

pub(super) fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Keeps a long file name inside the 268 pt detail pane without relying on mid-word clipping.
pub(super) fn truncate(name: &str, limit: usize) -> String {
    if name.chars().count() <= limit {
        return name.to_owned();
    }
    let head: String = name.chars().take(limit.saturating_sub(1)).collect();
    format!("{head}…")
}

/// Compact relative time for the detail meta row (matches the released card's "2h ago" style).
pub(super) fn format_relative_time(now_ms: i64, then_ms: i64) -> String {
    // Legacy rows can carry 0 for a missing timestamp (COALESCE of NULL); showing "19751d ago"
    // would be misleading, so present it as unknown instead.
    if then_ms <= 0 {
        return "unknown".into();
    }
    let elapsed = (now_ms - then_ms).max(0);
    let minutes = elapsed / 60_000;
    if minutes < 1 {
        "just now".into()
    } else if minutes < 60 {
        format!("{minutes}m ago")
    } else if minutes < 1440 {
        format!("{}h ago", minutes / 60)
    } else {
        format!("{}d ago", minutes / 1440)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_time_is_compact_and_clamped() {
        let now = 1_700_000_000_000i64;
        assert_eq!(format_relative_time(now, now), "just now");
        assert_eq!(format_relative_time(now, now - 30_000), "just now");
        assert_eq!(format_relative_time(now, now - 5 * 60_000), "5m ago");
        assert_eq!(format_relative_time(now, now - 3 * 3_600_000), "3h ago");
        assert_eq!(format_relative_time(now, now - 2 * 86_400_000), "2d ago");
        assert_eq!(
            format_relative_time(now, now + 10_000),
            "just now",
            "future is clamped"
        );
        assert_eq!(
            format_relative_time(now, 0),
            "unknown",
            "legacy NULL timestamp"
        );
    }

    #[test]
    fn file_sizes_are_human_readable() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(2048), "2.0 KiB");
    }

    #[test]
    fn long_names_are_truncated_to_the_detail_pane() {
        assert_eq!(truncate("short.txt", 32), "short.txt");
        let long = "a".repeat(40);
        let clipped = truncate(&long, 32);
        assert_eq!(clipped.chars().count(), 32);
        assert!(clipped.ends_with('…'));
    }

    /// F18 Step ①: the fullscreen entry must mount exactly once (as a button, with the advertised
    /// caption) on a loaded image and keep the original `m5-image-preview` key. A 1×1 decoded
    /// handle keeps this structural — no file decode or OS clipboard access. Framed directly so
    /// the assertion does not depend on a selected detail row.
    fn assert_fullscreen_button_on_image() {
        use rune::{El, Env, Runtime};

        fn preview_view(state: &crate::State, cx: &mut rune::Cx<crate::State>) -> El {
            let palette = state.palette(cx.system_dark());
            super::image_preview(state, palette)
        }

        let mut state = crate::State::placeholder_init();
        let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
        state.media.preview_image = Some(cache.rgba(1, 1, vec![255u8; 4]));
        let mut runtime = Runtime::new(
            state,
            preview_view,
            (520.0, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();

        let button = elements
            .iter()
            .filter(|e| e.key.as_deref() == Some("m5-image-fullscreen"))
            .collect::<Vec<_>>();
        assert_eq!(button.len(), 1, "fullscreen button must mount exactly once");
        assert_eq!(button[0].role, "button", "entry stays a button");
        assert_eq!(button[0].label.as_deref(), Some("Fullscreen"));
        assert_eq!(
            elements
                .iter()
                .filter(|e| e.key.as_deref() == Some("m5-image-preview"))
                .count(),
            1,
            "original m5-image-preview key must survive"
        );
    }

    #[test]
    fn fullscreen_entry_key_is_stable_on_a_loaded_image() {
        assert_fullscreen_button_on_image();
    }
}
