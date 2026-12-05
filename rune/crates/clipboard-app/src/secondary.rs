//! M4 secondary windows: settings and float panel.
//!
//! Both are `SharedWindowSpec<State>`: Rune keeps their state in sync with the main window and
//! closing one does not close the app (see `SharedWindowSpec` docs in the pinned revision). This
//! is the Rune equivalent of the released app's three WebviewWindows, without a WebView.
//!
//! Settings layout mirrors `StorageSettingsDialog.svelte`: a 168 px left navigation tree with a
//! search field and section groups, a parent-owned right detail header (breadcrumb, count,
//! section tabs, description) over a scrolling card list, and a status bar. All M3 typed editors
//! and handlers are preserved.

use clipboard_core::settings_registry::SectionEntry;
use rune::tok::type_;
use rune::{Cx, El, Key, KeyEvent, ScrollSpec, Tx, col, edit_access, el, row, text, text_input};

use crate::State;
use crate::palette::Palette;

const NAV_WIDTH: f32 = 168.0;
const NAV_ROW_HEIGHT: f32 = 26.0;
const NAV_GROUP_HEIGHT: f32 = 22.0;

/// Settings window view: the 29-section registry on the left, the selected panel's typed
/// controls on the right. Sections with no typed settings yet still have a route; their panel
/// says so honestly.
pub fn settings_view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let entries = clipboard_core::settings_registry::sections();
    let selected = state.settings_section.min(entries.len().saturating_sub(1));
    let current = &entries[selected];

    col()
        .key("settings-root")
        .w_full()
        .h_full()
        .fill(palette.bg_settings)
        .child(top_bar(state, palette))
        .child(
            row()
                .key("settings-main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(0.0)
                .child(nav_pane(state, &entries, selected, palette))
                .child(detail_pane(state, current, palette)),
        )
        .child(settings_status_bar(state, palette))
}

/// Top drag band: a small brand tile and a wide search field, mirroring the released settings
/// window's brand + sidebar search but kept in one window-wide drag header.
fn top_bar(state: &State, palette: Palette) -> El {
    let searching = !state.settings_query.text.is_empty();
    row()
        .key("settings-title")
        .window_drag()
        .w_full()
        .h(48.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], palette.border_subtle)
        .child(
            el().key("settings-brand")
                .size(20.0, 20.0)
                .radius(6.0)
                .fill(palette.accent),
        )
        .child(
            col()
                .key("settings-brand-text")
                .gap(1.0)
                .child(
                    text("Clipboard")
                        .key("settings-heading")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(
                    text("Settings")
                        .key("settings-subheading")
                        .font(type_::LABEL)
                        .color(palette.text_faint),
                ),
        )
        .child(el().key("settings-title-spacer").grow(1.0))
        .child(
            text_input(&state.settings_query, type_::LABEL)
                .key("settings-search")
                .label("Search settings")
                .w(220.0)
                .h(28.0)
                .px(8.0)
                .radius(6.0)
                .fill(palette.input_bg)
                .color(palette.text_primary)
                .on_edit(edit_access(|state: &mut crate::State| {
                    &mut state.settings_query
                })),
        )
        .child(if searching {
            row()
                .key("settings-search-clear")
                .role("button")
                .label("Clear settings search")
                .size(20.0, 20.0)
                .center()
                .radius(10.0)
                .fill(palette.hover_bg)
                .on_press(|state: &mut crate::State| state.settings_query.clear())
                .child(text("×").font(type_::LABEL).color(palette.text_muted))
        } else {
            el().key("settings-search-clear-hidden")
        })
}

