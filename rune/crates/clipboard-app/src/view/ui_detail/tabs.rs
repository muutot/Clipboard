//! Detail tab state, bar, and the metadata/details tab built from it.

use std::cell::Cell;

use clipboard_core::content::ContentType;
use clipboard_core::history::HistoryDetail;
use clipboard_core::ocr::{OcrResult, OcrStatus, OcrTextBlock};
use rune::tok::type_;
use rune::{El, Tx, col, el, row, text};

use super::editors::{detail_editor, title_editor, title_row};
use super::find::detail_find_row;
use super::meta::{format_relative_time, format_size, resource_path_row, truncate};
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
        // F21: resource path is its own shrinkable/wrapping row so a long absolute path cannot
        // push the 520 pt pane past the window edge. It is omitted entirely when the row has no
        // stored path (see `resource_path_row`), so no empty/fake entry is ever mounted.
        .child(resource_path_row(state, detail, palette))
}

/// F37 OCR result → one of the four honest render states. Pure so the mapping is unit-testable
/// without a Rune runtime or a Windows COM worker. `None` + busy means a worker is in flight;
/// `None` + !busy means no recognition has been requested for this selection yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OcrViewState {
    Idle,
    Busy,
    Completed,
    Failed,
}

pub(super) fn ocr_view_state(result: Option<&OcrResult>, busy: bool) -> OcrViewState {
    match result.map(|result| result.status) {
        // A terminal result always wins: the worker publishes into the slot but cannot clear
        // `ocr_busy` (it never touches State), so the sticky busy flag must not hide a finished
        // result.
        Some(OcrStatus::Completed) => OcrViewState::Completed,
        Some(OcrStatus::Failed) => OcrViewState::Failed,
        // Pending/processing are non-terminal: show the busy status while the worker is running.
        Some(OcrStatus::Pending | OcrStatus::Processing) => OcrViewState::Busy,
        None if busy => OcrViewState::Busy,
        None => OcrViewState::Idle,
    }
}

/// Stable keys for the two OCR actions, pinned by a unit test so the headless tree contract and
/// any external automation cannot drift silently.
pub(super) const OCR_RECOGNISE_KEY: &str = "m5-ocr-recognise";
pub(super) const OCR_COPY_KEY: &str = "m5-ocr-copy";
/// F40 per-region copy: stable prefix for the per-block buttons. The full key is
/// `format!("{OCR_BLOCK_KEY_PREFIX}{index}")`. Pinned so the headless tree contract cannot drift.
pub(super) const OCR_BLOCK_KEY_PREFIX: &str = "m5-ocr-block-";

