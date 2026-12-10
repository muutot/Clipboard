//! Status bar and the toolbar theme quick-switch.
//!
//! Mechanically split out of `chrome.rs` (single-file <=800-line refactor). Every body is copied
//! verbatim; only visibility and cross-module `use` paths changed. The export captions are shared
//! from `super::export_filter` so the status line and the writer dispatch cannot disagree.

use rune::tok::type_;
use rune::{El, el, row, text};

use crate::State;
use crate::app::setup::now_ms;
use crate::palette::Palette;

use super::export_filter::{
    export_date_bounds_caption, export_date_drafts, export_filter_caption, export_filter_preset,
    export_format, export_output_file_name, resolve_export_bounds,
};
use crate::view::widgets::secondary_button;

/// Footer mirroring `StatusBar.svelte`: a small live dot + runtime label on the left, a flexible
/// status message in the middle, and the record count pinned to the right.
pub(in crate::view) fn status_bar(state: &State, palette: Palette) -> El {
    let (message, message_color) = if let Some(error) = &state.shortcut_status {
        (format!("Shortcut conflict: {error}"), palette.danger)
    } else if let Some(error) = &state.history_error {
        (format!("Database: {error}"), palette.danger)
    } else if let Some(action) = &state.last_action {
        (action.clone(), palette.success)
    } else {
        (
            // No exact released locale string for this shortcut hint; kept as an English literal.
            "↑↓ navigate · Enter copies · Esc hides".to_owned(),
            palette.text_muted,
        )
    };
    row()
        .key("m1-status")
        .w_full()
        // Released `StatusBar.svelte:25-38`: `min-height:34px; padding:7px 14px`. The old Rune
        // value was 32px with only the 14px horizontal insets; h(34)+py(7)+px(14) now pins both
        // axes. The 6x6 status dot below already matches the released `i` rule and stays untouched.
        .h(34.0)
        .px(14.0)
        .py(7.0)
        .gap(10.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
        .child(
            el().key("m1-status-dot")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(palette.success)
                .shadow(0.0, 4.0, palette.success.alpha(0.4)),
        )
        .child(
            text("Rune preview · core connected")
                .key("m1-status-runtime")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .shrink_by(0.6)
                .min_w(0.0)
                .truncate(),
        )
        // F59: stable key; always shows the currently selected format, filter preset, the exact
        // target path and the actually-applied date range (explicit input overrides the preset),
        // not just after an export. Shrinks/truncates so the 520pt detail breakpoint still fits.
        .child(
            text({
                let preset = export_filter_preset();
                let (from_draft, to_draft) = export_date_drafts();
                // An invalid draft cannot produce a range here: the Export click already reports
                // it in `last_action`; the status line simply shows no range rather than guessing.
                let bounds = resolve_export_bounds(preset, &from_draft, &to_draft, now_ms()).ok();
                let range = bounds
                    .and_then(export_date_bounds_caption)
                    .map(|caption| format!(" · {caption}"))
                    .unwrap_or_default();
                format!(
                    "Export: {} · {} → {}{}",
                    export_format().label(),
                    export_filter_caption(preset),
                    export_output_file_name(export_format()),
                    range
                )
            })
            .key("m1-status-export")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .shrink_by(0.0)
            .min_w(0.0)
            .truncate(),
        )
        .child(
            text(message)
                .key("m1-status-text")
                .font(type_::LABEL)
                .color(message_color)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(
                state
                    .t("status.recordCount")
                    .replace("{count}", &state.rows.len().to_string()),
            )
            .key("m1-status-count")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .shrink_by(0.0),
        )
}

/// Toolbar quick switch between the two built-in themes. Mirrors the released app's theme
/// control: the press flips the effective theme through `State::toggle_theme_and_persist`, which
/// updates `config.general.theme` for the next `State::palette()` frame and persists the base
/// theme under the preview settings store's own key (ADR-06: never the released config dir).
/// `system`/`custom` resolve through the same `Palette::resolve` rules as the main view, so the
/// label and the flip target always agree with what is actually painted.
pub(in crate::view) fn theme_toggle_button(
    state: &State,
    palette: Palette,
    system_dark: bool,
) -> El {
    let label = theme_label(&state.config.general.theme, system_dark);
    secondary_button("m1-theme-toggle", label, palette, move |state, _| {
        state.toggle_theme_and_persist(system_dark);
    })
}

/// Short toolbar caption for the effective theme. `dark`/`custom` paint dark and `light` paints
/// light; `system` (and unknown values) follow the OS — all via `Palette::resolve`'s rules.
pub(in crate::view) fn theme_label(theme: &str, system_dark: bool) -> &'static str {
    if theme_is_dark(theme, system_dark) {
        "Dark"
    } else {
        "Light"
    }
}

pub(in crate::view) fn theme_is_dark(theme: &str, system_dark: bool) -> bool {
    match theme.trim().to_ascii_lowercase().as_str() {
        "dark" | "custom" => true,
        "light" => false,
        _ => system_dark,
    }
}
