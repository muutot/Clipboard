//! Main-window view: a native Rune rendering of the released Tauri layout.
//!
//! Structure mirrors `src/routes/+page.svelte` at window size 730x700:
//!   search header (drag) -> filter toolbar (drag) -> history list | detail pane
//!   -> write-action bar -> status bar.
//!
//! The history rows come from `clipboard_core::history`, which opens the released SQLite file
//! read-only. Nothing here is editable in the released DB: capture and mutation are M2 and use
//! the preview-owned store only.

use std::borrow::Cow;

use rune::tok::type_;
use rune::{Cx, El, GrowthSpec, ScrollSpec, Tx, col, edit_access, el, row, text, text_input};

use crate::State;
use crate::palette::Palette;

const ROW_HEIGHT: f32 = 60.0;
const DETAIL_WIDTH: f32 = 268.0;

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let alpha = state.config.general.window_transparency as f32 / 100.0;

    col()
        .key("m1-root")
        .w_full()
        .h_full()
        .fill(palette.bg_app.alpha(alpha))
        .child(search_header(state, palette))
        .child(filter_toolbar(state, palette))
        .child(
            row()
                .key("m1-main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .px(10.0)
                .py(6.0)
                .child(history_list(state, palette))
                .child(detail_pane(state, palette)),
        )
        .child(action_bar(state, palette))
        .child(status_bar(state, palette))
}

