//! Virtualised history list, row rendering, row type icons and tag chips.
//!
//! Split out of `view.rs` (§2.3 refactor). All row-level pure helpers and the
//! `TYPE_ICON_*` statics live here; `ROW_HEIGHT_BASE` is the shared estimate anchor.

use std::borrow::Cow;

use rune::tok::type_;
use rune::{
    El, GrowthSpec, Icon, PointerPress, PopupItem, PopupMenu, ScrollSpec, Tx, col, el, icon, row,
    text,
};

use crate::State;
use crate::palette::Palette;

use super::search::display_source;
use super::{number_tokens, row_line_height, sized, virtual_row_height};

/// F50: base virtual row height in points at the default density (1.0), matching the released
/// layout. `density` scales it at render time; every row shares the one computed value so the
/// virtual list still lays out in O(visible rows), not O(all rows).
pub(super) const ROW_HEIGHT_BASE: f32 = 60.0;

/// Small monochrome type glyphs for the four storage kinds (the `All` filter has no row kind).
/// Reuses the released icon shapes and the fixed released colours from `row_type_badge_color`,
/// so kind recognition survives the dot→glyph swap.
pub static TYPE_ICON_TEXT: Icon = Icon::svg(
    "type-text",
    r#"<svg viewBox="0 0 24 24"><path d="M5 4h14M9 20h6M12 4v16" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
pub static TYPE_ICON_LINK: Icon = Icon::svg(
    "type-link",
    r#"<svg viewBox="0 0 24 24"><path d="M10 13a5 5 0 0 0 7.1.1l2-2a5 5 0 0 0-7.1-7.1l-1.1 1.1M14 11a5 5 0 0 0-7.1-.1l-2 2a5 5 0 0 0 7.1 7.1l1.1-1.1" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
pub static TYPE_ICON_IMAGE: Icon = Icon::svg(
    "type-image",
    r#"<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="2" fill="none" stroke="currentColor"/><circle cx="8.5" cy="9" r="1.5" fill="currentColor"/><path d="m21 15-5-5L5 20" fill="none" stroke="currentColor"/></svg>"#,
);
pub static TYPE_ICON_FILE: Icon = Icon::svg(
    "type-file",
    r#"<svg viewBox="0 0 24 24"><path d="M6 2h8l4 4v16H6z" fill="none" stroke="currentColor"/><path d="M14 2v5h5" fill="none" stroke="currentColor"/></svg>"#,
);

/// Same for the four row storage kinds; unknown/fallback kinds take the text glyph, matching
/// `row_type_badge_color`'s fallback.
pub(super) fn row_type_icon(kind: &str) -> &'static Icon {
    match kind {
        "link" => &TYPE_ICON_LINK,
        "image" => &TYPE_ICON_IMAGE,
        "file" => &TYPE_ICON_FILE,
        _ => &TYPE_ICON_TEXT,
    }
}

pub(super) fn history_list(state: &State, palette: Palette) -> El {
    let count = state.rows.len();
    // One height for the whole virtual list: density changes the estimate and every row's box
    // together, so scrolling stays O(visible rows) and the 10k/16ms budget is untouched.
    let tokens = number_tokens(state);
    let row_h = virtual_row_height(tokens.density);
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
                        // No exact released locale string for "No history"; kept as an English literal.
                        "No history".to_owned()
                    } else {
                        format!("{} {}", count, state.t("storage.pageSizeUnit"))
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
                    text(state.t("app.noRecords"))
                        .key("m1-empty-title")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(
                    text(state.t("app.noRecordsHint"))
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
                            row_h,
                            |state: &State, index| -> Cow<'_, str> {
                                state
                                    .rows
                                    .get(index)
                                    .map_or_else(|| "".into(), |row| row.id.as_str().into())
                            },
                            move |state: &State, index| history_row(state, index, palette, row_h),
                        ),
                )
        })
}

/// Exact meta-line text of a history row: `kind · resolved source`. Extracted from `history_row`
/// so the displayed bytes are unit-testable without mounting a Rune tree, and so the `Cow` fast
/// path in `display_source` is exercised by the same code the frame uses. `format!` still writes
/// one `String` (Rune `text()` always owns), but the resolver no longer allocates an intermediate
/// `String` for the common no-rules case.
fn row_meta_source_text(kind: &str, source_app: &str, state: &State) -> String {
    format!("{kind} · {}", display_source(source_app, state))
}

