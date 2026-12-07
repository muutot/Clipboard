// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use rune::tok::type_;
use rune::{El, Tx, row, text};

use super::info::{info_card, info_card_parts, setting_card_with};
use crate::State;
use crate::palette::Palette;

pub(super) fn small_button(
    key: impl Into<String>,
    label: &str,
    palette: Palette,
    action: impl Fn(&mut crate::State) + 'static,
    accent: bool,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(6.0)
        // Tauri quiet action buttons (`.settings-action-btn`,
        // settings-shared.css:221-245) are transparent at rest and paint
        // `--hover-bg` on hover; only the accent variant is filled.
        .fill(if accent {
            palette.accent
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(if accent {
            palette.accent
        } else {
            palette.hover_bg
        })
        .border(
            1.0,
            if accent {
                palette.accent
            } else {
                palette.border_color
            },
        )
        .on_press(action)
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.text_primary))
}

pub(super) fn small_button_tx(
    key: impl Into<String>,
    label: &str,
    palette: Palette,
    action: impl Fn(&mut crate::State, &mut Tx) + 'static,
    accent: bool,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(6.0)
        // Same transparent rest / hover-fill rule as `small_button`.
        .fill(if accent {
            palette.accent
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(if accent {
            palette.accent
        } else {
            palette.hover_bg
        })
        .border(
            1.0,
            if accent {
                palette.accent
            } else {
                palette.border_color
            },
        )
        .on_press_tx(action)
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.text_primary))
}

/// Storage Limits action card (F08). The two steppers above only persist values; this explicit
/// button is the sole trigger for the destructive cleanup, so a single stepper increment can never
/// delete data. Feedback comes from `State::last_action`, the shared status surface also used by
/// the main window.
pub(super) fn retention_action_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "retention-apply",
        info_card_parts(
            "Apply retention now",
            "Permanently deletes old, non-favorite rows from the preview database only. \\
             Favorites and the recycle bin are exempt. The released database is read-only \\
             under ADR-06 and is never touched. Run manually so changing a limit with the \\
             steppers does not silently delete history.",
            palette,
        )
        .key("retention-apply-body")
        .gap(6.0)
        .child(small_button(
            "retention-apply-button",
            "Apply retention now",
            palette,
            |state: &mut crate::State| {
                // Errors are reported through `last_action` by `apply_retention` itself.
                let _ = state.apply_retention();
            },
            false,
        ))
        .child(
            text(state.last_action.as_deref().unwrap_or(""))
                .key("retention-apply-status")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F27 (USER_GUIDE:121): direct-delete switch. Off (default) means Delete/Backspace moves live
/// rows to the recycle bin; on means they are permanently deleted from the preview store. The
/// switch is persisted through `State::set_direct_delete` under an independent settings key and
/// only takes effect in the writable preview view (ADR-06 still gates every delete).
pub(super) fn direct_delete_card(state: &State, palette: Palette) -> El {
    let on = state.direct_delete();
    let value = if on { "On" } else { "Off" };
    setting_card_with(
        "direct-delete",
        info_card_parts(
            "Direct delete (recycle bin off)",
            "When on, Delete / Backspace permanently removes live rows instead of moving them \\
             to the recycle bin. Preview database only; the released database stays read-only \\
             under ADR-06.",
            palette,
        )
        .key("direct-delete-body")
        .gap(6.0)
        .child(
            row()
                .key("direct-delete-toggle")
                .role("button")
                .label(format!("Direct delete: {value}"))
                .w_full()
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .center()
                .radius(5.0)
                .fill(if on {
                    palette.accent
                } else {
                    palette.surface_bg
                })
                .on_press(|state: &mut crate::State| {
                    let next = !state.direct_delete();
                    state.set_direct_delete(next);
                })
                .child(text(value).font(type_::LABEL).color(palette.text_primary)),
        ),
        palette,
    )
}

/// F52 Storage Maintenance action card. This is a **read-only check**, not a repair: it opens the
/// preview database with `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` and runs
/// `PRAGMA integrity_check`. It never writes, VACUUMs, quarantines, or rebuilds anything — the
/// write-side repair belongs to the released app's platform layer, not to this preview build.
/// Feedback reuses `State::last_action`, the shared status surface also used by the main window.
pub(super) fn integrity_check_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "integrity-check",
        info_card_parts(
            "Check preview database integrity",
            "Read-only check of the preview database only — no repair, no VACUUM, no \\
             index rebuild. The released database is read-only under ADR-06; write-side \\
             repair belongs to the released app's platform layer and is not available \\
             here.",
            palette,
        )
        .key("integrity-check-body")
        .gap(6.0)
        .child(small_button(
            "integrity-check-button",
            "Check preview database integrity",
            palette,
            |state: &mut crate::State| {
                // Errors and ok/problem text are both reported through `last_action`.
                let _ = state.run_integrity_check();
            },
            false,
        ))
        .child(
            text(state.last_action.as_deref().unwrap_or(""))
                .key("integrity-check-status")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F59 export capability card (read-only). The data layer exists in `clipboard-core`
/// (`WriteStore::export_all` / `export_csv` in `history_write.rs`, `render_plain_text` in
/// `export_text.rs`), but the Rune GUI has no output-path picker, so there is no button here that
/// pretends to export a file. The only proven preview surfaces are headless: the
/// `CLIPBOARD_RUNE_EXPORT=<path>` env mode dumps the store's own JSON snapshot plus a sibling
/// `<stem>.stats.json` before any GUI side effect (`main.rs:1089-1127,1142-1152`; README.md:205),
/// and `--cli export <path>` reuses the same `run_export()` (`cli.rs:111-114`; README.md:113,122-123).
/// CSV and plain-text renderers are implemented and unit-tested but carry no UI or headless entry
/// point yet. Type/date/favorite filtering and an action-bar export UI likewise need new `State`
/// methods and an output path, which are outside this preview. Stating that here is more honest
/// than a fake "export" button.
pub(super) fn export_info_card(_state: &State, palette: Palette) -> El {
    info_card(
        "export-info",
        "export-info-body",
        "Export (data layer ready, no UI entry)",
        "JSON / CSV / plain-text exporters are implemented in the core crate. The preview can \\
         only dump a JSON snapshot headlessly via CLIPBOARD_RUNE_EXPORT=<path> or \\
         --cli export <path> (no GUI window, no path picker). CSV and plain-text have data-layer \\
         renderers but no preview entry point. Filtering by type / date / favorite and an \\
         action-bar export UI are not wired into the preview: a UI file export needs an output \\
         path and new State methods, which are outside this build.",
        4.0,
        palette,
    )
}
