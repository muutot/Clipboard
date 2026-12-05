//! M4 secondary windows: settings and float panel.
//!
//! Both are `SharedWindowSpec<State>`: Rune keeps their state in sync with the main window and
//! closing one does not close the app (see `SharedWindowSpec` docs in the pinned revision). This
//! is the Rune equivalent of the released app's three WebviewWindows, without a WebView.

use rune::tok::type_;
use rune::{Cx, El, Key, KeyEvent, Tx, col, edit_access, el, row, text, text_input};

use crate::State;
use crate::palette::Palette;

/// Settings window view: the 29-section registry on the left, the selected panel's typed
/// controls on the right. This is the Rune equivalent of the Svelte nav tree + detail pane.
/// Sections with no typed settings yet still have a route; their panel says so honestly.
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
        .child(
            row()
                .key("settings-title")
                .window_drag()
                .w_full()
                .h(34.0)
                .px(12.0)
                .center_y()
                .fill(palette.statusbar_bg)
                .child(
                    text("Clipboard — Settings")
                        .key("settings-heading")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(
                    text_input(&state.settings_query, type_::LABEL)
                        .key("settings-search")
                        .label("Search settings")
                        .w(220.0)
                        .h(26.0)
                        .px(8.0)
                        .radius(5.0)
                        .fill(palette.input_bg)
                        .color(palette.text_primary)
                        .on_edit(edit_access(|state: &mut crate::State| {
                            &mut state.settings_query
                        })),
                ),
        )
        .child(
            row()
                .key("settings-main")
                .w_full()
                .grow(1.0)
                .gap(10.0)
                .px(12.0)
                .py(12.0)
                .child(nav_pane(state, &entries, selected, palette))
                .child(detail_pane(state, current, palette)),
        )
}

fn nav_pane(
    state: &State,
    entries: &[clipboard_core::settings_registry::SectionEntry],
    selected: usize,
    palette: Palette,
) -> El {
    let query = state.settings_query.text.trim();
    let lower = query.to_ascii_lowercase();
    let hits = if query.is_empty() {
        None
    } else {
        Some(state.settings_index.matching_sections(query))
    };
    let visible: Vec<(usize, &clipboard_core::settings_registry::SectionEntry)> = entries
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
    col()
        .key("settings-nav")
        .w(168.0)
        .grow(1.0)
        .gap(2.0)
        .px(6.0)
        .py(8.0)
        .radius(8.0)
        .fill(palette.card_bg)
        .border(1.0, palette.border_subtle)
        .children(visible.into_iter().map(|(index, entry)| {
            let active = index == selected;
            row()
                .key(format!("nav-{}", entry.id))
                .role("button")
                .label(entry.label)
                .w_full()
                .h(26.0)
                .px(8.0)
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
                }))
        }))
}

fn detail_pane(
    state: &State,
    entry: &clipboard_core::settings_registry::SectionEntry,
    palette: Palette,
) -> El {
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
        .w_full()
        .grow(1.0)
        .gap(10.0)
        .px(14.0)
        .py(12.0)
        .radius(8.0)
        .fill(palette.card_bg)
        .border(1.0, palette.border_subtle)
        .child(
            text(format!(
                "{} / {} · batch {}",
                entry.section.as_str(),
                entry.label,
                entry.batch.as_str()
            ))
            .key("settings-breadcrumb")
            .font(type_::SECTION)
            .color(palette.text_muted),
        )
        .child(
            text(format!("{field_count} settings"))
                .key("settings-count")
                .font(type_::LABEL)
                .color(palette.text_faint),
        )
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
            col()
                .key("theme-pack-editor")
                .w_full()
                .gap(6.0)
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
                        .px(8.0)
                        .radius(5.0)
                        .fill(palette.input_bg)
                        .color(palette.text_primary)
                        .on_edit(edit_access(|state: &mut crate::State| &mut state.theme_json)),
                )
                .child(
                    row()
                        .key("theme-actions")
                        .w_full()
                        .gap(8.0)
                        .child(
                            row()
                                .key("theme-apply")
                                .role("button")
                                .label("Apply pack")
                                .h(26.0)
                                .px(10.0)
                                .center()
                                .radius(5.0)
                                .fill(palette.accent)
                                .on_press(|state: &mut crate::State| state.apply_theme_json())
                                .child(text("Apply").font(type_::LABEL).color(palette.text_primary)),
                        )
                        .child(
                            row()
                                .key("theme-export")
                                .role("button")
                                .label("Export pack")
                                .h(26.0)
                                .px(10.0)
                                .center()
                                .radius(5.0)
                                .fill(palette.surface_bg)
                                .border(1.0, palette.border_color)
                                .on_press_tx(|state: &mut crate::State, tx: &mut Tx| state.export_theme_json(tx))
                                .child(text("Export").font(type_::LABEL).color(palette.text_primary)),
                        ),
                )
                .child(
                    text(state.theme_status.as_deref().unwrap_or(""))
                        .key("theme-status")
                        .font(type_::LABEL)
                        .color(palette.text_muted)
                        .wrap(),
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
        )
}

/// Float panel: a narrow always-on-top window showing the most recently used live row.
pub fn float_view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let latest = state.rows.first();
    col()
        .key("float-root")
        .w_full()
        .h_full()
        .px(10.0)
        .py(8.0)
        .gap(6.0)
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
                ),
        )
        .child(match latest {
            Some(row) => col()
                .key("float-item")
                .w_full()
                .grow(1.0)
                .gap(4.0)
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
        return row()
            .key(format!("field-{}", field.id))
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
        _ => row().key(format!("{id}-value")).child(
            text(format!("{value}"))
                .font(type_::LABEL)
                .color(palette.text_muted)
                .wrap(),
        ),
    };

    row()
        .key(format!("field-{id}"))
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            text(label)
                .font(type_::BODY)
                .color(palette.text_primary)
                .min_w(180.0),
        )
        .child(editor)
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

    row()
        .key(format!("setting-{key}"))
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            text(setting.label)
                .font(type_::BODY)
                .color(palette.text_primary)
                .min_w(180.0),
        )
        .child(editor)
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
