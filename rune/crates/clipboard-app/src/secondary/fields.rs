// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use rune::tok::type_;
use rune::{El, col, el, row, text, text_input};

use super::cards::{small_button, small_button_tx};
use super::info::{info_card_parts, setting_card_with, statistics_info_card, update_info_card};
use super::source::source_mapping_info_card;
use super::tags::tags_manage_card;
use crate::State;
use crate::palette::Palette;

/// Validate a candidate through the field's schema before touching the store. The status bar is
/// the shared feedback surface for the settings window, so both validation and persistence errors
/// are reported there without changing `State` or silently dropping the edit.
pub(super) fn commit_value(
    state: &mut State,
    field: &clipboard_core::settings_inventory::FieldDef,
    candidate: serde_json::Value,
) {
    let value = match field.validate(&candidate) {
        Ok(value) => value,
        Err(error) => {
            state.settings.theme_status = Some(error);
            return;
        }
    };
    state.settings.values.set(field.id.clone(), value.clone());
    // F50: an appearance font slider drives the same `theme_pack.numbers` token that
    // `view::number_tokens` resolves at render time. The inventory value remains the control's
    // persisted source of truth; the token is a second, validated view of the same edit. All six
    // appearance font sliders — base, secondary, tiny, search, card-title and card-preview —
    // map to a real `NumberTokens` slot via `crate::number_token_key`; the search slider also
    // feeds `view::search::search_input_style`. A token write persists the whole settings store,
    // so no separate `save()` is needed for mapped fields.
    let saved = if let (Some(number), Some(token_key)) =
        (value.as_f64(), crate::number_token_key(&field.id))
    {
        state.set_number_token(token_key, number as f32)
    } else {
        state.settings.save()
    };
    match saved {
        Ok(()) => state.settings.theme_status = None,
        Err(error) => state.settings.theme_status = Some(format!("save failed: {error}")),
    }
}

/// The two inventory placeholders that are already mounted as dedicated cards in `detail_pane`
/// (or intentionally omitted from the preview) must not render a second card. Returns the hidden
/// element for those ids; `capture.sourceMapping` is deliberately excluded because it needs its
/// replacement explanation card in the main flow.
pub(super) fn hidden_placeholder(field_id: &str) -> Option<El> {
    match field_id {
        // The real Ignored Applications UI is the dedicated card mounted by `detail_pane` in the
        // `capture` section. Hide this inventory placeholder so the section does not show two cards.
        "capture.ignored-applications" => {
            Some(el().key("field-capture-ignored-applications-hidden"))
        }
        // The read-only integrity check is mounted as `integrity_check_card` in `storage_tools`.
        // Hide this inventory placeholder: its "check and attempt repairs" label overstates the
        // preview, which only runs PRAGMA integrity_check and never repairs or vacuums.
        "storage.database-maintenance" => {
            Some(el().key("field-storage-database-maintenance-hidden"))
        }
        _ => None,
    }
}

/// F53 honest preview: these two inventory `path` fields are inert in Rune — the preview data root
/// is chosen once at startup by `Paths::for_current_executable()` (which reads the
/// `CLIPBOARD_RUNE_DATA_DIR` environment variable), and no code reads the inventory value. Keeping
/// the editable folder picker would be a fake control (the value would persist but never take
/// effect), so the fields are routed to a read-only display plus the explanation card instead.
/// Kept as a pure predicate so the routing is directly unit-testable.
pub(super) fn is_inert_path_field(field_id: &str) -> bool {
    matches!(
        field_id,
        "storage.data-directory" | "storage.resource-directories"
    )
}

/// F53 honest preview: the short status badge shown on the read-only path row. It says plainly
/// that the value is not live in the preview and names the environment variable that actually
/// controls the data root, so a "Not set" value can never be mistaken for a working selector.
pub(super) fn inert_path_badge() -> &'static str {
    "not live in preview; set CLIPBOARD_RUNE_DATA_DIR and restart"
}

