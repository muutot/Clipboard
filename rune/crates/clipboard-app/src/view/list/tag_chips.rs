//! Tag chip domain for virtualised history rows: key/popup contracts and the row chip builder.
//!
//! Mechanically extracted from `super::list` (zero behaviour change). The five
//! `pub(in crate::view)` items are re-exported by the parent so existing call sites
//! (`view.rs`, tests) stay untouched; the private constants and `row_tag_chips`
//! stay inside this module tree.

use rune::tok::type_;
use rune::{El, PointerPress, PopupItem, PopupMenu, Tx, row, text};

use crate::State;
use crate::palette::Palette;

/// F24: up to three read-only tag chips on a history row's meta line. Each chip is a button that
/// toggles `State::toggle_tag_filter` (pressing the active tag again clears it) and refreshes the
/// list. 16pt high, 4pt radius, accent tint on a faint accent wash, matching the detail pane's
/// chip language at a size that fits the fixed 60pt virtual row. Non-string/empty tags are already
/// filtered out by the core parser; the cap keeps a heavily-tagged row from overflowing.
pub(in crate::view) const ROW_TAG_CHIP_LIMIT: usize = 3;

/// F24: the exact key of one row tag chip. Kept pure so the headless contract (`m1-row-tag-<id>-<i>`)
/// is unit-testable without mounting a Rune tree.
pub(in crate::view) fn row_tag_chip_key(id: &str, index: usize) -> String {
    format!("m1-row-tag-{id}-{index}")
}

/// F24 second round: item ids emitted by a tag chip's context menu. The shared prefix stops the
/// pick callback from ever treating an unrelated menu id as a tag action. `clear-colour` is
/// deliberately not spelled with the `color:` prefix so a colour value can never collide with it.
const TAG_CHIP_RENAME_ID: &str = "tagchip:rename";
const TAG_CHIP_CLEAR_COLOR_ID: &str = "tagchip:clear-colour";
const TAG_CHIP_COLOR_PREFIX: &str = "tagchip:color:";

/// Preset swatches mirror `secondary::fields::PRESET_COLORS` (the `tags.manage` palette), so a
/// chip's context menu writes exactly the same `tags.color` values as the settings swatches. The
/// list is local because that constant is `pub(super)` to `secondary`, unreachable from `view`.
const TAG_CHIP_PRESET_COLORS: [(&str, &str); 8] = [
    ("Blue", "#1a6ae8"),
    ("Bright blue", "#2576f8"),
    ("Red", "#d32f2f"),
    ("Green", "#388e3c"),
    ("Yellow", "#f9a825"),
    ("Gold", "#f5c842"),
    ("Grey", "#666666"),
    ("Black", "#1a1a1a"),
];

/// The full context menu for one tag chip: `Rename tag` and a `Set colour` submenu of the same
/// presets the settings card offers, plus Clear. Kept pure so the headless contract is testable
/// without mounting a Rune tree. `PopupEntry`/`PopupItem` are public on the pinned Rune rev, so
/// an outside test can inspect the ids without opening a native menu.
pub(in crate::view) fn tag_chip_popup_menu() -> PopupMenu {
    let mut colors = PopupMenu::new().item(PopupItem::new(TAG_CHIP_CLEAR_COLOR_ID, "Clear colour"));
    for (label, hex) in TAG_CHIP_PRESET_COLORS {
        colors = colors.item(PopupItem::new(
            format!("{TAG_CHIP_COLOR_PREFIX}{hex}"),
            label,
        ));
    }
    PopupMenu::new()
        .item(PopupItem::new(TAG_CHIP_RENAME_ID, "Rename tag"))
        .separator()
        .submenu("Set colour", colors)
}

/// One parsed pick from [`tag_chip_popup_menu`]. `Color` carries the exact hex string handed to
/// `State::set_tag_color`; `Rename` carries no text because a native popup has no text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::view) enum TagChipMenuAction<'a> {
    Rename,
    ClearColor,
    Color(&'a str),
}

pub(in crate::view) fn parse_tag_chip_menu_id(id: &str) -> Option<TagChipMenuAction<'_>> {
    match id {
        TAG_CHIP_RENAME_ID => Some(TagChipMenuAction::Rename),
        TAG_CHIP_CLEAR_COLOR_ID => Some(TagChipMenuAction::ClearColor),
        other => other
            .strip_prefix(TAG_CHIP_COLOR_PREFIX)
            .map(TagChipMenuAction::Color),
    }
}

pub(super) fn row_tag_chips(
    id: &str,
    tags: &[String],
    active: Option<&str>,
    palette: Palette,
) -> Vec<El> {
    tags.iter()
        .take(ROW_TAG_CHIP_LIMIT)
        .enumerate()
        .map(|(index, tag)| {
            let key = row_tag_chip_key(id, index);
            let is_active = active == Some(tag.as_str());
            let pressed = tag.clone();
            let secondary_tag = tag.clone();
            row()
                .key(key)
                .role("button")
                .label(format!("Filter by tag {tag}"))
                .checked(is_active)
                .h(16.0)
                .px(5.0)
                .center()
                .radius(4.0)
                .fill(palette.accent.alpha(if is_active { 0.28 } else { 0.12 }))
                .border(
                    1.0,
                    palette.accent.alpha(if is_active { 0.75 } else { 0.35 }),
                )
                .hover_fill(palette.accent.alpha(0.22))
                .press_fill(palette.accent.alpha(0.30))
                .shrink_by(0.0)
                .on_press(move |state: &mut State| {
                    state.toggle_tag_filter(&pressed);
                })
                // F24 second round: right-click opens a real Rune context menu. On the pinned rev
                // `El::on_secondary_press` receives `PointerPress` and `Tx::popup_menu` runs a
                // `FnOnce(&mut State, Option<&str>, &mut Tx)` callback on pick — so both actions are
                // genuinely wired, not a fixed fallback. Left-click filtering is a separate
                // handler and keeps the exact `m1-row-tag-*` key and chip geometry untouched.
                .on_secondary_press(
                    move |_state: &mut State, press: PointerPress, tx: &mut Tx| {
                        let tag = secondary_tag.clone();
                        tx.popup_menu(
                            tag_chip_popup_menu(),
                            press,
                            move |state: &mut State, picked, _| {
                                let Some(picked) = picked else { return };
                                let Some(action) = parse_tag_chip_menu_id(picked) else {
                                    return;
                                };
                                match action {
                                    TagChipMenuAction::Rename => {
                                        // A native popup has no free-text field. Seed the existing
                                        // settings rename form rather than painting a fake editor
                                        // inside the chip; the ADR-06 gate lives in the State method.
                                        if let Err(error) = state.open_tag_rename_in_settings(&tag)
                                        {
                                            state.last_action =
                                                Some(format!("tag rename failed: {error}"));
                                        }
                                    }
                                    TagChipMenuAction::ClearColor => {
                                        if let Err(error) = state.set_tag_color(&tag, None) {
                                            state.last_action =
                                                Some(format!("tag colour failed: {error}"));
                                        }
                                    }
                                    TagChipMenuAction::Color(color) => {
                                        if let Err(error) = state.set_tag_color(&tag, Some(color)) {
                                            state.last_action =
                                                Some(format!("tag colour failed: {error}"));
                                        }
                                    }
                                }
                            },
                        );
                    },
                )
                .child(
                    text(tag.clone())
                        .font(type_::SECTION)
                        .color(palette.accent)
                        .min_w(0.0)
                        .truncate(),
                )
        })
        .collect()
}
