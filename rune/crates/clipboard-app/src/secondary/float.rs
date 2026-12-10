// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use rune::tok::type_;
use rune::{Cx, El, ScrollSpec, Tx, col, el, row, text};

use crate::State;
use crate::app::settings_state::{FloatClickAction, FloatClickButton};
use crate::palette::Palette;

const FLOAT_ROW_LIMIT: usize = 100;

/// Float panel: a narrow always-on-top window showing the recent clipboard rows as a scrollable
/// list. The released float window (`+page.svelte`) is a header over a scrollable card list where
/// clicking a row copies it; this is the Rune equivalent, backed entirely by the shared
/// `State.rows`. Each row reuses the main window's card language (`view.rs::history_row`):
/// transparent at rest, accent when selected, radius 6, `6/8/6` padding, BODY/SECTION text.
/// ROUND-UIALIGN3 aligns those raw numbers to the released v1.8.6 `+page.svelte`: row
/// `padding: 6px 8px; gap: 8px; border-radius: 6px` (two-line Rune text kept: no control added or removed).
pub fn float_view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let rows: Vec<El> = state
        .rows
        .iter()
        .take(FLOAT_ROW_LIMIT)
        .enumerate()
        .map(|(index, row)| float_row(state, state.selected == Some(index), row, palette))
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

/// One float row. The left/right/middle press handlers all route through
/// [`dispatch_float_click`], so a row press dispatches the configured `keyboard.float-click-*`
/// action instead of hardcoding the released left-click "select + copy" behaviour. The default
/// configuration (left `copy`, right/middle `none`) reproduces that original behaviour exactly:
/// left still selects via `State::select_by_id` and copies the loaded detail, while right/middle do
/// nothing until configured. All actions reuse existing `State` helpers — no new state or platform
/// API is introduced here.
pub(super) fn float_row(
    state: &State,
    selected: bool,
    row: &clipboard_core::history::HistoryRow,
    palette: Palette,
) -> El {
    let id = row.id.clone();
    let left_id = id.clone();
    let right_id = id.clone();
    let middle_id = id;
    let left_action = state.float_click_action(FloatClickButton::Left);
    let right_action = state.float_click_action(FloatClickButton::Right);
    let middle_action = state.float_click_action(FloatClickButton::Middle);
    col()
        .key(format!("float-row-{}", row.id))
        .role("button")
        .label(format!("{}, {}", row.title, row.preview))
        .w_full()
        // Match the main card: Tauri `ClipboardCard` is transparent at rest, paints `--hover-bg`
        // on hover/focus and mixes the selection colour into the selected surface.
        .px(8.0)
        .pt(6.0)
        .pb(6.0)
        .gap(8.0)
        .radius(6.0)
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
        .clip_rounded(6.0)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            dispatch_float_click(state, &left_id, left_action, tx);
        })
        .on_secondary_press(move |state: &mut State, _press, tx: &mut Tx| {
            dispatch_float_click(state, &right_id, right_action, tx);
        })
        .on_middle_press(move |state: &mut State, tx: &mut Tx| {
            dispatch_float_click(state, &middle_id, middle_action, tx);
        })
        .child(float_text(&row.title, type_::BODY, palette.text_primary))
        .child(float_text(
            &row.preview,
            type_::SECTION,
            palette.text_secondary,
        ))
}

/// F79: honest `last_action` text for the `CopyPaste` action, mirroring F30's Enter outcome. Kept
/// local to this module so `app/input.rs` stays untouched; the strings match F30 byte-for-byte.
fn copy_paste_outcome(copy_ok: bool, paste: Option<Result<(), String>>) -> String {
    if !copy_ok {
        return "error: clipboard copy failed".into();
    }
    match paste {
        None => "copied".into(),
        Some(Err(error)) => format!("copied, paste failed: {error}"),
        Some(Ok(())) => "copied and pasted to previous window".into(),
    }
}