fn nav_pane(state: &State, entries: &[SectionEntry], selected: usize, palette: Palette) -> El {
    let query = state.settings_query.text.trim();
    let lower = query.to_ascii_lowercase();
    let hits = if query.is_empty() {
        None
    } else {
        Some(state.settings_index.matching_sections(query))
    };
    // Promote hits so a searched section that is a member of a group still appears under the
    // right group heading; unknown-section hits (the index carries richer ids) are ignored here.
    let visible: Vec<(usize, &SectionEntry)> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            hits.as_ref().is_none_or(|ids| {
                ids.iter().any(|id| id == entry.id)
                    || entry.id.contains(&lower)
                    || entry.label.to_ascii_lowercase().contains(&lower)
            })
        })
        .collect();

    let mut children: Vec<El> = Vec::new();
    let mut last_section: Option<clipboard_core::settings::Section> = None;
    for (index, entry) in visible {
        if last_section != Some(entry.section) {
            children.push(
                row()
                    .key(format!("nav-group-{}", entry.section.as_str()))
                    .w_full()
                    .h(NAV_GROUP_HEIGHT)
                    .px(8.0)
                    .center_y()
                    .child(
                        text(entry.section.as_str().to_ascii_uppercase())
                            .font(type_::LABEL)
                            .color(palette.text_faint),
                    ),
            );
            last_section = Some(entry.section);
        }
        let active = index == selected;
        children.push(
            row()
                .key(format!("nav-{}", entry.id))
                .role("button")
                .label(entry.label)
                .checked(active)
                .w_full()
                .h(NAV_ROW_HEIGHT)
                .px(10.0)
                .center_y()
                .radius(5.0)
                .fill(if active {
                    palette.hover_bg
                } else {
                    palette.card_bg
                })
                .on_press(move |state: &mut State| state.settings_section = index)
                .child(text(entry.label).font(type_::LABEL).color(if active {
                    palette.accent
                } else {
                    palette.text_secondary
                })),
        );
    }
    if children.is_empty() {
        children.push(
            text("No matching sections")
                .key("nav-empty")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .wrap(),
        );
    }

    col()
        .key("settings-nav")
        .w(NAV_WIDTH)
        .grow(1.0)
        .min_h(0.0)
        .gap(2.0)
        .px(8.0)
        .py(10.0)
        .fill(palette.surface_bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], palette.border_subtle)
        .child(
            col()
                .key("settings-nav-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children(children),
        )
        .child(rule(palette))
        .child(
            text("↑↓ select · Enter open · Esc close")
                .key("settings-nav-hint")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .wrap(),
        )
}

fn detail_pane(state: &State, entry: &SectionEntry, palette: Palette) -> El {
    // Prefer the generated inventory (all 163 fields) over the small hand-written registry.
    let inventory_fields = state
        .inventory
        .section(entry.id)
        .map(|section| section.settings.clone());
    let field_count = inventory_fields
        .as_ref()
        .map_or(entry.panel.settings.len(), Vec::len);

    col()
        .key("settings-detail")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(0.0)
        .child(
            col()
                .key("settings-detail-header")
                .w_full()
                .gap(6.0)
                .px(18.0)
                .py(12.0)
                .child(
                    row()
                        .key("settings-breadcrumb-row")
                        .w_full()
                        .center_y()
                        .child(
                            text(format!(
                                "{} / {}",
                                entry.section.as_str(),
                                entry.label
                            ))
                            .key("settings-breadcrumb")
                            .font(type_::SECTION)
                            .color(palette.text_primary),
                        )
                        .child(el().key("settings-breadcrumb-spacer").grow(1.0))
                        .child(
                            text(format!("{field_count} settings"))
                                .key("settings-count")
                                .font(type_::LABEL)
                                .color(palette.text_faint),
                        ),
                )
                .child(
                    text(format!("Batch · {}", entry.batch.as_str()))
                        .key("settings-section-subtitle")
                        .font(type_::LABEL)
                        .color(palette.text_muted),
                ),
        )
        .child(rule(palette))
        .child(
            col()
                .key("settings-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(8.0)
                .px(16.0)
                .py(12.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children({
                    let rows: Vec<El> = if let Some(fields) = &inventory_fields {
                        fields.iter().map(|field| field_row(state, field, palette)).collect()
                    } else {
                        entry
                            .panel
                            .settings
                            .iter()
                            .map(|setting| setting_row(state, setting, palette))
                            .collect()
                    };
                    rows
                })
                .child(if entry.id == "custom_css" {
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
                                text_input(&state.theme_json, type_::BODY)
                                    .key("theme-json")
                                    .label("Theme pack JSON")
                                    .w_full()
                                    .h(120.0)
                                    .px(10.0)
                                    .radius(5.0)
                                    .fill(palette.input_bg)
                                    .color(palette.text_primary)
                                    .on_edit(edit_access(|state: &mut crate::State| {
                                        &mut state.theme_json
                                    })),
                            )
                            .child(
                                row()
                                    .key("theme-actions")
                                    .w_full()
                                    .gap(8.0)
                                    .child(small_button(
                                        "theme-apply",
                                        "Apply",
                                        palette,
                                        |state: &mut crate::State| state.apply_theme_json(),
                                        true,
                                    ))
                                    .child(small_button_tx(
                                        "theme-export",
                                        "Export",
                                        palette,
                                        |state: &mut crate::State, tx: &mut Tx| {
                                            state.export_theme_json(tx)
                                        },
                                        false,
                                    )),
                            )
                            .child(
                                text(state.theme_status.as_deref().unwrap_or(""))
                                    .key("theme-status")
                                    .font(type_::LABEL)
                                    .color(palette.text_muted)
                                    .wrap(),
                            ),
                        palette,
                    )
                } else {
                    el().key("theme-editor-hidden")
                })
                .child(
                    text(if field_count == 0 {
                        "This section has no typed settings in the preview yet."
                    } else {
                        "Values are editable through the typed schema; persistence lands with the full panel migration."
                    })
                    .key("settings-note")
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .wrap(),
                ),
        )
}

