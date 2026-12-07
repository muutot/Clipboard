// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use rune::tok::type_;
use rune::{El, Tx, col, edit_access, row, text, text_input};

use super::cards::{small_button, small_button_tx};
use super::info::setting_card_with;
use crate::State;
use crate::palette::Palette;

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
            // F67 (named theme preset library): `SettingsState` only keeps one active
            // `ThemePack` plus the JSON/status (`main.rs:99-116`), and `tokens.rs` only
            // loads/saves a pack from an explicit path (`tokens.rs:302-316`). There is no
            // stored-pack directory scan or list API, so a browser here would be fiction.
            .child(
                text("Saved theme packs are loaded by name; a preset browser is not available in the preview.")
                    .key("theme-presets-note")
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .min_w(0.0)
                    .wrap(),
            ),
        palette,
    )
}
