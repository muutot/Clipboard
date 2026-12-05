//! The M0 skeleton view.
//!
//! It renders the facts the skeleton can prove — where config came from, which values were read,
//! where logs go — and two actions that exercise the tray lifecycle (hide and quit). It does not
//! render any history card, search result or setting: those arrive in M1–M3 and must not be
//! mistaken for working features.

use rune::tok::type_;
use rune::{Cx, El, Tx, col, el, row, text};

use crate::State;
use crate::palette::Palette;

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = Palette::resolve(&state.config.general.theme, cx.system_dark());
    let alpha = state.config.general.window_transparency as f32 / 100.0;

    col()
        .key("m0-root")
        .w_full()
        .h_full()
        .fill(palette.bg_app.alpha(alpha))
        .child(title_bar(palette))
        .child(
            col()
                .key("m0-body")
                .w_full()
                .grow(1.0)
                .gap(10.0)
                .px(20.0)
                .py(16.0)
                .child(
                    text("Rune preview — M0 skeleton")
                        .key("m0-title")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(
                    text("The Rune build can start, read the released settings, and stay in the tray. History, search and settings are not implemented yet.")
                        .key("m0-intro")
                        .font(type_::BODY)
                        .color(palette.text_secondary)
                        .wrap(),
                )
                .child(
                    col()
                        .key("m0-facts")
                        .w_full()
                        .gap(8.0)
                        .px(14.0)
                        .py(12.0)
                        .radius(8.0)
                        .fill(palette.card_bg)
                        .border(1.0, palette.border_subtle)
                        .child(fact(
                            "config",
                            "Configuration",
                            if state.config_loaded { &state.config_source } else { "none (defaults in use)" },
                            palette,
                        ))
                        .child(fact("data-root", "Preview data", &state.data_root, palette))
                        .child(fact(
                            "log-file",
                            "Log",
                            state.log_path.as_deref().unwrap_or("unavailable"),
                            palette,
                        ))
                        .child(fact(
                            "theme",
                            "Theme / language",
                            &format!(
                                "{} / {}",
                                state.config.general.theme,
                                state.config.general.language
                            ),
                            palette,
                        ))
                        .child(fact(
                            "window",
                            "Window",
                            &format!(
                                "{}x{} · {}% opacity · {} effect · {}",
                                state.config.window.width.unwrap_or(730),
                                state.config.window.height.unwrap_or(700),
                                state.config.general.window_transparency,
                                state.config.general.window_effect,
                                if state.config.window.close_to_tray {
                                    "close hides to tray"
                                } else {
                                    "close quits"
                                },
                            ),
                            palette,
                        ))
                        .child(fact("instance", "Single instance", crate::APP_ID, palette)),
                )
                .child(
                    text("Everything above is read-only. The preview writes only its own data directory and log file.")
                        .key("m0-readonly-note")
                        .font(type_::LABEL)
                        .color(palette.text_muted)
                        .wrap(),
                ),
        )
        .child(status_bar(palette))
}

fn title_bar(palette: Palette) -> El {
    // A borderless window needs an explicit drag region; without it the window cannot be moved.
    row()
        .key("m0-titlebar")
        .window_drag()
        .w_full()
        .h(34.0)
        .px(14.0)
        .gap(8.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .child(
            el().key("m0-logo")
                .size(10.0, 10.0)
                .radius(5.0)
                .fill(palette.accent),
        )
        .child(
            text("Clipboard")
                .key("m0-app-name")
                .font(type_::TITLE)
                .color(palette.text_primary),
        )
        .child(
            text("Rune preview")
                .key("m0-badge")
                .font(type_::LABEL)
                .color(palette.text_muted),
        )
}

fn status_bar(palette: Palette) -> El {
    row()
        .key("m0-status")
        .w_full()
        .h(44.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .border(1.0, palette.border_subtle)
        .child(
            text("Esc hides · Ctrl/Cmd Q quits")
                .key("m0-shortcuts")
                .font(type_::LABEL)
                .color(palette.text_muted),
        )
        .child(el().key("m0-spacer").grow(1.0))
        .child(button("m0-hide", "Hide", palette, |_, tx| {
            tx.close_window()
        }))
        .child(button("m0-quit", "Quit", palette, |_, tx| tx.quit()))
}

fn fact(key: &'static str, label: &str, value: &str, palette: Palette) -> El {
    row()
        .key(key)
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            text(label)
                .key(format!("{key}-label"))
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(120.0),
        )
        .child(
            text(value)
                .key(format!("{key}-value"))
                .font(type_::BODY)
                .color(palette.text_primary)
                .wrap(),
        )
}

fn button(key: &'static str, label: &str, palette: Palette, action: fn(&mut State, &mut Tx)) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(6.0)
        .fill(palette.surface_bg)
        .border(1.0, palette.border_color)
        .on_press_tx(action)
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.text_primary))
}