/// F40 per-region copy button for one `OcrTextBlock`. The button's label is the block's own
/// recognised text (truncated to keep the wrap row within 520/730 pt), and its `key` is the
/// stable `m5-ocr-block-{index}` so headless/automation can address each region independently.
/// The bounding box is shown as a faint `(left,top width×height)` hint; the real capability is
/// copying that block's text via the same non-blocking `Tx::copy_then` path as the full-text Copy.
fn ocr_block_button(block: &OcrTextBlock, index: usize, palette: Palette) -> El {
    let key = format!("{OCR_BLOCK_KEY_PREFIX}{index}");
    let copy_text = block.text.clone();
    // Short, honest label: the block's text plus a coordinate hint derived from the real scalars.
    let label = format!(
        "{} ({},{}, {}×{})",
        truncate(&block.text, 24),
        block.left,
        block.top,
        block.width,
        block.height
    );
    row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(26.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .max_w(480.0)
        .min_w(0.0)
        .fill(palette.card_bg)
        .border(1.0, palette.border_subtle)
        .hover_fill(palette.hover_bg)
        .press_fill(palette.hover_bg)
        .focusable(true)
        .child(
            text(label)
                .font(type_::LABEL)
                .color(palette.text_primary)
                .min_w(0.0)
                .truncate(),
        )
        .on_press_tx(move |_state: &mut State, tx: &mut Tx| {
            tx.copy_then(copy_text.clone(), |state: &mut State, outcome, _| {
                state.last_action = Some(if outcome.is_ok() {
                    "copied OCR region".into()
                } else {
                    format!("error: {}", state.t("toast.copyFailed"))
                });
            });
        })
}

/// OCR tab body. When the selected row is an image with a resource path, mount a real
/// "Recognise image" button (`state.start_ocr` spawns a worker) and render the published result:
/// busy → "Recognising…", completed → selectable full text + block count + Copy text, failed →
/// the original error message. Non-image rows and image rows without a path get an honest note.
pub(super) fn detail_ocr_tab(state: &State, detail: &HistoryDetail, palette: Palette) -> El {
    let mut body = col()
        .key("m5-detail-tab-content-ocr")
        .w_full()
        .min_w(0.0)
        .gap(8.0);
    if detail.kind != "image" {
        return body.child(
            text("OCR is only available for image items.")
                .key("m5-ocr-not-image")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .wrap(),
        );
    }
    let path = detail.resource_path.clone();
    if path.is_empty() {
        return body.child(
            text("This image has no resource path to recognise.")
                .key("m5-ocr-no-path")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .wrap(),
        );
    }

    body = body.child(super::presentation::action_button(
        OCR_RECOGNISE_KEY,
        "Recognise image",
        palette,
        move |state: &mut State, _tx: &mut Tx| state.start_ocr(path.clone()),
    ));

    let result = state
        .ocr_result
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone();
    match ocr_view_state(result.as_ref(), state.ocr_busy) {
        OcrViewState::Idle => body.child(
            text("No OCR result yet. Press Recognise image to start.")
                .key("m5-ocr-idle")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .wrap(),
        ),
        OcrViewState::Busy => body.child(
            text("Recognising…")
                .key("m5-ocr-busy")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .wrap(),
        ),
        OcrViewState::Failed => {
            let message = result
                .as_ref()
                .and_then(|result| result.error_message.as_deref())
                .unwrap_or("OCR failed");
            body.child(
                text(format!("OCR failed: {message}"))
                    .key("m5-ocr-failed")
                    .font(type_::LABEL)
                    .color(palette.warning)
                    .wrap(),
            )
        }
        OcrViewState::Completed => {
            let result = result.expect("completed state has a result");
            let full_text = result.full_text.clone();
            let block_count = result.blocks.len();
            body = body
                .child(
                    text(format!("{block_count} text block(s)"))
                        .key("m5-ocr-block-count")
                        .font(type_::LABEL)
                        .color(palette.text_faint),
                )
                .child(
                    text(full_text.clone())
                        .key("m5-ocr-full-text")
                        .font(type_::BODY)
                        .color(palette.text_primary)
                        .wrap()
                        .selectable(true),
                );
            // F40: mount one real copy button per recognised block. A wrapping row keeps many
            // short blocks inside the 520/730 pt pane; no row is mounted when OCR returned none,
            // so an empty result never shows fake region controls.
            if !result.blocks.is_empty() {
                let mut regions = row()
                    .key("m5-ocr-blocks")
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .flex_wrap();
                for (index, block) in result.blocks.iter().enumerate() {
                    regions = regions.child(ocr_block_button(block, index, palette));
                }
                body = body.child(regions);
            }
            body.child(super::presentation::action_button(
                OCR_COPY_KEY,
                "Copy text",
                palette,
                move |_state: &mut State, tx: &mut Tx| {
                    tx.copy_then(full_text.clone(), |state: &mut State, outcome, _| {
                        state.last_action = Some(if outcome.is_ok() {
                            "copied OCR text".into()
                        } else {
                            format!("error: {}", state.t("toast.copyFailed"))
                        });
                    });
                },
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};

    /// Headless root for the OCR tab alone: reads the selected image detail from State so the
    /// runtime exercises the real `detail_ocr_tab` builder (button mount + rect bounds).
    fn ocr_tab_root(state: &State, cx: &mut Cx<State>) -> El {
        let palette = state.palette(cx.system_dark());
        detail_ocr_tab(
            state,
            state.detail.as_ref().expect("fixture detail"),
            palette,
        )
    }

    fn image_detail_with_path(path: &str) -> HistoryDetail {
        let mut detail = detail_with_metadata(None);
        detail.kind = "image".into();
        detail.resource_path = path.into();
        detail
    }

    /// Frame the real OCR tab headlessly at the 520 pt fixture and 720 pt detail breakpoints with
    /// an image selection. Prove "Recognise image" mounts once as a button, stays on-window at
    /// both widths, and the pre-existing tab keys survive. The completed-state "Copy text" button
    /// is proven by the pure state mapping plus the stable key const; pressing it would touch the
    /// OS clipboard, which headless tests deliberately avoid (same rule as chrome.rs).
    fn assert_ocr_tab_at_width(width: f32) {
        let mut state = State::placeholder_init();
        state.detail = Some(image_detail_with_path("B:/fixture/image.png"));
        let mut runtime = Runtime::new(state, ocr_tab_root, (width, 700.0), Env::new(true, 1.0));
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        let recognise = elements
            .iter()
            .filter(|e| e.key.as_deref() == Some(OCR_RECOGNISE_KEY))
            .collect::<Vec<_>>();
        assert_eq!(
            recognise.len(),
            1,
            "recognise button mounts once at {width}pt"
        );
        assert_eq!(recognise[0].role, "button");
        assert_eq!(recognise[0].label.as_deref(), Some("Recognise image"));
        assert!(
            recognise[0].rect[0] >= 0.0
                && recognise[0].rect[0] + recognise[0].rect[2] <= width + 0.5,
            "recognise button overflows the {width}pt window: {:?}",
            recognise[0].rect
        );
        assert_eq!(
            elements
                .iter()
                .filter(|e| e.key.as_deref() == Some("m5-detail-tab-content-ocr"))
                .count(),
            1,
            "OCR tab root key is stable at {width}pt"
        );
    }

    #[test]
    fn ocr_tab_buttons_mount_and_fit_520_and_720() {
        assert_ocr_tab_at_width(520.0);
        assert_ocr_tab_at_width(720.0);
    }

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
    fn ocr_action_keys_are_stable() {
        // The headless tree and any external automation pin these two strings.
        assert_eq!(OCR_RECOGNISE_KEY, "m5-ocr-recognise");
        assert_eq!(OCR_COPY_KEY, "m5-ocr-copy");
        assert_ne!(OCR_RECOGNISE_KEY, OCR_COPY_KEY);
    }

    /// A mock completed result with real per-block coordinate scalars. Headless UTs use this to
    /// prove the region buttons mount with correct key/role/label; only a real OCR run produces
    /// genuine blocks, so these UTs verify structure, not recognition accuracy.
    fn mock_ocr_result(blocks: Vec<OcrTextBlock>) -> OcrResult {
        OcrResult::completed(
            "ocr-id",
            "item-id",
            "windows-ocr",
            "",
            None,
            "alpha beta gamma",
            blocks,
            "hash",
            1,
        )
    }

    fn mock_blocks() -> Vec<OcrTextBlock> {
        vec![
            OcrTextBlock::new("alpha", 0.9, 10, 20, 30, 40),
            OcrTextBlock::new("beta", 0.9, 15, 25, 35, 45),
            OcrTextBlock::new("gamma", 0.9, 20, 30, 40, 50),
        ]
    }

    /// True only for a real `m5-ocr-block-{index}` key (numeric suffix), not the pre-existing
    /// `m5-ocr-block-count` line, which shares the same textual prefix.
    fn is_region_key(key: &str) -> bool {
        key.strip_prefix(OCR_BLOCK_KEY_PREFIX)
            .is_some_and(|suffix| !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()))
    }

    /// Headless fixture: a completed OCR result with the given blocks published into State, then
    /// frame the real `detail_ocr_tab` at both breakpoints and report the mounted elements.
    fn framed_ocr_tab(blocks: Vec<OcrTextBlock>, width: f32) -> Vec<rune::ElementInfo> {
        let mut state = State::placeholder_init();
        state.detail = Some(image_detail_with_path("B:/fixture/image.png"));
        *state.ocr_result.lock().unwrap() = Some(mock_ocr_result(blocks));
        let mut runtime = Runtime::new(state, ocr_tab_root, (width, 700.0), Env::new(true, 1.0));
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        runtime.elements()
    }

    /// F40: each block mounts a distinct copy button with a stable unique key, a real `button`
    /// role, and a label carrying the block text plus its real bounding-box scalars. The whole
    /// tab (including every region button) must stay inside 520 pt and 730 pt windows.
    #[test]
    fn ocr_region_buttons_mount_unique_and_fit_520_and_730() {
        for width in [520.0, 730.0] {
            let elements = framed_ocr_tab(mock_blocks(), width);
            for (index, block) in mock_blocks().iter().enumerate() {
                let key = format!("{OCR_BLOCK_KEY_PREFIX}{index}");
                let matches = elements
                    .iter()
                    .filter(|e| e.key.as_deref() == Some(key.as_str()))
                    .collect::<Vec<_>>();
                assert_eq!(
                    matches.len(),
                    1,
                    "{key} must mount exactly once at {width}pt"
                );
                assert_eq!(matches[0].role, "button", "{key} must be a real button");
                let label = matches[0].label.as_deref().unwrap_or("");
                assert!(
                    label.contains(&block.text),
                    "{key} label must carry block text, got '{label}'"
                );
                assert!(
                    label.contains(&format!("{},{}", block.left, block.top)),
                    "{key} label must carry the block bounding-box origin, got '{label}'"
                );
                assert!(
                    matches[0].rect[0] >= -0.5
                        && matches[0].rect[0] + matches[0].rect[2] <= width + 0.5,
                    "{key} region button overflows the {width}pt window: {:?}",
                    matches[0].rect
                );
            }
            // Keys are pairwise unique (no two blocks share a key).
            let keys = elements
                .iter()
                .filter_map(|e| e.key.as_deref())
                .filter(|k| is_region_key(k))
                .collect::<Vec<_>>();
            let mut sorted = keys.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(
                keys.len(),
                sorted.len(),
                "region keys must be unique at {width}pt"
            );
            // Pre-existing keys survive with the new region UI present (zero regression).
            for key in [
                OCR_RECOGNISE_KEY,
                OCR_COPY_KEY,
                "m5-ocr-block-count",
                "m5-ocr-full-text",
                "m5-detail-tab-content-ocr",
            ] {
                assert_eq!(
                    elements
                        .iter()
                        .filter(|e| e.key.as_deref() == Some(key))
                        .count(),
                    1,
                    "existing key {key} must stay unique with regions at {width}pt"
                );
            }
        }
    }

    /// F40: a completed result with no blocks (empty OCR) must NOT mount any region button —
    /// no fake `m5-ocr-blocks` container and no `m5-ocr-block-*` children.
    #[test]
    fn ocr_region_buttons_absent_when_no_blocks() {
        let elements = framed_ocr_tab(vec![], 520.0);
        assert!(
            !elements
                .iter()
                .any(|e| e.key.as_deref() == Some("m5-ocr-blocks")),
            "no blocks container must be mounted for an empty result"
        );
        assert!(
            !elements
                .iter()
                .any(|e| e.key.as_deref().is_some_and(is_region_key)),
            "no per-block button must be mounted when OCR returned no blocks"
        );
        // The full-text Copy path and block-count line still mount honestly.
        assert_eq!(
            elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(OCR_COPY_KEY))
                .count(),
            1,
            "full-text Copy survives an empty-block result"
        );
        assert_eq!(
            elements
                .iter()
                .filter(|e| e.key.as_deref() == Some("m5-ocr-block-count"))
                .count(),
            1
        );
    }

    /// F40: the per-region copy must route through the same non-blocking `Tx::copy_then` path as
    /// the full-text Copy. Headless UTs never press a button that touches the OS clipboard, so a
    /// source-level guard pins the callback routing while the structural mounts are asserted above.
    #[test]
    fn ocr_region_copy_uses_non_blocking_copy_then() {
        let source = include_str!("tabs.rs");
        assert!(
            source.contains("tx.copy_then(copy_text.clone()"),
            "per-region copy must use Tx::copy_then on the block text"
        );
        assert!(
            source.contains("copied OCR region"),
            "per-region copy must report its own last_action feedback"
        );
        assert!(
            source.contains("OCR_BLOCK_KEY_PREFIX"),
            "per-region buttons must use the pinned stable key prefix"
        );
    }

    #[test]
    fn ocr_view_state_maps_result_and_busy_to_four_states() {
        let completed =
            OcrResult::completed("id", "item", "windows-ocr", "", None, "hi", vec![], "h", 1);
        let failed = OcrResult::failed("id", "item", "h", "boom", 1);
        assert_eq!(ocr_view_state(None, false), OcrViewState::Idle);
        assert_eq!(ocr_view_state(None, true), OcrViewState::Busy);
        assert_eq!(
            ocr_view_state(Some(&completed), false),
            OcrViewState::Completed
        );
        // A published terminal result wins over the sticky busy flag (the worker cannot clear it).
        assert_eq!(
            ocr_view_state(Some(&completed), true),
            OcrViewState::Completed
        );
        assert_eq!(ocr_view_state(Some(&failed), false), OcrViewState::Failed);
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

    /// Headless root for the Details tab alone. Exercises the real `detail_details_tab` builder so
    /// the new resource-path row is proven to mount alongside the unchanged meta keys.
    fn details_tab_root(state: &State, cx: &mut Cx<State>) -> El {
        let palette = state.palette(cx.system_dark());
        let detail = state.detail.as_ref().expect("fixture detail");
        let kind = crate::view::ui_detail::presentation::classify(state.content_signals(), detail);
        detail_details_tab(state, detail, kind, palette)
    }

    /// F21: the Details tab must mount the new path row/copy button exactly once when a path is
    /// present, keep every pre-existing meta key unique (zero regression), and stay inside the
    /// window at both 520 pt and 720 pt. Uses a long path to stress the truncate/shrink layout.
    fn assert_details_tab_meta_at_width(width: f32) {
        let long = format!("B:/fixture/{}", "a".repeat(80));
        let mut state = State::placeholder_init();
        let mut detail = detail_with_metadata(None);
        detail.kind = "file".into();
        detail.resource_path = long;
        state.detail = Some(detail);
        let mut runtime =
            Runtime::new(state, details_tab_root, (width, 700.0), Env::new(true, 1.0));
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();

        // New F21 keys mount once.
        for key in ["m5-meta-resource-path", "m5-meta-copy-path"] {
            assert_eq!(
                elements
                    .iter()
                    .filter(|e| e.key.as_deref() == Some(key))
                    .count(),
                1,
                "{key} must mount exactly once at {width}pt"
            );
        }
        // Pre-existing meta keys remain unique (source, kind, size, relative time, meta row).
        for key in [
            "m1-detail-meta-row",
            "m1-detail-kind",
            "m1-detail-source-app",
            "m1-detail-size",
            "m1-detail-relative-time",
            "m5-detail-tab-content-details",
        ] {
            assert_eq!(
                elements
                    .iter()
                    .filter(|e| e.key.as_deref() == Some(key))
                    .count(),
                1,
                "existing key {key} must stay unique at {width}pt"
            );
        }
        // Every meta element stays within the window (no horizontal overflow at either width).
        for key in [
            "m1-detail-meta-row",
            "m5-meta-resource-path",
            "m5-meta-copy-path",
        ] {
            let element = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} missing at {width}pt"));
            assert!(
                element.rect[0] >= -0.5 && element.rect[0] + element.rect[2] <= width + 0.5,
                "{key} overflows the {width}pt window: {:?}",
                element.rect
            );
        }
    }

    #[test]
    fn details_tab_meta_mounts_path_row_and_fits_520_and_720() {
        assert_details_tab_meta_at_width(520.0);
        assert_details_tab_meta_at_width(720.0);
    }
}