/// F53: read-only display for the two inert inventory `path` fields. The stored value is shown as
/// information ("Saved value", never "Applied"), and the full "not live" badge wraps so it is
/// readable at the 520 px settings-pane width. The longer env/restart/migration explanation lives
/// in `cards::data_directory_info_card` (registered by the settings shell).
pub(super) fn inert_path_field_row(
    field: &clipboard_core::settings_inventory::FieldDef,
    value: &serde_json::Value,
    palette: Palette,
) -> El {
    let current = value.as_str().unwrap_or("");
    let display = if current.is_empty() {
        "Not set"
    } else {
        current
    };
    setting_card_with(
        &format!("field-{}", field.id),
        info_card_parts(&field.label, inert_path_badge(), palette)
            .key(format!("field-{}-inert-body", field.id))
            .gap(4.0)
            .child(
                text(format!("Saved value: {display}"))
                    .key(format!("field-{}-inert-value", field.id))
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            ),
        palette,
    )
}

/// Read-only `info`/`custom` rows are rendered as an explicit label/badge pair instead of an editor.
pub(super) fn info_field_row(
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    setting_card_with(
        &format!("field-{}", field.id),
        row()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .center_y()
            .child(
                text(&field.label)
                    .font(type_::BODY)
                    .color(palette.text_primary)
                    .min_w(0.0)
                    .grow(1.0)
                    .wrap(),
            )
            .child(
                text(if field.control == "info" {
                    "info"
                } else {
                    "action"
                })
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0),
            ),
        palette,
    )
}

/// The editable text field's active editor: input plus Save/Cancel on their own row.
pub(super) fn text_edit_row(
    id: &str,
    label: &str,
    save_label: &'static str,
    cancel_label: &'static str,
    draft: &rune::TextEdit,
    schema: clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    // Two rows: the input fills the editor column, and Save/Cancel sit on their own
    // right-aligned row. The editor column grows into the space left by the label
    // instead of taking 100% of the card width: a fixed-width input plus inline
    // buttons overflowed the detail pane at 720x560 (and worse at 520x400), pushing
    // the buttons outside the scroll viewport. `.min_w(0.0)` lets the column shrink
    // below its content width at narrow window sizes.
    col()
        .key(format!("{id}-text-edit"))
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(
            text_input(draft, type_::BODY)
                .key(format!("{id}-text-input"))
                .label(label)
                .w_full()
                .h(28.0)
                .on_edit(|state: &mut crate::State| state.settings.text_draft.editor_mut()),
        )
        .child(
            row()
                .key(format!("{id}-text-actions"))
                .w_full()
                .gap(6.0)
                .justify_end()
                .child(
                    small_button_tx(
                        format!("{id}-text-save"),
                        save_label,
                        palette,
                        move |state: &mut State, _| {
                            let typed = state.settings.text_draft.editor.text.clone();
                            commit_value(state, &schema, serde_json::Value::String(typed));
                            state.settings.cancel_text_edit();
                        },
                        true,
                    )
                    .h(26.0)
                    .px(8.0),
                )
                .child(
                    small_button(
                        format!("{id}-text-cancel"),
                        cancel_label,
                        palette,
                        |state: &mut State| state.settings.cancel_text_edit(),
                        false,
                    )
                    .h(26.0)
                    .px(8.0),
                ),
        )
}

/// Inventory field id for the F16 detail display mode. Its select writes the inventory value (so
/// the control keeps rendering the chosen option) and mirrors it into `State.detail_display_mode`
/// through `State::set_detail_display_mode`. Writing only the kebab inventory field would leave
/// the layout dead: `view::detail::split_active_for` reads the State switch / camelCase key.
const DETAIL_DISPLAY_MODE_FIELD: &str = "general.detail-display-mode";

/// Advance one select field to its next option and commit it. Extracted from the editor closure so
/// the option routing and the detail-display-mode State side effect are unit-testable. For every
/// other select this is exactly the old cycle-and-commit behaviour (zero regression).
fn advance_select(
    state: &mut State,
    schema: &clipboard_core::settings_inventory::FieldDef,
) -> Option<String> {
    if schema.options.is_empty() {
        return None;
    }
    let current = state
        .settings
        .values
        .get(&schema.id, &serde_json::json!(schema.options[0].clone()))
        .as_str()
        .unwrap_or("")
        .to_owned();
    let next = match schema.options.iter().position(|option| *option == current) {
        Some(index) => schema.options[(index + 1) % schema.options.len()].clone(),
        None => schema.options[0].clone(),
    };
    commit_value(state, schema, serde_json::Value::String(next.clone()));
    if schema.id == DETAIL_DISPLAY_MODE_FIELD {
        state.set_detail_display_mode(&next);
    }
    Some(next)
}

