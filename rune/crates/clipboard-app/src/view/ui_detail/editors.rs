//! Title/detail inline editors bound to State-owned draft fields.

use clipboard_core::history::HistoryDetail;
use rune::tok::type_;
use rune::{El, col, edit_access, el, row, text, text_input};

use super::presentation::action_button;
use crate::State;
use crate::palette::Palette;

/// Title row with a Rename action, mirroring Tauri `DetailPanel.svelte:515-565`'s double-click
/// title rename. The button is only offered on the preview (writable) store; the released DB stays
/// read-only per ADR-06. While a rename is in progress the heading is replaced by `title_editor`.
pub(super) fn title_row(state: &State, detail: &HistoryDetail, palette: Palette) -> El {
    let heading = text(&detail.title)
        .key("m1-detail-heading")
        .font(type_::TITLE)
        .color(palette.text_primary)
        .wrap();
    if state.title_draft.active_id().is_some() || !state.use_preview {
        return heading;
    }
    row()
        .key("m5-title-row")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(heading.grow(1.0).min_w(0.0))
        // "Rename" has no exact released locale string; kept as an English literal.
        .child(action_button(
            "m5-title-rename",
            "Rename",
            palette,
            |state: &mut State, _tx| {
                if let Err(error) = state.begin_title_edit() {
                    state.last_action = Some(format!("rename failed: {error}"));
                }
            },
        ))
}

/// Inline title editor bound to the State-owned `title_draft`. It never reuses `detail_draft`
/// (agent-115: Rune's `text_input.on_edit` borrows a specific `TextEdit` from `State`).
pub(super) fn title_editor(state: &State, palette: Palette) -> El {
    if state.title_draft.active_id().is_none() {
        return el().key("m5-title-editor-hidden");
    }
    col()
        .key("m5-title-editor")
        .w_full()
        .gap(6.0)
        .child(
            text_input(&state.title_draft.editor, type_::BODY)
                .key("m5-title-editor-input")
                .label("Rename clipboard title")
                .w_full()
                .on_edit(edit_access(|state: &mut State| {
                    state.title_draft.editor_mut()
                })),
        )
        .child(
            row()
                .key("m5-title-editor-actions")
                .w_full()
                .gap(6.0)
                .child(action_button(
                    "m5-title-editor-save",
                    state.t("edit.save"),
                    palette,
                    |state: &mut State, _tx| {
                        if let Err(error) = state.save_title_edit() {
                            state.last_action = Some(format!("rename failed: {error}"));
                        }
                    },
                ))
                .child(action_button(
                    "m5-title-editor-cancel",
                    state.t("confirm.cancel"),
                    palette,
                    |state: &mut State, _tx| state.cancel_title_edit(),
                )),
        )
}

/// F28: inline detail editor. The `TextEdit` lives on `State` because Rune's `text_input` binds
/// through `on_edit(|state| state.detail_draft.editor_mut())`. Only the preview (writable) store
/// offers Edit; the released DB stays read-only per ADR-06.
pub(super) fn detail_editor(state: &State, palette: Palette) -> El {
    if state.detail_draft.active_id().is_some() {
        col()
            .key("m5-detail-editor")
            .w_full()
            .gap(6.0)
            .child(
                text_input(&state.detail_draft.editor, type_::BODY)
                    .key("m5-detail-editor-input")
                    .label("Edit clipboard text")
                    .w_full()
                    .h(96.0)
                    .on_edit(edit_access(|state: &mut State| {
                        state.detail_draft.editor_mut()
                    })),
            )
            .child(
                row()
                    .key("m5-detail-editor-actions")
                    .w_full()
                    .gap(6.0)
                    .child(action_button(
                        "m5-detail-editor-save",
                        state.t("edit.save"),
                        palette,
                        |state: &mut State, _tx| {
                            if let Err(error) = state.save_detail_edit() {
                                state.last_action = Some(format!("edit failed: {error}"));
                            }
                        },
                    ))
                    .child(action_button(
                        "m5-detail-editor-cancel",
                        state.t("confirm.cancel"),
                        palette,
                        |state: &mut State, _tx| state.cancel_detail_edit(),
                    )),
            )
    } else if state.use_preview && state.detail.is_some() {
        row()
            .key("m5-detail-edit-bar")
            .w_full()
            .justify_end()
            .child(action_button(
                "m5-detail-edit",
                state.t("card.edit"),
                palette,
                |state: &mut State, _tx| {
                    if let Err(error) = state.begin_detail_edit() {
                        state.last_action = Some(format!("edit failed: {error}"));
                    }
                },
            ))
    } else {
        el().key("m5-detail-edit-hidden")
    }
}