fn settings_status_bar(state: &State, palette: Palette) -> El {
    let total = state.inventory.sections.len();
    row()
        .key("settings-status")
        .w_full()
        .h(30.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
        .child(
            el().key("settings-status-dot")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(palette.success),
        )
        .child(
            text(format!("{total} sections registered"))
                .key("settings-status-text")
                .font(type_::LABEL)
                .color(palette.text_faint),
        )
        .child(el().key("settings-status-spacer").grow(1.0))
        .child(
            text("Preview data root")
                .key("settings-status-root")
                .font(type_::LABEL)
                .color(palette.text_faint),
        )
}

fn rule(palette: Palette) -> El {
    el().key("settings-rule")
        .w_full()
        .h(1.0)
        .fill(palette.border_subtle)
}

fn small_button(
    key: &'static str,
    label: &str,
    palette: Palette,
    action: fn(&mut crate::State),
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
        .fill(if accent {
            palette.accent
        } else {
            palette.surface_bg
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

fn small_button_tx(
    key: &'static str,
    label: &str,
    palette: Palette,
    action: fn(&mut crate::State, &mut Tx),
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
        .fill(if accent {
            palette.accent
        } else {
            palette.surface_bg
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

/// Float panel: a narrow always-on-top window showing the most recently used live row.
pub fn float_view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let latest = state.rows.first();
    col()
        .key("float-root")
        .w_full()
        .h_full()
        .px(12.0)
        .py(10.0)
        .gap(8.0)
        .fill(palette.bg_app)
        .child(
            row()
                .key("float-title")
                .window_drag()
                .w_full()
                .h(22.0)
                .center_y()
                .child(
                    text("Quick clipboard")
                        .key("float-heading")
                        .font(type_::LABEL)
                        .color(palette.text_muted),
                )
                .child(el().key("float-title-spacer").grow(1.0))
                .child(
                    el().key("float-dot")
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(palette.accent),
                ),
        )
        .child(rule(palette))
        .child(match latest {
            Some(row) => col()
                .key("float-item")
                .w_full()
                .grow(1.0)
                .gap(6.0)
                .child(
                    text(&row.title)
                        .font(type_::BODY)
                        .color(palette.text_primary)
                        .wrap(),
                )
                .child(
                    text(&row.preview)
                        .font(type_::LABEL)
                        .color(palette.text_secondary)
                        .wrap(),
                ),
            None => text("No history yet.")
                .key("float-empty")
                .font(type_::LABEL)
                .color(palette.text_muted),
        })
}

/// Renders one field from the generated 163-field inventory. Read-only `info`/`custom` fields are
/// shown as text; editable fields use the same type-appropriate editors as `setting_row`.
fn field_row(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    if !field.is_editable() {
        return setting_card_with(
            &format!("field-{}", field.id),
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    text(&field.label)
                        .font(type_::BODY)
                        .color(palette.text_primary)
                        .min_w(180.0),
                )
                .child(
                    text(if field.control == "info" {
                        "info"
                    } else {
                        "action"
                    })
                    .font(type_::LABEL)
                    .color(palette.text_faint),
                ),
            palette,
        );
    }

    let default = field.default.clone().unwrap_or(serde_json::json!(null));
    let value = state.settings_values.get(&field.id, &default);
    let id = field.id.clone();
    let label = field.label.clone();
    let editor = match field.control.as_str() {
        "toggle" => {
            let on = value.as_bool().unwrap_or(false);
            let text_value = if on { "On" } else { "Off" };
            let id = id.clone();
            row()
                .key(format!("{id}-toggle"))
                .role("button")
                .label(format!("{label}: {text_value}"))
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
                        .settings_values
                        .get(&id, &serde_json::json!(false))
                        .as_bool()
                        .unwrap_or(false);
                    state
                        .settings_values
                        .set(id.clone(), serde_json::json!(next));
                    let _ = state.save_settings();
                })
                .child(
                    text(text_value)
                        .font(type_::LABEL)
                        .color(palette.text_primary),
                )
        }
        "select" => {
            let current = value.as_str().unwrap_or("").to_owned();
            let options = field.options.clone();
            let id = id.clone();
            row()
                .key(format!("{id}-select"))
                .role("button")
                .label(format!("{label}: {current}"))
                .h(26.0)
                .px(10.0)
                .center()
                .radius(5.0)
                .fill(palette.surface_bg)
                .border(1.0, palette.border_color)
                .on_press_tx(move |state: &mut State, _| {
                    if options.is_empty() {
                        return;
                    }
                    let current = state
                        .settings_values
                        .get(&id, &serde_json::json!(options[0].clone()))
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    let next = options
                        .iter()
                        .position(|option| *option == current)
                        .map_or(options[0].clone(), |index| {
                            options[(index + 1) % options.len()].clone()
                        });
                    state
                        .settings_values
                        .set(id.clone(), serde_json::json!(next));
                    let _ = state.save_settings();
                })
                .child(text(current).font(type_::LABEL).color(palette.text_primary))
        }
        "slider" | "number" => {
            let number = value.as_f64().unwrap_or(0.0);
            let step = number_step(&id);
            let min = setting_min(&id);
            let max = setting_max(&id);
            let id_minus = id.clone();
            let id_plus = id.clone();
            row()
                .key(format!("{id}-number"))
                .role("spinbutton")
                .label(format!("{label}: {number}"))
                .gap(6.0)
                .child(
                    row()
                        .key(format!("{id}-minus"))
                        .role("button")
                        .label("Decrease")
                        .h(24.0)
                        .px(8.0)
                        .center()
                        .radius(5.0)
                        .fill(palette.surface_bg)
                        .border(1.0, palette.border_color)
                        .on_press_tx(move |state: &mut State, _| {
                            let current = state
                                .settings_values
                                .get(&id_minus, &serde_json::json!(min))
                                .as_f64()
                                .unwrap_or(min);
                            let next = (current - step).max(min);
                            state
                                .settings_values
                                .set(id_minus.clone(), serde_json::json!(next));
                            let _ = state.save_settings();
                        })
                        .child(text("−").font(type_::LABEL).color(palette.text_primary)),
                )
                .child(
                    text(format!("{number}"))
                        .font(type_::LABEL)
                        .color(palette.text_primary),
                )
                .child(
                    row()
                        .key(format!("{id}-plus"))
                        .role("button")
                        .label("Increase")
                        .h(24.0)
                        .px(8.0)
                        .center()
                        .radius(5.0)
                        .fill(palette.surface_bg)
                        .border(1.0, palette.border_color)
                        .on_press_tx(move |state: &mut State, _| {
                            let current = state
                                .settings_values
                                .get(&id_plus, &serde_json::json!(min))
                                .as_f64()
                                .unwrap_or(min);
                            let next = (current + step).min(max);
                            state
                                .settings_values
                                .set(id_plus.clone(), serde_json::json!(next));
                            let _ = state.save_settings();
                        })
                        .child(text("+").font(type_::LABEL).color(palette.text_primary)),
                )
        }
        "color" => {
            let current = value.as_str().unwrap_or("").to_owned();
            let id = id.clone();
            let action_id = id.clone();
            row()
                .key(format!("{id}-color"))
                .role("button")
                .label(format!("{label}: {current}"))
                .h(26.0)
                .px(10.0)
                .gap(6.0)
                .center()
                .radius(5.0)
                .fill(palette.surface_bg)
                .border(1.0, palette.border_color)
                .on_press_tx(move |state: &mut State, _| {
                    let current = state
                        .settings_values
                        .get(&action_id, &serde_json::json!(""))
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    let next = next_preset_color(&current);
                    state
                        .settings_values
                        .set(action_id.clone(), serde_json::json!(next));
                    let _ = state.save_settings();
                })
                .child(
                    el().key(format!("{id}-swatch"))
                        .size(14.0, 14.0)
                        .radius(3.0)
                        .fill(parse_color_or(&current, palette.accent)),
                )
                .child(text(current).font(type_::LABEL).color(palette.text_primary))
        }
        _ => row().key(format!("{id}-value")).child(
            text(format!("{value}"))
                .font(type_::LABEL)
                .color(palette.text_muted)
                .wrap(),
        ),
    };

    setting_card_with(
        &format!("field-{id}"),
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                col()
                    .key(format!("{id}-label"))
                    .gap(2.0)
                    .child(text(label).font(type_::BODY).color(palette.text_primary))
                    .child(
                        text(field.control.clone())
                            .font(type_::LABEL)
                            .color(palette.text_faint),
                    ),
            )
            .child(editor),
        palette,
    )
}

/// One setting row with an editor appropriate to its control type. Values are validated by
/// `SettingDef::validate` before being stored and persisted under the preview data root.
fn setting_row(
    state: &State,
    setting: &clipboard_core::settings::SettingDef,
    palette: Palette,
) -> El {
    use clipboard_core::settings::Control;

    let value = state.settings_values.get(setting.key, &setting.default);
    let key = setting.key;
    let editor = match setting.control {
        Control::Toggle => {
            let on = value.as_bool().unwrap_or(false);
            let label = if on { "On" } else { "Off" };
            row()
                .key(format!("{key}-toggle"))
                .role("button")
                .label(format!("{}: {}", setting.label, label))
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
                        .settings_values
                        .get(key, &serde_json::json!(false))
                        .as_bool()
                        .unwrap_or(false);
                    state.settings_values.set(key, serde_json::json!(next));
                    let _ = state.save_settings();
                })
                .child(text(label).font(type_::LABEL).color(palette.text_primary))
        }
        Control::Select => {
            let current = value.as_str().unwrap_or("");
            row()
                .key(format!("{key}-select"))
                .role("button")
                .label(format!("{}: {}", setting.label, current))
                .h(26.0)
                .px(10.0)
                .center()
                .radius(5.0)
                .fill(palette.surface_bg)
                .border(1.0, palette.border_color)
                .on_press_tx(move |state: &mut State, _| {
                    let options = setting_options(key);
                    if options.is_empty() {
                        return;
                    }
                    let current = state
                        .settings_values
                        .get(key, &serde_json::json!(options[0]))
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    let next = options
                        .iter()
                        .position(|option| *option == current)
                        .map_or(options[0], |index| options[(index + 1) % options.len()]);
                    state.settings_values.set(key, serde_json::json!(next));
                    let _ = state.save_settings();
                })
                .child(text(current).font(type_::LABEL).color(palette.text_primary))
        }
        Control::Slider | Control::Number => {
            let number = value.as_f64().unwrap_or(0.0);
            row()
                .key(format!("{key}-number"))
                .role("button")
                .label(format!("{}: {}", setting.label, number))
                .h(26.0)
                .px(10.0)
                .center()
                .radius(5.0)
                .fill(palette.surface_bg)
                .border(1.0, palette.border_color)
                .on_press_tx(move |state: &mut State, _| {
                    let current = state
                        .settings_values
                        .get(key, &serde_json::json!(0.0))
                        .as_f64()
                        .unwrap_or(0.0);
                    let next = (current + 5.0).clamp(setting_min(key), setting_max(key));
                    state.settings_values.set(key, serde_json::json!(next));
                    let _ = state.save_settings();
                })
                .child(
                    text(format!("{number}"))
                        .font(type_::LABEL)
                        .color(palette.text_primary),
                )
        }
        _ => row().key(format!("{key}-readonly")).child(
            text(format!("{value}"))
                .font(type_::LABEL)
                .color(palette.text_muted),
        ),
    };

    setting_card_with(
        &format!("setting-{key}"),
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                text(setting.label)
                    .font(type_::BODY)
                    .color(palette.text_primary)
                    .min_w(180.0),
            )
            .child(editor),
        palette,
    )
}