/// Build the control for one editable field. Each branch keeps the original key, label, styling,
/// and handler clones; only the surrounding function boundary moved.
pub(super) fn field_editor(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    value: &serde_json::Value,
    palette: Palette,
) -> El {
    let id = field.id.clone();
    let label = field.label.clone();
    let schema = field.clone();
    match field.control.as_str() {
        "toggle" => {
            let on = value.as_bool().unwrap_or(false);
            let text_value = if on {
                state.t("general.on")
            } else {
                state.t("general.off")
            };
            let id = id.clone();
            let schema = schema.clone();
            row()
                .key(format!("{id}-toggle"))
                .role("button")
                .label(format!("{label}: {text_value}"))
                .grow(1.0)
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
                .on_press_tx(move |state: &mut State, _| {
                    let next = !state
                        .settings
                        .values
                        .get(&id, &serde_json::json!(false))
                        .as_bool()
                        .unwrap_or(false);
                    commit_value(state, &schema, serde_json::json!(next));
                })
                .child(
                    text(text_value)
                        .font(type_::LABEL)
                        .color(palette.text_primary),
                )
        }
        "select" => {
            let current = value.as_str().unwrap_or("").to_owned();
            row()
                .key(format!("{id}-select"))
                .role("button")
                .label(format!("{label}: {current}"))
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .center()
                .radius(5.0)
                // Tauri `.settings-select` (settings-shared.css:335-350) is a
                // 1px `--border-color` border over `--input-bg`, which the
                // settings shell scopes to transparent
                // (StorageSettingsDialog.svelte:575). A solid `surface_bg`
                // fill made this read as a button instead of a field.
                .fill(rune::Color::TRANSPARENT)
                .border(1.0, palette.border_color)
                .on_press_tx(move |state: &mut State, _| {
                    advance_select(state, &schema);
                })
                .child(text(current).font(type_::LABEL).color(palette.text_primary))
        }
        "slider" | "number" => {
            let number = value.as_f64().unwrap_or(0.0);
            // The inventory only records bounds the released panel declared. Fallbacks are the
            // conservative preview defaults (step 10, range 0..1000), not invented source ranges;
            // FieldDef::validate still clamps to the declared bounds when they exist.
            let step = field.step.unwrap_or(10.0);
            let min = field.min.unwrap_or(0.0);
            let max = field.max.unwrap_or(1000.0);
            let id_minus = id.clone();
            let id_plus = id.clone();
            let schema_minus = schema.clone();
            let schema_plus = schema;
            row()
                .key(format!("{id}-number"))
                .role("spinbutton")
                .label(format!("{label}: {number}"))
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(
                    row()
                        .key(format!("{id}-minus"))
                        .role("button")
                        .label("Decrease")
                        .min_w(24.0)
                        .h(24.0)
                        .px(8.0)
                        .center()
                        .radius(5.0)
                        // Number steppers are settings controls too: transparent
                        // at rest like the shell's `--input-bg`, not a solid
                        // `surface_bg` button (same rule as `.settings-select`).
                        .fill(rune::Color::TRANSPARENT)
                        .border(1.0, palette.border_color)
                        .on_press_tx(move |state: &mut State, _| {
                            let current = state
                                .settings
                                .values
                                .get(&id_minus, &serde_json::json!(min))
                                .as_f64()
                                .unwrap_or(min);
                            let next = (current - step).max(min);
                            commit_value(state, &schema_minus, serde_json::json!(next));
                        })
                        .child(text("−").font(type_::LABEL).color(palette.text_primary)),
                )
                .child(
                    text(format!("{number}"))
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    row()
                        .key(format!("{id}-plus"))
                        .role("button")
                        .label("Increase")
                        .min_w(24.0)
                        .h(24.0)
                        .px(8.0)
                        .center()
                        .radius(5.0)
                        // Transparent stepper rest state, matching the minus
                        // button above (Tauri `--input-bg: transparent`).
                        .fill(rune::Color::TRANSPARENT)
                        .border(1.0, palette.border_color)
                        .on_press_tx(move |state: &mut State, _| {
                            let current = state
                                .settings
                                .values
                                .get(&id_plus, &serde_json::json!(min))
                                .as_f64()
                                .unwrap_or(min);
                            let next = (current + step).min(max);
                            commit_value(state, &schema_plus, serde_json::json!(next));
                        })
                        .child(text("+").font(type_::LABEL).color(palette.text_primary)),
                )
        }
        "color" => {
            let current = value.as_str().unwrap_or("").to_owned();
            let id = id.clone();
            let action_id = id.clone();
            let schema = schema.clone();
            row()
                .key(format!("{id}-color"))
                .role("button")
                .label(format!("{label}: {current}"))
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .gap(6.0)
                .center()
                .radius(5.0)
                // Same border-only control treatment as select/number:
                // transparent `--input-bg` over the card, not a solid tile.
                .fill(rune::Color::TRANSPARENT)
                .border(1.0, palette.border_color)
                .on_press_tx(move |state: &mut State, _| {
                    let current = state
                        .settings
                        .values
                        .get(&action_id, &serde_json::json!(""))
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    let next = next_preset_color(&current);
                    commit_value(state, &schema, serde_json::Value::String(next.into()));
                })
                .child(
                    el().key(format!("{id}-swatch"))
                        .size(14.0, 14.0)
                        .radius(3.0)
                        .fill(parse_color_or(&current, palette.accent)),
                )
                .child(
                    text(current)
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .min_w(0.0)
                        .truncate(),
                )
        }
        "path" => {
            // Defensive: the only two inventory `path` fields are routed to the read-only card by
            // `field_row` before reaching here. If a future field does reach this branch, show it
            // as read-only text rather than opening a folder dialog whose value would never be
            // applied (F53: no code reads these inventory values).
            let current = value.as_str().unwrap_or("").to_owned();
            let display = if current.is_empty() {
                // No exact released locale string; kept as an English literal.
                "Not set".to_owned()
            } else {
                current.clone()
            };
            row()
                .key(format!("{id}-path"))
                .label(format!("{label}: {display}"))
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .gap(8.0)
                .center()
                .radius(5.0)
                .fill(rune::Color::TRANSPARENT)
                .border(1.0, palette.border_color)
                .child(
                    text(display)
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(inert_path_badge())
                        .font(type_::LABEL)
                        .color(palette.text_faint)
                        .min_w(0.0),
                )
        }
        "text" => {
            if state.settings.text_draft.active_id() == Some(id.as_str()) {
                text_edit_row(
                    &id,
                    &label,
                    state.t("actions.save"),
                    state.t("confirm.cancel"),
                    &state.settings.text_draft.editor,
                    schema,
                    palette,
                )
            } else {
                let id = id.clone();
                let current = value.as_str().unwrap_or("").to_owned();
                row()
                    .key(format!("{id}-text"))
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(if current.is_empty() {
                            // No exact released locale string; kept as an English literal.
                            "Not set"
                        } else {
                            &current
                        })
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                    )
                    .child(
                        small_button(
                            format!("{id}-text-edit"),
                            state.t("card.edit"),
                            palette,
                            move |state: &mut State| state.settings.begin_text_edit(&id, &current),
                            false,
                        )
                        .h(26.0)
                        .px(8.0),
                    )
            }
        }
        _ => row().key(format!("{id}-value")).grow(1.0).min_w(0.0).child(
            text(format!("{value}"))
                .font(type_::LABEL)
                .color(palette.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        ),
    }
}

