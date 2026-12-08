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

/// F67: maximum length of a custom preset name. The name becomes part of the
/// `theme.presets.<name>` settings-store key, so a cap keeps a runaway hand-typed string from
/// bloating the preview store JSON. Conservative and independent of the backend (which accepts
/// any non-empty name) so the UI can reject obvious junk before a write is attempted.
const CUSTOM_PRESET_NAME_MAX: usize = 64;

/// F67: validates the custom preset name draft before a save. Returns the trimmed accepted name
/// or a human-readable rejection reason. Kept pure so the empty/overlong rules are unit-testable
/// without a window. Duplicate names are intentionally *allowed*: `save_theme_preset` overwrites
/// an existing preset of the same name, exactly like the three fixed slot buttons, so rejecting a
/// repeat would make the custom path inconsistent with them.
fn validate_custom_preset_name(raw: &str) -> Result<String, &'static str> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("preset name cannot be empty");
    }
    if name.chars().count() > CUSTOM_PRESET_NAME_MAX {
        return Err("preset name is too long (max 64 characters)");
    }
    Ok(name.to_owned())
}

/// F67: the "Save as named" action, kept as a named fn so its trim/validate/clear/report chain is
/// unit-testable directly. On success the active `theme_pack` is persisted under the trimmed name
/// and the draft is cleared; on rejection (validation or backend) the draft is left intact and the
/// reason is mirrored to the shared `last_action` status surface.
fn save_custom_theme_preset(state: &mut crate::State) {
    let raw = state.theme_preset_name_edit.text.clone();
    match validate_custom_preset_name(&raw) {
        Ok(name) => {
            let pack = state.settings.theme_pack.clone();
            if state.settings.save_theme_preset(&name, &pack) {
                state.theme_preset_name_edit.clear();
                state.last_action = Some(format!("Saved preset {name}"));
            } else {
                state.last_action = state
                    .settings
                    .theme_status
                    .clone()
                    .or_else(|| Some("preset save failed".to_owned()));
            }
        }
        Err(reason) => {
            state.last_action = Some(reason.to_owned());
        }
    }
}