fn setting_card_with(key: &str, content: El, palette: Palette) -> El {
    row()
        .key(key)
        .w_full()
        .px(12.0)
        .py(10.0)
        .radius(8.0)
        .fill(palette.card_bg)
        .border(1.0, palette.border_subtle)
        .child(content)
}

fn setting_options(key: &str) -> Vec<&'static str> {
    match key {
        "general.language" => vec!["system", "en", "zh-CN"],
        "general.windowEffect" => vec!["off", "acrylic", "mica"],
        "general.theme" => vec!["system", "light", "dark", "custom"],
        "general.uiFontFamily" => vec!["mono", "system"],
        "general.searchSuggestionMode" => vec!["off", "history"],
        _ => vec![],
    }
}

/// Increment for a numeric setting. Text capture bytes use a larger step; page sizes use 10.
fn number_step(key: &str) -> f64 {
    match key {
        "general.maxTextCaptureBytes" => 10_000.0,
        "general.windowTransparency" => 5.0,
        _ => 10.0,
    }
}

/// A small, explicit palette for colour settings. The released custom CSS text editor is gone
/// by ADR-01, so only enumerated token colours are offered here.
const PRESET_COLORS: [&str; 8] = [
    "#1a6ae8", "#2576f8", "#d32f2f", "#388e3c", "#f9a825", "#f5c842", "#666666", "#1a1a1a",
];

