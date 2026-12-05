//! The M1 read-only main path: search box, virtualized history list, detail pane.
//!
//! The history rows come from `clipboard_core::history`, which opens the released SQLite file
//! read-only. Nothing here is editable: capture and mutation are M2.

use std::borrow::Cow;

use rune::tok::type_;
use rune::{Cx, El, GrowthSpec, ScrollSpec, Tx, col, edit_access, el, row, text, text_input};

use crate::State;
use crate::palette::Palette;

const ROW_HEIGHT: f32 = 56.0;

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let alpha = state.config.general.window_transparency as f32 / 100.0;

    col()
        .key("m1-root")
        .w_full()
        .h_full()
        .fill(palette.bg_app.alpha(alpha))
        .child(title_bar(palette))
        .child(search_row(state, palette))
        .child(
            row()
                .key("m1-main")
                .w_full()
                .grow(1.0)
                .gap(10.0)
                .px(12.0)
                .py(10.0)
                .child(history_list(state, palette))
                .child(detail_pane(state, palette)),
        )
        .child(action_bar(state, palette))
        .child(status_bar(state, palette))
}

fn action_bar(state: &State, palette: Palette) -> El {
    let db_label = if state.use_preview {
        "DB: preview (writable)"
    } else {
        "DB: released (read-only)"
    };
    let action = state.last_action.as_deref().unwrap_or("");
    row()
        .key("m2-actions")
        .w_full()
        .h(32.0)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .fill(palette.surface_bg)
        .border(1.0, palette.border_subtle)
        .child(
            text(db_label)
                .key("m2-db")
                .font(type_::LABEL)
                .color(palette.accent),
        )
        .child(button("m2-switch", "Switch", palette, |state, _| {
            let result = state.toggle_preview();
            state.report(result);
        }))
        .child(button("m2-capture", "Capture", palette, |state, _| {
            let result = state.capture_test();
            state.report(result);
        }))
        .child(button("m2-favorite", "Favorite", palette, |state, _| {
            let result = state.toggle_favorite_selected();
            state.report(result);
        }))
        .child(button("m2-delete", "Delete", palette, |state, _| {
            let result = state.delete_selected();
            state.report(result);
        }))
        .child(button("m2-restore", "Restore", palette, |state, _| {
            let result = state.restore_selected();
            state.report(result);
        }))
        .child(el().key("m2-spacer").grow(1.0))
        .child(
            text(action)
                .key("m2-action")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .wrap(),
        )
}

