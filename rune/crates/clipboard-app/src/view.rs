//! Main-window view: a native Rune rendering of the released Tauri layout.
//!
//! Structure mirrors `src/routes/+page.svelte` at window size 730x700:
//!   search header (drag) -> filter toolbar (drag) -> history list | detail pane
//!   -> write-action bar -> status bar.
//!
//! The history rows come from `clipboard_core::history`, which opens the released SQLite file
//! read-only. Nothing here is editable in the released DB: capture and mutation are M2 and use
//! the preview-owned store only.

mod ui_detail;

use std::borrow::Cow;

use rune::tok::type_;
use rune::{Cx, El, GrowthSpec, ScrollSpec, Tx, col, edit_access, el, row, text, text_input};

use crate::HistoryFilterKind;
use crate::State;
use crate::palette::Palette;

const ROW_HEIGHT: f32 = 60.0;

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
                .px(11.0)
                .py(6.0)
                // Tauri default (non-split): the list owns the full width; the detail panel is
                // an overlay popup, not a permanent split column.
                .child(history_list(state, palette)),
        )
        .child(action_bar(state, palette))
        .child(status_bar(state, palette))
        // Tauri `DetailPanel` (non-split) is an absolutely positioned right-side popup over the
        // list: 75% width, left border, shadow, z-index 52, with an `onclose` control. Render it
        // last on the root so it paints above the normal flow; Rune's out-of-flow `pin` children
        // draw in tree order, so this layer sits over the full-window content. The list stays
        // visible under the remaining 25% on the left.
        .child(if state.detail_open && state.detail.is_some() {
            detail_overlay(state, palette, cx)
        } else {
            el().key("m1-detail-overlay-hidden")
        })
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
                .hover_fill(palette.border_color)
                .on_press(|state: &mut State| state.search.clear())
                .child(text("×").font(type_::TITLE).color(palette.text_muted)),
        );
    }
    children.push(
        el().key("m1-brand")
            .size(26.0, 26.0)
            .radius(8.0)
            .fill(palette.accent)
            .shadow(1.0, 4.0, palette.accent.alpha(0.35)),
    );
    row()
        .key("m1-search-header")
        .window_drag()
        .w_full()
        .h(48.0)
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
        .h(34.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .child(
            row()
                .key("m1-filters")
                .role("tablist")
                .label("History groups")
                .gap(3.0)
                .center_y()
                // The 6-tab strip must give way to the right-side Hide/Quit controls when the
                // window narrows (e.g. the 520px detail/fixture breakpoint). Without elastic
                // shrink the strip keeps its ~330pt natural width and pushes Quit 14px out of
                // the viewport. `min_w(0)` + `shrink()` lets it compress; each tab keeps its
                // role/label and its text truncates, so all six remain reachable.
                .min_w(0.0)
                .shrink()
                .child(filter_tab(
                    "All",
                    state.active_filter == HistoryFilterKind::All,
                    palette,
                    |state: &mut State| state.set_filter(HistoryFilterKind::All),
                ))
                .child(filter_tab(
                    "Text",
                    state.active_filter == HistoryFilterKind::Text,
                    palette,
                    |state: &mut State| state.set_filter(HistoryFilterKind::Text),
                ))
                .child(filter_tab(
                    "Links",
                    state.active_filter == HistoryFilterKind::Links,
                    palette,
                    |state: &mut State| state.set_filter(HistoryFilterKind::Links),
                ))
                .child(filter_tab(
                    "Images",
                    state.active_filter == HistoryFilterKind::Images,
                    palette,
                    |state: &mut State| state.set_filter(HistoryFilterKind::Images),
                ))
                .child(filter_tab(
                    "Files",
                    state.active_filter == HistoryFilterKind::Files,
                    palette,
                    |state: &mut State| state.set_filter(HistoryFilterKind::Files),
                ))
                .child(filter_tab(
                    "Recycle",
                    state.active_filter == HistoryFilterKind::Recycle,
                    palette,
                    |state: &mut State| state.set_filter(HistoryFilterKind::Recycle),
                )),
        )
        .child(el().key("m1-toolbar-spacer").grow(1.0))
        .child(
            text(format!("{count} · {source}"))
                .key("m1-toolbar-count")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .shrink_by(0.0),
        )
        .child(secondary_button(
            "m1-open-settings",
            "Settings",
            palette,
            |state, _| {
                if let Some(handle) = &state.settings_window {
                    handle.open();
                }
            },
        ))
        .child(secondary_button(
            "m1-open-float",
            "Quick",
            palette,
            |state, _| {
                if let Some(handle) = &state.float_window {
                    handle.open();
                }
            },
        ))
        .child(
            button("m1-hide", "Hide", palette, |_, tx| tx.close_window())
                .h(24.0)
                .px(8.0)
                .shrink_by(0.0),
        )
        .child(
            button("m1-quit", "Quit", palette, |_, tx| tx.quit())
                .h(24.0)
                .px(8.0)
                .shrink_by(0.0),
        )
}