fn next_preset_color(current: &str) -> &'static str {
    match PRESET_COLORS.iter().position(|color| *color == current) {
        Some(index) => PRESET_COLORS[(index + 1) % PRESET_COLORS.len()],
        None => PRESET_COLORS[0],
    }
}

fn parse_color_or(value: &str, fallback: rune::Color) -> rune::Color {
    rune::color::hex(value).unwrap_or(fallback)
}

fn setting_min(key: &str) -> f64 {
    match key {
        "general.windowTransparency" => 60.0,
        "general.searchPageSizeLimit" | "general.pageSizeLimit" | "general.maxTextCaptureBytes" => {
            10.0
        }
        _ => 0.0,
    }
}

fn setting_max(key: &str) -> f64 {
    match key {
        "general.windowTransparency" => 100.0,
        "general.maxTextCaptureBytes" => 5_000_000.0,
        _ => 1000.0,
    }
}

pub fn secondary_key(_: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Escape => {
            tx.close_window();
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_steps_match_setting_ranges() {
        assert_eq!(number_step("general.windowTransparency"), 5.0);
        assert_eq!(number_step("general.maxTextCaptureBytes"), 10_000.0);
        assert_eq!(number_step("general.pageSizeLimit"), 10.0);
        assert!(
            setting_min("general.windowTransparency") < setting_max("general.windowTransparency")
        );
    }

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
}
