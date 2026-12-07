//! Detail-side copy/save-as-new actions row.

use clipboard_core::history::HistoryDetail;
use rune::{El, Tx, el, row};

use super::presentation::action_button;
use crate::State;
use crate::palette::Palette;

/// Detail-side copy actions. "Copy as text" is the preview's smallest honest export of the current
/// entry: Rune has no output-path picker, so copying the full `detail.text` to the clipboard via
/// `Tx::copy_then` is the real, usable minimal form of "export this item" (the same path Enter and
/// Ctrl/Cmd+Shift+C use in `main.rs:865,1513-1516`). No file is written and none is claimed.
///
/// "Copy path" is kept for image/file rows (Tauri `DetailPanel.svelte:609-613`, USER_GUIDE.md:70):
/// `HistoryDetail.resource_path` holds the stored path and `Tx::copy_then` copies it without a new
/// State field. Reveal / open-folder are deliberately not added — Rune's `Tx` has no reveal-in-
/// explorer command (Tauri uses `reveal_in_explorer`, DetailPanel.svelte:618,628), so those would be
/// fake buttons. The whole row is omitted when there is neither text nor a path, keeping the pane
/// honest. Both buttons share the `.action_button` language and sit in one right-to-left-safe row;
/// `.min_w(0.0)` lets the row shrink inside the 268 pt detail pane at 520 px windows.
///
/// "Save as new" (F28) is offered on the preview (writable) store only — the released DB stays
/// read-only per ADR-06 and `State::save_detail_as_new` refuses there. It reuses the same
/// `action_button` language and shrinks with the row at 520 px.
pub(super) fn detail_actions(state: &State, detail: &HistoryDetail, palette: Palette) -> El {
    let text = detail.text.clone();
    let has_path =
        (detail.kind == "image" || detail.kind == "file") && !detail.resource_path.is_empty();
    if text.is_empty() && !has_path {
        return el().key("m5-detail-actions-empty");
    }

    let mut actions = row()
        .key("m5-detail-actions")
        .role("group")
        .label("Detail actions")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .h(30.0)
        .px(8.0)
        .radius(6.0)
        .fill(palette.input_bg)
        .border(1.0, palette.border_subtle);

    if !text.is_empty() {
        // "Copy as text" has no exact released locale string; kept as an English literal.
        actions = actions.child(action_button(
            "m5-detail-copy-text",
            "Copy as text",
            palette,
            move |_state: &mut State, tx: &mut Tx| {
                tx.copy_then(text.clone(), |state: &mut State, result, _| {
                    if result.is_err() {
                        state.last_action = Some("error: clipboard copy failed".into());
                    } else {
                        state.last_action = Some("copied text".into());
                    }
                });
            },
        ));
    }

    if has_path {
        let path = detail.resource_path.clone();
        actions = actions.child(action_button(
            "m5-detail-copy-path",
            state.t("card.copyPath"),
            palette,
            move |_state: &mut State, tx: &mut Tx| {
                tx.copy_then(path.clone(), |state: &mut State, result, _| {
                    if result.is_err() {
                        state.last_action = Some("error: clipboard copy failed".into());
                    } else {
                        state.last_action = Some("copied path".into());
                    }
                });
            },
        ));
    }

    if state.use_preview {
        actions = actions.child(action_button(
            "m5-detail-save-as-new",
            state.t("edit.saveAsNew"),
            palette,
            |state: &mut State, _tx| {
                if let Err(error) = state.save_detail_as_new() {
                    state.last_action = Some(format!("error: {error}"));
                }
            },
        ));
    }

    actions
}