fn title_bar(palette: Palette) -> El {
    row()
        .key("m1-titlebar")
        .window_drag()
        .w_full()
        .h(30.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .child(
            el().key("m1-logo")
                .size(9.0, 9.0)
                .radius(5.0)
                .fill(palette.accent),
        )
        .child(
            text("Clipboard")
                .key("m1-app-name")
                .font(type_::TITLE)
                .color(palette.text_primary),
        )
        .child(
            text("Rune preview · M1")
                .key("m1-badge")
                .font(type_::LABEL)
                .color(palette.text_muted),
        )
}

fn search_row(state: &State, palette: Palette) -> El {
    row()
        .key("m1-search-row")
        .w_full()
        .h(44.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(palette.surface_bg)
        .border(1.0, palette.border_subtle)
        .child(
            text_input(&state.search, type_::BODY)
                .key("m1-search")
                .w_full()
                .h(30.0)
                .px(10.0)
                .radius(6.0)
                .fill(palette.input_bg)
                .color(palette.text_primary)
                .label("Search clipboard history")
                .on_edit(edit_access(|state: &mut State| &mut state.search)),
        )
        .child(button("m1-hide", "Hide", palette, |_, tx| {
            tx.close_window()
        }))
        .child(button("m1-quit", "Quit", palette, |_, tx| tx.quit()))
}

fn history_list(state: &State, palette: Palette) -> El {
    let count = state.rows.len();
    col()
        .key("m1-list-wrap")
        .w_full()
        .grow(1.0)
        .gap(6.0)
        .child(
            text(if count == 0 {
                "No matching history"
            } else {
                "History"
            })
            .key("m1-list-title")
            .font(type_::SECTION)
            .color(palette.text_muted),
        )
        .child(
            col()
                .key("m1-list-scroll")
                .w_full()
                .grow(1.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    col()
                        .key("m1-rows")
                        .w_full()
                        .growth(GrowthSpec::default())
                        .virtual_rows(
                            count,
                            ROW_HEIGHT,
                            |state: &State, index| -> Cow<'_, str> {
                                state
                                    .rows
                                    .get(index)
                                    .map_or_else(|| "".into(), |row| row.id.as_str().into())
                            },
                            move |state: &State, index| history_row(state, index, palette),
                        ),
                ),
        )
}

fn history_row(state: &State, index: usize, palette: Palette) -> El {
    let Some(row) = state.rows.get(index) else {
        return el().key("m1-row-missing");
    };
    let selected = state.selected == Some(index);
    let fill = if selected {
        palette.hover_bg
    } else {
        palette.card_bg
    };
    let id = row.id.clone();

    col()
        .key(format!("m1-row-{}", row.id))
        .role("button")
        .label(format!("{}, {}", row.title, row.preview))
        .w_full()
        .h(ROW_HEIGHT - 4.0)
        .px(10.0)
        .py(6.0)
        .gap(3.0)
        .radius(6.0)
        .fill(fill)
        .border(
            1.0,
            if selected {
                palette.accent
            } else {
                palette.border_subtle
            },
        )
        .on_press_tx(move |state: &mut State, _tx: &mut Tx| state.select_by_id(&id))
        .child(row_text(&row.title, type_::LABEL, palette.text_primary))
        .child(row_text(&row.preview, type_::BODY, palette.text_secondary))
        .child(row_text(
            &format!("{} · {}", row.kind, row.source_app),
            type_::LABEL,
            palette.text_faint,
        ))
}

fn row_text(content: &str, style: rune::tok::TextStyle, color: rune::Color) -> El {
    text(content).font(style).color(color).wrap()
}

fn detail_pane(state: &State, palette: Palette) -> El {
    let detail = state.detail.as_ref();
    col()
        .key("m1-detail")
        .w(280.0)
        .grow(1.0)
        .gap(8.0)
        .px(12.0)
        .py(10.0)
        .radius(8.0)
        .fill(palette.card_bg)
        .border(1.0, palette.border_subtle)
        .child(
            text("Detail")
                .key("m1-detail-title")
                .font(type_::SECTION)
                .color(palette.text_muted),
        )
        .child(
            text(format!(
                "DB: {} · config: {}",
                if state.config_source.is_empty() {
                    "defaults"
                } else {
                    "released"
                },
                if state.config_source.is_empty() {
                    "defaults"
                } else {
                    &state.config_source
                }
            ))
            .key("m1-detail-source")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .wrap(),
        )
        .child(match detail {
            Some(detail) => col()
                .key("m1-detail-body")
                .w_full()
                .grow(1.0)
                .gap(8.0)
                .child(
                    text(&detail.title)
                        .key("m1-detail-heading")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(
                    text(&detail.text)
                        .key("m1-detail-text")
                        .font(type_::BODY)
                        .color(palette.text_primary)
                        .wrap()
                        .selectable(true),
                )
                .child(
                    text(format!(
                        "{} · {} · Enter copies",
                        content_type_label(detail),
                        detail.source_app
                    ))
                    .key("m1-detail-meta")
                    .font(type_::LABEL)
                    .color(palette.text_muted),
                )
                .child(if let Some(image) = &state.preview_image {
                    el().key("m5-image-preview")
                        .w_full()
                        .h(180.0)
                        .radius(6.0)
                        .role("img")
                        .label("Image preview")
                        .pixels_fit(image.pixels(), rune::SurfaceFit::Fit)
                } else {
                    el().key("m5-image-empty")
                })
                .child(
                    text(state.image_status.as_deref().unwrap_or(""))
                        .key("m5-image-status")
                        .font(type_::LABEL)
                        .color(palette.text_faint)
                        .wrap(),
                )
                .child(
                    text(if detail.resource_path.is_empty() {
                        String::new()
                    } else {
                        format!("Resource: {}", detail.resource_path)
                    })
                    .key("m5-resource")
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .wrap(),
                ),
            None => text("Select a row to preview its full text.")
                .key("m1-detail-empty")
                .font(type_::BODY)
                .color(palette.text_muted)
                .wrap(),
        })
}

/// M5: text payloads are classified into one of the ten content types the released app shows.
/// Image/file resources are previewed by M5's later phases; this badge is the honest entry point.
fn content_type_label(detail: &clipboard_core::history::HistoryDetail) -> &'static str {
    clipboard_core::content::ContentType::detect(&detail.kind, &detail.text).as_str()
}

fn status_bar(state: &State, palette: Palette) -> El {
    let status = if let Some(error) = &state.shortcut_status {
        format!("Shortcut conflict: {error}")
    } else if let Some(error) = &state.history_error {
        format!("Database: {error}")
    } else {
        format!(
            "{} rows · Ctrl+Alt+Shift+C shows · ↑↓ navigate · Enter copies · Esc hides · data: {}",
            state.rows.len(),
            state.data_root
        )
    };
    row()
        .key("m1-status")
        .w_full()
        .h(30.0)
        .px(12.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .border(1.0, palette.border_subtle)
        .child(
            text(status)
                .key("m1-status-text")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .wrap(),
        )
}

fn button(key: &'static str, label: &str, palette: Palette, action: fn(&mut State, &mut Tx)) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(26.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .fill(palette.surface_bg)
        .border(1.0, palette.border_color)
        .on_press_tx(action)
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.text_primary))
}
