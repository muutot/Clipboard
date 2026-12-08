//! Detail tab state, bar, and the metadata/details tab built from it.

use std::cell::Cell;

use clipboard_core::content::ContentType;
use clipboard_core::history::HistoryDetail;
use rune::tok::type_;
use rune::{El, Tx, col, el, row, text};

use super::editors::{detail_editor, title_editor, title_row};
use super::find::detail_find_row;
use super::meta::{format_relative_time, format_size};
use crate::State;
use crate::palette::Palette;
use crate::view::search::display_source;

/// Which section of the detail body is shown. Mirrors Tauri `DetailPanel.svelte`'s four-tab
/// `activeTab` (`:136`, `:569-600`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DetailTab {
    Preview,
    Details,
    Tags,
    Ocr,
}

// View-local tab selection. `State` has no `detail_tab` field and this file owns no `State`
// fields, so the selection lives here as a thread-local `Cell` until a `main.rs` field can be
// added. DEBT: this is per-UI-thread, not per-detail-window; separate Rune windows on the same
// thread would share one selection. The main detail panel is open as a single overlay, so this
// is invisible today, but a second concurrent detail window would need a State-backed field.
thread_local! {
    static DETAIL_TAB: Cell<DetailTab> = const { Cell::new(DetailTab::Preview) };
    static DETAIL_TAB_FINGERPRINT: Cell<Option<(String, i64)>> = const { Cell::new(None) };
}

/// Resets the tab to preview when the selected entry changes (matching Tauri's per-open reset).
/// Uses the title + last-used timestamp as a cheap identity fingerprint because this file cannot
/// read `detail.id` (not carried in `HistoryDetail`) and cannot add a State field.
pub(super) fn sync_detail_tab(detail: &HistoryDetail) -> DetailTab {
    let fingerprint = Some((detail.title.clone(), detail.last_used_at_ms));
    let previous = DETAIL_TAB_FINGERPRINT.replace(fingerprint.clone());
    if previous.as_ref() != fingerprint.as_ref() {
        set_detail_tab(DetailTab::Preview);
    }
    detail_tab()
}

pub(super) fn detail_tab() -> DetailTab {
    DETAIL_TAB.get()
}

pub(super) fn set_detail_tab(tab: DetailTab) {
    DETAIL_TAB.set(tab);
}

/// Four-tab bar mirroring Tauri `DetailPanel.svelte:569-600`. Each tab is a real, focusable
/// control whose `on_press_tx_any` writes the view-local `Cell`; a normal (non-`live_only`)
/// press makes Rune rebuild the view, so the selected tab and the body content switch on the
/// next frame. No State field or `main.rs` change is needed.
pub(super) fn detail_tab_bar(tab: DetailTab, palette: Palette) -> El {
    let tabs = [
        (DetailTab::Preview, "Preview", "m5-detail-tab-preview"),
        (DetailTab::Details, "Details", "m5-detail-tab-details"),
        (DetailTab::Tags, "Tags", "m5-detail-tab-tags"),
        (DetailTab::Ocr, "OCR", "m5-detail-tab-ocr"),
    ];
    let mut bar = row()
        .key("m5-detail-tabs")
        .role("tablist")
        .label("Detail sections")
        .w_full()
        .min_w(0.0)
        .gap(2.0)
        .center_y()
        .px(8.0)
        .py(6.0)
        .border(1.0, palette.border_subtle);
    for (candidate, label, key) in tabs {
        let active = candidate == tab;
        bar = bar.child(
            row()
                .key(key)
                .role("tab")
                .label(label)
                .checked(active)
                .h(26.0)
                .px(10.0)
                .center()
                .radius(6.0)
                .fill(if active {
                    palette.hover_bg
                } else {
                    palette.card_bg
                })
                .hover_fill(palette.hover_bg)
                .press_fill(palette.hover_bg)
                .focusable(true)
                .min_w(0.0)
                .shrink()
                .child(
                    text(label)
                        .font(type_::LABEL)
                        .color(if active {
                            palette.text_primary
                        } else {
                            palette.text_muted
                        })
                        .min_w(0.0)
                        .truncate(),
                )
                .on_press_tx_any(move |_tx: &mut Tx| set_detail_tab(candidate)),
        );
    }
    bar
}

