//! M4 secondary windows: settings and float panel.
//!
//! Both are `SharedWindowSpec<State>`: Rune keeps their state in sync with the main window and
//! closing one does not close the app (see `SharedWindowSpec` docs in the pinned revision). This
//! is the Rune equivalent of the released app's three WebviewWindows, without a WebView.

use rune::tok::type_;
use rune::{Cx, El, Key, KeyEvent, Tx, col, row, text};

use crate::State;
use crate::palette::Palette;

/// Settings window view. M3's full 29-section tree is not built yet; this renders the live
/// configuration facts and the token identity so the window is real, not a placeholder that
/// pretends settings are implemented.
pub fn settings_view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = Palette::resolve(&state.config.general.theme, cx.system_dark());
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
                ),
        )
        .child(
            col()
                .key("settings-body")
                .w_full()
                .grow(1.0)
                .gap(10.0)
                .px(16.0)
                .py(14.0)
                .child(
                    text("Settings panels arrive with the M3 UI migration.")
                        .key("settings-note")
                        .font(type_::BODY)
                        .color(palette.text_secondary)
                        .wrap(),
                )
                .child(fact("theme", "Theme", &state.config.general.theme, palette))
                .child(fact(
                    "language",
                    "Language",
                    &state.config.general.language,
                    palette,
                ))
                .child(fact(
                    "opacity",
                    "Window opacity",
                    &format!("{}%", state.config.general.window_transparency),
                    palette,
                ))
                .child(fact(
                    "effect",
                    "Window effect",
                    &state.config.general.window_effect,
                    palette,
                ))
                .child(fact(
                    "shortcut",
                    "Global shortcut",
                    state
                        .shortcut_status
                        .as_deref()
                        .unwrap_or("Ctrl+Alt+Shift+C (registered)"),
                    palette,
                ))
                .child(fact(
                    "platform",
                    "Platform",
                    &clipboard_core::platform::Capabilities::current().describe(),
                    palette,
                )),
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

fn fact(key: &'static str, label: &str, value: &str, palette: Palette) -> El {
    row()
        .key(key)
        .w_full()
        .gap(12.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(100.0),
        )
        .child(
            text(value)
                .font(type_::BODY)
                .color(palette.text_primary)
                .wrap(),
        )
}