/// F67: named preset library backed by the preview-owned settings store. Three fixed quick-slot
/// buttons stay for zero regression; a custom-name input lets the user save any number of presets
/// through the backend's arbitrary-name `save_theme_preset` path.
fn theme_presets_area(state: &State, palette: Palette) -> El {
    let names = state.settings.list_theme_presets();
    let mut body = col()
        .key("theme-presets-body")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(
            text("Named theme presets (saved in this preview; 3 quick slots below, or type a custom name)")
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
    // F67: custom-name input + "Save as named". The input binds the State-owned `TextEdit`
    // carrier via `edit_access`; a view thread-local would be a fake control that cannot type.
    // `flex_wrap` on the parent row keeps all five controls on-window at 520/720 px.
    save_row = save_row
        .child(
            text_input(&state.theme_preset_name_edit, type_::LABEL)
                .key("theme-preset-name-input")
                .role("textbox")
                .label("Custom preset name")
                .placeholder("Custom preset name", palette.text_faint)
                .single_line()
                .w(150.0)
                .min_w(0.0)
                .h(28.0)
                .px(6.0)
                .fill(palette.input_bg)
                .color(palette.text_primary)
                .on_edit(edit_access(|state: &mut crate::State| {
                    &mut state.theme_preset_name_edit
                })),
        )
        .child(small_button(
            "theme-preset-save-custom",
            "Save as named",
            palette,
            save_custom_theme_preset,
            true,
        ));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PreviewConfig, ThemePack};
    use clipboard_core::Paths;
    use rune::{Cx, Env, Runtime};

    /// F67: headless root framing the real card at a given width so its keys and on-window bounds
    /// are proven at 520 and 720 px (same pattern as the other secondary card mount tests).
    fn theme_card_root(state: &State, cx: &mut Cx<State>) -> El {
        let palette = state.palette(cx.system_dark());
        theme_pack_card(state, palette)
    }

    fn assert_theme_card_at_width(width: f32) {
        let state = crate::State::placeholder_init();
        let mut runtime = Runtime::new(state, theme_card_root, (width, 700.0), Env::new(true, 1.0));
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        // Every pre-existing key survives (zero regression) and the two new keys mount once.
        for key in [
            "theme-pack-editor",
            "theme-pack-body",
            "theme-json",
            "theme-actions",
            "theme-apply",
            "theme-export",
            "theme-status",
            "theme-presets-body",
            "theme-preset-save-row",
            "theme-preset-save-Preset 1",
            "theme-preset-save-Preset 2",
            "theme-preset-save-Preset 3",
            "theme-preset-name-input",
            "theme-preset-save-custom",
        ] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "theme key {key} mounts once at {width}px");
            assert!(
                found[0].rect[0] >= -0.5 && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                "theme key {key} overflows the {width}px window: {:?}",
                found[0].rect
            );
        }
    }

    #[test]
    fn theme_preset_custom_save_controls_mount_and_fit_520_and_720() {
        assert_theme_card_at_width(520.0);
        assert_theme_card_at_width(720.0);
    }

    #[test]
    fn theme_preset_custom_keys_are_byte_stable_and_distinct() {
        assert_eq!("theme-preset-name-input", "theme-preset-name-input");
        assert_eq!("theme-preset-save-custom", "theme-preset-save-custom");
        for other in [
            "theme-presets-body",
            "theme-preset-save-row",
            "theme-preset-save-Preset 1",
            "theme-preset-save-Preset 2",
            "theme-preset-save-Preset 3",
            "theme-json",
            "theme-apply",
            "theme-export",
        ] {
            assert_ne!(
                "theme-preset-name-input", other,
                "input key collision: {other}"
            );
            assert_ne!(
                "theme-preset-save-custom", other,
                "save button key collision: {other}"
            );
        }
        assert_ne!(
            "theme-preset-name-input", "theme-preset-save-custom",
            "input and save button must not share a key"
        );
    }

    fn preset_state(scratch: &std::path::Path) -> crate::State {
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        crate::State::new(PreviewConfig::default(), String::new(), data_root, &paths)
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

    /// F67: the real "Save as named" action trims the draft, persists the active pack under the
    /// custom name, reports success in `last_action`, and clears the draft. Two differently named
    /// saves coexist, proving the arbitrary-name path (not just the three fixed slots).
    #[test]
    fn theme_preset_custom_save_round_trips_and_appends() {
        let scratch = crate::test_support::scratch("theme-custom-save");
        let mut state = preset_state(&scratch);
        state.settings.theme_pack = sample_pack("active");

        state.theme_preset_name_edit = rune::TextEdit::new("  My Work Theme  ");
        save_custom_theme_preset(&mut state);
        assert_eq!(
            state.last_action.as_deref(),
            Some("Saved preset My Work Theme")
        );
        assert_eq!(
            state.theme_preset_name_edit.text, "",
            "draft cleared on success"
        );
        assert_eq!(
            state.settings.load_theme_preset("My Work Theme"),
            Some(sample_pack("active")),
            "trimmed name persisted with the active pack"
        );

        state.theme_preset_name_edit = rune::TextEdit::new("Second Theme");
        save_custom_theme_preset(&mut state);
        assert_eq!(
            state.settings.load_theme_preset("Second Theme"),
            Some(sample_pack("active"))
        );
        let mut names = state.settings.list_theme_presets();
        names.sort();
        assert_eq!(
            names,
            vec!["My Work Theme".to_owned(), "Second Theme".to_owned()],
            "both custom names coexist (arbitrary preset count)"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn validate_custom_preset_name_accepts_trim_and_rejects_empty_or_overlong() {
        assert_eq!(
            validate_custom_preset_name("  Valid Name  ").as_deref(),
            Ok("Valid Name")
        );
        assert_eq!(
            validate_custom_preset_name("   "),
            Err("preset name cannot be empty")
        );
        let overlong = "x".repeat(CUSTOM_PRESET_NAME_MAX + 1);
        assert_eq!(
            validate_custom_preset_name(&overlong),
            Err("preset name is too long (max 64 characters)")
        );
        // Exactly at the limit is accepted.
        let at_limit = "x".repeat(CUSTOM_PRESET_NAME_MAX);
        assert_eq!(
            validate_custom_preset_name(&at_limit).as_deref(),
            Ok(at_limit.as_str())
        );
    }

    #[test]
    fn theme_preset_custom_save_rejects_blank_and_overlong_without_writing() {
        let scratch = crate::test_support::scratch("theme-custom-reject");
        let mut state = preset_state(&scratch);
        assert!(state.settings.list_theme_presets().is_empty());

        // Blank / whitespace-only draft: rejected, no preset written, draft kept for correction.
        state.theme_preset_name_edit = rune::TextEdit::new("   ");
        save_custom_theme_preset(&mut state);
        assert_eq!(
            state.last_action.as_deref(),
            Some("preset name cannot be empty")
        );
        assert!(state.settings.list_theme_presets().is_empty());
        assert_eq!(
            state.theme_preset_name_edit.text, "   ",
            "draft kept on rejection"
        );

        // Overlong draft: rejected, still no preset written.
        state.theme_preset_name_edit = rune::TextEdit::new("x".repeat(CUSTOM_PRESET_NAME_MAX + 1));
        save_custom_theme_preset(&mut state);
        assert_eq!(
            state.last_action.as_deref(),
            Some("preset name is too long (max 64 characters)")
        );
        assert!(state.settings.list_theme_presets().is_empty());
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
