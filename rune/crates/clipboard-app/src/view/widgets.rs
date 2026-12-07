//! Shared button builders for the toolbar and action bar.
//!
//! Split out of `view.rs` (§2.3 refactor). All three take the same key/label/palette/action
//! shape and differ only in size and shrink behaviour.

use rune::tok::type_;
use rune::{El, Tx, row, text};

use crate::State;
use crate::palette::Palette;

pub(super) fn button(
    key: &'static str,
    label: &str,
    palette: Palette,
    action: fn(&mut State, &mut Tx),
) -> El {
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

/// Action-bar button: same control as `button()` but elastic at narrow widths. The action bar
/// owns seven buttons plus a DB label, and up to two more (Delete forever / Empty recycle bin)
/// in the Recycle view; at the 520px detail/fixture breakpoint their natural widths would push
/// the row past the window. `.min_w(0).shrink()` lets each button yield space in proportion to
/// its basis while keeping every mounted button reachable; `.truncate()` on the caption keeps the
/// label inside the shrunken button. role/key/label/focus/action are unchanged, so headless gates
/// still find and press every control.
pub(super) fn action_button(
    key: &'static str,
    label: &str,
    palette: Palette,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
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
        .min_w(0.0)
        .shrink()
        .child(
            text(label)
                .font(type_::LABEL)
                .color(palette.text_primary)
                .min_w(0.0)
                .truncate(),
        )
}

/// Toolbar entry that reopens a secondary shared window through its retained `WindowHandle`.
/// Styled like the main window's new filters: transparent at rest, 7pt corners, accent border on
/// hover, text truncates and the button never forces the 520px toolbar to overflow (Hide/Quit
/// stay put). Rune exposes no hover-text-colour modifier, so the accent cue is the border.
pub(super) fn secondary_button(
    key: &'static str,
    label: &str,
    palette: Palette,
    action: impl Fn(&mut State, &mut Tx) + 'static,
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
