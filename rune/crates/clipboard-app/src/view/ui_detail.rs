//! M5 rich detail presentation for the main window.
//!
//! Classification comes from `clipboard_core::content` (fed by `State::content_signals`) and the
//! file list comes from `clipboard_core::file_entries`. Rune has no HTML/RTF renderer, so those
//! two types are shown as plain text with an explicit downgrade note. Absolute `originalPath`
//! values are deliberately never rendered.

mod actions;
mod editors;
mod files;
mod find;
mod meta;
mod presentation;
mod tabs;
mod tags;

use rune::tok::type_;
use rune::{El, col, el, text};

use crate::State;
use crate::palette::Palette;

use self::actions::detail_actions;
use self::editors::{title_editor, title_row};
use self::meta::image_preview;
use self::presentation::{classify, ocr_unavailable_note, presentation};
use self::tabs::{DetailTab, detail_details_tab, detail_tab_bar, sync_detail_tab};
use self::tags::tag_chips;
/// Builds the scrollable detail body for the selected row (or an honest empty state).
pub(super) fn detail_body(state: &State, palette: Palette, dark: bool) -> El {
    let Some(detail) = state.detail.as_ref() else {
        return col()
            .key("m1-detail-empty")
            .w_full()
            .grow(1.0)
            .center()
            .gap(8.0)
            .child(
                el().key("m1-detail-empty-icon")
                    .size(36.0, 36.0)
                    .radius(10.0)
                    .fill(palette.hover_bg)
                    .border(1.0, palette.border_subtle),
            )
            .child(
                text("Nothing selected")
                    .key("m1-detail-empty-title")
                    .font(type_::TITLE)
                    .color(palette.text_primary),
            )
            .child(
                text("Select a row to preview its full text.")
                    .key("m1-detail-empty-text")
                    .font(type_::BODY)
                    .color(palette.text_muted)
                    .wrap(),
            );
    };

    let signals = state.content_signals();
    let kind = classify(signals, detail);
    let tab = sync_detail_tab(detail);

    // Tauri DetailPanel: header (owned by view.rs's detail_pane) → tab bar →
    // detail-actions on its own row → body. Each section keeps stable keys so the
    // headless tree can assert the structure and every existing button callback is unchanged.
    col()
        .key("m1-detail-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(detail_tab_bar(tab, palette))
        .child(detail_actions(state, detail, palette))
        .child(match tab {
            DetailTab::Preview => col()
                .key("m5-detail-tab-content-preview")
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(title_row(state, detail, palette))
                .child(title_editor(state, palette))
                .child(presentation(state, detail, kind, palette, dark))
                .child(if detail.kind == "image" {
                    image_preview(state, palette)
                } else {
                    el().key("m5-image-empty")
                }),
            DetailTab::Details => detail_details_tab(state, detail, kind, palette),
            DetailTab::Tags => col()
                .key("m5-detail-tab-content-tags")
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(tag_chips(detail, palette)),
            DetailTab::Ocr => col()
                .key("m5-detail-tab-content-ocr")
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(if detail.kind == "image" {
                    ocr_unavailable_note(palette)
                } else {
                    text("OCR is only available for image items in the released app.")
                        .key("m5-ocr-not-image")
                        .font(type_::LABEL)
                        .color(palette.text_muted)
                        .wrap()
                }),
        })
}