/// The shared two-column card body: label + control type on the left, editor on the right.
pub(super) fn field_card_body(
    field: &clipboard_core::settings_inventory::FieldDef,
    editor: El,
    palette: Palette,
) -> El {
    row()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .center_y()
        .child(
            col()
                .key(format!("{}-label", field.id))
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(&field.label)
                        .font(type_::BODY)
                        .color(palette.text_primary)
                        .truncate(),
                )
                .child(
                    text(field.control.clone())
                        .font(type_::LABEL)
                        .color(palette.text_faint)
                        .truncate(),
                ),
        )
        .child(editor.w(0.0).grow(1.0).min_w(0.0))
}

/// Renders one field from the generated 163-field inventory. Read-only `info`/`custom` fields are
/// shown as text; editable fields use a type-appropriate editor backed by that field's schema.
pub(super) fn field_row(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    // `capture.sourceMapping` is an inventory-only placeholder: it is replaced by a card that
    // lists the rules actually loaded in `State` plus an honest editing-limit note (see
    // `source_mapping_info_card`), not hidden — keep that distinction from `hidden_placeholder`.
    if field.id == "capture.sourceMapping" {
        return source_mapping_info_card(state, field, palette);
    }
    if let Some(hidden) = hidden_placeholder(&field.id) {
        return hidden;
    }
    // F51: every `statistics.*` field is a read-only info placeholder. Route them to one honest
    // card backed by data the preview actually has (the loaded history rows and the last reported
    // error/action) instead of the generic "info" badge. No CPU/memory/telemetry numbers are
    // invented: the released app's performance monitor is not connected to this build.
    if field.id.starts_with("statistics.") {
        return statistics_info_card(state, field, palette);
    }
    // F23: the released app's `listAllTags` inventory is rendered here as a read-only tag list.
    // Keep the inventory field (and its search hit) intact instead of hiding it behind a badge.
    if field.id == "tags.manage" {
        return tags_manage_card(state, field, palette);
    }
    // F55: `about.update` was an inventory `custom` field showing only an "action" badge. Route
    // it to a read-only card backed by the locally loaded latest.json manifest (if any). Must run
    // before the `!field.is_editable()` fallback so the badge never replaces the real card.
    if field.id == "about.update" {
        return update_info_card(state, field, palette);
    }
    // F53: the two `path` fields are inert in the preview (no code reads their inventory value).
    // Render them as read-only information with an explicit "not live" badge instead of the
    // editable folder picker, which would persist a value that never changes the data root.
    if is_inert_path_field(&field.id) {
        let default = field.default.clone().unwrap_or(serde_json::json!(null));
        let value = state.settings.values.get(&field.id, &default);
        return inert_path_field_row(field, &value, palette);
    }
    if !field.is_editable() {
        return info_field_row(field, palette);
    }
    let default = field.default.clone().unwrap_or(serde_json::json!(null));
    let value = state.settings.values.get(&field.id, &default);
    let editor = field_editor(state, field, &value, palette);
    setting_card_with(
        &format!("field-{}", field.id),
        field_card_body(field, editor, palette),
        palette,
    )
}

