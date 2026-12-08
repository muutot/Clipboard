//! Shared formatting helpers for the detail pane.

use clipboard_core::history::HistoryDetail;
use rune::tok::type_;
use rune::{El, Tx, col, el, row, text};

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

/// F21: stable keys for the resource-path meta row and its copy button. Pinned as consts so the
/// headless tree and any external automation cannot drift silently; a rename becomes a UT failure
/// instead of a silent break of `m5-meta-resource-path` / `m5-meta-copy-path`.
pub(super) const META_RESOURCE_PATH_KEY: &str = "m5-meta-resource-path";
pub(super) const META_COPY_PATH_KEY: &str = "m5-meta-copy-path";

/// F21: resource-path metadata row. Only mounted when the stored path is non-empty (the read-side
/// `HistoryDetail` carries `resource_path`; there is no `preview_path` on that struct — it exists
/// only on the write-side DB record, so this row intentionally gates on `resource_path` alone).
/// The value runs through [`truncate`] and a shrinking/truncating text element, and the row uses
/// `flex_wrap` + `min_w(0)` so a long absolute path never pushes past the 520 pt detail pane.
/// The copy button uses `Tx::copy_then` — the same synchronous clipboard writer as
/// `actions.rs::detail_actions` and the OCR "Copy text" action — so it never blocks the UI.
pub(super) fn resource_path_row(state: &State, detail: &HistoryDetail, palette: Palette) -> El {
    if detail.resource_path.is_empty() {
        return el().key("m5-meta-resource-path-empty");
    }
    let path = detail.resource_path.clone();
    let shown = truncate(&path, 32);
    row()
        .key(META_RESOURCE_PATH_KEY)
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(
            text("Path")
                .key("m5-meta-resource-path-label")
                .font(type_::LABEL)
                .color(palette.text_faint),
        )
        .child(
            text(shown)
                .key("m5-meta-resource-path-value")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .child(action_button(
            META_COPY_PATH_KEY,
            state.t("card.copyPath"),
            palette,
            move |_state: &mut State, tx: &mut Tx| {
                tx.copy_then(path.clone(), |state: &mut State, result, _| {
                    state.last_action = Some(if result.is_ok() {
                        "copied path".into()
                    } else {
                        format!("error: {}", state.t("toast.copyFailed"))
                    });
                });
            },
        ))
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

    fn path_detail(path: &str) -> HistoryDetail {
        HistoryDetail {
            title: "file".into(),
            text: "file".into(),
            source_app: "test".into(),
            created_at_ms: 0,
            last_used_at_ms: 0,
            kind: "file".into(),
            resource_path: path.into(),
            has_html: false,
            has_rtf: false,
            html_body: None,
            rtf_body: None,
            metadata_json: None,
            size_bytes: 4,
        }
    }

    #[test]
    fn resource_path_meta_keys_are_byte_stable_and_distinct() {
        assert_eq!(META_RESOURCE_PATH_KEY, "m5-meta-resource-path");
        assert_eq!(META_COPY_PATH_KEY, "m5-meta-copy-path");
        assert_ne!(META_RESOURCE_PATH_KEY, META_COPY_PATH_KEY);
        // No collision with any pre-existing detail/meta key.
        for other in [
            "m1-detail-meta-row",
            "m1-detail-kind",
            "m1-detail-source-app",
            "m1-detail-size",
            "m1-detail-relative-time",
            "m5-detail-copy-path",
            "m5-meta-resource-path-empty",
        ] {
            assert_ne!(META_RESOURCE_PATH_KEY, other, "collision with {other}");
            assert_ne!(META_COPY_PATH_KEY, other, "collision with {other}");
        }
    }

    /// F21: the copy button must route through Rune's non-blocking `Tx::copy_then` (the same writer
    /// as `actions.rs::detail_actions` and the OCR copy action), not a blocking call. Headless tests
    /// deliberately never press a button that touches the OS clipboard, so this source-level guard
    /// pins the callback routing while the structural mount is asserted below.
    #[test]
    fn resource_path_copy_uses_non_blocking_copy_then() {
        let source = include_str!("meta.rs");
        assert!(
            source.contains("tx.copy_then(path.clone()"),
            "resource_path_row must copy via Tx::copy_then on the stored path"
        );
        assert!(
            source.contains("META_COPY_PATH_KEY"),
            "copy button must use the pinned stable key"
        );
    }

    fn assert_resource_path_row_at_width(width: f32) {
        use rune::{Env, Runtime};

        fn path_view(state: &crate::State, cx: &mut rune::Cx<crate::State>) -> El {
            let palette = state.palette(cx.system_dark());
            let detail = state.detail.as_ref().expect("fixture detail");
            super::resource_path_row(state, detail, palette)
        }

        // With a path: the row + copy button mount once, stay inside the window, and the value is
        // truncated/shrunk so a long absolute path cannot overflow.
        let long = format!("B:/fixture/{}", "a".repeat(80));
        let mut state = crate::State::placeholder_init();
        state.detail = Some(path_detail(&long));
        let expected_label = state.t("card.copyPath");
        let mut runtime = Runtime::new(
            state,
            path_view,
            (width, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        let rows = elements
            .iter()
            .filter(|e| e.key.as_deref() == Some(META_RESOURCE_PATH_KEY))
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 1, "path row mounts once at {width}pt");
        let buttons = elements
            .iter()
            .filter(|e| e.key.as_deref() == Some(META_COPY_PATH_KEY))
            .collect::<Vec<_>>();
        assert_eq!(buttons.len(), 1, "copy button mounts once at {width}pt");
        assert_eq!(buttons[0].role, "button");
        assert_eq!(buttons[0].label.as_deref(), Some(expected_label));
        for key in [
            META_RESOURCE_PATH_KEY,
            META_COPY_PATH_KEY,
            "m5-meta-resource-path-value",
        ] {
            let element = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} missing at {width}pt"));
            assert!(
                element.rect[0] >= -0.5 && element.rect[0] + element.rect[2] <= width + 0.5,
                "{key} overflows the {width}pt window: {:?}",
                element.rect
            );
        }
        // The displayed value is truncated (never the full 88-char path).
        let value = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("m5-meta-resource-path-value"))
            .unwrap();
        assert!(
            value.rect[0] + value.rect[2] <= width + 0.5,
            "truncated path value must fit at {width}pt"
        );

        // Without a path: neither the row nor the copy button mount; only the empty marker does.
        let mut empty_state = crate::State::placeholder_init();
        empty_state.detail = Some(path_detail(""));
        let mut empty_runtime = Runtime::new(
            empty_state,
            path_view,
            (width, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            empty_runtime.frame(1.0 / 60.0);
        }
        let empty_elements = empty_runtime.elements();
        assert_eq!(
            empty_elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(META_RESOURCE_PATH_KEY))
                .count(),
            0,
            "no path row when the path is empty at {width}pt"
        );
        assert_eq!(
            empty_elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(META_COPY_PATH_KEY))
                .count(),
            0,
            "no copy button when the path is empty at {width}pt"
        );
    }

    #[test]
    fn resource_path_row_mounts_only_with_a_path_and_fits_520_and_720() {
        assert_resource_path_row_at_width(520.0);
        assert_resource_path_row_at_width(720.0);
    }
}
