// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use std::cell::RefCell;
use std::collections::HashSet;

use rune::tok::type_;
use rune::{El, col, edit_access, row, text, text_input};

use super::cards::small_button;
use super::fields::{PRESET_COLORS, parse_color_or};
use super::info::{setting_card_with, tag_count_label};
use crate::State;
use crate::palette::Palette;

// F23 round 4: view-local multi-selection for the tags.manage bulk bar. `State` is owned by
// `main.rs`, which this module does not own, so a thread-local is the smallest way to hold
// checkbox state without adding a State field (same pattern as `view/search.rs`).
// Debt: the set is per UI thread and is never persisted; it is pruned against the live inventory
// on every render, so a tag deleted elsewhere cannot stay selected once the list refreshes.
thread_local! {
    static SELECTED_TAGS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

fn selected_tags() -> Vec<String> {
    SELECTED_TAGS.with(|selected| selected.borrow().iter().cloned().collect())
}

fn toggle_tag_selection(tag: &str) {
    SELECTED_TAGS.with(|selected| {
        let mut selected = selected.borrow_mut();
        if !selected.remove(tag) {
            selected.insert(tag.to_owned());
        }
    });
}

/// One clickable preset swatch that applies a colour to every selected tag in a single bulk call.
fn bulk_color_swatch(key: String, color: &'static str, palette: Palette) -> El {
    row()
        .key(key)
        .role("button")
        .label(format!("Set selected tags colour to {color}"))
        .w(18.0)
        .h(18.0)
        .center()
        .radius(4.0)
        .fill(parse_color_or(color, palette.accent))
        .border(1.0, palette.border_color)
        .hover_fill(palette.hover_bg)
        .on_press(move |state: &mut crate::State| {
            let tags = selected_tags();
            if tags.is_empty() {
                state.last_action = Some("no tags selected".to_owned());
                return;
            }
            let pairs: Vec<(String, Option<String>)> = tags
                .into_iter()
                .map(|tag| (tag, Some(color.to_owned())))
                .collect();
            if let Err(error) = state.bulk_set_tag_colors(&pairs) {
                state.last_action = Some(format!("bulk recolour failed: {error}"));
            }
        })
}

/// F23 round 4: "Apply to selected" bar. Rows are kept short (preset swatches wrap onto their own
/// row) so the card never overflows a 520px settings panel. Every button calls an ADR-06-gated
/// bulk `State` wrapper; none of them fabricate a local-only result.
fn tags_bulk_bar(state: &State, palette: Palette) -> El {
    let count = SELECTED_TAGS.with(|selected| selected.borrow().len());

    let selection_row = row()
        .key("tags-manage-bulk-selection")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .child(
            text(format!("Apply to selected ({count})"))
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(small_button(
            "tags-manage-bulk-select-all",
            "Select all",
            palette,
            |state: &mut crate::State| {
                let tags = state
                    .store
                    .as_ref()
                    .and_then(|store| store.all_tags().ok())
                    .unwrap_or_default();
                SELECTED_TAGS.with(|selected| {
                    *selected.borrow_mut() = tags.into_iter().collect();
                });
                state.last_action = Some(format!("{} tags selected", selected_tags().len()));
            },
            false,
        ))
        .child(small_button(
            "tags-manage-bulk-clear",
            "Clear selection",
            palette,
            |state: &mut crate::State| {
                SELECTED_TAGS.with(|selected| selected.borrow_mut().clear());
                state.last_action = Some("tag selection cleared".to_owned());
            },
            false,
        ));

    let rename_input = text_input(&state.tag_draft.editor, type_::BODY)
        .key("tags-manage-bulk-rename-input")
        .label("Bulk rename target")
        .w_full()
        .h(28.0)
        .on_edit(edit_access(|state: &mut crate::State| {
            state.tag_draft.editor_mut()
        }));

    let rename_row = row()
        .key("tags-manage-bulk-rename-actions")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .child(small_button(
            "tags-manage-bulk-rename",
            "Rename all",
            palette,
            |state: &mut crate::State| {
                let tags = selected_tags();
                if tags.is_empty() {
                    state.last_action = Some("no tags selected".to_owned());
                    return;
                }
                if let Err(error) = state.bulk_rename_selected(&tags) {
                    state.last_action = Some(format!("bulk rename failed: {error}"));
                }
            },
            true,
        ))
        .child(small_button(
            "tags-manage-bulk-delete",
            "Delete selected",
            palette,
            |state: &mut crate::State| {
                let tags = selected_tags();
                if tags.is_empty() {
                    state.last_action = Some("no tags selected".to_owned());
                    return;
                }
                if let Err(error) = state.bulk_delete_tags(&tags) {
                    state.last_action = Some(format!("bulk delete failed: {error}"));
                } else {
                    SELECTED_TAGS.with(|selected| selected.borrow_mut().clear());
                }
            },
            false,
        ));

    let mut colour_row = row()
        .key("tags-manage-bulk-colour-actions")
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .center_y()
        // Like info.rs `auto-tag-add-presets`: the swatches + Clear colour button
        // exceed the 520x400 settings-scroll width; wrap overflow instead of clipping.
        .flex_wrap()
        .child(
            text("Colour all")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0),
        );
    for (index, color) in PRESET_COLORS.iter().copied().enumerate() {
        colour_row = colour_row.child(bulk_color_swatch(
            format!("tags-manage-bulk-color-{index}"),
            color,
            palette,
        ));
    }
    colour_row = colour_row.child(small_button(
        "tags-manage-bulk-color-clear",
        "Clear colour",
        palette,
        |state: &mut crate::State| {
            let tags = selected_tags();
            if tags.is_empty() {
                state.last_action = Some("no tags selected".to_owned());
                return;
            }
            let pairs: Vec<(String, Option<String>)> =
                tags.into_iter().map(|tag| (tag, None)).collect();
            if let Err(error) = state.bulk_set_tag_colors(&pairs) {
                state.last_action = Some(format!("bulk recolour failed: {error}"));
            }
        },
        false,
    ));

    col()
        .key("tags-manage-bulk-bar")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(selection_row)
        .child(rename_input)
        .child(rename_row)
        .child(colour_row)
}

/// One clickable preset swatch in a tag's colour palette. Reuses the shared preset list and the
/// appearance fields' `parse_color_or` helper, so a malformed preset can never panic the view.
fn tag_color_swatch(key: String, tag: String, color: &'static str, palette: Palette) -> El {
    row()
        .key(key)
        .role("button")
        .label(format!("Set tag colour to {color}"))
        .w(18.0)
        .h(18.0)
        .center()
        .radius(4.0)
        .fill(parse_color_or(color, palette.accent))
        .border(1.0, palette.border_color)
        .hover_fill(palette.hover_bg)
        .on_press(move |state: &mut crate::State| {
            if let Err(error) = state.set_tag_color(&tag, Some(color)) {
                state.last_action = Some(format!("recolour failed: {error}"));
            }
        })
}

/// F23: global tag inventory with rename/delete/recolour CRUD for the `tags.manage` placeholder.
///
/// The released app's TagManagementSettingsPanel loads `listAllTags()` (one row per distinct tag,
/// with rename/delete/colour actions) from the shared store. The Rune `State` owns the preview
/// `WriteStore`, so this card reads `WriteStore::all_tags()` and mounts real rename/delete/recolour
/// buttons backed by `WriteStore::rename_tag` / `delete_tag` / `set_tag_color` through `State`
/// wrappers (ADR-06 gated). Rename uses an inline `DraftEdit` form like the F05 rule editor;
/// recolouring uses the shared preset palette from `secondary/fields.rs` (plus a Clear action).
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

    // Drop selections that no longer exist in the live inventory, so a bulk action can never
    // target a tag removed elsewhere while this panel was closed.
    SELECTED_TAGS.with(|selected| {
        selected
            .borrow_mut()
            .retain(|tag| tags.iter().any(|current| current == tag));
    });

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
            let palette_tag = tag.clone();
            let clear_tag = tag.clone();
            let select_tag = tag.clone();
            let selected = SELECTED_TAGS.with(|set| set.borrow().contains(&tag));
            // Keep the original row key stable; the palette is an extra child row so a long tag
            // name plus three actions never has to compete with the swatches for horizontal space.
            let entry = col()
                .key(format!("tags-manage-entry-{tag}"))
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .child(
                    row()
                        .key(format!("tags-manage-row-{tag}"))
                        .w_full()
                        .min_w(0.0)
                        .gap(8.0)
                        .center_y()
                        .child(
                            row()
                                .key(format!("tags-manage-select-{tag}"))
                                .role("button")
                                .label(format!("Select tag {tag}"))
                                .w(18.0)
                                .h(18.0)
                                .center()
                                .radius(4.0)
                                .fill(if selected {
                                    palette.accent
                                } else {
                                    palette.surface_bg
                                })
                                .border(1.0, palette.border_color)
                                .hover_fill(palette.hover_bg)
                                .on_press(move |state: &mut crate::State| {
                                    toggle_tag_selection(&select_tag);
                                    state.last_action =
                                        Some(format!("{} tags selected", selected_tags().len()));
                                })
                                .child(
                                    text(if selected { "✓" } else { "" })
                                        .font(type_::LABEL)
                                        .color(palette.text_primary),
                                ),
                        )
                        .child(
                            text(tag.clone())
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

            // Preset palette + Clear. Eight 18px swatches plus gaps fit inside a 520px settings
            // card, so this row never overflows; the label text below still uses `wrap()`.
            let mut palette_row = row()
                .key(format!("tags-manage-colors-{tag}"))
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .center_y();
            for (index, color) in PRESET_COLORS.iter().copied().enumerate() {
                palette_row = palette_row.child(tag_color_swatch(
                    format!("tags-manage-color-{tag}-{index}"),
                    palette_tag.clone(),
                    color,
                    palette,
                ));
            }
            palette_row = palette_row.child(small_button(
                format!("tags-manage-color-clear-{tag}"),
                "Clear",
                palette,
                move |state: &mut crate::State| {
                    if let Err(error) = state.set_tag_color(&clear_tag, None) {
                        state.last_action = Some(format!("clear tag colour failed: {error}"));
                    }
                },
                false,
            ));
            body = body.child(entry.child(palette_row));
        }
        body = body.child(tags_bulk_bar(state, palette));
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
        text("Recolouring is supported in the preview: pick a preset swatch above to set a tag's colour, or Clear to restore the default. Tags on individual items are shown as chips in the detail view.")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .min_w(0.0)
            .wrap(),
    );

    setting_card_with("field-tags.manage", body, palette)
}