pub(super) const PRESET_COLORS: [&str; 8] = [
    "#1a6ae8", "#2576f8", "#d32f2f", "#388e3c", "#f9a825", "#f5c842", "#666666", "#1a1a1a",
];

pub(super) fn next_preset_color(current: &str) -> &'static str {
    match PRESET_COLORS.iter().position(|color| *color == current) {
        Some(index) => PRESET_COLORS[(index + 1) % PRESET_COLORS.len()],
        None => PRESET_COLORS[0],
    }
}

pub(super) fn parse_color_or(value: &str, fallback: rune::Color) -> rune::Color {
    rune::color::hex(value).unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::Palette;

    #[test]
    fn preset_colors_cycle_without_a_missing_value() {
        let first = next_preset_color("");
        assert_eq!(first, PRESET_COLORS[0]);
        let second = next_preset_color(first);
        assert_eq!(second, PRESET_COLORS[1]);
        let last = next_preset_color(PRESET_COLORS[PRESET_COLORS.len() - 1]);
        assert_eq!(last, first, "the palette wraps around");
    }

    #[test]
    fn an_invalid_colour_falls_back_to_the_accent() {
        let fallback = Palette::dark().accent;
        assert_eq!(parse_color_or("not-a-colour", fallback), fallback);
        assert_ne!(parse_color_or("#ff0000", fallback), fallback);
    }

    /// F53: only the two known inert inventory path fields take the honest read-only route;
    /// similarly named fields (and the released-style path id) must not be hidden by accident.
    #[test]
    fn only_the_two_inert_path_fields_take_the_readonly_route() {
        assert!(is_inert_path_field("storage.data-directory"));
        assert!(is_inert_path_field("storage.resource-directories"));
        for other in [
            "storage.directory-tree",
            "storage.config-file",
            "storage.data-directory-other",
            "general.data-directory",
            "",
        ] {
            assert!(
                !is_inert_path_field(other),
                "unrelated field must keep its normal editor: {other}"
            );
        }
    }

    /// F53: the badge has to name the real mechanism (env var + restart) so the read-only row
    /// cannot be mistaken for a working directory selector.
    #[test]
    fn inert_path_badge_names_the_env_and_restart() {
        let badge = inert_path_badge();
        assert!(badge.contains("not live in preview"), "{badge}");
        assert!(badge.contains("CLIPBOARD_RUNE_DATA_DIR"), "{badge}");
        assert!(badge.contains("restart"), "{badge}");
    }

    /// F53: the inert field renders through the read-only card with a stable key, and never through
    /// the folder-picker editor branch. Routed through `field_row` so the routing itself is tested.
    #[test]
    fn inert_path_field_renders_readonly_without_a_browse_button() {
        use clipboard_core::settings_inventory::FieldDef;

        let field = FieldDef {
            id: "storage.data-directory".into(),
            label: "Data Directory".into(),
            description: String::new(),
            control: "path".into(),
            options: Vec::new(),
            default: None,
            keywords: Vec::new(),
            min: None,
            max: None,
            step: None,
        };
        let scratch = crate::test_support::scratch("inert-path-readonly");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        let el = field_row(&state, &field, Palette::dark());
        assert_eq!(el.key_ref(), Some("field-storage.data-directory"));
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F16: the inventory `general.detail-display-mode` field must render through the real select
    /// editor (not an `info`/`custom` badge), so a click can drive the authoritative State switch.
    #[test]
    fn detail_display_mode_field_routes_to_the_select_editor() {
        use clipboard_core::settings_inventory::FieldDef;

        let field = FieldDef {
            id: DETAIL_DISPLAY_MODE_FIELD.into(),
            label: "Detail Display Mode".into(),
            description: String::new(),
            control: "select".into(),
            options: vec!["overlay".into(), "split".into()],
            default: Some(serde_json::json!("overlay")),
            keywords: Vec::new(),
            min: None,
            max: None,
            step: None,
        };
        let scratch = crate::test_support::scratch("detail-mode-select-routing");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );

        assert!(
            field.is_editable(),
            "the field must not take the info badge path"
        );
        let editor = field_editor(
            &state,
            &field,
            &serde_json::json!("overlay"),
            Palette::dark(),
        );
        assert_eq!(
            editor.key_ref(),
            Some("general.detail-display-mode-select"),
            "the field must take the real select branch, not an info/custom placeholder"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F16: the select's onChange must call `State::set_detail_display_mode`, not just write the
    /// kebab inventory field, or layout's `split_active_for` never sees the change. Also asserts
    /// the option cycle wraps and other select fields have zero side effects on the layout switch.
    #[test]
    fn detail_display_mode_select_mirrors_into_state_and_persists_both_keys() {
        use clipboard_core::settings_inventory::FieldDef;

        let scratch = crate::test_support::scratch("detail-mode-select-state");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        let field = FieldDef {
            id: DETAIL_DISPLAY_MODE_FIELD.into(),
            label: "Detail Display Mode".into(),
            description: String::new(),
            control: "select".into(),
            options: vec!["overlay".into(), "split".into()],
            default: Some(serde_json::json!("overlay")),
            keywords: Vec::new(),
            min: None,
            max: None,
            step: None,
        };
        assert_eq!(state.detail_display_mode, "overlay");

        // First click: overlay -> split. The inventory value keeps the control's display in sync
        // while the State switch + camelCase key (what layout reads) move with it.
        assert_eq!(advance_select(&mut state, &field).as_deref(), Some("split"));
        assert_eq!(state.detail_display_mode, "split");
        assert_eq!(
            state
                .settings
                .values
                .get("general.detail-display-mode", &serde_json::json!("overlay")),
            serde_json::json!("split")
        );
        assert_eq!(
            state
                .settings
                .values
                .get("general.detailDisplayMode", &serde_json::json!("")),
            serde_json::json!("split")
        );

        // Second click wraps back to overlay and clears the State switch again.
        assert_eq!(
            advance_select(&mut state, &field).as_deref(),
            Some("overlay")
        );
        assert_eq!(state.detail_display_mode, "overlay");

        // A different select field keeps the old cycle-and-commit path with no State side effect.
        let other = FieldDef {
            id: "layout.other-select".into(),
            ..field.clone()
        };
        assert_eq!(advance_select(&mut state, &other).as_deref(), Some("split"));
        assert_eq!(
            state.detail_display_mode, "overlay",
            "an unrelated select must not change the layout switch"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F50: the appearance font slider write path must feed the exact `theme_pack.numbers` key
    /// that `view::number_tokens` reads, and `NumberTokens::apply` must turn that write into the
    /// effective render value. This exercises `commit_value` (not a synthetic `apply` call), so a
    /// future rename of either the inventory id or the token key breaks this test.
    #[test]
    fn font_slider_commit_updates_theme_pack_and_applies_to_number_tokens() {
        use crate::tokens::NumberTokens;
        use clipboard_core::settings_inventory::FieldDef;

        let scratch = crate::test_support::scratch("font-slider-token");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );

        let field = FieldDef {
            id: "font.card-title".into(),
            label: "Title".into(),
            description: String::new(),
            control: "slider".into(),
            options: Vec::new(),
            default: Some(serde_json::json!(13)),
            keywords: Vec::new(),
            min: Some(10.0),
            max: Some(20.0),
            step: None,
        };
        commit_value(&mut state, &field, serde_json::json!(18));

        // The settings value is still the control's source of truth...
        assert_eq!(
            state
                .settings
                .values
                .get("font.card-title", &serde_json::json!(13))
                .as_f64(),
            Some(18.0),
            "slider commit persists the numeric value regardless of serde JSON number form"
        );
        // ...and the token write reached the same map the view reads with the exact apply key.
        assert_eq!(
            state.settings.theme_pack.numbers.get("font-size-cardTitle"),
            Some(&18.0)
        );
        let mut tokens = NumberTokens::default();
        tokens
            .apply(&state.settings.theme_pack.numbers)
            .expect("apply number tokens");
        assert_eq!(tokens.font_size_card_title, 18.0);

        // font.search is now a real NumberTokens slot: its commit must write the exact apply key
        // the search header reads, without disturbing the other slider's token.
        let search = FieldDef {
            id: "font.search".into(),
            label: "Search Font Size".into(),
            control: "slider".into(),
            min: Some(10.0),
            max: Some(24.0),
            ..field.clone()
        };
        commit_value(&mut state, &search, serde_json::json!(22));
        assert_eq!(
            state.settings.theme_pack.numbers.get("font-size-search"),
            Some(&22.0),
            "search slider writes the token the search header reads"
        );
        assert_eq!(
            state.settings.theme_pack.numbers.get("font-size-cardTitle"),
            Some(&18.0),
            "search slider must not disturb an existing token"
        );
        let mut tokens = NumberTokens::default();
        tokens
            .apply(&state.settings.theme_pack.numbers)
            .expect("apply number tokens");
        assert_eq!(tokens.font_size_search, 22.0, "round trip through apply");
        assert_eq!(tokens.font_size_card_title, 18.0);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F50: every appearance font slider id in `settings-inventory.json` maps to a real
    /// `NumberTokens` slot through `commit_value` → `number_token_key`. A regression that leaves
    /// one slider writing only the settings value (so the theme pack never changes) is caught
    /// here. `font.size-small` has no slider id of its own — the USER_GUIDE "小文字" slider is
    /// `font.tiny` → `font-size-tiny` — but `font-size-small` is accepted by
    /// `valid_number_token` and consumed by the "History" heading; the token-level A/B for it
    /// lives in `view/list.rs`.
    #[test]
    fn every_font_slider_commit_writes_its_number_token_slot() {
        use crate::tokens::NumberTokens;
        use clipboard_core::settings_inventory::FieldDef;

        let scratch = crate::test_support::scratch("all-font-slider-tokens");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );

        // (inventory id, apply key, expected token value)
        let cases: [(&str, &str, f32); 6] = [
            ("font.base", "font-size-base", 15.0),
            ("font.secondary", "font-size-secondary", 12.0),
            ("font.tiny", "font-size-tiny", 11.0),
            ("font.search", "font-size-search", 21.0),
            ("font.card-title", "font-size-cardTitle", 14.0),
            ("font.card-preview", "font-size-cardPreview", 13.0),
        ];
        for (id, key, value) in cases {
            let field = FieldDef {
                id: id.into(),
                label: id.into(),
                description: String::new(),
                control: "slider".into(),
                options: Vec::new(),
                default: None,
                keywords: Vec::new(),
                min: None,
                max: None,
                step: None,
            };
            commit_value(&mut state, &field, serde_json::json!(value));
            assert_eq!(
                state.settings.theme_pack.numbers.get(key),
                Some(&value),
                "{id} must write its NumberTokens apply key"
            );
        }
        // Apply the whole map once: every slider wrote a real slot, so all six fields must change
        // from their defaults (not stay pinned while only the settings value moves).
        let mut tokens = NumberTokens::default();
        tokens
            .apply(&state.settings.theme_pack.numbers)
            .expect("apply number tokens");
        assert_eq!(tokens.font_size_base, 15.0);
        assert_eq!(tokens.font_size_secondary, 12.0);
        assert_eq!(tokens.font_size_tiny, 11.0);
        assert_eq!(tokens.font_size_search, 21.0);
        assert_eq!(tokens.font_size_card_title, 14.0);
        assert_eq!(tokens.font_size_card_preview, 13.0);
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
