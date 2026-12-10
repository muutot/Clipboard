//! Toolbar filter strip: filter definitions, static icons and the tab builder.
//!
//! Split out of `view.rs` (§2.3 refactor). The FILTER_ICON_* statics and `filter_icon` live here
//! because only the filter toolbar consumes them.

use rune::tok::type_;
use rune::{El, Icon, el, icon, row, text};

use crate::HistoryFilterKind;
use crate::State;
use crate::app::settings_state::GroupDisplayMode;
use crate::palette::Palette;

use super::chrome::{
    CAPTURE_CLIPBOARD_KEY, CAPTURE_FILES_KEY, CAPTURE_IMAGE_KEY, theme_toggle_button,
};
use super::widgets::{action_button, button, secondary_button};

/// The Toolbar group filters, in render order. Drives the tab strip in `filter_toolbar`;
/// labels come from `HistoryFilterKind::as_str` so the literals live in one place. The F26
/// favourites tab cuts across every storage kind (`main.rs` routes it through `favorite_only`).
pub(super) const FILTERS: [HistoryFilterKind; 7] = [
    HistoryFilterKind::All,
    HistoryFilterKind::Text,
    HistoryFilterKind::Links,
    HistoryFilterKind::Images,
    HistoryFilterKind::Files,
    HistoryFilterKind::Favorite,
    HistoryFilterKind::Recycle,
];

/// Dictionary key for one filter chip. Kept separate from `HistoryFilterKind::as_str` so the
/// headless El key (`m1-filter-{as_str}`) stays byte-stable while only the caption localizes.
pub(super) fn filter_label_key(kind: HistoryFilterKind) -> &'static str {
    match kind {
        HistoryFilterKind::All => "filter.all",
        HistoryFilterKind::Text => "filter.text",
        HistoryFilterKind::Links => "filter.link",
        HistoryFilterKind::Images => "filter.image",
        HistoryFilterKind::Files => "filter.file",
        HistoryFilterKind::Favorite => "filter.favorite",
        HistoryFilterKind::Recycle => "filter.deleted",
    }
}