/// Details tab: metadata row plus the State-owned edit/find drafts. Kept as its own keyed
/// section so "edit" and "find" no longer appear above the preview body.
pub(super) fn detail_details_tab(
    state: &State,
    detail: &HistoryDetail,
    kind: ContentType,
    palette: Palette,
) -> El {
    col()
        .key("m5-detail-tab-content-details")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(title_row(state, detail, palette))
        .child(title_editor(state, palette))
        .child(detail_editor(state, palette))
        .child(detail_find_row(state, detail, palette))
        .child(
            el().key("m5-detail-meta-rule")
                .w_full()
                .h(1.0)
                .fill(palette.border_subtle),
        )
        .child(
            row()
                .key("m1-detail-meta-row")
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(
                    text(kind.as_str())
                        .key("m1-detail-kind")
                        .font(type_::LABEL)
                        .color(palette.accent),
                )
                .child(text("·").font(type_::LABEL).color(palette.text_faint))
                .child(
                    text(display_source(&detail.source_app, state))
                        .key("m1-detail-source-app")
                        .font(type_::LABEL)
                        .color(palette.text_muted)
                        .truncate(),
                )
                .child(text("·").font(type_::LABEL).color(palette.text_faint))
                .child(
                    text(format_size(detail.size_bytes.max(0) as u64))
                        .key("m1-detail-size")
                        .font(type_::LABEL)
                        .color(palette.text_muted),
                )
                .child(text("·").font(type_::LABEL).color(palette.text_faint))
                .child(
                    text(format_relative_time(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as i64)
                            .unwrap_or(0),
                        detail.last_used_at_ms.max(detail.created_at_ms),
                    ))
                    .key("m1-detail-relative-time")
                    .font(type_::LABEL)
                    .color(palette.text_muted),
                )
                .child(el().key("m1-detail-meta-spacer").grow(1.0))
                .child(
                    text("Enter copies")
                        .key("m1-detail-hint")
                        .font(type_::LABEL)
                        .color(palette.text_faint),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detail_with_metadata(metadata: Option<&str>) -> HistoryDetail {
        HistoryDetail {
            title: "test".into(),
            text: "test".into(),
            source_app: "test".into(),
            created_at_ms: 0,
            last_used_at_ms: 0,
            kind: "text".into(),
            resource_path: String::new(),
            has_html: false,
            has_rtf: false,
            html_body: None,
            rtf_body: None,
            metadata_json: metadata.map(str::to_owned),
            size_bytes: 4,
        }
    }

    #[test]
    fn detail_tab_selection_is_view_local_and_defaults_to_preview() {
        set_detail_tab(DetailTab::Preview);
        assert_eq!(detail_tab(), DetailTab::Preview);
        for tab in [
            DetailTab::Details,
            DetailTab::Tags,
            DetailTab::Ocr,
            DetailTab::Preview,
        ] {
            set_detail_tab(tab);
            assert_eq!(detail_tab(), tab);
        }
    }

    #[test]
    fn detail_tab_resets_to_preview_when_selected_entry_changes() {
        set_detail_tab(DetailTab::Tags);
        let mut first = detail_with_metadata(None);
        first.title = "first".into();
        first.last_used_at_ms = 100;
        assert_eq!(
            sync_detail_tab(&first),
            DetailTab::Preview,
            "first selection"
        );

        set_detail_tab(DetailTab::Ocr);
        assert_eq!(
            sync_detail_tab(&first),
            DetailTab::Ocr,
            "same entry keeps tab"
        );

        let mut second = detail_with_metadata(None);
        second.title = "second".into();
        second.last_used_at_ms = 200;
        assert_eq!(
            sync_detail_tab(&second),
            DetailTab::Preview,
            "new entry resets"
        );
    }
}