fn filter_tab(label: &'static str, active: bool, palette: Palette, on_press: fn(&mut State)) -> El {
    row()
        .key(format!("m1-filter-{label}"))
        .role("tab")
        .label(label)
        .checked(active)
        .h(26.0)
        .px(11.0)
        .center()
        .radius(7.0)
        // Tauri Toolbar.svelte: filters rest transparent and paint --hover-bg on hover; the
        // active tab keeps a quiet neutral fill, with accent reserved for the "All" tab text.
        .fill(if active {
            palette.hover_bg
        } else {
            palette.card_bg
        })
        .hover_fill(palette.hover_bg)
        .press_fill(palette.hover_bg)
        .on_press(on_press)
        .focusable(true)
        // Shrink with the strip at narrow widths; the text truncates rather than hiding the tab.
        .min_w(0.0)
        .shrink()
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if active {
                    palette.accent
                } else {
                    palette.text_secondary
                })
                .min_w(0.0)
                .truncate(),
        )
}

fn history_list(state: &State, palette: Palette) -> El {
    let count = state.rows.len();
    col()
        .key("m1-list-wrap")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(4.0)
        .child(
            row()
                .key("m1-list-heading")
                .w_full()
                .h(18.0)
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
                    .color(palette.text_faint)
                    .truncate(),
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
                        .size(32.0, 32.0)
                        .radius(9.0)
                        .fill(palette.hover_bg)
                        .border(1.0, palette.border_subtle),
                )
                .child(
                    text("No clipboard history yet")
                        .key("m1-empty-title")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(
                    text("Copy something, or switch to the preview database to capture.")
                        .key("m1-empty-hint")
                        .font(type_::LABEL)
                        .color(palette.text_muted)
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
        .px(8.0)
        .pt(6.0)
        .pb(4.0)
        .gap(2.0)
        .radius(7.0)
        // Tauri ClipboardCard: transparent at rest, --hover-bg on hover, selection colour mixed
        // into the selected surface. Never a permanently elevated card.
        .fill(if selected {
            palette.accent.alpha(0.14)
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(palette.hover_bg)
        .press_fill(palette.hover_bg)
        .border(
            1.0,
            if selected {
                palette.accent.alpha(0.70)
            } else {
                rune::Color::TRANSPARENT
            },
        )
        .hover_border(palette.border_color)
        .clip_rounded(7.0)
        .on_press_tx(move |state: &mut State, _tx: &mut Tx| state.select_by_id(&id))
        // Tauri card hierarchy: title 13px (--font-size-cardTitle, inherited normal weight),
        // preview 11px (--font-size-cardPreview), meta 11px (--font-size-secondary).
        // Rune's coarsest type tokens are BODY 13/400, LABEL 12/500, SECTION 11.5/600,
        // TITLE 13/600; BODY matches the title exactly, SECTION is the nearest 11px token
        // (11.5/600, no exact 11/400 exists) for preview and meta.
        .child(row_text(&row.title, type_::BODY, palette.text_primary))
        .child(row_text(
            &row.preview,
            type_::SECTION,
            palette.text_secondary,
        ))
        .child(row_text(
            &format!("{} · {}", row.kind, row.source_app),
            type_::SECTION,
            palette.text_faint,
        ))
}

/// One-line, ellipsised row text. Row height is fixed (virtualised), so wrapping here lets a
/// multi-line title/preview paint outside its row and overlap its neighbour — the exact overlap
/// seen when selecting the markdown fixture next to the code fixture. Rune's `.truncate()` still
/// lays out embedded newlines as separate lines, so flatten them to single spaces before display
/// (the Svelte card clamps title/preview to one line too). The `label` above keeps the full text
/// for screen readers.
fn row_text(content: &str, style: rune::tok::TextStyle, color: rune::Color) -> El {
    text(row_text_line(content))
        .font(style)
        .color(color)
        .truncate()
}

/// Flattens embedded newlines/tabs to single spaces so a fixed-height virtual row paints on one
/// line. Hot path: the common case has no whitespace to collapse, so borrow instead of allocating.
/// When flattening is needed, write into one `String` rather than collecting a `Vec<&str>` first —
/// this runs for every visible virtual row on every frame.
fn row_text_line(content: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;

    let mut chars = content.chars();
    let needs_flatten = chars.any(|ch| ch.is_whitespace() && ch != ' ')
        || content.starts_with(' ')
        || content.ends_with(' ')
        || content.contains("  ");
    if !needs_flatten {
        return Cow::Borrowed(content);
    }

    let mut flattened = String::with_capacity(content.len());
    let mut pending_space = false;
    for ch in content.chars() {
        if ch.is_whitespace() {
            pending_space = !flattened.is_empty();
        } else {
            if pending_space {
                flattened.push(' ');
                pending_space = false;
            }
            flattened.push(ch);
        }
    }
    Cow::Owned(flattened)
}

/// Tauri parity overlay for the default (non-split) detail display mode.
///
/// `DetailPanel.svelte` paints a fixed, right-anchored 75%-width panel at `z-index: 52` with a
/// left border, `settingsBg` fill and a soft left shadow, over a dimmed backdrop. Rune has no
/// CSS z-index: out-of-flow `pin` children draw in tree order on top of the normal flow, and
/// this layer is the root's last child, so it stacks above the list. A `modal` scope keeps the
/// list inert while open (matching the popup), and `on_escape` mirrors the panel's `onclose`.
fn detail_overlay(state: &State, palette: Palette, cx: &mut Cx<State>) -> El {
    let (window_w, _) = cx.window_size();
    let panel_w = window_w * 0.75;
    el()
        .key("m1-detail-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        // Tauri `detail backdrop` sits at z-index 51, beneath the 52 panel. A light scrim keeps
        // the left 25% of the list readable while signalling the modal surface.
        .fill(palette.bg_app.alpha(0.35))
        .modal(true, |state: &mut State| state.close_detail())
        .hit()
        .child(
            col()
                .key("m1-detail-overlay-panel")
                // Right-anchored, full height, 75% of the window width.
                .pin(None, Some(0.0), Some(0.0), Some(0.0))
                .w(panel_w)
                .min_h(0.0)
                .fill(palette.bg_settings)
                // CSS `border-left: 1px solid --border-color`; border_sides is [T,R,B,L].
                .border_sides([0.0, 0.0, 0.0, 1.0], palette.border_color)
                // `box-shadow: -8px 0 32px rgba(0,0,0,.5)` — blur is CSS radius (2σ).
                .shadow(0.0, 32.0, palette.bg_app.alpha(0.5))
                .on_escape(|state: &mut State, _tx: &mut Tx| state.close_detail())
                .child(detail_pane(state, palette, cx)),
        )
}

fn detail_pane(state: &State, palette: Palette, cx: &mut Cx<State>) -> El {
    col()
        .key("m1-detail")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(9.0)
        // Tauri DetailPanel: flat --bg-settings surface, no card border/shadow/radius; the
        // header keeps a bottom 1px --border-subtle divider (the `rule` below).
        .px(16.0)
        .py(14.0)
        .fill(palette.bg_settings)
        .child(
            row()
                .key("m1-detail-header")
                .w_full()
                .center_y()
                .child(
                    text("Details")
                        .key("m1-detail-title")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(el().key("m1-detail-header-spacer").grow(1.0))
                .child(
                    row()
                        .key("m1-detail-close")
                        .role("button")
                        .label("Close detail")
                        .h(24.0)
                        .px(8.0)
                        .center()
                        .radius(6.0)
                        .fill(palette.hover_bg)
                        .border(1.0, palette.border_color)
                        .hover_fill(palette.border_color)
                        .press_fill(palette.border_color)
                        .on_press(|state: &mut State| state.close_detail())
                        .focusable(true)
                        .child(
                            text("×")
                                .font(type_::TITLE)
                                .color(palette.text_secondary),
                        ),
                )
                .child(
                    el().key("m1-detail-accent")
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(palette.accent),
                ),
        )
        .child(rule(palette))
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
        .child(ui_detail::detail_body(state, palette, cx.system_dark()))
}

fn rule(palette: Palette) -> El {
    el().key("m1-detail-rule")
        .w_full()
        .h(1.0)
        .fill(palette.border_subtle)
}

/// The action bar shares one flex row with the DB badge, five buttons and the data-root label, so
/// show a bounded tail of the data root. The full absolute path stays in the log; the label itself
/// is `truncate()`d so the row can shrink it further at narrow widths. The cap is deliberately
/// tight because the left-hand controls already occupy ~525 px at 730.
fn short_data_root(data_root: &str) -> String {
    const MAX_LABEL_CHARS: usize = 20;
    let trimmed = data_root.trim_end_matches(['/', '\\']);
    let parts: Vec<&str> = trimmed
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    let tail = match parts.as_slice() {
        [] => trimmed.to_owned(),
        [last] => (*last).to_owned(),
        [second, last] => format!("{second}/{last}"),
        [.., second, last] => format!("{second}/{last}"),
    };
    if tail.chars().count() <= MAX_LABEL_CHARS {
        return tail;
    }
    let kept: String = tail.chars().rev().take(MAX_LABEL_CHARS - 1).collect();
    format!("…{}", kept.chars().rev().collect::<String>())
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
                .color(palette.accent)
                .truncate(),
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
                format!("data: {}", short_data_root(&state.data_root))
            } else {
                action.to_owned()
            })
            .key("m2-action")
            .font(type_::LABEL)
            .color(palette.text_muted)
            .min_w(0.0)
            .truncate(),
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
                .fill(palette.success)
                .shadow(0.0, 4.0, palette.success.alpha(0.4)),
        )
        .child(
            text("Rune preview · core connected")
                .key("m1-status-runtime")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .shrink_by(0.6)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(message)
                .key("m1-status-text")
                .font(type_::LABEL)
                .color(message_color)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(format!("{} rows", state.rows.len()))
                .key("m1-status-count")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .shrink_by(0.0),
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
        .hover_fill(palette.hover_bg)
        .hover_border(palette.text_faint)
        .press_fill(palette.hover_bg)
        .on_press_tx(action)
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.text_primary))
}

/// Toolbar entry that reopens a secondary shared window through its retained `WindowHandle`.
/// Styled like the main window's new filters: transparent at rest, 7pt corners, accent border on
/// hover, text truncates and the button never forces the 520px toolbar to overflow (Hide/Quit
/// stay put). Rune exposes no hover-text-colour modifier, so the accent cue is the border.
fn secondary_button(
    key: &'static str,
    label: &str,
    palette: Palette,
    action: fn(&mut State, &mut Tx),
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(24.0)
        .px(8.0)
        .center()
        .radius(7.0)
        .fill(palette.card_bg)
        .border(1.0, palette.card_bg)
        .hover_fill(palette.hover_bg)
        .hover_border(palette.accent)
        .press_fill(palette.hover_bg)
        .on_press_tx(action)
        .focusable(true)
        .shrink_by(0.0)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(palette.text_secondary)
                .min_w(0.0)
                .truncate(),
        )
}

#[cfg(test)]
mod tests {
    use super::{row_text_line, short_data_root};

    #[test]
    fn row_text_is_single_line_even_with_embedded_newlines() {
        // The virtual row is a fixed height: a multi-line label would overflow into the
        // neighbouring row (the markdown/code overlap bug). Flatten before painting.
        assert_eq!(
            row_text_line("fn main() {\n    let x = 1;\n}"),
            "fn main() { let x = 1; }"
        );
        assert_eq!(row_text_line("# Heading\n\n- item"), "# Heading - item");
        assert_eq!(row_text_line("plain title"), "plain title");
        // The hot path must borrow when there is nothing to collapse (no allocation per frame).
        assert!(matches!(
            row_text_line("plain title"),
            std::borrow::Cow::Borrowed(_)
        ));
        assert!(matches!(row_text_line("a\nb"), std::borrow::Cow::Owned(_)));
        assert_eq!(row_text_line("a  b"), "a b", "double spaces collapse too");
    }

    #[test]
    fn data_root_label_stays_short_for_long_windows_paths() {
        assert_eq!(short_data_root("b:/tmp/rv"), "tmp/rv");
        let long = "C:\\Users\\someone\\a-very-long-project-name\\clipboard\\preview-data";
        let short = short_data_root(long);
        assert!(short.chars().count() <= 20, "got {short}");
        assert!(
            !short.contains("Users"),
            "no absolute prefix in the status bar"
        );
        assert!(short.ends_with("preview-data"));
    }
}
