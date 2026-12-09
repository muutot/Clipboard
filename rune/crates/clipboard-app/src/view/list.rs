//! Virtualised history list, row rendering, row type icons and tag chips.
//!
//! Split out of `view.rs` (§2.3 refactor). All row-level pure helpers and the
//! `TYPE_ICON_*` statics live here; `ROW_HEIGHT_BASE` is the shared estimate anchor.

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use rune::tok::type_;
use rune::{
    El, GrowthSpec, Icon, PointerPress, PopupItem, PopupMenu, ScrollSpec, Tx, col, el, icon, row,
    text,
};

use crate::State;
use crate::app::settings_state::{preview_line_count, row_height_for_lines};
use crate::palette::Palette;

use clipboard_core::content::{ContentType, detect_contact_kind, detect_date_or_currency};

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

/// F68 extension: glyphs for the rich content shapes the released detail pane distinguishes.
/// These are *presentation* icons, not storage kinds: the four storage-kind glyphs above stay the
/// released shapes/colours byte-for-byte. A plain-text row whose body is a single colour/date/
/// currency/email/phone/code/markdown value gets one of these instead of the generic text T.
pub static TYPE_ICON_COLOR: Icon = Icon::svg(
    "type-color",
    r#"<svg viewBox="0 0 24 24"><path d="M12 2a10 10 0 1 0 0 20v-2a8 8 0 1 1 8-8" fill="none" stroke="currentColor"/><circle cx="12" cy="12" r="3" fill="currentColor"/></svg>"#,
);
pub static TYPE_ICON_DATE: Icon = Icon::svg(
    "type-date",
    r#"<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="18" rx="2" fill="none" stroke="currentColor"/><path d="M16 2v4M8 2v4M3 10h18" fill="none" stroke="currentColor"/></svg>"#,
);
pub static TYPE_ICON_CURRENCY: Icon = Icon::svg(
    "type-currency",
    r#"<svg viewBox="0 0 24 24"><path d="M12 2v20M17 6.5C17 4.6 14.8 3 12 3S7 4.6 7 6.5 9.2 10 12 10s5 1.6 5 3.5S14.8 17 12 17s-5-1.6-5-3.5" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
pub static TYPE_ICON_EMAIL: Icon = Icon::svg(
    "type-email",
    r#"<svg viewBox="0 0 24 24"><rect x="2" y="4" width="20" height="16" rx="2" fill="none" stroke="currentColor"/><path d="m22 4-10 8L2 4" fill="none" stroke="currentColor"/></svg>"#,
);
pub static TYPE_ICON_PHONE: Icon = Icon::svg(
    "type-phone",
    r#"<svg viewBox="0 0 24 24"><path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.79 19.79 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6A19.79 19.79 0 0 1 2.12 4.18 2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.127.96.362 1.903.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.907.338 1.85.573 2.81.7A2 2 0 0 1 22 16.92z" fill="none" stroke="currentColor"/></svg>"#,
);
pub static TYPE_ICON_CODE: Icon = Icon::svg(
    "type-code",
    r#"<svg viewBox="0 0 24 24"><path d="m16 18 6-6-6-6M8 6l-6 6 6 6" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
pub static TYPE_ICON_MARKDOWN: Icon = Icon::svg(
    "type-markdown",
    r#"<svg viewBox="0 0 24 24"><rect x="2" y="5" width="20" height="14" rx="2" fill="none" stroke="currentColor"/><path d="M6 15V9l3 3 3-3v6M16 9v6M16 15l3-6 3 6" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);

/// One resolved badge: stable icon name, fixed released hue and glyph. All three come from the
/// same decision, and all three are consumed by `row_type_badge`, so none can drift or go dead.
struct RowBadge {
    /// Stable icon name (`type-text`, `type-color`, ...). Also feeds the a11y label.
    key: &'static str,
    /// Fixed colour from the released `DEFAULT_ICON_COLORS` palette.
    hex: &'static str,
    glyph: &'static Icon,
}

/// Independent rich-type palette. Every value is an existing released `DEFAULT_ICON_COLORS` hue
/// (`src/lib/types/clipboard.ts:274-328`) that is NOT one of the four storage-kind hues. The
/// released list only paints `AppIcon name={item.kind}` (text/link/image/file) — it never shows a
/// rich-type list icon — so these hues are a new, palette-consistent design rather than a direct
/// replication. Keeping them off the four storage hues means a rich badge can never be mistaken
/// for a storage badge by colour alone.
const RICH_PINK: &str = "#ff6fa8"; // released `palette` (colour swatch)
const RICH_GOLD: &str = "#e2c05d"; // released `filter`/`edit`/`star`
const RICH_GREEN: &str = "#51b96b"; // released `restore`/`phone`/`code`/`check`
const RICH_GRAY: &str = "#8a8f98"; // released `lock`/`settings`/`scissors`
const RICH_RED: &str = "#e85d5d"; // released `trash`/`pin`

/// `link`/`image`/`file` are *locked* to the released shapes and hues (zero regression); `text`
/// (and unknown/empty) is a body that may carry a single rich value, so it is classified and falls
/// back to the generic text T when the body is ordinary prose. The four storage hues stay
/// exactly `#4aa8ff`/`#2cc3a3`/`#a06bff`/`#f0914a`; every rich hue comes from the independent
/// palette above and never collides with them.
fn resolve_row_type(kind: &str, text: &str) -> RowBadge {
    let locked = match kind {
        "link" => Some(RowBadge {
            key: "type-link",
            hex: "#2cc3a3",
            glyph: &TYPE_ICON_LINK,
        }),
        "image" => Some(RowBadge {
            key: "type-image",
            hex: "#a06bff",
            glyph: &TYPE_ICON_IMAGE,
        }),
        "file" => Some(RowBadge {
            key: "type-file",
            hex: "#f0914a",
            glyph: &TYPE_ICON_FILE,
        }),
        _ => None,
    };
    if let Some(locked) = locked {
        return locked;
    }
    match classify_rich_text(text) {
        RichType::Color => RowBadge {
            key: "type-color",
            hex: RICH_PINK,
            glyph: &TYPE_ICON_COLOR,
        },
        RichType::Date => RowBadge {
            key: "type-date",
            hex: RICH_GOLD,
            glyph: &TYPE_ICON_DATE,
        },
        RichType::Currency => RowBadge {
            key: "type-currency",
            hex: RICH_GREEN,
            glyph: &TYPE_ICON_CURRENCY,
        },
        RichType::Email => RowBadge {
            key: "type-email",
            hex: RICH_GRAY,
            glyph: &TYPE_ICON_EMAIL,
        },
        RichType::Phone => RowBadge {
            key: "type-phone",
            hex: RICH_GREEN,
            glyph: &TYPE_ICON_PHONE,
        },
        RichType::Code => RowBadge {
            key: "type-code",
            hex: RICH_GREEN,
            glyph: &TYPE_ICON_CODE,
        },
        RichType::Markdown => RowBadge {
            key: "type-markdown",
            hex: RICH_RED,
            glyph: &TYPE_ICON_MARKDOWN,
        },
        RichType::Plain => RowBadge {
            key: "type-text",
            hex: "#4aa8ff",
            glyph: &TYPE_ICON_TEXT,
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RichType {
    Plain,
    Color,
    Date,
    Currency,
    Email,
    Phone,
    Code,
    Markdown,
}

/// Classify a plain-text row body by the same core classifiers the detail pane uses
/// (`content.rs`): `ContentType` for colour/code/markdown, `detect_contact_kind` for email/phone,
/// `detect_date_or_currency` for date/currency. Every classifier requires the *whole* trimmed
/// input to be one value, so ordinary prose still shows the generic text T — no false positives
/// from a date or email mentioned inside a sentence. Link/image/file storage kinds are filtered
/// out by `resolve_row_type` before this runs.
fn classify_rich_text(text: &str) -> RichType {
    match ContentType::detect("text", text) {
        ContentType::Color => return RichType::Color,
        ContentType::Code => return RichType::Code,
        ContentType::Markdown => return RichType::Markdown,
        // `ContentType::detect("text", ..)` can also return Link for a bare URL; the released
        // list stores those as `kind = "link"`, and that case is handled by `resolve_row_type`. A
        // stray text-kind URL falls back to the text glyph rather than inventing a new key.
        ContentType::Link
        | ContentType::PlainText
        | ContentType::Html
        | ContentType::Rtf
        | ContentType::Image
        | ContentType::MultiFile
        | ContentType::Folder => {}
    }
    if let Some(kind) = detect_contact_kind(text) {
        return match kind {
            clipboard_core::content::ContactKind::Email => RichType::Email,
            clipboard_core::content::ContactKind::Phone => RichType::Phone,
            clipboard_core::content::ContactKind::Ipv4
            | clipboard_core::content::ContactKind::Ipv6 => RichType::Plain,
        };
    }
    match detect_date_or_currency(text) {
        Some(clipboard_core::content::ValueKind::Date) => RichType::Date,
        Some(clipboard_core::content::ValueKind::Currency) => RichType::Currency,
        None => RichType::Plain,
    }
}

/// F69 (round 105 / block 2): the signature of the per-row known-height cache. Every field is
/// read in O(1) from `State`/tokens on the render path; none depends on scroll offset or
/// selection, so panning and clicking never invalidate the cache (A′ guardrail 3).
///
/// `rows_len`/`first_id`/`last_id` are a cheap O(1) *generation proxy* for `State.rows`: the app has
/// no rows-counter field, and adding one would mean touching `main.rs` (out of this block's scope).
/// A reorder/query change that keeps the same endpoints reuses the cache; Rune carries known heights
/// by id across rekeys and prefers a mounted row's measured height, so stale offscreen known values
/// cannot shift a visible card. The remaining fields are every input the pure height mapping reads:
/// the applied query, the max-lines setting, secondary-text visibility, and the density-derived
/// `row_h`/`line_h` bit patterns (the "font token" the mapping depends on — `sized()` pins each
/// card font's line box to `line_h`, so no other number token enters the height arithmetic).
#[derive(Clone, PartialEq, Eq, Debug)]
struct RowHeightSignature {
    rows_len: usize,
    first_id: Option<String>,
    last_id: Option<String>,
    query: String,
    max_lines: usize,
    secondary_visible: bool,
    row_h_bits: u32,
    line_h_bits: u32,
}

impl RowHeightSignature {
    fn capture(state: &State, row_h: f32, line_h: f32) -> Self {
        Self {
            rows_len: state.rows.len(),
            first_id: state.rows.first().map(|row| row.id.clone()),
            last_id: state.rows.last().map(|row| row.id.clone()),
            query: state.search.text.clone(),
            max_lines: state.max_text_lines(),
            secondary_visible: state.show_secondary_text(),
            row_h_bits: row_h.to_bits(),
            line_h_bits: line_h.to_bits(),
        }
    }
}

/// F69 (round 105 / block 2): O(rows) result of the pure height mapping, cached across frames so
/// the `virtual_row_heights` callback can stay O(1). `recomputes` is a test-only counter used by the
/// signature hit/invalidate UTs; it is incremented exactly once per signature change.
struct RowHeightCache {
    signature: Option<RowHeightSignature>,
    heights: Rc<[f32]>,
    recomputes: u64,
}

impl Default for RowHeightCache {
    fn default() -> Self {
        Self {
            signature: None,
            heights: Rc::from(Vec::new()),
            recomputes: 0,
        }
    }
}

thread_local! {
    /// View-local cache (no `State` field, so `main.rs` stays untouched). Built during the view
    /// pass; the `virtual_row_heights` callback captures an `Rc` clone of `heights`, so the commit
    /// pass never borrows this cell or allocates — it reads one `f32` by index.
    static ROW_HEIGHT_CACHE: RefCell<RowHeightCache> = RefCell::new(RowHeightCache::default());
}

/// Returns the cached per-row known heights for the current signature. On a miss (first frame or
/// any signature field changed) the O(rows) mapping runs once; on a hit it returns a clone of the
/// cached `Rc<[f32]>` — two atomic refcount ops, no text measuring, no lock, no allocation of the
/// height data. The callback installed on the list captures this `Rc`, so the hot callback is a
/// single bounds-checked slice read.
fn row_heights_for(state: &State, row_h: f32, line_h: f32) -> Rc<[f32]> {
    let signature = RowHeightSignature::capture(state, row_h, line_h);
    ROW_HEIGHT_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.signature.as_ref() == Some(&signature) {
            return Rc::clone(&cache.heights);
        }
        // A′: one O(rows) pass through the block-1 pure functions. No `measure_lines`, no shaping,
        // no font metrics — `text_len` is a cheap deterministic line-count estimate. Base height is
        // the list's uniform `row_h` so a 1-line row keeps today's exact extent (zero regression).
        let secondary_visible = signature.secondary_visible;
        let max_lines = signature.max_lines;
        let heights: Vec<f32> = state
            .rows
            .iter()
            .map(|row| {
                let lines =
                    preview_line_count(max_lines, secondary_visible, row.preview.chars().count());
                row_height_for_lines(lines, row_h, line_h)
            })
            .collect();
        let heights: Rc<[f32]> = Rc::from(heights);
        cache.signature = Some(signature);
        cache.heights = Rc::clone(&heights);
        cache.recomputes += 1;
        heights
    })
}

pub(super) fn history_list(state: &State, palette: Palette) -> El {
    let count = state.rows.len();
    // One height for the whole virtual list: density changes the estimate and every row's box
    // together, so scrolling stays O(visible rows) and the 10k/16ms budget is untouched.
    let tokens = number_tokens(state);
    let row_h = virtual_row_height(tokens.density);
    let line_h = row_line_height(row_h);
    // F69 (round 106 / block 3): build (or reuse) the per-row known-height cache before mounting
    // the virtual list, then move an `Rc` clone into the callback. The callback itself only reads
    // `heights[index]` — no measure/shape/alloc/lock — and returns `Option<f32>` so an out-of-range
    // index falls back to Rune's uniform estimate. Block 3 makes the mounted card's `.h()` read the
    // very same `row_height_for_lines` value (see `history_row`), so measured == known bit-for-bit
    // and scrolling a row into view no longer shifts the list extent.
    let known_heights = row_heights_for(state, row_h, line_h);
    // F69 (card-gap): the released card paints `margin-bottom: var(--cg)` (`ClipboardCard.svelte:820`),
    // driven by the `layout.card-gap` slider (inventory default 2pt, range 0..=20). The Rune list
    // mounted no inter-row gap at all. Read the same persisted inventory field the settings window
    // writes and mount it as the growth-stack gap between virtual rows. The row card's box now
    // comes from `row_height_for_lines` (block 3, the same source as the known height), so at one
    // preview line it is `row_h` (6pt taller than the old `row_h - 6`) and grows with extra lines;
    // `ROW_HEIGHT_BASE` / `virtual_row_height` stay untouched — O(visible rows), 10k/16ms budget
    // untouched, and the visible slot pitch now changes with the setting.
    let card_gap = state.card_gap();
    // F69 (card-padding): the internal top/bottom padding is consumed inside `history_row` via
    // `state.card_padding_top()/bottom()`; no per-list value is needed here, and the row height
    // estimate below stays independent of both gap and padding.
    // F50: the released `HistoryList.svelte` paints its `.section-heading` (the "History" label
    // and its trailing count) with `font-size: var(--font-size-small)`. Drive both from the same
    // `NumberTokens::font_size_small` token the appearance "小文字" slider writes, instead of
    // the pinned `SECTION`/`LABEL` constants. `sized()` keeps each constant's weight/family and
    // pins the line box to the 18pt heading band so a large token cannot push the count out of
    // the header. These are plain (non-virtual) rows, so this cannot disturb row height.
    let heading_font = sized(type_::SECTION, tokens.font_size_small, 18.0);
    let heading_count_font = sized(type_::LABEL, tokens.font_size_small, 18.0);
    // F50: the released `HistoryList.svelte` paints `.empty-state strong` (the main line of the
    // empty list, "No records") with `font-size: var(--font-size-base)` (:262) — the "general
    // UI/body" default. Drive it from the same `NumberTokens::font_size_base` token the appearance
    // "正文基准" slider writes, instead of the pinned TITLE constant. `sized()` keeps TITLE's
    // weight/family and its proportional `line_height` (0.0); the shipped 14pt default lands on
    // the released CSS value. This is a plain (non-virtual) row, so it cannot disturb row height.
    let base_font = sized(
        type_::TITLE,
        tokens.font_size_base,
        type_::TITLE.line_height,
    );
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
                        .font(heading_font)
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
                    .font(heading_count_font)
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
                        .font(base_font)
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
                        // F69: the gap between adjacent virtual rows is the user's card-gap
                        // setting (external margin), matching the released `margin-bottom: --cg`.
                        // Rune's growth-stack gap is measured/honoured because the parent is also
                        // a scroll viewport, so changing the setting moves real row rects.
                        .gap(card_gap)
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
                        )
                        .virtual_row_heights(move |_state: &State, index| {
                            known_heights.get(index).copied()
                        }),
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
    // F69 (round 106 / block 3): the exact same pure mapping the block-2 `virtual_row_heights`
    // cache uses (`row_heights_for` in `history_list`). Both read `state.max_text_lines()`,
    // `state.show_secondary_text()`, `row.preview.chars().count()` and the same `row_h`/`line_h`
    // bit patterns, so the mounted card's `.h()` below is bit-for-bit the known height — Rune's
    // measured height wins but equals known, so scrolling a row in/out cannot change the extent.
    let lines = preview_line_count(
        state.max_text_lines(),
        state.show_secondary_text(),
        history_row_ref.preview.chars().count(),
    );
    let card_h = row_height_for_lines(lines, row_h, line_h);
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
        // F69 (round 106 / block 3): same source as the block-2 `virtual_row_heights` known value.
        // Rune lays this box with `BoxSizing::BorderBox` by default (`rune-taffy/style/traits.rs:32`),
        // so `measured = n.local.h == card_h == known` bit-for-bit — scrolling a row in/out no
        // longer changes the extent. The old `row_h - 6` left a 6pt measured<known gap that grew
        // with each extra preview line. `card-gap` stays an external growth-stack margin and the
        // 10k/16ms estimate `row_h` is untouched.
        .h(card_h)
        .px(8.0)
        // F69 (card-padding): the released card paints `padding: var(--cpt) 8px var(--cpb) 8px`
        // (`ClipboardCard.svelte:811`), so the top/bottom whitespace is *internal* to the card box
        // and the three fixed line boxes start below the top inset. Drive both from the persisted
        // inventory fields (`layout.card-padding-top/bottom`, default 3pt each) the settings
        // window writes. The 3pt default keeps the released look byte-for-byte (zero regression);
        // the card box stays at `row_h - 6` and `ROW_HEIGHT_BASE` / `virtual_row_height` are
        // untouched — a large padding only shrinks the content area inside the same box (the
        // released app does the same via `box-sizing: border-box`), so the 10k/16ms budget is
        // unchanged. Content clipping at extreme values is the released behaviour we mirror.
        .pt(state.card_padding_top())
        .pb(state.card_padding_bottom())
        .gap(2.0)
        // F69 (圆角): the released Tauri `ClipboardCard` paints `--cbr: 7px`; the Rune row card
        // used a hardcoded 7.0 corner. Drive both the visible corner and its matching clip from
        // the same `NumberTokens::radius_panel` token the theme pack writes, so a theme can restyle
        // the card corner. The 7.0 default keeps the released look byte-for-byte (zero regression).
        // Only the card/row container changes; the tag chip (4pt) and type badge dot (6pt) keep
        // their own radii — they are not card corners.
        .radius(tokens.radius_panel)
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
        .clip_rounded(tokens.radius_panel)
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
                    &history_row_ref.preview,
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
        // F69: the released `general.showSecondaryText` toggle gates the card's secondary
        // `content-preview` line (`ClipboardCard.svelte:710-712` + `card-height.ts:68/82/94`).
        // When the setting is off, do not mount the preview element at all (a real user-visible
        // capability, not a fake control). `State::show_secondary_text` reads the persisted
        // inventory field with the inventory-declared default (true), so a fresh install keeps the
        // shipped look byte-for-byte. A stable per-id key lets headless frame tests assert the
        // mount/unmount across the settings-window → main-window process boundary; the release
        // has no key for this line, so the key is new and never collides with an existing one.
        .children(if state.show_secondary_text() {
            // F69 (round 106 / block 3): clamp the preview to exactly `lines` lines so the rendered
            // row matches the known height. `.truncate()` (row_text) and `.max_lines()` are
            // mutually exclusive — truncate forces one unwrapped line and resets max_lines=0
            // (wrap.rs:160-179), while max_lines enables wrap and disables truncate (:195-203) —
            // so branch instead of chaining. `wrap_anywhere` mirrors the released
            // `overflow-wrap: anywhere` and guarantees CJK/long-token fixtures wrap at all.
            // At lines==1 max_lines still wraps+clamps to a single ellipsised line (zero fallback
            // regression vs the old single-line truncate). The key stays byte-identical.
            vec![
                preview_text(
                    &history_row_ref.preview,
                    preview_font,
                    palette.text_secondary,
                    lines,
                )
                .key(format!("m1-row-preview-{}", history_row_ref.id)),
            ]
        } else {
            Vec::new()
        })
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

/// F69 (round 106 / block 3): the preview text of a history row, clamped to exactly `lines` visual
/// lines with a trailing ellipsis — Rune's equivalent of the released
/// `-webkit-line-clamp: var(--max-text-lines)` (`ClipboardCard.svelte:948-949`). Flatten embedded
/// newlines first (the old `row_text` did this too), so a pasted multi-line body still occupies one
/// flow and cannot overflow the card. `wrap_anywhere` mirrors `overflow-wrap: anywhere` so CJK and
/// unbroken ASCII tokens always wrap and the clamp has real lines to cut. The key is owned by the
/// caller and stays byte-identical to the old preview key.
fn preview_text(
    content: &str,
    style: rune::tok::TextStyle,
    color: rune::Color,
    lines: usize,
) -> El {
    text(row_text_line(content))
        .font(style)
        .color(color)
        .wrap_anywhere()
        .max_lines(lines)
}

/// Type-swatch colour for a resolved badge. The released build's four fixed colours come from
/// `DEFAULT_ICON_COLORS` (`src/lib/types/clipboard.ts:274-328`); the rich-shape hues reuse released
/// marker icons from the same table (`palette`/`calendar`/`mail`/`phone`/`code`). `.unwrap_or`
/// keeps the function total even though every `RowBadge.hex` literal is fixed and valid.
fn row_type_badge_color(badge: &RowBadge, palette: Palette) -> rune::Color {
    rune::color::hex(badge.hex).unwrap_or(palette.accent)
}

/// The small type swatch placed before the title. Tauri paints a coloured `AppIcon` here; the
/// released build's fixed colour is kept as the 8x8 dot so the four storage kinds stay
/// distinguishable at a glance and the row geometry (52pt text line at 520px, no reflow) does not
/// change. The matching 10pt monochrome type glyph sits beside it, tinted in the same released
/// colour. F68 extension: a text row whose body is one rich value (colour/date/currency/email/
/// phone/code/markdown) now resolves to its own icon+colour; the four storage kinds stay
/// byte-identical. Every glyph is rigid (`.shrink_by(0.0)`), so a long title still truncates alone.
/// The key stays per id, with a stable `-glyph` suffix.
fn row_type_badge(id: &str, kind: &str, text: &str, palette: Palette) -> El {
    let badge = resolve_row_type(kind, text);
    let color = row_type_badge_color(&badge, palette);
    row()
        .key(format!("m1-row-type-{id}"))
        .role("img")
        .label(format!("{} content", badge.key))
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
            icon(badge.glyph, 10.0)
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
        RICH_GOLD, RICH_GRAY, RICH_GREEN, RICH_PINK, RICH_RED, ROW_HEIGHT_CACHE,
        ROW_TAG_CHIP_LIMIT, RichType, TYPE_ICON_CODE, TYPE_ICON_COLOR, TYPE_ICON_CURRENCY,
        TYPE_ICON_DATE, TYPE_ICON_EMAIL, TYPE_ICON_FILE, TYPE_ICON_IMAGE, TYPE_ICON_LINK,
        TYPE_ICON_MARKDOWN, TYPE_ICON_PHONE, TYPE_ICON_TEXT, TagChipMenuAction, classify_rich_text,
        display_source, parse_tag_chip_menu_id, resolve_row_type, row_height_for_lines,
        row_heights_for, row_line_height, row_meta_source_text, row_tag_chip_key, row_text_line,
        row_type_badge, row_type_badge_color, tag_chip_popup_menu, virtual_row_height,
    };
    use crate::State;
    use rune::{El, Env, PopupEntry, Runtime};
    use std::rc::Rc;

    /// F50: frame the real main window headlessly, set `font-size-small` through the same
    /// `State::set_number_token` path the appearance sliders use, then reload into a **fresh**
    /// `State` before rendering — the settings-window → main-window process boundary that the
    /// `font-search-token-main-730x700` / `font-search-restored-main-730x700` snapshot A/B crosses.
    /// Read the resolved `textStyle.size` of the "History" heading (`m1-list-title`) and its count
    /// (`m1-list-count`): a token write must survive persistence and change a real, user-visible
    /// main-window text node, not just a struct field in the writer process.
    fn heading_style_after_small_token(
        value: f32,
        width: f32,
    ) -> (f32, f32, Vec<rune::ElementInfo>) {
        let scratch = crate::test_support::scratch("small-token-heading");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        // Process A (settings window): the slider writes the token, which persists the store.
        {
            let mut writer = crate::State::new(
                clipboard_core::PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            writer
                .set_number_token("font-size-small", value)
                .expect("font-size-small is a valid number token");
        }
        // Process B (main window): a fresh State loads the persisted token before rendering.
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        state.load_number_tokens();
        assert_eq!(
            state.settings.theme_pack.numbers.get("font-size-small"),
            Some(&value),
            "token survived the settings-store round trip into the fresh window"
        );
        state.rows = vec![clipboard_core::history::HistoryRow {
            id: "small-token-row".into(),
            kind: "text".into(),
            title: "Small token".into(),
            preview: "heading probe".into(),
            source_app: "fixture".into(),
            is_favorite: false,
            created_at_ms: 0,
            last_used_at_ms: 0,
            size_bytes: 0,
            tags: Vec::new(),
        }];
        let mut runtime = Runtime::new(
            state,
            crate::view::view,
            (width, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        let size = |key: &str| -> f32 {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} must mount in the main window"))
                .text_style
                .as_ref()
                .unwrap_or_else(|| panic!("{key} must be a text element"))
                .size
        };
        let result = (size("m1-list-title"), size("m1-list-count"), elements);
        let _ = std::fs::remove_dir_all(&scratch);
        result
    }

    #[test]
    fn small_font_token_drives_heading_text_style_a_b() {
        // A/B: 18pt then 12pt — the two snapshots must differ and follow the token verbatim.
        let (title_a, count_a, _) = heading_style_after_small_token(18.0, crate::DEFAULT_WIDTH);
        let (title_b, count_b, _) = heading_style_after_small_token(12.0, crate::DEFAULT_WIDTH);
        assert_eq!(title_a, 18.0, "token drives the visible 'History' heading");
        assert_eq!(count_a, 18.0, "token drives the heading count too");
        assert_eq!(title_b, 12.0, "restored token restores the heading");
        assert_eq!(count_b, 12.0);
        assert_ne!(title_a, title_b, "the two A/B snapshots must differ");
    }

    #[test]
    fn small_font_heading_stays_inside_520_and_730() {
        // A large "小文字" token must not push the heading or count past the window edge. Both
        // keys keep their stable geometry (18pt band, min_w(0), truncate) at both breakpoints.
        for width in [520.0, crate::DEFAULT_WIDTH] {
            let (_, _, elements) = heading_style_after_small_token(18.0, width);
            for key in ["m1-list-title", "m1-list-count", "m1-list-heading"] {
                let found = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("{key} must mount at {width}pt"));
                assert!(
                    found.rect[0] >= -0.5 && found.rect[0] + found.rect[2] <= width + 0.5,
                    "{key} overflows the {width}pt window: {:?}",
                    found.rect
                );
            }
        }
    }

    /// F69 (圆角): frame the real main window headlessly, set `radius-panel` through the same
    /// `State::set_number_token` path the theme editor uses, then reload into a **fresh** `State`
    /// before rendering — the settings-window → main-window process boundary the F50 A/B crosses.
    /// Read the resolved `radius` of the row/card container (`m1-row-<id>`): a token write must
    /// survive persistence and change a real, user-visible main-window card corner, not just a
    /// struct field in the writer process.
    fn card_radius_after_panel_token(value: f32, width: f32) -> (f32, Vec<rune::ElementInfo>) {
        let scratch = crate::test_support::scratch("panel-token-card");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        // Process A (settings window): the theme editor writes the token, persisting the store.
        {
            let mut writer = crate::State::new(
                clipboard_core::PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            writer
                .set_number_token("radius-panel", value)
                .expect("radius-panel is a valid number token");
        }
        // Process B (main window): a fresh State loads the persisted token before rendering.
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        state.load_number_tokens();
        assert_eq!(
            state.settings.theme_pack.numbers.get("radius-panel"),
            Some(&value),
            "radius-panel survived the settings-store round trip into the fresh window"
        );
        state.rows = vec![clipboard_core::history::HistoryRow {
            id: "radius-token-row".into(),
            kind: "text".into(),
            title: "Corner token".into(),
            preview: "radius probe".into(),
            source_app: "fixture".into(),
            is_favorite: false,
            created_at_ms: 0,
            last_used_at_ms: 0,
            size_bytes: 0,
            tags: Vec::new(),
        }];
        let mut runtime = Runtime::new(
            state,
            crate::view::view,
            (width, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        // `virtual_rows` rekeys each built row to the id from the `id` closure (`history_row_ref.id`);
        // the `m1-row-*` key inside `history_row` is replaced when mounted in the virtual list.
        let radius = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("radius-token-row"))
            .unwrap_or_else(|| panic!("row card must mount in the main window"))
            .radius;
        let _ = std::fs::remove_dir_all(&scratch);
        (radius, elements)
    }

    #[test]
    fn radius_panel_token_drives_card_corner_a_b() {
        // A/B: 12pt then 7pt — the two snapshots must differ and follow the token verbatim.
        // The 7pt value is the released default, so restoring it restores the shipped look.
        let (radius_a, _) = card_radius_after_panel_token(12.0, crate::DEFAULT_WIDTH);
        let (radius_b, _) = card_radius_after_panel_token(7.0, crate::DEFAULT_WIDTH);
        assert_eq!(radius_a, 12.0, "token drives the visible card corner");
        assert_eq!(radius_b, 7.0, "restored token restores the released corner");
        assert_ne!(radius_a, radius_b, "the two A/B snapshots must differ");
    }

    #[test]
    fn radius_panel_default_is_zero_regression_and_stays_inside_520_and_730() {
        // The shipped default is 7.0 (tokens.rs pin) and the 7.0 A/B case above proves the card
        // renders exactly the released corner, i.e. zero regression with no theme pack installed.
        assert_eq!(crate::tokens::NumberTokens::default().radius_panel, 7.0);
        let (radius_default, _) = card_radius_after_panel_token(7.0, crate::DEFAULT_WIDTH);
        assert_eq!(
            radius_default, 7.0,
            "default corner matches the released 7pt"
        );

        // An explicit large token keeps the card box inside both breakpoint windows.
        for width in [520.0, crate::DEFAULT_WIDTH] {
            let (radius, elements) = card_radius_after_panel_token(12.0, width);
            assert_eq!(radius, 12.0, "card corner follows the token at {width}pt");
            let card = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("radius-token-row"))
                .unwrap_or_else(|| panic!("row card must mount at {width}pt"));
            assert!(
                card.rect[0] >= -0.5 && card.rect[0] + card.rect[2] <= width + 0.5,
                "row card overflows the {width}pt window: {:?}",
                card.rect
            );
        }
    }

    /// F50 last mile: frame the real main window headlessly, set `font-size-base` through the same
    /// `State::set_number_token` path the appearance sliders use, then reload into a **fresh**
    /// `State` before rendering — the settings-window → main-window process boundary. Read the
    /// resolved `textStyle.size` of the empty-list main line (`m1-empty-title`, the released
    /// `.empty-state strong` that paints `--font-size-base`): a token write must survive
    /// persistence and change a real, user-visible main-window text node.
    fn empty_title_style_after_base_token(value: f32, width: f32) -> (f32, Vec<rune::ElementInfo>) {
        let scratch = crate::test_support::scratch("base-token-empty-title");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        // Process A (settings window): the slider writes the token, persisting the store.
        {
            let mut writer = crate::State::new(
                clipboard_core::PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            writer
                .set_number_token("font-size-base", value)
                .expect("font-size-base is a valid number token");
        }
        // Process B (main window): a fresh State loads the persisted token before rendering.
        // `rows` is left empty on purpose so the empty-state (and its main line) is mounted.
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        state.load_number_tokens();
        assert_eq!(
            state.settings.theme_pack.numbers.get("font-size-base"),
            Some(&value),
            "font-size-base survived the settings-store round trip into the fresh window"
        );
        // `State::new` loads preview DB fixture rows; clear them so the empty-state (and its main
        // line) is the surface under test.
        state.rows.clear();
        assert!(
            state.rows.is_empty(),
            "empty-state fixture must have no rows"
        );
        let mut runtime = Runtime::new(
            state,
            crate::view::view,
            (width, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        let size = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("m1-empty-title"))
            .unwrap_or_else(|| panic!("m1-empty-title must mount in the main window"))
            .text_style
            .as_ref()
            .unwrap_or_else(|| panic!("m1-empty-title must be a text element"))
            .size;
        let _ = std::fs::remove_dir_all(&scratch);
        (size, elements)
    }

    #[test]
    fn base_font_token_drives_empty_title_text_style_a_b() {
        // A/B: 18pt then 14pt — the two snapshots must differ and follow the token verbatim.
        // 14pt is the shipped default, so restoring it restores the released look.
        let (size_a, _) = empty_title_style_after_base_token(18.0, crate::DEFAULT_WIDTH);
        let (size_b, _) = empty_title_style_after_base_token(14.0, crate::DEFAULT_WIDTH);
        assert_eq!(
            size_a, 18.0,
            "token drives the visible empty-state main line"
        );
        assert_eq!(
            size_b, 14.0,
            "default token restores the released 14pt line"
        );
        assert_ne!(size_a, size_b, "the two A/B snapshots must differ");
    }

    #[test]
    fn base_font_empty_title_is_zero_regression_and_stays_inside_520_and_730() {
        // The shipped default is 14.0 (tokens.rs pin, released `--font-size-base: 14px`), so the
        // 14pt A/B case above proves zero regression with no theme pack installed.
        assert_eq!(crate::tokens::NumberTokens::default().font_size_base, 14.0);
        let (default, _) = empty_title_style_after_base_token(14.0, crate::DEFAULT_WIDTH);
        assert_eq!(default, 14.0, "default matches the released 14pt body base");
        // A large token keeps the empty-state title inside both breakpoint windows.
        for width in [520.0, crate::DEFAULT_WIDTH] {
            let (size, elements) = empty_title_style_after_base_token(18.0, width);
            assert_eq!(size, 18.0, "empty title follows the token at {width}pt");
            let title = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("m1-empty-title"))
                .unwrap_or_else(|| panic!("m1-empty-title must mount at {width}pt"));
            assert!(
                title.rect[0] >= -0.5 && title.rect[0] + title.rect[2] <= width + 0.5,
                "empty title overflows the {width}pt window: {:?}",
                title.rect
            );
        }
    }

    /// F69: frame the real main window headlessly, persist `general.show-secondary-text` through
    /// the same validated settings-store field the settings window writes, then reload into a
    /// **fresh** `State` before rendering — the settings-window → main-window process boundary the
    /// F50 A/B crosses. Report whether the secondary preview element (`m1-row-preview-<id>`) is
    /// mounted, so a real toggle write can be proven to change a user-visible main-window line.
    fn preview_mount_after_toggle(value: bool, width: f32) -> (bool, Vec<rune::ElementInfo>) {
        let scratch = crate::test_support::scratch("secondary-text-toggle");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        // Process A (settings window): the toggle writes the editable inventory field, persisting
        // the store through the same atomic save every other settings control uses.
        {
            let mut writer = crate::State::new(
                clipboard_core::PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            writer.settings.values.set(
                crate::app::settings_state::SHOW_SECONDARY_TEXT_FIELD,
                serde_json::Value::Bool(value),
            );
            writer
                .settings
                .save()
                .expect("show-secondary-text persists through the settings store");
        }
        // Process B (main window): a fresh State loads the persisted value before rendering.
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        assert_eq!(
            state.settings.values.get(
                crate::app::settings_state::SHOW_SECONDARY_TEXT_FIELD,
                &serde_json::Value::Bool(!value),
            ),
            serde_json::Value::Bool(value),
            "show-secondary-text survived the settings-store round trip into the fresh window"
        );
        assert_eq!(
            state.show_secondary_text(),
            value,
            "fresh window reads the persisted toggle verbatim"
        );
        state.rows = vec![clipboard_core::history::HistoryRow {
            id: "secondary-text-row".into(),
            kind: "text".into(),
            title: "Toggle title".into(),
            preview: "secondary preview probe".into(),
            source_app: "fixture".into(),
            is_favorite: false,
            created_at_ms: 0,
            last_used_at_ms: 0,
            size_bytes: 0,
            tags: Vec::new(),
        }];
        let mut runtime = Runtime::new(
            state,
            crate::view::view,
            (width, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        let mounted = elements
            .iter()
            .any(|e| e.key.as_deref() == Some("m1-row-preview-secondary-text-row"));
        let _ = std::fs::remove_dir_all(&scratch);
        (mounted, elements)
    }

    #[test]
    fn show_secondary_text_toggle_drives_preview_row_a_b() {
        // A/B across the settings → main process boundary: on mounts the preview line, off does not.
        let (on, _) = preview_mount_after_toggle(true, crate::DEFAULT_WIDTH);
        let (off, _) = preview_mount_after_toggle(false, crate::DEFAULT_WIDTH);
        assert!(on, "show-secondary-text=true mounts m1-row-preview");
        assert!(!off, "show-secondary-text=false unmounts m1-row-preview");
        assert_ne!(on, off, "the two A/B snapshots must differ");
    }

    #[test]
    fn show_secondary_text_default_is_zero_regression_and_stays_inside_520_and_730() {
        // No toggle written at all: the inventory-declared default (true) must mount the preview,
        // i.e. a fresh install keeps the released look byte-for-byte (zero fallback of our own).
        let scratch = crate::test_support::scratch("secondary-text-default");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        assert!(
            state.show_secondary_text(),
            "inventory default (true) is honoured with no persisted override"
        );
        assert!(
            !state
                .settings
                .values
                .values
                .contains_key(crate::app::settings_state::SHOW_SECONDARY_TEXT_FIELD),
            "no key was injected — the fallback comes from the inventory declaration"
        );
        let _ = std::fs::remove_dir_all(&scratch);

        // Both breakpoints: the preview line (on) and the row/meta keys stay inside the window,
        // and every pre-existing m1-row-* key is unchanged when the toggle is off.
        for width in [520.0, crate::DEFAULT_WIDTH] {
            let (_, elements) = preview_mount_after_toggle(true, width);
            for key in [
                "m1-row-preview-secondary-text-row",
                "m1-row-meta-secondary-text-row",
                "m1-row-title-line-secondary-text-row",
            ] {
                let found = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("{key} must mount at {width}pt"));
                assert!(
                    found.rect[0] >= -0.5 && found.rect[0] + found.rect[2] <= width + 0.5,
                    "{key} overflows the {width}pt window: {:?}",
                    found.rect
                );
            }
            let (_, off_elements) = preview_mount_after_toggle(false, width);
            for key in [
                "secondary-text-row", // virtual_rows rekeys the row card to the id
                "m1-row-meta-secondary-text-row",
                "m1-row-title-line-secondary-text-row",
                "m1-row-type-secondary-text-row",
            ] {
                assert_eq!(
                    off_elements
                        .iter()
                        .filter(|e| e.key.as_deref() == Some(key))
                        .count(),
                    1,
                    "pre-existing key {key} is preserved with the toggle off at {width}pt"
                );
            }
            assert!(
                !off_elements
                    .iter()
                    .any(|e| e.key.as_deref() == Some("m1-row-preview-secondary-text-row")),
                "preview line is absent with the toggle off at {width}pt"
            );
        }
    }

    /// F69 (card-gap): frame the real main window headlessly, persist `layout.card-gap` through the
    /// same validated settings-store field the settings window writes, then reload into a **fresh**
    /// `State` before rendering — the settings-window → main-window process boundary the F69
    /// toggle/token A/Bs cross. Seed two rows so the inter-row gap is observable: with a growth
    /// stack `.gap(g)` and a fixed `row_h` estimate, the second row's top differs from the first
    /// by `card_height + g`, so writing `g` must move the second row's rect by exactly `g`.
    /// Returns (first_top, second_top, card_gap_read, elements).
    fn row_gap_after_setting(value: f64, width: f32) -> (f32, f32, f32, Vec<rune::ElementInfo>) {
        let scratch = crate::test_support::scratch("card-gap-setting");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        // Process A (settings window): the slider writes the editable inventory field, persisting
        // the store through the same atomic save every other settings control uses.
        {
            let mut writer = crate::State::new(
                clipboard_core::PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            writer.settings.values.set(
                crate::app::settings_state::CARD_GAP_FIELD,
                serde_json::json!(value),
            );
            writer
                .settings
                .save()
                .expect("card-gap persists through the settings store");
        }
        // Process B (main window): a fresh State loads the persisted value before rendering.
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        assert_eq!(
            state
                .settings
                .values
                .get(
                    crate::app::settings_state::CARD_GAP_FIELD,
                    &serde_json::json!(2.0),
                )
                .as_f64(),
            Some(value),
            "card-gap survived the settings-store round trip into the fresh window"
        );
        assert_eq!(
            state.card_gap(),
            value as f32,
            "fresh window reads the persisted gap verbatim"
        );
        state.rows = vec![
            clipboard_core::history::HistoryRow {
                id: "gap-row-a".into(),
                kind: "text".into(),
                title: "Gap A".into(),
                preview: "first card".into(),
                source_app: "fixture".into(),
                is_favorite: false,
                created_at_ms: 0,
                last_used_at_ms: 0,
                size_bytes: 0,
                tags: Vec::new(),
            },
            clipboard_core::history::HistoryRow {
                id: "gap-row-b".into(),
                kind: "text".into(),
                title: "Gap B".into(),
                preview: "second card".into(),
                source_app: "fixture".into(),
                is_favorite: false,
                created_at_ms: 0,
                last_used_at_ms: 0,
                size_bytes: 0,
                tags: Vec::new(),
            },
        ];
        let mut runtime = Runtime::new(
            state,
            crate::view::view,
            (width, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..3 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        let top = |key: &str| -> f32 {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} must mount in the main window"))
                .rect[1]
        };
        let result = (top("gap-row-a"), top("gap-row-b"), value as f32, elements);
        let _ = std::fs::remove_dir_all(&scratch);
        result
    }

    #[test]
    fn card_gap_setting_drives_inter_row_spacing_a_b() {
        // A/B across the settings → main process boundary: a 6pt larger gap moves the second row
        // down by exactly 6pt; the first row stays put (it anchors the top of the list).
        let (a_top_a, a_top_b, gap_a, _) = row_gap_after_setting(2.0, crate::DEFAULT_WIDTH);
        let (b_top_a, b_top_b, gap_b, _) = row_gap_after_setting(8.0, crate::DEFAULT_WIDTH);
        assert_eq!(gap_a, 2.0);
        assert_eq!(gap_b, 8.0);
        assert!(
            (b_top_b - a_top_b - 6.0).abs() < 1.5,
            "second row moves by the gap delta: 2pt→{a_top_b} vs 8pt→{b_top_b}"
        );
        assert!(
            (a_top_a - b_top_a).abs() < 0.5,
            "first row is the anchor and does not move"
        );
        assert!(b_top_b > a_top_b, "a larger gap increases the spacing");
    }

    #[test]
    fn card_gap_default_is_two_and_keeps_all_row_keys_inside_520_and_730() {
        // No setting written: the inventory-declared default (2pt) must be what a fresh install
        // reads — zero fallback of our own, matching the released `general.cardGap: 2`.
        let scratch = crate::test_support::scratch("card-gap-default");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        assert_eq!(
            state.card_gap(),
            2.0,
            "inventory default (2pt) is honoured with no persisted override"
        );
        assert!(
            !state
                .settings
                .values
                .values
                .contains_key(crate::app::settings_state::CARD_GAP_FIELD),
            "no key was injected — the fallback comes from the inventory declaration"
        );
        let _ = std::fs::remove_dir_all(&scratch);

        // Both breakpoints, at the max range value (20pt): every pre-existing per-row key still
        // mounts exactly once and stays inside the window; the `m1-row-<id>` virtual rows, the
        // title/meta lines and the type badge are untouched by the gap setting.
        for width in [520.0, crate::DEFAULT_WIDTH] {
            let (_, _, _, elements) = row_gap_after_setting(20.0, width);
            for key in [
                "gap-row-a",
                "gap-row-b",
                "m1-row-title-line-gap-row-a",
                "m1-row-meta-gap-row-a",
                "m1-row-type-gap-row-a",
            ] {
                let found = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("{key} must mount at {width}pt"));
                assert!(
                    found.rect[0] >= -0.5 && found.rect[0] + found.rect[2] <= width + 0.5,
                    "{key} overflows the {width}pt window: {:?}",
                    found.rect
                );
            }
        }
    }

    /// Headless frame of one card under the two padding settings, for the F69 padding A/Bs below.
    struct PaddingFrame {
        inset_top: f32,
        inset_bottom: f32,
        card_rect: [f32; 4],
        title_rect: [f32; 4],
        padding_top: f32,
        padding_bottom: f32,
        card_gap: f32,
        elements: Vec<rune::ElementInfo>,
    }

    /// F69 (card-padding): frame the real main window headlessly, persist both `layout.card-padding-*`
    /// fields through the same validated settings store the settings window writes, then reload into
    /// a **fresh** `State` before rendering — the settings-window → main-window process boundary the
    /// other F69 A/Bs cross. One row is enough: the card's own `inset` exposes padding + border, and
    /// its title line exposes the content-area start y, so a persisted padding change must move the
    /// text inside an unchanged card box. `None` means "no key written" (inventory default path).
    fn row_padding_after_settings(
        top: Option<f64>,
        bottom: Option<f64>,
        width: f32,
    ) -> PaddingFrame {
        let scratch = crate::test_support::scratch("card-padding-setting");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        // Process A (settings window): the two sliders write the editable inventory fields.
        {
            let mut writer = crate::State::new(
                clipboard_core::PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            if let Some(top) = top {
                writer.settings.values.set(
                    crate::app::settings_state::CARD_PADDING_TOP_FIELD,
                    serde_json::json!(top),
                );
            }
            if let Some(bottom) = bottom {
                writer.settings.values.set(
                    crate::app::settings_state::CARD_PADDING_BOTTOM_FIELD,
                    serde_json::json!(bottom),
                );
            }
            writer
                .settings
                .save()
                .expect("card-padding persists through the settings store");
        }
        // Process B (main window): a fresh State loads the persisted values before rendering.
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        let (padding_top, padding_bottom, card_gap) = (
            state.card_padding_top(),
            state.card_padding_bottom(),
            state.card_gap(),
        );
        state.rows = vec![clipboard_core::history::HistoryRow {
            id: "padding-row".into(),
            kind: "text".into(),
            title: "Padding".into(),
            preview: "inset probe".into(),
            source_app: "fixture".into(),
            is_favorite: false,
            created_at_ms: 0,
            last_used_at_ms: 0,
            size_bytes: 0,
            tags: Vec::new(),
        }];
        let mut runtime = Runtime::new(
            state,
            crate::view::view,
            (width, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..3 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        let find = |key: &str| -> &rune::ElementInfo {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} must mount in the main window"))
        };
        let card = find("padding-row");
        let result = PaddingFrame {
            inset_top: card.inset[1],
            inset_bottom: card.inset[3],
            card_rect: card.rect,
            title_rect: find("m1-row-title-line-padding-row").rect,
            padding_top,
            padding_bottom,
            card_gap,
            elements,
        };
        let _ = std::fs::remove_dir_all(&scratch);
        result
    }

    #[test]
    fn card_padding_settings_drive_card_inset_a_b() {
        // A/B across the settings → main process boundary: +6pt top moves the card's top inset
        // (padding + 1pt border) and the title line down by 6pt; +4pt bottom moves the bottom inset
        // by 4pt. The card box itself must not change height — padding is internal, not carved out
        // of the row height (mirrors the released `box-sizing: border-box` + fixed card height).
        let frame_a = row_padding_after_settings(Some(3.0), Some(3.0), crate::DEFAULT_WIDTH);
        let frame_b = row_padding_after_settings(Some(9.0), Some(7.0), crate::DEFAULT_WIDTH);
        assert_eq!(frame_a.padding_top, 3.0);
        assert_eq!(frame_a.padding_bottom, 3.0);
        assert_eq!(frame_b.padding_top, 9.0);
        assert_eq!(frame_b.padding_bottom, 7.0);
        assert!(
            (frame_b.inset_top - frame_a.inset_top - 6.0).abs() < 0.5,
            "top padding delta must move the card's top inset: {} → {}",
            frame_a.inset_top,
            frame_b.inset_top
        );
        assert!(
            (frame_b.inset_bottom - frame_a.inset_bottom - 4.0).abs() < 0.5,
            "bottom padding delta must move the card's bottom inset: {} → {}",
            frame_a.inset_bottom,
            frame_b.inset_bottom
        );
        assert!(
            (frame_b.title_rect[1] - frame_a.title_rect[1] - 6.0).abs() < 0.5,
            "top padding must shift the content start y: {} → {}",
            frame_a.title_rect[1],
            frame_b.title_rect[1]
        );
        assert!(
            ((frame_b.card_rect[3] - frame_b.card_rect[1])
                - (frame_a.card_rect[3] - frame_a.card_rect[1]))
                .abs()
                < 0.5,
            "card box height must stay fixed when internal padding changes"
        );
        // card-gap was untouched by the padding writes: the fresh state still reads its default.
        assert_eq!(
            frame_a.card_gap, 2.0,
            "card-gap default survives padding writes"
        );
        assert_eq!(
            frame_b.card_gap, 2.0,
            "card-gap default survives padding writes"
        );
    }

    #[test]
    fn card_padding_default_is_three_with_no_key_injected() {
        // No setting written: both inventory-declared defaults (3pt) must be what a fresh install
        // reads — zero fallback of our own, matching the released `general.cardPaddingTop/Bottom: 3`.
        let scratch = crate::test_support::scratch("card-padding-default");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        assert_eq!(state.card_padding_top(), 3.0);
        assert_eq!(state.card_padding_bottom(), 3.0);
        assert!(
            !state
                .settings
                .values
                .values
                .contains_key(crate::app::settings_state::CARD_PADDING_TOP_FIELD)
                && !state
                    .settings
                    .values
                    .values
                    .contains_key(crate::app::settings_state::CARD_PADDING_BOTTOM_FIELD),
            "no key was injected — the 3pt fallback comes from the inventory declaration"
        );
        let _ = std::fs::remove_dir_all(&scratch);

        // The no-key frame must be inset-identical to an explicit 3/3 write (zero regression).
        let default_frame = row_padding_after_settings(None, None, crate::DEFAULT_WIDTH);
        let explicit_frame = row_padding_after_settings(Some(3.0), Some(3.0), crate::DEFAULT_WIDTH);
        assert_eq!(default_frame.padding_top, 3.0);
        assert_eq!(default_frame.padding_bottom, 3.0);
        assert!(
            (default_frame.inset_top - explicit_frame.inset_top).abs() < 0.5
                && (default_frame.inset_bottom - explicit_frame.inset_bottom).abs() < 0.5,
            "default and explicit 3/3 must render the same card inset"
        );
    }

    #[test]
    fn card_padding_max_keeps_existing_row_keys_inside_520_and_730() {
        // At the inventory max (20pt) every pre-existing per-row key still mounts exactly once and
        // stays inside the window; the card box does not grow, so neither `ROW_HEIGHT_BASE` nor the
        // virtual-row estimate can be affected. Extreme padding shrinks the released content area
        // the same way (fixed height + `box-sizing: border-box` + `overflow: hidden`).
        for width in [520.0, crate::DEFAULT_WIDTH] {
            let frame = row_padding_after_settings(Some(20.0), Some(20.0), width);
            assert_eq!(frame.padding_top, 20.0);
            assert_eq!(frame.padding_bottom, 20.0);
            for key in [
                "padding-row",
                "m1-row-title-line-padding-row",
                "m1-row-preview-padding-row",
                "m1-row-meta-padding-row",
                "m1-row-type-padding-row",
            ] {
                let found = frame
                    .elements
                    .iter()
                    .filter(|e| e.key.as_deref() == Some(key))
                    .collect::<Vec<_>>();
                assert_eq!(found.len(), 1, "{key} must mount exactly once at {width}pt");
                let rect = found[0].rect;
                assert!(
                    rect[0] >= -0.5 && rect[0] + rect[2] <= width + 0.5,
                    "{key} overflows the {width}pt window: {rect:?}"
                );
            }
            // The card box height is content-independent: comparing the same row at max padding
            // against the default frame proves padding never grows the box (no row-height drift).
            let default_frame = row_padding_after_settings(Some(3.0), Some(3.0), width);
            assert!(
                ((frame.card_rect[3] - frame.card_rect[1])
                    - (default_frame.card_rect[3] - default_frame.card_rect[1]))
                    .abs()
                    < 0.5,
                "card box height must not grow with max internal padding"
            );
        }
    }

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

    /// Released evidence: DEFAULT_ICON_COLORS (src/lib/types/clipboard.ts:274-328) paints
    /// text/link/image/file icons #4aa8ff/#2cc3a3/#a06bff/#f0914a. The badge reproduces those
    /// exact values for the four storage kinds, identical in light and dark themes (icon colours
    /// are fixed hex in the released app too, not theme tokens). Rich-shape body classification
    /// must NOT change a storage kind's colour — link/image/file stay locked regardless of text.
    #[test]
    fn row_type_badge_matches_released_icon_colours() {
        for palette in [
            crate::palette::Palette::dark(),
            crate::palette::Palette::light(),
        ] {
            let hex = |kind: &str, text: &str| {
                let badge = resolve_row_type(kind, text);
                row_type_badge_color(&badge, palette)
            };
            let expected = [
                ("text", rune::color::hex("#4aa8ff").unwrap()),
                ("link", rune::color::hex("#2cc3a3").unwrap()),
                ("image", rune::color::hex("#a06bff").unwrap()),
                ("file", rune::color::hex("#f0914a").unwrap()),
            ];
            for (kind, color) in expected {
                assert_eq!(hex(kind, "plain"), color, "{kind} storage kind colour");
            }
            // All four distinct: a viewer can tell the kinds apart without the meta line.
            for (i, (_, a)) in expected.iter().enumerate() {
                for (_, b) in expected.iter().skip(i + 1) {
                    assert_ne!(a, b, "two storage kinds share one badge colour");
                }
            }
            // Storage kinds never reclassify even when their body is a rich value.
            assert_eq!(hex("link", "#2576f8"), hex("link", "plain"));
            assert_eq!(hex("image", "2024-01-15"), hex("image", "plain"));
            assert_eq!(hex("file", "user@example.com"), hex("file", "plain"));
            // Unknown/empty kinds with ordinary prose fall back to the released text blue.
            assert_eq!(hex("html", "plain"), hex("text", "plain"));
            assert_eq!(hex("", "plain"), hex("text", "plain"));
        }
    }

    /// Every icon key is unique and every rich shape resolves to its dedicated glyph. The four
    /// storage kinds keep the exact released static glyphs so the existing list look is untouched.
    #[test]
    fn row_type_icons_are_unique_and_storage_kinds_are_byte_stable() {
        let cases = [
            ("text", "plain text", &TYPE_ICON_TEXT),
            ("link", "plain", &TYPE_ICON_LINK),
            ("image", "plain", &TYPE_ICON_IMAGE),
            ("file", "plain", &TYPE_ICON_FILE),
            ("text", "#2576f8", &TYPE_ICON_COLOR),
            ("text", "2024-01-15", &TYPE_ICON_DATE),
            ("text", "$99.99", &TYPE_ICON_CURRENCY),
            ("text", "user@example.com", &TYPE_ICON_EMAIL),
            ("text", "13812345678", &TYPE_ICON_PHONE),
            ("text", "fn main() { let x = 1; }", &TYPE_ICON_CODE),
            ("text", "# Heading\n- item", &TYPE_ICON_MARKDOWN),
        ];
        let mut names = Vec::new();
        for (kind, text, expected) in cases {
            let badge = resolve_row_type(kind, text);
            assert_eq!(
                badge.glyph.name, expected.name,
                "glyph for kind={kind:?} text={text:?}"
            );
            assert_eq!(
                badge.glyph.body, expected.body,
                "glyph body for kind={kind:?} text={text:?}"
            );
            assert!(!badge.key.is_empty(), "badge needs a stable key");
            names.push(badge.key);
        }
        // All eleven icon keys distinct; no two presentation types share an icon name.
        for (i, a) in names.iter().enumerate() {
            for b in names.iter().skip(i + 1) {
                assert_ne!(a, b, "two row types share one icon key: {a}");
            }
        }
    }

    /// Rich hues come from the independent palette (released `DEFAULT_ICON_COLORS` hues that are
    /// NOT the four storage hues) and stay constant across light/dark themes. Every rich hue is
    /// distinct from every storage hue — a rich badge can never be confused with a storage badge
    /// by colour alone.
    #[test]
    fn row_type_rich_colours_are_unique_and_theme_stable() {
        let palette = crate::palette::Palette::dark();
        let samples = [
            ("#2576f8", RICH_PINK),
            ("2024-01-15", RICH_GOLD),
            ("$99.99", RICH_GREEN),
            ("user@example.com", RICH_GRAY),
            ("13812345678", RICH_GREEN),
            ("fn main() { let x = 1; }", RICH_GREEN),
            ("# Heading\n- item", RICH_RED),
        ];
        let storage = ["#4aa8ff", "#2cc3a3", "#a06bff", "#f0914a"];
        for (text, expected) in samples {
            let badge = resolve_row_type("text", text);
            assert_eq!(badge.hex, expected, "rich hue for {text:?}");
            assert!(
                !storage.contains(&expected),
                "rich hue {expected} collides with a storage hue for {text:?}"
            );
            assert_eq!(
                row_type_badge_color(&badge, palette),
                rune::color::hex(expected).unwrap()
            );
        }
        // Four released storage hues stay mutually distinct (the early agent-288 contract).
        for (i, a) in storage.iter().enumerate() {
            for b in storage.iter().skip(i + 1) {
                assert_ne!(a, b, "released storage hue collision");
            }
        }
        // The independent palette itself has no collisions with the storage palette.
        for rich in [RICH_PINK, RICH_GOLD, RICH_GREEN, RICH_GRAY, RICH_RED] {
            assert!(
                !storage.contains(&rich),
                "rich hue {rich} collides with storage"
            );
        }
    }

    /// Classification is conservative: every core classifier requires the whole trimmed body to be
    /// one value, so prose that merely mentions a date/email stays a plain text T.
    #[test]
    fn rich_text_classification_matches_core_detectors() {
        assert_eq!(classify_rich_text("#2576f8"), RichType::Color);
        assert_eq!(classify_rich_text("rgb(30, 40, 50)"), RichType::Color);
        assert_eq!(classify_rich_text("2024-01-15"), RichType::Date);
        assert_eq!(classify_rich_text("$99.99"), RichType::Currency);
        assert_eq!(classify_rich_text("user@example.com"), RichType::Email);
        assert_eq!(classify_rich_text("13812345678"), RichType::Phone);
        assert_eq!(
            classify_rich_text("fn main() {\n    let x = 1;\n}"),
            RichType::Code
        );
        assert_eq!(classify_rich_text("# Heading\n- item"), RichType::Markdown);
        // Prose / IP / ambiguous date stay plain; no icon-key fallback to a rich type.
        assert_eq!(classify_rich_text("Meeting notes"), RichType::Plain);
        assert_eq!(classify_rich_text("192.168.1.1"), RichType::Plain);
        assert_eq!(classify_rich_text("03/04/2024"), RichType::Plain);
        assert_eq!(classify_rich_text(""), RichType::Plain);
    }

    /// Frame a real row badge at both the 520pt fixture and 730pt released widths. The dot and
    /// glyph keep their stable keys, mount exactly once, and stay inside the window; a rich body
    /// selects the rich glyph without changing the row geometry.
    fn assert_row_badge_at_width(width: f32) {
        use rune::{Cx, Env, Runtime};

        // The root closure reads the fixture from a thread-local so it can stay a plain fn item
        // (Runtime::new takes a fn pointer) while the loop below varies kind/text per case.
        thread_local! {
            static FIXTURE: std::cell::RefCell<(String, String)> =
                const { std::cell::RefCell::new((String::new(), String::new())) };
        }

        fn root(state: &State, cx: &mut Cx<State>) -> El {
            let palette = state.palette(cx.system_dark());
            let (kind, text) = FIXTURE.with(|f| {
                let f = f.borrow();
                (f.0.clone(), f.1.clone())
            });
            row_type_badge("r1", &kind, &text, palette)
        }

        for (kind, text, glyph_name) in [
            ("link", "plain", "type-link"),
            ("text", "#2576f8", "type-color"),
            ("text", "user@example.com", "type-email"),
        ] {
            FIXTURE.with(|f| {
                *f.borrow_mut() = (kind.into(), text.into());
            });
            let state = crate::State::placeholder_init();
            let mut runtime = Runtime::new(state, root, (width, 700.0), Env::new(true, 1.0));
            for _ in 0..2 {
                runtime.frame(1.0 / 60.0);
            }
            let elements = runtime.elements();
            for key in [
                "m1-row-type-r1",
                "m1-row-type-dot-r1",
                "m1-row-type-glyph-r1",
            ] {
                assert_eq!(
                    elements
                        .iter()
                        .filter(|e| e.key.as_deref() == Some(key))
                        .count(),
                    1,
                    "{key} mounts once at {width}pt"
                );
            }
            let badge = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("m1-row-type-r1"))
                .expect("badge root");
            let expected_label = format!("{glyph_name} content");
            assert_eq!(badge.label.as_deref(), Some(expected_label.as_str()));
            for element in elements.iter() {
                assert!(
                    element.rect[0] >= 0.0 && element.rect[0] + element.rect[2] <= width + 0.5,
                    "row badge element overflows the {width}pt window: {:?}",
                    element.rect
                );
            }
            assert_eq!(resolve_row_type(kind, text).glyph.name, glyph_name);
        }
    }

    #[test]
    fn row_type_badge_mounts_and_fits_520_and_730() {
        assert_row_badge_at_width(520.0);
        assert_row_badge_at_width(730.0);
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

    /// F69 (round 105 / block 2): the 10k/16ms M1 budget must still hold with the
    /// `virtual_row_heights` cache mounted and `general.max-text-lines` set to 1 / 5 / 12 — the
    /// three extremes of the inventory range. The 480-char preview makes `preview_line_count`
    /// land exactly on `max_lines` (480/40 = 12 → clamped), so each variant really drives a
    /// different per-row known height instead of all collapsing to one line. Same 3 warm-up + 7
    /// samples + fastest-of-7 methodology as `app::history::assert_10k_frame_budget_with_numbers`.
    fn assert_10k_frame_budget_with_max_lines(value: usize) {
        use std::time::Instant;

        use rune::{Env, Runtime};

        let scratch = crate::test_support::scratch("10k-max-text-lines");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.values.set(
            crate::app::settings_state::MAX_TEXT_LINES_FIELD,
            serde_json::json!(value),
        );
        assert_eq!(
            state.max_text_lines(),
            value,
            "the reader honours the persisted max-lines value"
        );
        let preview = "x".repeat(480);
        state.rows = (0..10_000)
            .map(|index| clipboard_core::history::HistoryRow {
                id: format!("row-{index}"),
                kind: "text".into(),
                title: format!("Item {index}"),
                preview: preview.clone(),
                source_app: "fixture".into(),
                is_favorite: false,
                created_at_ms: index as i64,
                last_used_at_ms: index as i64,
                size_bytes: 48,
                tags: Vec::new(),
            })
            .collect();

        let mut runtime = Runtime::new(
            state,
            crate::view::view,
            (crate::DEFAULT_WIDTH, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..3 {
            runtime.frame(1.0 / 60.0);
        }
        let fastest = (0..7)
            .map(|_| {
                let started = Instant::now();
                runtime.frame(1.0 / 60.0);
                started.elapsed()
            })
            .min()
            .expect("at least one sample");

        eprintln!(
            "F69 frame budget: max_text_lines={value} fastest-of-7 10k frame = {:?}",
            fastest
        );
        assert!(
            fastest.as_millis() < 16,
            "max-text-lines={value}: fastest of 7 sampled 10,000-row frames took {fastest:?}; \
             the M1 budget is 16 ms"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn ten_thousand_rows_stay_within_a_frame_budget_with_max_text_lines_one() {
        assert_10k_frame_budget_with_max_lines(1);
    }

    #[test]
    fn ten_thousand_rows_stay_within_a_frame_budget_with_max_text_lines_five() {
        assert_10k_frame_budget_with_max_lines(5);
    }

    #[test]
    fn ten_thousand_rows_stay_within_a_frame_budget_with_max_text_lines_twelve() {
        assert_10k_frame_budget_with_max_lines(12);
    }

    /// Builds a small mixed-length fixture and returns it together with the two height inputs the
    /// render path derives (`row_h` / `line_h` from `virtual_row_height` / `row_line_height`).
    fn cached_height_fixture() -> (crate::State, f32, f32) {
        let mut state = crate::State::placeholder_init();
        state.rows = [0usize, 1, 2, 3]
            .into_iter()
            .map(|i| clipboard_core::history::HistoryRow {
                id: format!("cache-row-{i}"),
                kind: "text".into(),
                title: format!("Row {i}"),
                preview: if i == 0 {
                    String::new()
                } else {
                    "x".repeat(40 * i)
                },
                source_app: "fixture".into(),
                is_favorite: false,
                created_at_ms: i as i64,
                last_used_at_ms: i as i64,
                size_bytes: 0,
                tags: Vec::new(),
            })
            .collect();
        let row_h = virtual_row_height(1.0);
        let line_h = row_line_height(row_h);
        (state, row_h, line_h)
    }

    /// F69 (round 105 / block 2): the O(rows) mapping runs exactly once per signature change. A
    /// second call with an identical signature reuses the same `Rc` (no recompute); changing
    /// `max_lines`, the query, or the row-height tokens each invalidates exactly once. Selection
    /// and scroll-like state are *not* part of the signature and must never invalidate (guardrail 3).
    #[test]
    fn virtual_row_height_cache_hits_and_invalidates_on_signature_fields() {
        use super::RowHeightCache;
        use crate::app::settings_state::MAX_TEXT_LINES_FIELD;

        let (mut state, row_h, line_h) = cached_height_fixture();
        ROW_HEIGHT_CACHE.with(|cell| *cell.borrow_mut() = RowHeightCache::default());

        let first = row_heights_for(&state, row_h, line_h);
        let after_first = ROW_HEIGHT_CACHE.with(|cell| cell.borrow().recomputes);
        assert_eq!(after_first, 1, "first call populates the cache");

        let second = row_heights_for(&state, row_h, line_h);
        assert_eq!(
            ROW_HEIGHT_CACHE.with(|cell| cell.borrow().recomputes),
            after_first,
            "identical signature must not recompute"
        );
        assert!(Rc::ptr_eq(&first, &second), "hit returns the same Rc");

        // Selection is deliberately absent from the signature.
        state.selected = Some(2);
        let third = row_heights_for(&state, row_h, line_h);
        assert_eq!(
            ROW_HEIGHT_CACHE.with(|cell| cell.borrow().recomputes),
            after_first,
            "selection change must not invalidate the cache"
        );
        assert!(Rc::ptr_eq(&first, &third));

        // max_lines change → one recompute.
        state.settings.values.set(
            MAX_TEXT_LINES_FIELD,
            serde_json::json!(state.max_text_lines() + 1),
        );
        let fourth = row_heights_for(&state, row_h, line_h);
        assert_eq!(
            ROW_HEIGHT_CACHE.with(|cell| cell.borrow().recomputes),
            after_first + 1,
            "max_lines change invalidates exactly once"
        );
        assert!(!Rc::ptr_eq(&first, &fourth));

        // Query change → one recompute.
        state.search.text = "needle".into();
        let fifth = row_heights_for(&state, row_h, line_h);
        assert_eq!(
            ROW_HEIGHT_CACHE.with(|cell| cell.borrow().recomputes),
            after_first + 2,
            "query change invalidates exactly once"
        );
        assert!(!Rc::ptr_eq(&fourth, &fifth));

        // Row-height token change (density → row_h/line_h bits) → one recompute.
        let tall_row_h = virtual_row_height(1.5);
        let tall_line_h = row_line_height(tall_row_h);
        let sixth = row_heights_for(&state, tall_row_h, tall_line_h);
        assert_eq!(
            ROW_HEIGHT_CACHE.with(|cell| cell.borrow().recomputes),
            after_first + 3,
            "row-height token change invalidates exactly once"
        );
        assert!(!Rc::ptr_eq(&fifth, &sixth));
    }

    /// F69 (round 105 / block 2): the value returned by the `virtual_row_heights` callback is
    /// bit-for-bit stable for the same rows. Any drift would make Rune's `new_h != old_h`, which
    /// invalidates the row's measured height and forces a full rekey + up-to-8-pass retry — the
    /// exact failure mode guardrail 2 forbids. This drives the same `Rc` slice the installed
    /// callback reads, twice, and compares `f32::to_bits`.
    #[test]
    fn virtual_row_height_callback_is_bit_stable_across_repeated_reads() {
        let (state, row_h, line_h) = cached_height_fixture();
        let heights = row_heights_for(&state, row_h, line_h);
        assert_eq!(heights.len(), state.rows.len());

        // Mirrors the callback installed by `history_list`: one bounds-checked slice read.
        let read = |index: usize| -> Option<f32> { heights.get(index).copied() };
        for index in 0..state.rows.len() {
            let a = read(index).expect("in-range index has a known height");
            let b = read(index).expect("in-range index has a known height");
            assert_eq!(a.to_bits(), b.to_bits(), "row {index} height drifted");
        }
        // A second build from the same rows (signature hit) returns the same bit patterns.
        let again = row_heights_for(&state, row_h, line_h);
        for (a, b) in heights.iter().zip(again.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
        // Out-of-range indices fall back to Rune's estimate via `None`.
        assert_eq!(read(state.rows.len()), None);
    }

    /// F69 (round 106 / block 3): a full headless A/B across the settings-window → main-window
    /// process boundary, mirroring the card-gap/padding范式 at `list.rs:~1412`. For each
    /// `general.max-text-lines` value a writer `State` persists the field, then a **fresh** `State`
    /// reloads it before rendering the real main window. A long ASCII preview makes
    /// `preview_line_count` saturate at `max_lines`, so the card's `.h()` (now the same pure mapping
    /// as the known height) must grow by `(n-1)*line_h`; a short preview must stay at one line.
    /// `show_secondary_text=false` is the control: the preview unmounts and every card is 1 line.
    /// Returns (card_h_long, card_h_short, top_of_first, preview_lines, preview_mounted, elements).
    fn max_lines_frame(
        max_lines: Option<serde_json::Value>,
        secondary: Option<bool>,
        width: f32,
        long_preview: String,
    ) -> (f32, f32, f32, usize, bool, Vec<rune::ElementInfo>) {
        use crate::app::settings_state::{MAX_TEXT_LINES_FIELD, SHOW_SECONDARY_TEXT_FIELD};
        use rune::{Env, Runtime};

        let scratch = crate::test_support::scratch("max-lines-setting");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        // Process A (settings window): persist the editable inventory field(s).
        {
            let mut writer = crate::State::new(
                clipboard_core::PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            if let Some(value) = max_lines.clone() {
                writer.settings.values.set(MAX_TEXT_LINES_FIELD, value);
            }
            if let Some(value) = secondary {
                writer
                    .settings
                    .values
                    .set(SHOW_SECONDARY_TEXT_FIELD, serde_json::json!(value));
            }
            writer
                .settings
                .save()
                .expect("max-text-lines persists through the settings store");
        }
        // Process B (main window): a fresh State loads the persisted value before rendering.
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        let expected_lines = match max_lines.as_ref().and_then(|v| v.as_i64()) {
            Some(v) if (1..=12).contains(&v) => v as usize,
            _ => 3, // illegal / missing → inventory default
        };
        let expected_secondary = secondary.unwrap_or(true);
        assert_eq!(
            state.max_text_lines(),
            expected_lines,
            "fresh window reads the persisted max-lines value"
        );
        assert_eq!(
            state.show_secondary_text(),
            expected_secondary,
            "fresh window reads the persisted secondary-text toggle"
        );
        state.rows = vec![
            clipboard_core::history::HistoryRow {
                id: "ml-row-long".into(),
                kind: "text".into(),
                title: "Long".into(),
                preview: long_preview,
                source_app: "fixture".into(),
                is_favorite: false,
                created_at_ms: 0,
                last_used_at_ms: 0,
                size_bytes: 0,
                tags: Vec::new(),
            },
            clipboard_core::history::HistoryRow {
                id: "ml-row-short".into(),
                kind: "text".into(),
                title: "Short".into(),
                preview: "five".into(),
                source_app: "fixture".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 0,
                tags: Vec::new(),
            },
        ];
        let mut runtime = Runtime::new(
            state,
            crate::view::view,
            (width, crate::DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..3 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        let find = |key: &str| -> &rune::ElementInfo {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} must mount at {width}pt"))
        };
        let long = find("ml-row-long");
        let short = find("ml-row-short");
        let row_h = virtual_row_height(1.0);
        let line_h = row_line_height(row_h);
        let preview_key = "m1-row-preview-ml-row-long";
        let mounted = elements
            .iter()
            .any(|e| e.key.as_deref() == Some(preview_key));
        let preview_lines = if mounted {
            let pv = find(preview_key);
            let lh = pv
                .text_style
                .as_ref()
                .map(|s| s.line_height)
                .unwrap_or(line_h);
            (pv.text_size.map(|t| t[1]).unwrap_or(lh) / lh)
                .round()
                .max(1.0) as usize
        } else {
            0
        };
        let result = (
            long.rect[3],
            short.rect[3],
            long.rect[1],
            preview_lines,
            mounted,
            elements,
        );
        let _ = std::fs::remove_dir_all(&scratch);
        result
    }

    /// Rune quantizes text line boxes to 1/64pt, so a rendered card rect differs from the pure
    /// `row_height_for_lines` mapping by a constant sub-point amount. The *known* callback value is
    /// bit-stable (proved by `virtual_row_height_callback_is_bit_stable_across_repeated_reads`),
    /// which is what governs extent jitter; compare rendered heights with a sub-point tolerance.
    fn assert_card_height(actual: f32, lines: usize) {
        let row_h = virtual_row_height(1.0);
        let line_h = row_line_height(row_h);
        let expected = row_height_for_lines(lines, row_h, line_h);
        assert!(
            (actual - expected).abs() < 0.5,
            "card height {actual} ≈ {expected} for {lines} lines"
        );
    }

    #[test]
    fn max_text_lines_drives_card_height_and_preview_line_count_a_b() {
        // A/B across the process boundary: 1 → 5 lines grows the long card by (5-1)*line_h, while
        // a 5-char preview stays at one line in both. The first row anchors at the same top.
        let ascii = "x".repeat(480); // saturates `preview_line_count` at max_lines (480/40 = 12)
        let (h1, short1, top1, pv1, mounted1, els1) = max_lines_frame(
            Some(serde_json::json!(1)),
            Some(true),
            crate::DEFAULT_WIDTH,
            ascii.clone(),
        );
        let (h5, short5, top5, pv5, mounted5, els5) = max_lines_frame(
            Some(serde_json::json!(5)),
            Some(true),
            crate::DEFAULT_WIDTH,
            ascii,
        );
        let line_h = row_line_height(virtual_row_height(1.0));
        assert_card_height(h1, 1);
        assert_card_height(h5, 5);
        assert!(
            (h5 - h1 - 4.0 * line_h).abs() < 0.5,
            "card grows by (5-1)*line_h: {h1} → {h5}"
        );
        assert_card_height(short1, 1);
        assert!(
            (short5 - short1).abs() < 0.5,
            "short preview stays one line"
        );
        assert!(
            (top1 - top5).abs() < 0.5,
            "first row is the anchor: {top1} vs {top5}"
        );
        assert!(mounted1 && mounted5);
        assert_eq!(pv1, 1, "max_lines=1 keeps the single-line look");
        assert!(
            (1..=5).contains(&pv5),
            "preview clamps to at most 5 lines: {pv5}"
        );
        // Every pre-existing key still mounts exactly once in both variants and stays in-bounds.
        for (els, width, tag) in [
            (&els1, crate::DEFAULT_WIDTH, "1-line"),
            (&els5, crate::DEFAULT_WIDTH, "5-line"),
        ] {
            for key in [
                "ml-row-long",
                "ml-row-short",
                "m1-row-preview-ml-row-long",
                "m1-row-title-line-ml-row-long",
                "m1-row-meta-ml-row-long",
                "m1-row-type-ml-row-long",
            ] {
                let found = els
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("{key} missing in {tag}"));
                assert_eq!(
                    els.iter().filter(|e| e.key.as_deref() == Some(key)).count(),
                    1,
                    "{key} mounted more than once in {tag}"
                );
                assert!(
                    found.rect[0] >= -0.5 && found.rect[0] + found.rect[2] <= width + 0.5,
                    "{key} overflows the {width}pt window: {:?}",
                    found.rect
                );
            }
        }
    }

    #[test]
    fn max_text_lines_control_and_invalid_value_fallback() {
        // showSecondaryText=false: the preview unmounts and even a 480-char body renders as a
        // single-line 60pt card — the exact control the released `-webkit-line-clamp: 1` produces.
        let (h_long, h_short, _, pv, mounted, els) = max_lines_frame(
            Some(serde_json::json!(5)),
            Some(false),
            crate::DEFAULT_WIDTH,
            "x".repeat(480),
        );
        assert!(
            !mounted,
            "preview unmounts with the secondary-text toggle off"
        );
        assert_eq!(pv, 0);
        assert_card_height(h_long, 1);
        assert_card_height(h_short, 1);
        assert!(
            !els.iter()
                .any(|e| e.key.as_deref() == Some("m1-row-preview-ml-row-long")),
            "no stale preview key when the toggle is off"
        );

        // Illegal values (out of range, wrong type) fall back to the inventory default 3.
        for bad in [
            serde_json::json!(0),
            serde_json::json!(99),
            serde_json::json!("five"),
        ] {
            let (h, _, _, _, mounted, _) = max_lines_frame(
                Some(bad.clone()),
                Some(true),
                crate::DEFAULT_WIDTH,
                "x".repeat(480),
            );
            assert_card_height(h, 3);
            assert!(mounted);
        }
    }

    #[test]
    fn max_text_lines_a_b_keeps_keys_inside_520_and_730_with_cjk_newlines() {
        // Both breakpoints at the range maximum (12) with a CJK + embedded-newline preview: the
        // flattened body must be long enough that the cheap chars/40 estimate saturates at 12, so
        // the card height reaches `row_height_for_lines(12, ..)` and the clamp has real lines to
        // cut. Every pre-existing key still mounts once and stays inside the window (zero regression).
        let cjk = "中文测试内容换行\n第二行填充文字\n第三行填充文字".repeat(20); // 480 chars (CJK + \n) → ceil(480/40)=12
        for width in [520.0, crate::DEFAULT_WIDTH] {
            let (h, _, _, pv, mounted, els) =
                max_lines_frame(Some(serde_json::json!(12)), Some(true), width, cjk.clone());
            assert_card_height(h, 12);
            assert!(mounted && (1..=12).contains(&pv), "CJK preview clamp: {pv}");
            for key in [
                "ml-row-long",
                "ml-row-short",
                "m1-row-preview-ml-row-long",
                "m1-row-title-line-ml-row-long",
                "m1-row-meta-ml-row-long",
                "m1-row-type-ml-row-long",
            ] {
                let found = els
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("{key} must mount at {width}pt"));
                assert_eq!(
                    els.iter().filter(|e| e.key.as_deref() == Some(key)).count(),
                    1,
                    "{key} mounted more than once at {width}pt"
                );
                assert!(
                    found.rect[0] >= -0.5 && found.rect[0] + found.rect[2] <= width + 0.5,
                    "{key} overflows the {width}pt window: {:?}",
                    found.rect
                );
            }
        }
    }
}