fn history_row(state: &State, index: usize, palette: Palette, row_h: f32) -> El {
    let Some(history_row_ref) = state.rows.get(index) else {
        return el().key("m1-row-missing");
    };
    // Rebuild the tokens from State here: the virtual-row builder is `'static`, so it cannot
    // borrow the ones computed in `history_list`. Cheap (a few f32s + a short map scan) and only
    // runs for the visible overscan rows, not all 10k.
    let tokens = number_tokens(state);
    let line_h = row_line_height(row_h);
    let title_font = sized(type_::BODY, tokens.font_size_card_title, line_h);
    let preview_font = sized(type_::SECTION, tokens.font_size_card_preview, line_h);
    let meta_font = sized(type_::SECTION, tokens.font_size_secondary, line_h);
    let selected = state.selected == Some(index);
    let checked = state.is_selected_id(&history_row_ref.id);
    let id = history_row_ref.id.clone();

    col()
        .key(format!("m1-row-{}", history_row_ref.id))
        .role("button")
        .label(format!(
            "{}, {}",
            history_row_ref.title, history_row_ref.preview
        ))
        .checked(selected || checked)
        .w_full()
        .h(row_h - 6.0)
        .px(8.0)
        .pt(6.0)
        .pb(4.0)
        .gap(2.0)
        .radius(7.0)
        // Tauri ClipboardCard: transparent at rest, --hover-bg on hover, selection colour mixed
        // into the selected surface. Never a permanently elevated card.
        .fill(if selected || checked {
            palette.accent.alpha(0.14)
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(palette.hover_bg)
        .press_fill(palette.hover_bg)
        .border(
            1.0,
            if selected || checked {
                palette.accent.alpha(0.70)
            } else {
                rune::Color::TRANSPARENT
            },
        )
        .hover_border(palette.border_color)
        .clip_rounded(7.0)
        // Ctrl/Cmd+click toggles the row's checkbox highlight and leaves `state.selected` (and
        // therefore the detail overlay) alone, matching the released `selectItem` branch
        // (+page.svelte:1360-1363). A plain click still selects via `select_by_id`. `Tx::mods()`
        // reports the modifiers held at press time in the pinned Rune rev.
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            let mods = tx.mods();
            if mods.ctrl || mods.cmd {
                state.toggle_selected_id(&id);
            } else {
                state.select_by_id(&id);
            }
        })
        // Tauri card hierarchy: title uses --font-size-cardTitle, preview --font-size-cardPreview,
        // meta --font-size-secondary (all F50 number tokens, resolved from the active theme pack
        // above). The semantic weights/family come from the original BODY/SECTION constants; only
        // the size is token-driven, and line_height is pinned to the row box so a larger token
        // cannot let any of the three lines overflow into the neighbouring virtual row.
        // F26: the released app marks a favourited card with a star in the title line (the
        // `--favorite-color` token in app.css). `HistoryRow` already carries `is_favorite`, so the
        // list can surface the same cue without a State/core change. The star shares the title
        // line — a separate fourth line would overflow the fixed-height virtual row and paint
        // over the next card. Screen-reader `label` stays the unadorned title + preview, so search
        // and copy text are unchanged.
        // A-class F68 (coloured icon system): a small type colour badge sits at the start of the
        // title row, before any star and before the title text. It shares this existing line (a
        // fourth line would overflow the fixed virtual row), and its 8x8 pt footprint plus
        // `.shrink_by(0.0)` keeps the title truncating cleanly at the 520pt breakpoint. Every
        // pre-existing key (row, star, title, preview, meta) is untouched; only the new child is
        // inserted ahead of them.
        .child(
            row()
                .key(format!("m1-row-title-line-{}", history_row_ref.id))
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .center_y()
                .child(row_type_badge(
                    &history_row_ref.id,
                    &history_row_ref.kind,
                    palette,
                ))
                .child(if history_row_ref.is_favorite {
                    // The title row used to be `.w_full()` (100% of the line), but the type badge
                    // now sits ahead of it and consumes ~12pt (8pt dot + 2pt gap + 10pt glyph).
                    // A fixed 692pt row starting at x=43 then ended at x=735 > 730pt. Make the
                    // starred row elastic (`grow` + `shrink_by`, `min_w(0)`) so it fills only the
                    // space the badge leaves; the title inside still truncates and every key
                    // (row/star/title) is unchanged.
                    row()
                        .key(format!("m1-row-title-starred-{}", history_row_ref.id))
                        .grow(1.0)
                        .shrink_by(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .center_y()
                        .child(
                            text("★")
                                .key(format!("m1-row-star-{}", history_row_ref.id))
                                .font(title_font)
                                .color(palette.warning)
                                .shrink_by(0.0),
                        )
                        .child(
                            text(row_text_line(&history_row_ref.title))
                                .font(title_font)
                                .color(palette.text_primary)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        )
                } else {
                    row_text(&history_row_ref.title, title_font, palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                }),
        )
        .child(row_text(
            &history_row_ref.preview,
            preview_font,
            palette.text_secondary,
        ))
        // Released cards resolve the web source display name through ordered mapping rules
        // (`source-mapping.svelte.ts:39-58`); route the meta line through the same resolver.
        // Rules come from `State`, so any persisted/added rule renames every row's source.
        // F24: tag chips share this meta line (a fourth line would overflow the fixed virtual
        // row), capped at three, so they never grow the row box. Each chip is a real button that
        // toggles the tag filter and refreshes; the active tag's chip gets a stronger fill.
        .child(
            row()
                .key(format!("m1-row-meta-{}", history_row_ref.id))
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .center_y()
                .child(
                    row_text(
                        &row_meta_source_text(
                            &history_row_ref.kind,
                            &history_row_ref.source_app,
                            state,
                        ),
                        meta_font,
                        palette.text_faint,
                    )
                    .shrink_by(1.0),
                )
                .children(row_tag_chips(
                    &history_row_ref.id,
                    &history_row_ref.tags,
                    state.tag_filter(),
                    palette,
                )),
        )
}

/// F24: up to three read-only tag chips on a history row's meta line. Each chip is a button that
/// toggles `State::toggle_tag_filter` (pressing the active tag again clears it) and refreshes the
/// list. 16pt high, 4pt radius, accent tint on a faint accent wash, matching the detail pane's
/// chip language at a size that fits the fixed 60pt virtual row. Non-string/empty tags are already
/// filtered out by the core parser; the cap keeps a heavily-tagged row from overflowing.
pub(super) const ROW_TAG_CHIP_LIMIT: usize = 3;

/// F24: the exact key of one row tag chip. Kept pure so the headless contract (`m1-row-tag-<id>-<i>`)
/// is unit-testable without mounting a Rune tree.
pub(super) fn row_tag_chip_key(id: &str, index: usize) -> String {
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
pub(super) fn tag_chip_popup_menu() -> PopupMenu {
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
pub(super) enum TagChipMenuAction<'a> {
    Rename,
    ClearColor,
    Color(&'a str),
}

pub(super) fn parse_tag_chip_menu_id(id: &str) -> Option<TagChipMenuAction<'_>> {
    match id {
        TAG_CHIP_RENAME_ID => Some(TagChipMenuAction::Rename),
        TAG_CHIP_CLEAR_COLOR_ID => Some(TagChipMenuAction::ClearColor),
        other => other
            .strip_prefix(TAG_CHIP_COLOR_PREFIX)
            .map(TagChipMenuAction::Color),
    }
}

fn row_tag_chips(id: &str, tags: &[String], active: Option<&str>, palette: Palette) -> Vec<El> {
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

/// Type-swatch colour for a stored row, copied verbatim from the released build's coloured icon
/// system. `DEFAULT_ICON_COLORS` (`src/lib/types/clipboard.ts:274-328`) paints the released card
/// icons `text=#4aa8ff`, `link=#2cc3a3`, `image=#a06bff`, `file=#f0914a`; `AppIcon.svelte:15-21`
/// applies those values when `colorIcons` is on (the default, `defaults.ts:67`). The row badge uses
/// the same four colours so the Rune preview matches the released palette exactly rather than
/// approximating it with theme tokens (which collapse `accent`/`selection` in the light theme).
/// `HistoryRow.kind` only carries these four storage kinds, so the five richer `ContentType`
/// shapes (HTML/RTF/colour/code/Markdown) remain a detail-pane concern and fall back to the text
/// blue here. The pure mapping is unit-testable without a GPU; a malformed literal is impossible
/// because these four constants are fixed, but `.unwrap_or` keeps the function total.
fn row_type_badge_color(kind: &str, palette: Palette) -> rune::Color {
    let hex = match kind {
        "link" => "#2cc3a3",
        "image" => "#a06bff",
        "file" => "#f0914a",
        _ => "#4aa8ff", // text, html, rtf, code, markdown, colour all use the text blue here
    };
    rune::color::hex(hex).unwrap_or(palette.accent)
}

/// The small type swatch placed before the title. Tauri paints a coloured `AppIcon` here; the
/// released build's fixed colour lives in `row_type_badge_color` and is kept as the 8x8 dot so
/// the four kinds stay distinguishable at a glance and the row geometry (52pt text line at
/// 520px, no reflow) does not change. The matching 10pt monochrome type glyph sits beside it,
/// tinted in the same released colour, giving the row a real icon without growing the virtual
/// row height: 10pt < the 8pt dot's 6pt radius + 2pt gap and both are rigid (`.shrink_by(0.0)`),
/// so a long title still truncates alone. The key stays per id, with a stable `-glyph` suffix.
fn row_type_badge(id: &str, kind: &str, palette: Palette) -> El {
    let color = row_type_badge_color(kind, palette);
    row()
        .key(format!("m1-row-type-{id}"))
        .role("img")
        .label(format!("{kind} content"))
        .gap(2.0)
        .center_y()
        .shrink_by(0.0)
        .child(
            el().key(format!("m1-row-type-dot-{id}"))
                .size(8.0, 8.0)
                .radius(6.0)
                .fill(color)
                .shrink_by(0.0),
        )
        .child(
            icon(row_type_icon(kind), 10.0)
                .key(format!("m1-row-type-glyph-{id}"))
                .color(color)
                .shrink_by(0.0),
        )
}

/// Flattens embedded newlines/tabs to single spaces so a fixed-height virtual row paints on one
/// line. Hot path: the common case has no whitespace to collapse, so borrow instead of allocating.
/// When flattening is needed, write into one `String` rather than collecting a `Vec<&str>` first —
/// this runs for every visible virtual row on every frame.
pub(super) fn row_text_line(content: &str) -> std::borrow::Cow<'_, str> {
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
    use super::{
        ROW_TAG_CHIP_LIMIT, TagChipMenuAction, display_source, parse_tag_chip_menu_id,
        row_meta_source_text, row_tag_chip_key, row_text_line, row_type_badge_color,
        tag_chip_popup_menu,
    };
    use rune::PopupEntry;

    #[test]
    fn row_tag_chip_keys_are_stable_and_capped_at_three() {
        // F24 headless contract: one chip per visible tag, key `m1-row-tag-<id>-<i>`, at most 3 so
        // the fixed-height virtual row never overflows.
        assert_eq!(row_tag_chip_key("row-a", 0), "m1-row-tag-row-a-0");
        assert_eq!(row_tag_chip_key("row-a", 2), "m1-row-tag-row-a-2");
        let tags: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let visible: Vec<String> = tags
            .iter()
            .take(ROW_TAG_CHIP_LIMIT)
            .enumerate()
            .map(|(i, _)| row_tag_chip_key("row-a", i))
            .collect();
        assert_eq!(
            visible,
            [
                "m1-row-tag-row-a-0",
                "m1-row-tag-row-a-1",
                "m1-row-tag-row-a-2"
            ]
        );
    }

    #[test]
    fn tag_chip_menu_exposes_rename_and_preset_colour_submenu() {
        // Right-click is a real Rune `PopupMenu`, not a fixed fallback: assert the two entry
        // points the task asks for and that every swatch id round-trips into a colour action.
        let menu = tag_chip_popup_menu();
        assert_eq!(menu.entries().len(), 3);
        let PopupEntry::Item(rename) = &menu.entries()[0] else {
            panic!("first entry must be Rename tag");
        };
        assert_eq!(rename.id(), "tagchip:rename");
        assert_eq!(rename.title(), "Rename tag");
        assert!(matches!(&menu.entries()[1], PopupEntry::Separator));
        let PopupEntry::Submenu {
            title,
            menu: colors,
            enabled,
        } = &menu.entries()[2]
        else {
            panic!("third entry must be the Set colour submenu");
        };
        assert_eq!(title.as_str(), "Set colour");
        assert!(*enabled);
        let ids: Vec<&str> = colors
            .entries()
            .iter()
            .map(|entry| match entry {
                PopupEntry::Item(item) => item.id(),
                other => panic!("colour submenu holds only items: {other:?}"),
            })
            .collect();
        assert_eq!(ids.len(), 9, "eight presets plus Clear");
        assert_eq!(ids[0], "tagchip:clear-colour");
        assert_eq!(ids[1], "tagchip:color:#1a6ae8");
        assert_eq!(ids[8], "tagchip:color:#1a1a1a");
        for id in &ids[1..] {
            assert!(matches!(
                parse_tag_chip_menu_id(id),
                Some(TagChipMenuAction::Color(_))
            ));
        }
    }

    #[test]
    fn tag_chip_menu_pick_ids_route_only_known_actions() {
        assert_eq!(
            parse_tag_chip_menu_id("tagchip:rename"),
            Some(TagChipMenuAction::Rename)
        );
        assert_eq!(
            parse_tag_chip_menu_id("tagchip:clear-colour"),
            Some(TagChipMenuAction::ClearColor)
        );
        assert_eq!(
            parse_tag_chip_menu_id("tagchip:color:#d32f2f"),
            Some(TagChipMenuAction::Color("#d32f2f"))
        );
        // An empty colour value is a parse hit but core will reject it on write, same as a
        // malformed value typed in the settings card — no fake editor is mounted here.
        assert_eq!(
            parse_tag_chip_menu_id("tagchip:color:"),
            Some(TagChipMenuAction::Color(""))
        );
        assert_eq!(parse_tag_chip_menu_id(""), None);
        assert_eq!(parse_tag_chip_menu_id("m1-row-tag-a-0"), None);
        assert_eq!(parse_tag_chip_menu_id("tagchip:rename:extra"), None);
    }

    #[test]
    fn row_type_badge_matches_released_icon_colours() {
        // Released evidence: DEFAULT_ICON_COLORS (src/lib/types/clipboard.ts:274-328) paints
        // text/link/image/file icons #4aa8ff/#2cc3a3/#a06bff/#f0914a. The badge reproduces those
        // exact values, so it is identical in light and dark themes (icon colours are fixed hex
        // in the released app too, not theme tokens).
        for palette in [
            crate::palette::Palette::dark(),
            crate::palette::Palette::light(),
        ] {
            let hex = |kind: &str| row_type_badge_color(kind, palette);
            assert_eq!(hex("text"), rune::color::hex("#4aa8ff").unwrap());
            assert_eq!(hex("link"), rune::color::hex("#2cc3a3").unwrap());
            assert_eq!(hex("image"), rune::color::hex("#a06bff").unwrap());
            assert_eq!(hex("file"), rune::color::hex("#f0914a").unwrap());
            // All four distinct: a viewer can tell the kinds apart without the meta line.
            let all = [hex("text"), hex("link"), hex("image"), hex("file")];
            for (i, a) in all.iter().enumerate() {
                for b in all.iter().skip(i + 1) {
                    assert_ne!(a, b, "two storage kinds share one badge colour");
                }
            }
            // Unrecognised/empty kinds fall back to the released text blue.
            assert_eq!(hex("html"), hex("text"));
            assert_eq!(hex(""), hex("text"));
        }
    }

    #[test]
    fn row_meta_source_text_is_byte_identical_with_and_without_rules() {
        // The meta line is built for every visible row on every frame. Extracting it makes the
        // exact displayed string testable: no rules / a miss / a hit must render exactly as the
        // old `format!("{} · {}", kind, display_source(...))` did, and the common path borrows.
        let mut state = crate::State::placeholder_init();
        assert_eq!(
            row_meta_source_text("link", "VS Code", &state),
            "link · VS Code"
        );
        assert!(matches!(
            display_source("VS Code", &state),
            std::borrow::Cow::Borrowed(_)
        ));

        state.source_rules = vec![clipboard_core::source_map::SourceRule::domain(
            "example.com",
            "Example",
        )];
        assert_eq!(
            row_meta_source_text("link", "docs.example.com", &state),
            "link · Example"
        );
        assert_eq!(
            row_meta_source_text("link", "notexample.com", &state),
            "link · notexample.com"
        );
        assert!(matches!(
            display_source("notexample.com", &state),
            std::borrow::Cow::Borrowed(_)
        ));
    }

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
}
