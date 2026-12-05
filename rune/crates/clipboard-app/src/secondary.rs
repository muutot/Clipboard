//! M4 secondary windows: settings and float panel.
//!
//! Both are `SharedWindowSpec<State>`: Rune keeps their state in sync with the main window and
//! closing one does not close the app (see `SharedWindowSpec` docs in the pinned revision). This
//! is the Rune equivalent of the released app's three WebviewWindows, without a WebView.

use rune::tok::type_;
use rune::{Cx, El, Key, KeyEvent, Tx, col, edit_access, row, text, text_input};

use crate::State;
use crate::palette::Palette;

/// Settings window view: the 29-section registry on the left, the selected panel's typed
/// controls on the right. This is the Rune equivalent of the Svelte nav tree + detail pane.
/// Sections with no typed settings yet still have a route; their panel says so honestly.
pub fn settings_view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = Palette::resolve(&state.config.general.theme, cx.system_dark());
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
    _state: &State,
    entries: &[clipboard_core::settings_registry::SectionEntry],
    selected: usize,
    palette: Palette,
) -> El {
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
        .children(entries.iter().enumerate().map(|(index, entry)| {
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
    let settings = &entry.panel.settings;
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
            text(format!("{} settings", settings.len()))
                .key("settings-count")
                .font(type_::LABEL)
                .color(palette.text_faint),
        )
        .children(settings.iter().map(|setting| {
            let value = state.settings_values.get(setting.key, &setting.default);
            row()
                .key(format!("setting-{}", setting.key))
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    text(setting.label)
                        .font(type_::BODY)
                        .color(palette.text_primary)
                        .min_w(180.0),
                )
                .child(
                    text(format!("{value}"))
                        .font(type_::LABEL)
                        .color(palette.text_muted)
                        .wrap(),
                )
        }))
        .child(
            text(if settings.is_empty() {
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
    let palette = Palette::resolve(&state.config.general.theme, cx.system_dark());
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

pub fn secondary_key(_: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Escape => {
            tx.close_window();
            true
        }
        _ => false,
    }
}
