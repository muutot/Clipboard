//! Write-action bar shell, its controls and the stable capture-button keys.
//!
//! Mechanically split out of `chrome.rs` (single-file <=800-line refactor). Every body is copied
//! verbatim; only visibility and cross-module `use` paths changed.

use rune::tok::type_;
use rune::{El, col, el, row, text};

use crate::State;
use crate::app::setup::now_ms;
use crate::cli::ExportFormat;
use crate::palette::Palette;

use super::export_filter::{
    cycle_export_format, export_date_bounds_caption, export_date_drafts, export_date_inputs,
    export_filter_caption, export_filter_preset, export_format, export_output_file_name,
    resolve_export_bounds, set_export_filter_preset,
};
use crate::view::widgets::{action_button, secondary_button};

/// F01/F36 (Windows, manual trigger): stable headless key for the real-clipboard capture entry.
/// Pinned as a const so the button builder (`view::filter::filter_toolbar`) and this module's unit
/// tests share one source of truth; no existing `m2-*` key is renamed or removed. The control lives
/// in the always-mounted filter toolbar, not the selection-gated action bar, so it is reachable
/// before any row is selected (lead follow-up 2026-12-08).
pub(in crate::view) const CAPTURE_CLIPBOARD_KEY: &str = "m2-capture-clipboard";

/// F01/F36 (Windows, manual trigger): stable headless key for the real-clipboard **image** entry.
/// Mirrors [`CAPTURE_CLIPBOARD_KEY`]: a const shared by the button builder
/// (`view::filter::filter_toolbar`) and this module's headless tests, so a future rename is a test
/// failure instead of a silent break. No existing `m2-*` key is renamed or removed; the control
/// lives in the always-mounted filter toolbar beside the text capture entry.
pub(in crate::view) const CAPTURE_IMAGE_KEY: &str = "m2-capture-image";

/// F01 (Windows, manual trigger): stable headless key for the real-clipboard **file** entry
/// (`text/uri-list` / CF_HDROP). Mirrors [`CAPTURE_CLIPBOARD_KEY`] and [`CAPTURE_IMAGE_KEY`]: a
/// const shared by the button builder (`view::filter::filter_toolbar`) and this module's headless
/// tests, so a future rename is a test failure instead of a silent break. No existing `m2-*` key is
/// renamed or removed; the control lives in the always-mounted filter toolbar beside its text and
/// image siblings.
pub(in crate::view) const CAPTURE_FILES_KEY: &str = "m2-capture-files";
/// Whether the write-action bar is mounted. Released `BulkBar.svelte:29` mounts only when
/// `selectedCount > 0`; the Rune preview also needs the bar while a detail is open, because its
/// single-row Copy/Favorite/Delete/Restore callbacks live there. Idle windows render an empty
/// placeholder so the root key set stays stable and the list reclaims the full 40pt height.
pub(in crate::view) fn action_bar_visible(state: &State) -> bool {
    !state.selected_ids().is_empty() || (state.detail_open && state.detail.is_some())
}