/// Static, single-colour SVG icons copied from the released `AppIcon.svelte` bodies
/// (`src/lib/components/card/AppIcon.svelte:36-65`, viewBox `0 0 24 24`), drawn through
/// `rune::icon(&Icon, pt).color(..)`. Rune's `Icon::svg` is `const`, so these are zero-allocation
/// statics; one per filter, keyed by the same `HistoryFilterKind` the El keys use. The released
/// toolbar draws these at 16pt in each group's fixed hue (`Toolbar.svelte:127-133,364-378`).
pub static FILTER_ICON_ALL: Icon = Icon::svg(
    "filter-all",
    r#"<svg viewBox="0 0 24 24"><rect x="3" y="3" width="7" height="7" rx="1" fill="none" stroke="currentColor"/><rect x="14" y="3" width="7" height="7" rx="1" fill="none" stroke="currentColor"/><rect x="3" y="14" width="7" height="7" rx="1" fill="none" stroke="currentColor"/><rect x="14" y="14" width="7" height="7" rx="1" fill="none" stroke="currentColor"/></svg>"#,
);
pub static FILTER_ICON_TEXT: Icon = Icon::svg(
    "filter-text",
    r#"<svg viewBox="0 0 24 24"><path d="M5 4h14M9 20h6M12 4v16" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
pub static FILTER_ICON_LINK: Icon = Icon::svg(
    "filter-link",
    r#"<svg viewBox="0 0 24 24"><path d="M10 13a5 5 0 0 0 7.1.1l2-2a5 5 0 0 0-7.1-7.1l-1.1 1.1M14 11a5 5 0 0 0-7.1-.1l-2 2a5 5 0 0 0 7.1 7.1l1.1-1.1" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);
pub static FILTER_ICON_IMAGE: Icon = Icon::svg(
    "filter-image",
    r#"<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="2" fill="none" stroke="currentColor"/><circle cx="8.5" cy="9" r="1.5" fill="currentColor"/><path d="m21 15-5-5L5 20" fill="none" stroke="currentColor"/></svg>"#,
);
pub static FILTER_ICON_FILE: Icon = Icon::svg(
    "filter-file",
    r#"<svg viewBox="0 0 24 24"><path d="M6 2h8l4 4v16H6z" fill="none" stroke="currentColor"/><path d="M14 2v5h5" fill="none" stroke="currentColor"/></svg>"#,
);
pub static FILTER_ICON_FAVORITE: Icon = Icon::svg(
    "filter-favorite",
    r#"<svg viewBox="0 0 24 24"><path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-3-5.6 3 1.1-6.2L3 9.6l6.2-.9z" fill="none" stroke="currentColor" stroke-linejoin="round"/></svg>"#,
);
pub static FILTER_ICON_RECYCLE: Icon = Icon::svg(
    "filter-recycle",
    r#"<svg viewBox="0 0 24 24"><path d="M4 7h16M9 7V4h6v3m-8 0 1 14h8l1-14M10 11v6M14 11v6" fill="none" stroke="currentColor" stroke-linecap="round"/></svg>"#,
);

/// Pure mapping from a `HistoryFilterKind` to its static vector icon. Kept separate from the El
/// builder so the wiring is unit-testable without a GPU (the test asserts no two filters share
/// one icon name or body).
pub(super) fn filter_icon(kind: HistoryFilterKind) -> &'static Icon {
    match kind {
        HistoryFilterKind::All => &FILTER_ICON_ALL,
        HistoryFilterKind::Text => &FILTER_ICON_TEXT,
        HistoryFilterKind::Links => &FILTER_ICON_LINK,
        HistoryFilterKind::Images => &FILTER_ICON_IMAGE,
        HistoryFilterKind::Files => &FILTER_ICON_FILE,
        HistoryFilterKind::Favorite => &FILTER_ICON_FAVORITE,
        HistoryFilterKind::Recycle => &FILTER_ICON_RECYCLE,
    }
}

/// Compact group tabs plus window actions, matching `Toolbar.svelte`: a tab strip on the left,
/// dropdown/action buttons on the right. In the preview the history groups are surfaced as a
/// filter row; the active group is highlighted with the selection colour.
pub(super) fn filter_toolbar(state: &State, palette: Palette, system_dark: bool) -> El {
    let count = state.rows.len();
    let has_selection = !state.selected_ids().is_empty();
    let source = if state.use_preview {
        "preview"
    } else {
        "released"
    };
    row()
        .key("m1-toolbar")
        .window_drag()
        .w_full()
        // Released `Toolbar.svelte:292-298`: `padding: 2px 8px 8px` around a 30px-tall filter
        // tab strip, i.e. a 40px toolbar with 8px horizontal insets. The old Rune value was
        // 34px / px(10); only the geometry changes — keys, roles, callbacks and shrink guards
        // stay byte-stable so the 520pt fixture keeps every control on-window.
        .h(40.0)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .child(
            row()
                .key("m1-filters")
                .role("tablist")
                // "History groups" has no exact released locale string; kept as an English literal.
                .label("History groups")
                .gap(3.0)
                .center_y()
                // The tab strip must give way to the right-side Hide/Quit controls when the
                // window narrows (e.g. the 520px detail/fixture breakpoint). Without elastic
                // shrink the strip keeps its natural width and pushes Quit out of the viewport.
                // `min_w(0)` + `shrink()` lets it compress; each tab keeps its role/label and its
                // text truncates, so every tab (including F26 Favorite) remains reachable.
                .min_w(0.0)
                .shrink()
                .children(FILTERS.iter().copied().map(|kind| {
                    filter_tab(
                        kind.as_str(),
                        state.t(filter_label_key(kind)),
                        state.active_filter == kind,
                        filter_icon(kind),
                        state.group_display_mode(),
                        palette,
                        move |s| s.set_filter(kind),
                    )
                })),
        )
        .child(el().key("m1-toolbar-spacer").grow(1.0))
        .child(
            text(format!("{count} · {source}"))
                .key("m1-toolbar-count")
                .font(type_::LABEL)
                .color(palette.text_faint)
                // The toolbar is over-committed at the 520pt fixture/detail breakpoint (the
                // native main window minimum is 730). Let the count caption yield and truncate
                // before the action buttons so every control stays on-window.
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        // Released BulkBar selection total (ClipboardCard.svelte:74-75 / bulk.svelte.ts:41):
        // only painted while rows are checked, like the released bar, so the idle 520px toolbar
        // keeps its fixed-width Hide/Quit controls. The count comes from the State-owned
        // `selected_ids` set, the same set the batch Delete/Favorite/Restore buttons act on.
        .child(if has_selection {
            text(format!(
                "{} {}",
                state.selected_ids().len(),
                state.t("storage.selected")
            ))
            .key("m1-toolbar-selected")
            .font(type_::LABEL)
            .color(palette.accent)
            .shrink_by(0.0)
        } else {
            el().key("m1-toolbar-selected-hidden")
        })
        // Every right-side control is elastic: the toolbar carries 14 controls (incl. the text,
        // image and file capture buttons) plus the count, which over-commits the 520pt fixture/detail
        // breakpoint (the native main window minimum is 730). `secondary_button` already sets shrink/min_w(0)/
        // truncate; a small `shrink_by` bias keeps the fixed-width Hide/Quit on-window at 520 while
        // captions truncate. Keys/labels/callbacks stay byte-stable, so headless gates still find
        // and press every control at both 520 and 730.
        // Released `Toolbar.svelte:465-476` paints `.toolbar-actions button` at 30x30 with 0 padding;
        // Rune keeps text captions (no icon-only glyphs for these controls), so only the HEIGHT is
        // aligned here via a builder override — widths stay elastic for the 520pt overflow guard.
        // The released dropdown trigger (`:388-401`) is 29px, but Rune has no dropdown widget in
        // this row (the released `.filter-dropdowns` media rule at `:495-505` hides one at <=660px),
        // so no new control or 520-specific branch is introduced.
        .child(
            secondary_button(
                "m1-open-settings",
                state.t("toolbar.settings"),
                palette,
                |state, _| {
                    if let Some(handle) = &state.settings_window {
                        handle.open();
                    }
                },
            )
            .h(30.0)
            .shrink_by(1.0),
        )
        .child(
            secondary_button(
                "m1-open-float",
                // "Quick" has no exact released locale string; kept as an English literal.
                "Quick",
                palette,
                |state, _| {
                    if let Some(handle) = &state.float_window {
                        handle.open();
                    }
                },
            )
            .h(30.0)
            .shrink_by(1.0),
        )
        .child(
            theme_toggle_button(state, palette, system_dark)
                .h(30.0)
                .shrink_by(1.0),
        )
        // Preview/debug-only write controls moved out of the always-on action bar so the idle
        // window matches Tauri's surface height. Keys, labels and callbacks are unchanged; they
        // now share the already-crowded toolbar row and shrink with it at narrow widths.
        .child(
            secondary_button(
                "m2-switch",
                state.t("storage.keyboardSwitchTab"),
                palette,
                |state, _| {
                    let result = state.toggle_preview();
                    state.report(result);
                },
            )
            .h(30.0)
            .shrink_by(1.0),
        )
        .child(
            secondary_button(
                "m2-capture",
                state.t("storage.captureTab"),
                palette,
                |state, _| {
                    let result = state.capture_test();
                    state.report(result);
                },
            )
            .h(30.0)
            .shrink_by(1.0),
        )
        // F01/F36 (Windows, manual trigger): read the REAL OS clipboard text on an explicit click.
        // Placed here in the always-mounted toolbar (not the selection-gated action bar) so the
        // entry is reachable before any row is selected — a user usually wants to capture before
        // the list has anything checked. Deliberately distinct from `m2-capture` above, which stores
        // fixed demo text: this one calls `State::capture_from_clipboard`, which goes through Rune's
        // `clipboard_read_format` (no FFI), capture_gate, auto_tag and the ADR-06 writable gate. The
        // method already writes every status through `last_action` (empty / non-UTF-8 / ignored /
        // captured / gated); `report` is a no-op on Ok and only covers the rare DB-write Err path
        // the method does not report itself. Only meaningful with `use_preview = true` (the method's
        // `ensure_writable` refuses the released read-only DB). Automatic capture (F07/F36 listener)
        // is NOT provided here: this reads the clipboard only on click, never on a per-frame poll
        // or OS change notification. `action_button` (not `secondary_button`) is intentional: it
        // sets role="button" + min_w(0)/shrink()/truncate() in one builder, so the extra caption
        // absorbs shrink alongside the other right-side controls while the headless gate still
        // sees a button. Key/label/callback stay byte-stable.
        .child(
            action_button(
                CAPTURE_CLIPBOARD_KEY,
                "Capture clipboard",
                palette,
                |state, _| {
                    let result = state.capture_from_clipboard();
                    state.report(result);
                },
            )
            .h(30.0),
        )
        // F01/F36 (Windows, manual trigger): read the REAL OS clipboard's PNG payload on an
        // explicit click, mirroring the text capture button immediately above. Also lives in the
        // always-mounted filter toolbar (not the selection-gated action bar), so it is reachable
        // before any row is selected. Calls `State::capture_image_from_clipboard`, which runs the
        // ADR-06 writable gate *first*, then registers a `Tx::read_clipboard` request: on the next
        // frame the callback reads the registered PNG format and falls back to Rune's DIB→PNG
        // `content.image()` for DIB-only clipboards, stores through `WriteStore::capture_image`,
        // and writes every status through `last_action`. `read_clipboard` is a frame-tail latch,
        // so the capture runs in the read callback, not on a per-frame poll. Deliberately distinct
        // key `m2-capture-image`; `action_button` gives role="button" plus min_w(0)/shrink()/truncate()
        // so the extra caption absorbs shrink at the 520pt fixture breakpoint without pushing
        // Hide/Quit out. Only meaningful with `use_preview = true` (ADR-06 refuses the released
        // read-only DB and never even reads the clipboard).
        .child(
            action_button(CAPTURE_IMAGE_KEY, "Capture image", palette, |state, tx| {
                state.capture_image_from_clipboard(tx)
            })
            .h(30.0),
        )
        // F01 (Windows, manual trigger): read the REAL OS clipboard's `text/uri-list` (CF_HDROP)
        // file payload on an explicit click, mirroring the text/image capture buttons above. Also
        // lives in the always-mounted filter toolbar (not the selection-gated action bar), so the
        // entry is reachable before any row is selected. Calls `State::capture_files_from_clipboard`,
        // which runs the ADR-06 writable gate *first*, then parses the uri-list with the safety
        // rules (comments/foreign hosts/over-count/symlink/oversize all fail closed with zero DB
        // writes), safely copies each file into the preview root, stores via `WriteStore::capture_files`,
        // and writes every status through `last_action`; `report` is a no-op on Ok and only covers
        // the rare DB-write Err path the method does not report itself. Deliberately distinct key
        // `m2-capture-files`; `action_button` gives role="button" plus min_w(0)/shrink()/truncate()
        // so the extra caption absorbs shrink at the 520pt fixture breakpoint without pushing
        // Hide/Quit out. Only meaningful with `use_preview = true` (ADR-06 refuses the released
        // read-only DB). No automatic capture / per-frame poll.
        .child(
            action_button(CAPTURE_FILES_KEY, "Capture files", palette, |state, _| {
                let result = state.capture_files_from_clipboard();
                state.report(result);
            })
            .h(30.0),
        )
        // The two Recycle-only actions share the crowded toolbar row with the always-on
        // Hide/Quit controls. Full-size captions ("Delete forever" / "Empty recycle bin") plus
        // all seven filter tabs even collapse the tab strip to zero and still push Hide/Quit
        // past 730pt. Keep short labels and make both buttons elastic (`.shrink_by(1.0).min_w(0)`)
        // so they yield space instead: keys/labels/callbacks stay byte-stable for the headless
        // gates, only the visible caption and shrink behaviour change.
        .child(if state.active_filter == HistoryFilterKind::Recycle {
            secondary_button("m2-delete-forever", "Delete", palette, |state, _| {
                let _ = state.delete_permanently_selected();
            })
            .h(30.0)
            .shrink_by(1.0)
            .min_w(0.0)
        } else {
            el().key("m2-delete-forever-hidden")
        })
        .child(if state.active_filter == HistoryFilterKind::Recycle {
            secondary_button("m2-empty-recycle", "Empty", palette, |state, _| {
                let _ = state.empty_recycle_bin();
            })
            .h(30.0)
            .shrink_by(1.0)
            .min_w(0.0)
        } else {
            el().key("m2-empty-recycle-hidden")
        })
        .child(
            button(
                "m1-hide",
                state.t("keyboard.refHideWindow"),
                palette,
                |_, tx| tx.close_window(),
            )
            .h(30.0)
            .px(8.0)
            // Very low shrink weight: at 520pt the other elastic controls absorb most of the
            // overflow and Hide yields only the rest; at 730pt it keeps its full caption.
            .shrink_by(0.05)
            .min_w(0.0),
        )
        .child(
            // "Quit" has no exact released locale string; kept as an English literal.
            button("m1-quit", "Quit", palette, |_, tx| tx.quit())
                .h(30.0)
                .px(8.0)
                .shrink_by(0.0),
        )
}

fn filter_tab(
    key_label: &'static str,
    label: &'static str,
    active: bool,
    tab_icon: &'static Icon,
    mode: GroupDisplayMode,
    palette: Palette,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    row()
        .key(format!("m1-filter-{key_label}"))
        .role("tab")
        .label(label)
        .checked(active)
        // Released `Toolbar.svelte:337-343`: `gap:5px; height:30px; padding:3px 8px;
        // border-radius:6px`. Geometry only — key/role/label/checked/on_press and both
        // group-display-mode children stay exactly as before; the wider gap pairs with the
        // narrower px(8) so the strip does not grow at the 520pt fixture breakpoint.
        .h(30.0)
        .px(8.0)
        .gap(5.0)
        .center()
        .radius(6.0)
        // Tauri Toolbar.svelte: filters rest transparent and paint --hover-bg on hover; the
        // active tab keeps a quiet neutral fill, with accent reserved for the "All" tab text.
        .fill(if active {
            palette.hover_bg
        } else {
            palette.card_bg
        })
        .hover_fill(palette.hover_bg)
        .press_fill(palette.hover_bg)
        .on_press(on_press)
        .focusable(true)
        // Shrink with the strip at narrow widths; the text truncates rather than hiding the tab.
        .min_w(0.0)
        .shrink()
        // `general.group-display-mode` (released `Toolbar.svelte:127-136`) decides which of the two
        // children mount: icon unless `textOnly`, caption unless `iconOnly`. Both children are
        // pre-existing Rune building blocks (`icon` / `text`) — no new overlay, popup or tooltip.
        // The tab El itself keeps its key, role ("tab"), label, checked state and press callback in
        // every mode, so the headless key (`m1-filter-{as_str}`) and accessibility name stay stable
        // even when the visible caption is hidden (iconOnly): screen readers still announce the
        // tab's label, and the Rectangle hit area is the same row the press handler lives on.
        .children(
            [
                mode.shows_icon().then(|| {
                    icon(tab_icon, 16.0)
                        .key(format!("m1-filter-icon-{}", key_label))
                        .color(if active {
                            palette.accent
                        } else {
                            palette.text_secondary
                        })
                        // Tauri Toolbar.svelte:127-133 draws a 16pt AppIcon left of the caption. The
                        // glyph takes the same foreground as its caption (accent on the active tab,
                        // secondary otherwise), matching the released tint rather than the per-group
                        // fixed hues in the CSS: those hues are overridden by the active/hover rules.
                        // Keep the glyph rigid so only the text truncates at 520px.
                        .shrink_by(0.0)
                }),
                mode.shows_text().then(|| {
                    text(label)
                        .key(format!("m1-filter-label-{}", key_label))
                        .font(type_::LABEL)
                        .color(if active {
                            palette.accent
                        } else {
                            palette.text_secondary
                        })
                        .min_w(0.0)
                        .truncate()
                }),
            ]
            .into_iter()
            .flatten(),
        )
}

#[cfg(test)]
mod tests {
    use super::{FILTERS, filter_icon, filter_label_key};
    use crate::HistoryFilterKind;
    use crate::app::settings_state::{GROUP_DISPLAY_MODE_FIELD, GroupDisplayMode};
    use rune::{Env, Runtime};

    #[test]
    fn filter_labels_use_dictionary_keys_without_changing_el_keys() {
        // Every filter chip resolves to a real dictionary key, and its `as_str()` (the headless
        // El key suffix) keeps its exact historical value — only the visible caption localizes.
        // The strings.rs UTs cover EN/ZH values for every key; here we pin the wiring itself.
        let cases = [
            (HistoryFilterKind::All, "filter.all", "All", "全部"),
            (HistoryFilterKind::Text, "filter.text", "Text", "文本"),
            (HistoryFilterKind::Links, "filter.link", "Links", "链接"),
            (HistoryFilterKind::Images, "filter.image", "Images", "图片"),
            (HistoryFilterKind::Files, "filter.file", "Files", "文件"),
            (
                HistoryFilterKind::Favorite,
                "filter.favorite",
                "Favorite",
                "收藏",
            ),
            (
                HistoryFilterKind::Recycle,
                "filter.deleted",
                "Recycle",
                "回收站",
            ),
        ];
        for (kind, key, as_str, zh) in cases {
            assert_eq!(filter_label_key(kind), key);
            assert_eq!(kind.as_str(), as_str, "El key must not change");
            assert_ne!(crate::strings::get("en", key), key, "EN arm missing");
            assert_eq!(crate::strings::get("zh-CN", key), zh, "ZH arm drifted");
        }
    }

    #[test]
    fn filter_icon_names_are_pinned_to_each_tab() {
        // The released Toolbar.svelte gives each group a fixed icon. Pin the exact static name so
        // a future refactor cannot silently swap two tabs' glyphs; the El key stays byte-stable
        // (pinned by `filter_labels_use_dictionary_keys_without_changing_el_keys` above).
        let cases = [
            (HistoryFilterKind::All, "filter-all"),
            (HistoryFilterKind::Text, "filter-text"),
            (HistoryFilterKind::Links, "filter-link"),
            (HistoryFilterKind::Images, "filter-image"),
            (HistoryFilterKind::Files, "filter-file"),
            (HistoryFilterKind::Favorite, "filter-favorite"),
            (HistoryFilterKind::Recycle, "filter-recycle"),
        ];
        for (kind, name) in cases {
            assert_eq!(
                filter_icon(kind).name,
                name,
                "icon name drifted for {kind:?}"
            );
        }
    }

    #[test]
    fn filter_icon_names_and_bodies_are_unique_per_tab() {
        // The seven toolbar tabs get one static SVG glyph each. `Icon::svg` is const, so no GPU
        // work is needed to check the wiring: every tab must have a distinct icon name *and* a
        // distinct body, otherwise two filters would render as the same shape. The El key
        // (`m1-filter-{as_str}`) is pinned by the test above and must stay byte-stable.
        let icons: Vec<_> = FILTERS.iter().copied().map(filter_icon).collect();
        assert_eq!(icons.len(), 7);
        for (i, a) in icons.iter().enumerate() {
            assert!(!a.name.is_empty(), "filter icon needs a non-empty name");
            assert!(
                a.view_box().is_some(),
                "filter icon needs a valid SVG viewBox"
            );
            for b in icons.iter().skip(i + 1) {
                assert_ne!(a.name, b.name, "two filter tabs share an icon name");
                assert_ne!(a.body, b.body, "two filter tabs share an icon body");
            }
        }
    }

    /// Frames the real main window headlessly after writing `general.group-display-mode` through
    /// the same validated settings store the settings window uses, then reloading into a **fresh**
    /// `State` (the settings-window → main-window process boundary, F79 three-key pattern).
    /// Returns the persisted mode read back from that fresh window plus the full element tree.
    fn filter_frame_after_mode(
        value: Option<&str>,
        width: f32,
    ) -> (GroupDisplayMode, Vec<rune::ElementInfo>) {
        let scratch = crate::test_support::scratch("group-display-mode");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        // Process A (settings window): write the editable inventory select if a value was given.
        if let Some(value) = value {
            let mut writer = crate::State::new(
                clipboard_core::PreviewConfig::default(),
                String::new(),
                scratch.clone(),
                &paths,
            );
            writer.settings.values.set(
                GROUP_DISPLAY_MODE_FIELD,
                serde_json::Value::String(value.to_owned()),
            );
            writer
                .settings
                .save()
                .expect("group-display-mode persists through the settings store");
        }
        // Process B (main window): a fresh State loads the persisted mode before rendering.
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        let mode = state.group_display_mode();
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
        let _ = std::fs::remove_dir_all(&scratch);
        (mode, elements)
    }

    /// Every element whose path is inside the `m1-filter-{as_str}` tab (children carry the tab
    /// key as a path segment). Used to assert which of icon/caption mounted in a given mode.
    fn tab_children(
        elements: &[rune::ElementInfo],
        kind: HistoryFilterKind,
    ) -> Vec<&rune::ElementInfo> {
        let needle = format!("m1-filter-{}", kind.as_str());
        elements
            .iter()
            .filter(|e| e.path.split('/').any(|seg| seg == needle))
            .collect()
    }

    #[test]
    fn filter_tabs_render_by_group_display_mode_across_processes() {
        // A/B/C across the settings → main process boundary. The tab El, its key, role and label
        // stay byte-stable in every mode; only the icon/caption children mount or unmount, exactly
        // like released `Toolbar.svelte:127-136`.
        // The active interface language may be EN or ZH depending on the host locale; the key is
        // stable, so derive the expected caption from the active dictionary rather than hardcode.
        let cases: [(HistoryFilterKind, &str); 3] = [
            (HistoryFilterKind::All, "filter.all"),
            (HistoryFilterKind::Favorite, "filter.favorite"),
            (HistoryFilterKind::Recycle, "filter.deleted"),
        ];
        for (kind, label_key) in cases {
            let en = crate::strings::get("en", label_key);
            let zh = crate::strings::get("zh-CN", label_key);
            let tab_key = format!("m1-filter-{}", kind.as_str());

            // iconText (explicit): both children present — the released mixed look.
            let (mode, elements) = filter_frame_after_mode(Some("iconText"), crate::DEFAULT_WIDTH);
            assert_eq!(mode, GroupDisplayMode::IconText);
            let children = tab_children(&elements, kind);
            assert!(
                children.iter().any(|e| e.role == "icon"),
                "iconText: {tab_key} keeps its icon"
            );
            assert!(
                children.iter().any(|e| e.role == "text"),
                "iconText: {tab_key} keeps its caption"
            );
            let tab = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(tab_key.as_str()))
                .unwrap_or_else(|| panic!("{tab_key} must mount"));
            assert_eq!(tab.role, "tab");
            assert!(
                tab.label.as_deref() == Some(en) || tab.label.as_deref() == Some(zh),
                "iconText: {tab_key} a11y name must be the localized caption"
            );

            // iconOnly: the caption text node is gone; the icon, tab key and a11y name remain.
            let (mode, elements) = filter_frame_after_mode(Some("iconOnly"), crate::DEFAULT_WIDTH);
            assert_eq!(mode, GroupDisplayMode::IconOnly);
            let children = tab_children(&elements, kind);
            assert!(
                children.iter().any(|e| e.role == "icon"),
                "iconOnly: {tab_key} keeps its icon"
            );
            assert!(
                !children.iter().any(|e| e.role == "text"),
                "iconOnly: {tab_key} drops its caption text node"
            );
            let tab = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(tab_key.as_str()))
                .unwrap_or_else(|| panic!("{tab_key} must still mount in iconOnly"));
            assert_eq!(tab.role, "tab", "iconOnly keeps the tab role");
            assert!(
                tab.label.as_deref() == Some(en) || tab.label.as_deref() == Some(zh),
                "iconOnly keeps the accessible name even with no visible caption"
            );

            // textOnly: the icon node is gone; the caption, tab key and a11y name remain.
            let (mode, elements) = filter_frame_after_mode(Some("textOnly"), crate::DEFAULT_WIDTH);
            assert_eq!(mode, GroupDisplayMode::TextOnly);
            let children = tab_children(&elements, kind);
            assert!(
                !children.iter().any(|e| e.role == "icon"),
                "textOnly: {tab_key} drops its icon node"
            );
            assert!(
                children.iter().any(|e| e.role == "text"),
                "textOnly: {tab_key} keeps its caption"
            );
            let tab = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(tab_key.as_str()))
                .unwrap_or_else(|| panic!("{tab_key} must still mount in textOnly"));
            assert_eq!(tab.role, "tab");
            assert!(
                tab.label.as_deref() == Some(en) || tab.label.as_deref() == Some(zh),
                "textOnly: {tab_key} a11y name must be the localized caption"
            );
        }
    }

    #[test]
    fn filter_tabs_default_to_icon_text_with_zero_fallback() {
        // No key written at all: the inventory-declared default `iconText` must mount both children,
        // i.e. a fresh install keeps the released look byte-for-byte (zero fallback of our own).
        let (mode, elements) = filter_frame_after_mode(None, crate::DEFAULT_WIDTH);
        assert_eq!(mode, GroupDisplayMode::IconText);
        let tab_key = "m1-filter-All";
        assert!(elements.iter().any(|e| e.key.as_deref() == Some(tab_key)));
        let children = tab_children(&elements, HistoryFilterKind::All);
        assert!(children.iter().any(|e| e.role == "icon"));
        assert!(children.iter().any(|e| e.role == "text"));

        // No key was injected into the store by the reader — the fallback is the inventory
        // declaration, not a value we wrote.
        let scratch = crate::test_support::scratch("group-display-default-key");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.settings.load();
        assert!(
            !state
                .settings
                .values
                .values
                .contains_key(GROUP_DISPLAY_MODE_FIELD),
            "no group-display-mode key was injected"
        );
        let declared = state
            .settings
            .inventory
            .field(GROUP_DISPLAY_MODE_FIELD)
            .and_then(|f| f.default.clone())
            .and_then(|v| v.as_str().map(str::to_owned))
            .expect("inventory declares a default");
        assert_eq!(declared, "iconText");
        assert_eq!(state.group_display_mode(), GroupDisplayMode::IconText);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn filter_tabs_fall_back_to_icon_text_on_invalid_values() {
        // Illegal option strings are dropped by `validate_store` on load; the reader's `from_option`
        // is the total guard for an in-memory hand-edit. Neither may hide both glyph and caption.
        for bad in ["", "ICONS", "both", "hidden", "iconOnly ", "42"] {
            let (mode, elements) = filter_frame_after_mode(Some(bad), crate::DEFAULT_WIDTH);
            assert_eq!(
                mode,
                GroupDisplayMode::IconText,
                "invalid value {bad:?} fails closed to iconText"
            );
            let children = tab_children(&elements, HistoryFilterKind::All);
            assert!(children.iter().any(|e| e.role == "icon"), "{bad:?}");
            assert!(children.iter().any(|e| e.role == "text"), "{bad:?}");
        }
        // A non-string value (even directly in the in-memory store) also fails closed.
        let scratch = crate::test_support::scratch("group-display-bad-type");
        let paths = clipboard_core::Paths::resolve(None, Some(scratch.clone()));
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state
            .settings
            .values
            .set(GROUP_DISPLAY_MODE_FIELD, serde_json::Value::Bool(true));
        assert_eq!(state.group_display_mode(), GroupDisplayMode::IconText);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn filter_tabs_keys_stay_unique_and_inside_520_and_730_in_every_mode() {
        // Every filter tab (all 7, incl. F26 Favorite) keeps a unique, byte-stable key and stays on
        // window in all three modes at both the 520pt fixture and 730pt native-minimum widths.
        for value in ["iconText", "iconOnly", "textOnly"] {
            for width in [520.0, crate::DEFAULT_WIDTH] {
                let (_, elements) = filter_frame_after_mode(Some(value), width);
                for kind in FILTERS.iter().copied() {
                    let key = format!("m1-filter-{}", kind.as_str());
                    let found: Vec<_> = elements
                        .iter()
                        .filter(|e| e.key.as_deref() == Some(key.as_str()))
                        .collect();
                    assert_eq!(
                        found.len(),
                        1,
                        "{key} must mount exactly once in {value} at {width}pt"
                    );
                    let rect = found[0].rect;
                    assert!(
                        rect[0] >= -0.5 && rect[0] + rect[2] <= width + 0.5,
                        "{key} overflows the {width}pt window in {value}: {rect:?}"
                    );
                }
                // The tab keys are globally unique — no two filters share a headless key.
                let keys: Vec<_> = elements.iter().filter_map(|e| e.key.as_deref()).collect();
                for kind in FILTERS.iter().copied() {
                    let key = format!("m1-filter-{}", kind.as_str());
                    assert_eq!(
                        keys.iter().filter(|k| **k == key).count(),
                        1,
                        "duplicate tab key {key} in {value} at {width}pt"
                    );
                }
            }
        }
    }
}
