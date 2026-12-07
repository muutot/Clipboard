// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use rune::tok::type_;
use rune::{El, Tx, col, edit_access, row, text, text_input};

use super::cards::{small_button, small_button_tx};
use super::info::setting_card_with;
use crate::State;
use crate::app::settings_state::THEME_PRESET_SLOTS;
use crate::palette::Palette;

/// F67: named preset library backed by the preview-owned settings store. Slot names are fixed
/// because `SettingsState` has no free-text name draft field (`main.rs:185-202`); the label says so
/// honestly instead of implying the release's custom-name preset browser.
fn theme_presets_area(state: &State, palette: Palette) -> El {
    let names = state.settings.list_theme_presets();
    let mut body = col()
        .key("theme-presets-body")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(
            text("Named theme presets (saved in this preview; fixed slots Preset 1/2/3 — no custom names)")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        );
    if names.is_empty() {
        body = body.child(
            text("No saved presets yet. Use a Save button below.")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
        );
    }
    for name in names {
        let apply_name = name.clone();
        let delete_name = name.clone();
        body = body.child(
            row()
                .key(format!("theme-preset-row-{name}"))
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .flex_wrap()
                .child(
                    text(name)
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(small_button(
                    format!("theme-preset-apply-{apply_name}"),
                    "Apply",
                    palette,
                    move |state: &mut crate::State| {
                        state.settings.apply_theme_preset(&apply_name);
                    },
                    false,
                ))
                .child(small_button(
                    format!("theme-preset-delete-{delete_name}"),
                    "Delete",
                    palette,
                    move |state: &mut crate::State| {
                        state.settings.delete_theme_preset(&delete_name);
                    },
                    false,
                )),
        );
    }
    let mut save_row = row()
        .key("theme-preset-save-row")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        // Three slot buttons exceed the narrow settings scroll width; wrap instead of overflow.
        .flex_wrap();
    for &(slot, label) in &THEME_PRESET_SLOTS {
        save_row = save_row.child(small_button(
            format!("theme-preset-save-{slot}"),
            label,
            palette,
            move |state: &mut crate::State| {
                state.settings.save_current_theme_preset(slot);
            },
            false,
        ));
    }
    body.child(save_row)
}

/// Theme pack editor for `custom_css`: a JSON token editor with Apply / Export actions, extracted
/// from the old inline `detail_pane` branch so every extra card has the same helper shape.
pub(super) fn theme_pack_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "theme-pack-editor",
        col()
            .key("theme-pack-body")
            .w_full()
            .gap(8.0)
            .child(
                text("Theme pack (JSON) — no CSS selectors, only token names")
                    .font(type_::LABEL)
                    .color(palette.text_muted),
            )
            .child(
                text_input(&state.settings.theme_json, type_::BODY)
                    .key("theme-json")
                    .label("Theme pack JSON")
                    .w_full()
                    .h(120.0)
                    .px(10.0)
                    .radius(5.0)
                    .fill(palette.input_bg)
                    .color(palette.text_primary)
                    .on_edit(edit_access(|state: &mut crate::State| {
                        &mut state.settings.theme_json
                    })),
            )
            .child(
                row()
                    .key("theme-actions")
                    .w_full()
                    .gap(8.0)
                    .child(small_button(
                        "theme-apply",
                        state.t("storage.ocrModelApply"),
                        palette,
                        |state: &mut crate::State| state.settings.apply_theme_json(),
                        true,
                    ))
                    .child(small_button_tx(
                        "theme-export",
                        state.t("storage.exportLabel"),
                        palette,
                        |state: &mut crate::State, tx: &mut Tx| {
                            state.settings.export_theme_json(tx)
                        },
                        false,
                    )),
            )
            .child(
                text(state.settings.theme_status.as_deref().unwrap_or(""))
                    .key("theme-status")
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .wrap(),
            )
            // F67: the old "not available" note is replaced by a real named preset library
            // backed by preview-owned settings-store keys (see `settings_state.rs`).
            .child(theme_presets_area(state, palette)),
        palette,
    )
}