/// Write-action bar, mirroring the released app's BulkBar (`BulkBar.svelte:29-64`): mounted only
/// while rows are selected (or a detail needs its single-row actions). It uses the released
/// `input-bg` surface, top border, 8/14 padding, 30pt buttons and a trailing deselect control.
/// Preview/debug-only controls (Switch DB / Capture / Delete forever / Empty recycle bin) live in
/// the filter toolbar instead, so they never occupy the idle main area.
fn action_bar_controls(state: &State, palette: Palette) -> El {
    let has_selection = !state.selected_ids().is_empty();
    row()
        .key("m2-actions")
        .w_full()
        // BulkBar.svelte: padding 8px 14px + 30px buttons => 46pt high, not the old 40pt bar.
        .h(46.0)
        .px(14.0)
        .py(8.0)
        .gap(6.0)
        .center_y()
        .fill(palette.input_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
        .child(
            text(format!(
                "{} {}",
                state.selected_ids().len(),
                state.t("storage.selected")
            ))
            .key("m2-db")
            .font(type_::LABEL)
            .color(palette.text_secondary)
            .shrink_by(0.0)
            .truncate(),
        )
        .child(action_button(
            "m2-copy",
            state.t("card.copy"),
            palette,
            move |state, tx| {
                if !has_selection {
                    // Single-row path matches Enter / Ctrl+Shift+C: copy the open detail's text.
                    if let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) {
                        tx.copy_then(text, |_: &mut State, _, _| {});
                    }
                } else {
                    state.copy_selected_ids(tx);
                }
            },
        ))
        .child(action_button(
            "m2-favorite",
            state.t("card.favorite"),
            palette,
            move |state, _| {
                if !has_selection {
                    let result = state.toggle_favorite_selected();
                    state.report(result);
                } else {
                    state.toggle_favorite_selected_ids();
                }
            },
        ))
        .child(action_button(
            "m2-delete",
            state.t("card.delete"),
            palette,
            move |state, _| {
                if !has_selection {
                    let result = state.delete_selected();
                    state.report(result);
                } else {
                    state.delete_selected_ids();
                }
            },
        ))
        .child(action_button(
            "m2-restore",
            state.t("card.restore"),
            palette,
            move |state, _| {
                if !has_selection {
                    let result = state.restore_selected();
                    state.report(result);
                } else {
                    state.restore_selected_ids();
                }
            },
        ))
        // F59 GUI export entry. Rune has no save-file dialog, so the output stays the fixed default
        // `<preview data root>/export.<suffix>` (ADR-06: preview store only). The adjacent
        // `m2-export-format` button is the honest selector: clicking Export never silently changes
        // the format. JSON with no active preset keeps the exact `crate::run_export` path (plus its
        // `<stem>.stats.json` sidecar); CSV/TXT and any filtered JSON call the same core-backed
        // writers the CLI uses. `m2-export-favorites` / `m2-export-week` are session-only filter
        // presets; the selected format, filter and path are reported through `last_action` and the
        // status bar's stable `m1-status-export` line.
        // F59 GUI export filter presets. All are independent, session-only selectors of the exact
        // flags the CLI exposes (`--favorite`, `--kind`, `--from`/`--to`), so the Export button
        // never claims to filter when it does not. `secondary_button` is elastic
        // (min_w(0)/shrink/truncate), keeping every control on-window at 520/730; keys are new and
        // stable (`m2-export-kind`, `m2-export-range`), no existing key is renamed.
        // Rune has no date picker or dropdown: `m2-export-kind` cycles All/text/link/image/file and
        // `m2-export-range` cycles real relative UTC windows (Any/Today/Last 7/Last 30 days); the
        // dedicated `m2-export-week` toggle keeps its original Press-on/Press-off semantics. Full
        // ISO date ranges remain CLI-only and are never faked as a date input.
        .child(secondary_button(
            "m2-export-favorites",
            if export_filter_preset().favorite_only {
                "Favorites only: on"
            } else {
                "Favorites only"
            },
            palette,
            |state, _| {
                let preset = export_filter_preset().toggle_favorites();
                set_export_filter_preset(preset);
                state.last_action =
                    Some(format!("Export filter: {}", export_filter_caption(preset)));
            },
        ))
        .child(secondary_button(
            "m2-export-week",
            if export_filter_preset().this_week() {
                "This week: on"
            } else {
                "This week"
            },
            palette,
            |state, _| {
                let preset = export_filter_preset().toggle_this_week();
                set_export_filter_preset(preset);
                state.last_action =
                    Some(format!("Export filter: {}", export_filter_caption(preset)));
            },
        ))
        .child(secondary_button(
            "m2-export-kind",
            &format!("Kind: {}", export_filter_preset().kind.label()),
            palette,
            |state, _| {
                let preset = export_filter_preset().cycle_kind();
                set_export_filter_preset(preset);
                state.last_action =
                    Some(format!("Export filter: {}", export_filter_caption(preset)));
            },
        ))
        .child(secondary_button(
            "m2-export-range",
            &format!("Range: {}", export_filter_preset().range.label()),
            palette,
            |state, _| {
                let preset = export_filter_preset().cycle_range();
                set_export_filter_preset(preset);
                state.last_action =
                    Some(format!("Export filter: {}", export_filter_caption(preset)));
            },
        ))
        .child(action_button(
            "m2-export-format",
            &format!("Format: {}", export_format().label()),
            palette,
            move |state, _| {
                let format = cycle_export_format();
                state.last_action = Some(format!(
                    "Export format: {} (click Export to write <preview data root>/export.{})",
                    format.label(),
                    format.extension()
                ));
            },
        ))
        .child(action_button(
            "m2-export",
            state.t("storage.exportLabel"),
            palette,
            move |state, _| {
                let root = std::path::PathBuf::from(state.data_root.as_str());
                let format = export_format();
                let out_path = root.join(export_output_file_name(format));
                let preset = export_filter_preset();
                let (from_draft, to_draft) = export_date_drafts();
                // Explicit valid dates override the preset; empty drafts fall back to it; a
                // malformed value or from > to aborts the export with an honest status message
                // instead of crashing or silently exporting the wrong range.
                let (from_ms, to_ms) =
                    match resolve_export_bounds(preset, &from_draft, &to_draft, now_ms()) {
                        Ok(bounds) => bounds,
                        Err(error) => {
                            state.last_action = Some(format!("Export cancelled: {error}"));
                            return;
                        }
                    };
                let kind_token = preset.kind.cli_token();
                // Only the exact no-filter JSON path keeps `run_export`'s `<stem>.stats.json`
                // sidecar byte-for-byte; any active preset (or non-JSON format) uses the shared
                // filtered writers with the same `(favorite, kind, from, to)` tuple the CLI passes.
                // All three writers accept `kind` (JSON/CSV/TXT), so every selector is honoured.
                let result = match format {
                    ExportFormat::Json if !preset.active() => crate::run_export(&root, &out_path),
                    ExportFormat::Json => crate::cli::run_export_json_filtered(
                        &root,
                        &out_path,
                        preset.favorite_only,
                        kind_token,
                        from_ms,
                        to_ms,
                    ),
                    ExportFormat::Csv => crate::cli::run_export_csv(
                        &root,
                        &out_path,
                        preset.favorite_only,
                        kind_token,
                        from_ms,
                        to_ms,
                    ),
                    ExportFormat::Text => crate::cli::run_export_text(
                        &root,
                        &out_path,
                        preset.favorite_only,
                        kind_token,
                        from_ms,
                        to_ms,
                    ),
                };
                match result {
                    Ok(()) => {
                        let range = export_date_bounds_caption((from_ms, to_ms))
                            .map(|caption| format!(" ({caption})"))
                            .unwrap_or_default();
                        state.last_action = Some(format!(
                            "Exported {} ({}){} to {}",
                            format.label(),
                            export_filter_caption(preset),
                            range,
                            out_path.display()
                        ))
                    }
                    Err(error) => state.report(Err(error)),
                }
            },
        ))
        // F27 destructive actions live only in the filter toolbar now (agent-283 migration):
        // mounting them here too would duplicate `m2-delete-forever` / `m2-empty-recycle` keys
        // in one frame and trigger Rune duplicate-key warnings. The callbacks are unchanged there,
        // so the Recycle view keeps both hard-delete actions reachable.
        .child(el().key("m2-spacer").grow(1.0))
        // Released BulkBar's trailing X: clear the selection without touching the open detail.
        .child(
            row()
                .key("m2-deselect")
                .role("button")
                // "Deselect all" has no exact Rune preview dictionary arm yet; unreleased key.
                .label("Deselect all")
                .h(30.0)
                .px(8.0)
                .center()
                .radius(6.0)
                .border(1.0, palette.border_color)
                .hover_fill(palette.hover_bg)
                .on_press(|state: &mut State| state.clear_selected_ids())
                .focusable(true)
                .child(text("×").font(type_::TITLE).color(palette.text_muted)),
        )
}

/// Write-action bar shell: the primary control row plus the F59 arbitrary-date input row stacked
/// vertically. Stacking keeps every control on-window at the 520pt fixture and 730pt native
/// minimum (a single 520pt row with two extra inputs would overflow); the bar grows from 46pt to
/// ~80pt only while mounted, matching the released app's multi-row bulk bar philosophy.
pub(in crate::view) fn action_bar(state: &State, palette: Palette) -> El {
    if !action_bar_visible(state) {
        return el().key("m2-actions-hidden");
    }
    col()
        .key("m2-actions")
        .w_full()
        .px(14.0)
        .py(6.0)
        .gap(4.0)
        .fill(palette.input_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
        .child(action_bar_controls(state, palette).key("m2-actions-controls"))
        .child(export_date_inputs(state, palette))
}
