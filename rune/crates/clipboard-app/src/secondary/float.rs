// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use rune::tok::type_;
use rune::{Cx, El, ScrollSpec, Tx, col, el, row, text};

use crate::State;
use crate::palette::Palette;

const FLOAT_ROW_LIMIT: usize = 100;

/// Float panel: a narrow always-on-top window showing the recent clipboard rows as a scrollable
/// list. The released float window (`+page.svelte`) is a header over a scrollable card list where
/// clicking a row copies it; this is the Rune equivalent, backed entirely by the shared
/// `State.rows`. Each row reuses the main window's card language (`view.rs::history_row`):
/// transparent at rest, accent when selected, radius 7, `6/8/4` padding, BODY/SECTION text.
pub fn float_view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let rows: Vec<El> = state
        .rows
        .iter()
        .take(FLOAT_ROW_LIMIT)
        .enumerate()
        .map(|(index, row)| float_row(state.selected == Some(index), row, palette))
        .collect();

    col()
        .key("float-root")
        .w_full()
        .h_full()
        .gap(0.0)
        .fill(palette.bg_app)
        .child(
            row()
                .key("float-title")
                .window_drag()
                .w_full()
                .h(24.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], palette.border_subtle)
                .child(
                    text("Quick clipboard")
                        .key("float-heading")
                        .font(type_::SECTION)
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
        .child(
            col()
                .key("float-list")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(4.0)
                .pt(4.0)
                .pb(4.0)
                .gap(4.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children(if rows.is_empty() {
                    vec![
                        text("No history yet.")
                            .key("float-empty")
                            .font(type_::LABEL)
                            .color(palette.text_muted),
                    ]
                } else {
                    rows
                }),
        )
}

/// One float row. A press selects the row (loading its full detail through the existing
/// `State::select_by_id`) and copies that detail text with `Tx::copy_then` — the released float
/// page's default left-click action (`docs/USER_GUIDE.md:134`). Both are existing methods, so no
/// new state or platform API is introduced here.
pub(super) fn float_row(
    selected: bool,
    row: &clipboard_core::history::HistoryRow,
    palette: Palette,
) -> El {
    let id = row.id.clone();
    col()
        .key(format!("float-row-{}", row.id))
        .role("button")
        .label(format!("{}, {}", row.title, row.preview))
        .w_full()
        // Match the main card: Tauri `ClipboardCard` is transparent at rest, paints `--hover-bg`
        // on hover/focus and mixes the selection colour into the selected surface.
        .px(8.0)
        .pt(6.0)
        .pb(4.0)
        .gap(2.0)
        .radius(7.0)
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
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            state.select_by_id(&id);
            let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) else {
                return;
            };
            tx.copy_then(text, |_: &mut State, _, _| {});
        })
        .child(float_text(&row.title, type_::BODY, palette.text_primary))
        .child(float_text(
            &row.preview,
            type_::SECTION,
            palette.text_secondary,
        ))
}

/// One-line, ellipsised row text with the same BODY/SECTION hierarchy as the main card. Embedded
/// whitespace is flattened to single spaces so a wrapped title cannot paint over the next row.
pub(super) fn float_text(content: &str, style: rune::tok::TextStyle, color: rune::Color) -> El {
    text(float_line(content))
        .font(style)
        .color(color)
        .truncate()
}

pub(super) fn float_line(content: &str) -> std::borrow::Cow<'_, str> {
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
