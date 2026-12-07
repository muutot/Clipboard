// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use rune::tok::type_;
use rune::{El, col, edit_access, row, text, text_input};

use super::cards::small_button;
use super::info::{setting_card_with, tag_count_label};
use crate::State;
use crate::palette::Palette;

/// F23: global tag inventory with rename/delete CRUD for the `tags.manage` placeholder.
///
/// The released app's TagManagementSettingsPanel loads `listAllTags()` (one row per distinct tag,
/// with rename/delete/colour actions) from the shared store. The Rune `State` owns the preview
/// `WriteStore`, so this card reads `WriteStore::all_tags()` and mounts real rename/delete buttons
/// backed by `WriteStore::rename_tag` / `delete_tag` through `State` wrappers (ADR-06 gated).
/// Rename uses an inline `DraftEdit` form like the F05 rule editor; recolour remains a documented
/// gap (the released per-tag colour picker has no preview store column exposed here).
pub(super) fn tags_manage_card(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    let (description, tags): (&str, Vec<String>) = match state.store.as_ref() {
        None => (
            "Tag management requires a preview store; none is open in this session.",
            Vec::new(),
        ),
        Some(store) => match store.all_tags() {
            Ok(tags) => ("", tags),
            Err(_) => (
                "The preview tag inventory could not be read right now.",
                Vec::new(),
            ),
        },
    };

    let mut body = col()
        .key("tags-manage-body")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(
            text(&field.label)
                .font(type_::BODY)
                .color(palette.text_primary)
                .truncate(),
        );

    if !description.is_empty() {
        body = body.child(
            text(description)
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        );
    }

    if tags.is_empty() {
        if description.is_empty() {
            body = body.child(
                text("No tags are in use yet. Tags added to preview items appear here.")
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .min_w(0.0)
                    .wrap(),
            );
        }
    } else {
        body = body.child(
            text(tag_count_label(tags.len()))
                .font(type_::LABEL)
                .color(palette.text_muted),
        );
        for tag in tags {
            let rename_tag = tag.clone();
            let delete_tag = tag.clone();
            body = body.child(
                row()
                    .key(format!("tags-manage-row-{tag}"))
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(tag)
                            .font(type_::LABEL)
                            .color(palette.text_primary)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(small_button(
                        format!("tags-manage-rename-{rename_tag}"),
                        "Rename",
                        palette,
                        move |state: &mut crate::State| {
                            if let Err(error) = state.begin_tag_rename(&rename_tag) {
                                state.last_action = Some(format!("rename failed: {error}"));
                            }
                        },
                        false,
                    ))
                    .child(small_button(
                        format!("tags-manage-delete-{delete_tag}"),
                        "Delete",
                        palette,
                        move |state: &mut crate::State| {
                            if let Err(error) = state.delete_tag_global(&delete_tag) {
                                state.last_action = Some(format!("delete failed: {error}"));
                            }
                        },
                        false,
                    )),
            );
        }
    }

    // Inline rename form: only mounted while a tag draft is open. The draft target id is the old
    // tag name; Save calls `save_tag_rename` (which clears the draft), Cancel discards it.
    if state.tag_draft.active_id().is_some() {
        let renaming = state.tag_draft.active_id().unwrap_or_default().to_owned();
        body = body
            .child(
                text(format!("Renaming tag: {renaming}"))
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                text_input(&state.tag_draft.editor, type_::BODY)
                    .key("tags-manage-rename-input")
                    .label("New tag name")
                    .w_full()
                    .h(28.0)
                    .on_edit(edit_access(|state: &mut crate::State| {
                        state.tag_draft.editor_mut()
                    })),
            )
            .child(
                row()
                    .key("tags-manage-rename-actions")
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .child(small_button(
                        "tags-manage-rename-save",
                        state.t("actions.save"),
                        palette,
                        |state: &mut crate::State| {
                            if let Err(error) = state.save_tag_rename() {
                                state.last_action = Some(format!("rename failed: {error}"));
                            }
                        },
                        true,
                    ))
                    .child(small_button(
                        "tags-manage-rename-cancel",
                        state.t("confirm.cancel"),
                        palette,
                        |state: &mut crate::State| state.cancel_tag_edit(),
                        false,
                    )),
            );
    }

    body = body.child(
        text("Recolouring is not available in the preview. Tags on individual items are shown as chips in the detail view.")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .min_w(0.0)
            .wrap(),
    );

    setting_card_with("field-tags.manage", body, palette)
}