/// Top drag band: one large, borderless search input plus the window brand, matching
/// `SearchHeader.svelte` (input on the left, app icon on the right, no visible border).
fn search_header(state: &State, palette: Palette) -> El {
    let searching = !state.search.text.is_empty();
    let mut children = vec![
        text_input(&state.search, type_::TITLE)
            .key("m1-search")
            .grow(1.0)
            .h(38.0)
            .px(4.0)
            .color(palette.text_primary)
            .label(if searching {
                "Search clipboard history"
            } else {
                "Search"
            })
            .on_edit(edit_access(|state: &mut State| &mut state.search)),
    ];
    if searching {
        children.push(
            row()
                .key("m1-search-clear")
                .role("button")
                .label("Clear search")
                .size(22.0, 22.0)
                .center()
                .radius(11.0)
                .fill(palette.hover_bg)
                .on_press(|state: &mut State| state.search.clear())
                .child(text("×").font(type_::TITLE).color(palette.text_muted)),
        );
    }
    children.push(
        el().key("m1-brand")
            .size(22.0, 22.0)
            .radius(6.0)
            .fill(palette.accent),
    );
    row()
        .key("m1-search-header")
        .window_drag()
        .w_full()
        .h(52.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .children(children)
}

/// Compact group tabs plus window actions, matching `Toolbar.svelte`: a tab strip on the left,
/// dropdown/action buttons on the right. In the preview the history groups are surfaced as a
/// filter row; the active group is highlighted with the selection colour.
fn filter_toolbar(state: &State, palette: Palette) -> El {
    let count = state.rows.len();
    let source = if state.use_preview {
        "preview"
    } else {
        "released"
    };
    row()
        .key("m1-toolbar")
        .window_drag()
        .w_full()
        .h(38.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .child(
            row()
                .key("m1-filters")
                .role("tablist")
                .label("History groups")
                .gap(4.0)
                .center_y()
                .child(filter_tab("All", true, palette))
                .child(filter_tab("Text", false, palette))
                .child(filter_tab("Links", false, palette))
                .child(filter_tab("Images", false, palette))
                .child(filter_tab("Files", false, palette)),
        )
        .child(el().key("m1-toolbar-spacer").grow(1.0))
        .child(
            text(format!("{count} · {source}"))
                .key("m1-toolbar-count")
                .font(type_::LABEL)
                .color(palette.text_faint),
        )
        .child(
            button("m1-hide", "Hide", palette, |_, tx| tx.close_window())
                .h(24.0)
                .px(8.0),
        )
        .child(
            button("m1-quit", "Quit", palette, |_, tx| tx.quit())
                .h(24.0)
                .px(8.0),
        )
}

fn filter_tab(label: &'static str, active: bool, palette: Palette) -> El {
    row()
        .key(format!("m1-filter-{label}"))
        .role("tab")
        .label(label)
        .checked(active)
        .h(26.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .fill(if active {
            palette.hover_bg
        } else {
            palette.card_bg
        })
        .child(text(label).font(type_::LABEL).color(if active {
            palette.accent
        } else {
            palette.text_secondary
        }))
}

fn history_list(state: &State, palette: Palette) -> El {
    let count = state.rows.len();
    col()
        .key("m1-list-wrap")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(6.0)
        .child(
            row()
                .key("m1-list-heading")
                .w_full()
                .h(20.0)
                .center_y()
                .child(
                    text("History")
                        .key("m1-list-title")
                        .font(type_::SECTION)
                        .color(palette.text_secondary),
                )
                .child(el().key("m1-list-heading-spacer").grow(1.0))
                .child(
                    text(if count == 0 {
                        "No history".to_owned()
                    } else {
                        format!("{count} items")
                    })
                    .key("m1-list-count")
                    .font(type_::LABEL)
                    .color(palette.text_faint),
                ),
        )
        .child(if count == 0 {
            col()
                .key("m1-list-empty")
                .w_full()
                .grow(1.0)
                .center()
                .gap(8.0)
                .child(
                    el().key("m1-empty-icon")
                        .size(24.0, 24.0)
                        .radius(6.0)
                        .fill(palette.hover_bg),
                )
                .child(
                    text("No clipboard history yet")
                        .key("m1-empty-title")
                        .font(type_::BODY)
                        .color(palette.text_secondary),
                )
                .child(
                    text("Copy something, or switch to the preview database to capture.")
                        .key("m1-empty-hint")
                        .font(type_::LABEL)
                        .color(palette.text_faint)
                        .wrap(),
                )
        } else {
            col()
                .key("m1-list-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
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
                )
        })
}

fn history_row(state: &State, index: usize, palette: Palette) -> El {
    let Some(row) = state.rows.get(index) else {
        return el().key("m1-row-missing");
    };
    let selected = state.selected == Some(index);
    let id = row.id.clone();

    col()
        .key(format!("m1-row-{}", row.id))
        .role("button")
        .label(format!("{}, {}", row.title, row.preview))
        .w_full()
        .h(ROW_HEIGHT - 6.0)
        .px(12.0)
        .py(6.0)
        .gap(2.0)
        .radius(8.0)
        .fill(if selected {
            palette.hover_bg
        } else {
            palette.card_bg
        })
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
        .w(DETAIL_WIDTH)
        .min_h(0.0)
        .gap(10.0)
        .px(14.0)
        .py(12.0)
        .radius(9.0)
        .fill(palette.card_bg)
        .border(1.0, palette.border_subtle)
        .child(
            row()
                .key("m1-detail-header")
                .w_full()
                .center_y()
                .child(
                    text("Details")
                        .key("m1-detail-title")
                        .font(type_::SECTION)
                        .color(palette.text_primary),
                )
                .child(el().key("m1-detail-header-spacer").grow(1.0))
                .child(
                    el().key("m1-detail-accent")
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(palette.accent),
                ),
        )
        .child(
            text(format!(
                "DB {} · config {}",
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
        .child(rule(palette))
        .child(match detail {
            Some(detail) => col()
                .key("m1-detail-body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(8.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    text(&detail.title)
                        .key("m1-detail-heading")
                        .font(type_::TITLE)
                        .color(palette.text_primary)
                        .wrap(),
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
                    .color(palette.text_muted)
                    .wrap(),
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
            None => col()
                .key("m1-detail-empty")
                .w_full()
                .grow(1.0)
                .center()
                .gap(8.0)
                .child(
                    el().key("m1-detail-empty-icon")
                        .size(28.0, 28.0)
                        .radius(8.0)
                        .fill(palette.hover_bg),
                )
                .child(
                    text("Select a row to preview its full text.")
                        .key("m1-detail-empty-text")
                        .font(type_::BODY)
                        .color(palette.text_muted)
                        .wrap(),
                ),
        })
}

fn rule(palette: Palette) -> El {
    el().key("m1-detail-rule")
        .w_full()
        .h(1.0)
        .fill(palette.border_subtle)
}

/// M5: text payloads are classified into one of the ten content types the released app shows.
/// Image/file resources are previewed by M5's later phases; this badge is the honest entry point.
fn content_type_label(detail: &clipboard_core::history::HistoryDetail) -> &'static str {
    clipboard_core::content::ContentType::detect(&detail.kind, &detail.text).as_str()
}

/// Write-action bar, mirroring the released app's BulkBar: it sits directly above the status bar
/// and keeps all M2 write operations one click away. A neutral DB badge occupies the left edge.
fn action_bar(state: &State, palette: Palette) -> El {
    let db_label = if state.use_preview {
        "Preview DB (writable)"
    } else {
        "Released DB (read-only)"
    };
    let action = state.last_action.as_deref().unwrap_or("");
    row()
        .key("m2-actions")
        .w_full()
        .h(40.0)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .fill(palette.surface_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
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
            text(if action.is_empty() {
                format!("data: {}", state.data_root)
            } else {
                action.to_owned()
            })
            .key("m2-action")
            .font(type_::LABEL)
            .color(palette.text_muted)
            .wrap(),
        )
}

/// Footer mirroring `StatusBar.svelte`: a small live dot + runtime label on the left, a flexible
/// status message in the middle, and the record count pinned to the right.
fn status_bar(state: &State, palette: Palette) -> El {
    let (message, message_color) = if let Some(error) = &state.shortcut_status {
        (format!("Shortcut conflict: {error}"), palette.danger)
    } else if let Some(error) = &state.history_error {
        (format!("Database: {error}"), palette.danger)
    } else if let Some(action) = &state.last_action {
        (action.clone(), palette.success)
    } else {
        (
            "↑↓ navigate · Enter copies · Esc hides".to_owned(),
            palette.text_muted,
        )
    };
    row()
        .key("m1-status")
        .w_full()
        .h(32.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
        .child(
            el().key("m1-status-dot")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(palette.success),
        )
        .child(
            text("Rune preview · core connected")
                .key("m1-status-runtime")
                .font(type_::LABEL)
                .color(palette.text_faint),
        )
        .child(
            text(message)
                .key("m1-status-text")
                .font(type_::LABEL)
                .color(message_color)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            text(format!("{} rows", state.rows.len()))
                .key("m1-status-count")
                .font(type_::LABEL)
                .color(palette.text_faint),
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