/// F79: dispatch one configured float-row click action against the stable row id, reusing only
/// helpers that already exist on `State`. Kept as a free function (not a closure body) so a focused
/// unit test can drive it directly with a real preview store and a headless `Tx`:
///
/// - `None` — no operation at all.
/// - `Copy` — select the row (load detail) and copy its detail text. This is the released
///   left-click behaviour, preserved byte-for-byte as the left default.
/// - `CopyPaste` — the same copy plus F30's `take_quick_paste_target` / `restore_window_and_paste`
///   in the `copy_then` callback, so a paste reaches the window we came from only after the OS
///   clipboard accepted the write. The target is consumed once even if the paste later fails.
/// - `Favorite` — toggle the row via `toggle_favorite_selected_ids`. The click selects the row
///   first so the batch helper's stable-id set contains exactly this row.
/// - `Detail` — `select_by_id`, which loads the detail and opens the overlay (`detail_open = true`).
/// - `Delete` — soft-delete the selected row via `delete_selected_ids`.
fn dispatch_float_click(state: &mut State, id: &str, action: FloatClickAction, tx: &mut Tx) {
    match action {
        FloatClickAction::None => {}
        FloatClickAction::Copy | FloatClickAction::CopyPaste => {
            // The released left click always selects first and copies the loaded detail.
            state.select_by_id(id);
            let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) else {
                return;
            };
            let paste = matches!(action, FloatClickAction::CopyPaste);
            tx.copy_then(text, move |state: &mut State, result, _| {
                if paste {
                    let target = clipboard_core::platform::take_quick_paste_target();
                    let outcome = target.map(clipboard_core::platform::restore_window_and_paste);
                    state.last_action = Some(copy_paste_outcome(result.is_ok(), outcome));
                }
            });
        }
        FloatClickAction::Favorite => {
            // The batch helper keys by stable id only; scope it to exactly the clicked row without
            // opening the detail overlay (unlike Copy/Detail, which deliberately select the row).
            state.clear_selected_ids();
            state.toggle_selected_id(id);
            state.toggle_favorite_selected_ids();
        }
        FloatClickAction::Detail => {
            state.select_by_id(id);
        }
        FloatClickAction::Delete => {
            state.clear_selected_ids();
            state.toggle_selected_id(id);
            state.delete_selected_ids();
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::settings_state::{
        FLOAT_CLICK_LEFT_FIELD, FLOAT_CLICK_MIDDLE_FIELD, FLOAT_CLICK_RIGHT_FIELD,
    };
    use crate::test_support;
    use clipboard_core::Paths;
    use clipboard_core::PreviewConfig;
    use clipboard_core::history_write::WriteStore;
    use rune::{Env, PointerButton, Runtime};

    const FIXTURE_TEXT: &str = "float action payload";

    /// A headless float window backed by a real preview store with one row. `actions` are written
    /// through the same validated settings-store fields the settings window uses, then loaded into
    /// a fresh `State` — the settings-window → float-window process boundary the A/B crosses.
    /// Returns the runtime plus the in-memory clipboard so the caller can read a copy effect.
    fn float_runtime_with_actions(
        tag: &str,
        left: Option<&str>,
        right: Option<&str>,
        middle: Option<&str>,
        width: f32,
    ) -> (Runtime<State>, rune::clipboard::MemoryClipboard) {
        let scratch = test_support::scratch(tag);
        let paths = Paths::resolve(None, Some(scratch.clone()));
        // Process A (settings window): write each configured select through the same key the
        // settings inventory declares and persist via the atomic settings save.
        {
            let mut writer = State::new(
                PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            for (field, option) in [
                (FLOAT_CLICK_LEFT_FIELD, left),
                (FLOAT_CLICK_RIGHT_FIELD, right),
                (FLOAT_CLICK_MIDDLE_FIELD, middle),
            ] {
                if let Some(option) = option {
                    writer
                        .settings
                        .values
                        .set(field, serde_json::Value::String(option.to_owned()));
                }
            }
            writer.settings.save().expect("persist float-click fields");
        }
        // Process B (float window): seed one real preview row, then reload the settings and rows
        // into a fresh State before framing the real float_view.
        {
            let store = WriteStore::open(paths.data_root()).expect("open preview store");
            store
                .capture(FIXTURE_TEXT, "float-fixture", false)
                .expect("seed preview row");
        }
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        state.use_preview = true;
        state.refresh();
        assert_eq!(state.rows.len(), 1, "the seeded row is listed");
        assert_eq!(state.rows[0].title, FIXTURE_TEXT);

        let board = rune::clipboard::memory();
        let mut runtime = Runtime::new(
            state,
            super::float_view,
            (width, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        runtime.use_clipboard(&board);
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        // Consume any quick-paste target another test may have left in the process-wide slot, so
        // the copyPaste assertion below is not polluted by unrelated global state.
        let _ = clipboard_core::platform::take_quick_paste_target();
        (runtime, board)
    }

    /// The centre of the shown float row, in view points, from the real rendered element rect.
    fn float_row_center(rt: &Runtime<State>) -> (f32, f32) {
        let row = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("float-row-"))
            })
            .expect("float row is mounted");
        (
            row.rect[0] + row.rect[2] / 2.0,
            row.rect[1] + row.rect[3] / 2.0,
        )
    }

    /// Fire a primary press/tap at a point through the real headless runtime.
    fn tap_primary(rt: &mut Runtime<State>, x: f32, y: f32) {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    /// Fire a secondary (right) press/release through the real headless runtime.
    fn tap_secondary(rt: &mut Runtime<State>, x: f32, y: f32) {
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.frame(1.0 / 60.0);
        rt.secondary_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    /// Fire a middle-button press/release through the real headless runtime.
    fn tap_middle(rt: &mut Runtime<State>, x: f32, y: f32) {
        rt.pointer_move(x, y);
        rt.button_down(x, y, PointerButton::Middle);
        rt.frame(1.0 / 60.0);
        rt.button_up(x, y, PointerButton::Middle);
        rt.frame(1.0 / 60.0);
    }

    /// F79 default zero-regression: with no float-click key written, left click still selects and
    /// copies the row detail (the released behaviour), while right/middle are inert.
    #[test]
    fn float_click_default_keeps_released_left_copy_and_inert_right_middle() {
        let (mut rt, board) = float_runtime_with_actions("float-default", None, None, None, 320.0);

        let (x, y) = float_row_center(&rt);
        tap_secondary(&mut rt, x, y);
        assert_eq!(
            board.text().as_deref(),
            None,
            "default right click copies nothing"
        );
        assert!(
            rt.state.last_action.is_none(),
            "default right click reports no action"
        );
        tap_middle(&mut rt, x, y);
        assert_eq!(
            board.text().as_deref(),
            None,
            "default middle click copies nothing"
        );

        tap_primary(&mut rt, x, y);
        // copy_then is applied on a later frame once the memory clipboard accepts the write.
        rt.frame(1.0 / 60.0);
        assert_eq!(
            board.text().as_deref().map(String::as_str),
            Some(FIXTURE_TEXT),
            "default left click selects and copies the row detail"
        );
        assert_eq!(rt.state.selected, Some(0));
        assert!(rt.state.detail_open, "left click opens the detail overlay");
    }

    /// F79 A/B cross-process: configuring the right button to `favorite` toggles the real preview
    /// row's favorite flag on a middle-window press, while the left default still copies.
    #[test]
    fn float_click_right_favorite_toggles_real_row() {
        let (mut rt, _) =
            float_runtime_with_actions("float-favorite", None, Some("favorite"), None, 320.0);
        assert!(!rt.state.rows[0].is_favorite, "row starts unfavorited");

        let (x, y) = float_row_center(&rt);
        tap_secondary(&mut rt, x, y);
        assert!(
            rt.state.rows[0].is_favorite,
            "right click toggled the persisted favorite flag"
        );
        assert!(
            rt.state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("favorite")),
            "favorite action reported: {:?}",
            rt.state.last_action
        );
    }

    /// F79 A/B cross-process: configuring the middle button to `detail` selects the row and opens
    /// the detail overlay; the detail text is loaded from the real preview store.
    #[test]
    fn float_click_middle_detail_opens_overlay() {
        let (mut rt, _) =
            float_runtime_with_actions("float-detail", None, None, Some("detail"), 320.0);
        assert!(!rt.state.detail_open, "detail starts closed");

        let (x, y) = float_row_center(&rt);
        tap_middle(&mut rt, x, y);
        assert_eq!(rt.state.selected, Some(0));
        assert!(
            rt.state.detail_open,
            "middle click opened the detail overlay"
        );
        assert_eq!(
            rt.state.detail.as_ref().map(|d| d.text.as_str()),
            Some(FIXTURE_TEXT),
            "detail text loaded from the preview store"
        );
    }

    /// F79 A/B cross-process: configuring right to `delete` soft-deletes the real preview row and
    /// refreshes the list, leaving no active rows.
    #[test]
    fn float_click_right_delete_removes_real_row() {
        let (mut rt, _) =
            float_runtime_with_actions("float-delete", None, Some("delete"), None, 320.0);
        assert_eq!(rt.state.rows.len(), 1);

        let (x, y) = float_row_center(&rt);
        tap_secondary(&mut rt, x, y);
        assert!(
            rt.state.rows.is_empty(),
            "right click soft-deleted the row and refreshed the list"
        );
        assert!(
            rt.state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("delete")),
            "delete action reported: {:?}",
            rt.state.last_action
        );
    }

    /// F79 A/B cross-process: `copyPaste` on the left goes through `copy_then` and reports the
    /// honest F30 outcome. On headless Windows no previous window is captured, so the target is
    /// consumed once and the status reads `copied` — the structural path is proven, and a real
    /// foreground paste remains a manual/real-device check.
    #[test]
    fn float_click_left_copy_paste_reports_honest_outcome() {
        let (mut rt, board) =
            float_runtime_with_actions("float-copy-paste", Some("copyPaste"), None, None, 320.0);

        let (x, y) = float_row_center(&rt);
        tap_primary(&mut rt, x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            board.text().as_deref().map(String::as_str),
            Some(FIXTURE_TEXT),
            "copyPaste wrote the row detail to the clipboard"
        );
        assert_eq!(
            rt.state.last_action.as_deref(),
            Some("copied"),
            "no captured window: honest 'copied' outcome (F30 parity)"
        );
    }

    /// F79: a configured `none` action is a true no-op on every button — no copy, no selection, no
    /// status, and the row stays mounted.
    #[test]
    fn float_click_none_is_a_true_no_op() {
        let (mut rt, board) = float_runtime_with_actions(
            "float-none",
            Some("none"),
            Some("none"),
            Some("none"),
            320.0,
        );

        let (x, y) = float_row_center(&rt);
        tap_primary(&mut rt, x, y);
        tap_secondary(&mut rt, x, y);
        tap_middle(&mut rt, x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(board.text().as_deref(), None, "none copies nothing");
        assert!(rt.state.last_action.is_none(), "none reports no action");
        assert_eq!(rt.state.selected, None, "none does not select");
        assert!(!rt.state.detail_open, "none does not open detail");
        assert_eq!(rt.state.rows.len(), 1, "none does not delete");
    }

    /// F79 zero-regression for the existing float-row element keys at both the 520pt fixture and
    /// the 730pt released minimum: the root/title/list/row keys stay unique and the row stays
    /// inside the window. No configuration is written, so this is the shipped default tree.
    /// ROUND-UIALIGN3 also locks the released row geometry (radius 6, laid-out inset 6px 8px).
    #[test]
    fn float_row_keys_and_bounds_are_unchanged_at_520_and_730() {
        for width in [520.0, 730.0] {
            let (rt, _) = float_runtime_with_actions("float-bounds", None, None, None, width);
            let elements = rt.elements();
            for key in ["float-root", "float-title", "float-list"] {
                assert_eq!(
                    elements
                        .iter()
                        .filter(|e| e.key.as_deref() == Some(key))
                        .count(),
                    1,
                    "{key} stays unique at {width}pt"
                );
            }
            let rows: Vec<_> = elements
                .iter()
                .filter(|e| {
                    e.key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("float-row-"))
                })
                .collect();
            assert_eq!(rows.len(), 1, "float row stays unique at {width}pt");
            assert_eq!(rows[0].role, "button");
            // ROUND-UIALIGN3: lock the released v1.8.6 row geometry. `inset` is the laid-out
            // padding here (the 1pt paint border does not add to layout inset): 6px vertical /
            // 8px side, i.e. CSS `padding: 6px 8px`.
            assert_eq!(
                rows[0].radius, 6.0,
                "float row corner matches released 6px at {width}pt"
            );
            assert_eq!(
                rows[0].inset,
                [8.0, 6.0, 8.0, 6.0],
                "float row inset = released 6px 8px padding at {width}pt: {:?}",
                rows[0].inset
            );
            let rect = rows[0].rect;
            assert!(
                rect[0] >= 0.0 && rect[0] + rect[2] <= width + 0.5,
                "float row stays inside {width}pt: {rect:?}"
            );
        }
    }
}
