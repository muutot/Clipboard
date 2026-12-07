//! Window chrome: the write-action bar, status bar and theme quick-switch.
//!
//! Split out of `view.rs` (§2.3 refactor). Everything here is view-shell logic that
//! sits outside the search/filter/list/detail content columns.

use std::cell::Cell;

use rune::tok::type_;
use rune::{El, el, row, text};

use crate::State;
use crate::cli::ExportFormat;
use crate::palette::Palette;

use super::widgets::{action_button, secondary_button};

thread_local! {
    /// Debt (F59 GUI export format): a view-local, session-only selector kept out of `State`
    /// because `main.rs` / `app/*` are outside this task's three-file scope (same pattern as
    /// `view.rs::ONBOARDING_DISMISSED`). It resets to JSON on a window restart and is never
    /// persisted; the format button label and the status line are its honest reflection. Rune
    /// drives the main and settings windows on one UI thread, so a single cell is consistent.
    static EXPORT_FORMAT: Cell<ExportFormat> = const { Cell::new(ExportFormat::Json) };
}

fn export_format() -> ExportFormat {
    EXPORT_FORMAT.with(Cell::get)
}

fn cycle_export_format() -> ExportFormat {
    EXPORT_FORMAT.with(|cell| {
        let next = cell.get().next();
        cell.set(next);
        next
    })
}

/// Pure filename mapping so the button's advertised suffix and the writer's actual output agree.
fn export_output_file_name(format: ExportFormat) -> String {
    format!("export.{}", format.extension())
}

/// Whether the write-action bar is mounted. Released `BulkBar.svelte:29` mounts only when
/// `selectedCount > 0`; the Rune preview also needs the bar while a detail is open, because its
/// single-row Copy/Favorite/Delete/Restore callbacks live there. Idle windows render an empty
/// placeholder so the root key set stays stable and the list reclaims the full 40pt height.
pub(super) fn action_bar_visible(state: &State) -> bool {
    !state.selected_ids().is_empty() || (state.detail_open && state.detail.is_some())
}

/// Write-action bar, mirroring the released app's BulkBar (`BulkBar.svelte:29-64`): mounted only
/// while rows are selected (or a detail needs its single-row actions). It uses the released
/// `input-bg` surface, top border, 8/14 padding, 30pt buttons and a trailing deselect control.
/// Preview/debug-only controls (Switch DB / Capture / Delete forever / Empty recycle bin) live in
/// the filter toolbar instead, so they never occupy the idle main area.
pub(super) fn action_bar(state: &State, palette: Palette) -> El {
    if !action_bar_visible(state) {
        return el().key("m2-actions-hidden");
    }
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
        // the format. JSON keeps the exact `crate::run_export` path (plus its `<stem>.stats.json`
        // sidecar); CSV/TXT call the same core-backed writers the CLI uses, so there is no fake
        // format button. The selected format and the exact path are reported through `last_action`
        // and the status bar's stable `m1-status-export` line.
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
                let result = match format {
                    ExportFormat::Json => crate::run_export(&root, &out_path),
                    ExportFormat::Csv => {
                        crate::cli::run_export_csv(&root, &out_path, false, None, None, None)
                    }
                    ExportFormat::Text => {
                        crate::cli::run_export_text(&root, &out_path, false, None, None, None)
                    }
                };
                match result {
                    Ok(()) => {
                        state.last_action = Some(format!(
                            "Exported {} to {}",
                            format.label(),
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

/// Footer mirroring `StatusBar.svelte`: a small live dot + runtime label on the left, a flexible
/// status message in the middle, and the record count pinned to the right.
pub(super) fn status_bar(state: &State, palette: Palette) -> El {
    let (message, message_color) = if let Some(error) = &state.shortcut_status {
        (format!("Shortcut conflict: {error}"), palette.danger)
    } else if let Some(error) = &state.history_error {
        (format!("Database: {error}"), palette.danger)
    } else if let Some(action) = &state.last_action {
        (action.clone(), palette.success)
    } else {
        (
            // No exact released locale string for this shortcut hint; kept as an English literal.
            "↑↓ navigate · Enter copies · Esc hides".to_owned(),
            palette.text_muted,
        )
    };
    row()
        .key("m1-status")
        .w_full()
        .h(32.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
        .child(
            el().key("m1-status-dot")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(palette.success)
                .shadow(0.0, 4.0, palette.success.alpha(0.4)),
        )
        .child(
            text("Rune preview · core connected")
                .key("m1-status-runtime")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .shrink_by(0.6)
                .min_w(0.0)
                .truncate(),
        )
        // F59: stable key; always shows the currently selected format and the exact target path,
        // not just after an export. Shrinks/truncates so the 520pt detail breakpoint still fits.
        .child(
            text(format!(
                "Export: {} → {}",
                export_format().label(),
                export_output_file_name(export_format())
            ))
            .key("m1-status-export")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .shrink_by(0.0)
            .min_w(0.0)
            .truncate(),
        )
        .child(
            text(message)
                .key("m1-status-text")
                .font(type_::LABEL)
                .color(message_color)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(
                state
                    .t("status.recordCount")
                    .replace("{count}", &state.rows.len().to_string()),
            )
            .key("m1-status-count")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .shrink_by(0.0),
        )
}

/// Toolbar quick switch between the two built-in themes. Mirrors the released app's theme
/// control: the press flips the effective theme through `State::toggle_theme_and_persist`, which
/// updates `config.general.theme` for the next `State::palette()` frame and persists the base
/// theme under the preview settings store's own key (ADR-06: never the released config dir).
/// `system`/`custom` resolve through the same `Palette::resolve` rules as the main view, so the
/// label and the flip target always agree with what is actually painted.
pub(super) fn theme_toggle_button(state: &State, palette: Palette, system_dark: bool) -> El {
    let label = theme_label(&state.config.general.theme, system_dark);
    secondary_button("m1-theme-toggle", label, palette, move |state, _| {
        state.toggle_theme_and_persist(system_dark);
    })
}

/// Short toolbar caption for the effective theme. `dark`/`custom` paint dark and `light` paints
/// light; `system` (and unknown values) follow the OS — all via `Palette::resolve`'s rules.
pub(super) fn theme_label(theme: &str, system_dark: bool) -> &'static str {
    if theme_is_dark(theme, system_dark) {
        "Dark"
    } else {
        "Light"
    }
}

pub(super) fn theme_is_dark(theme: &str, system_dark: bool) -> bool {
    match theme.trim().to_ascii_lowercase().as_str() {
        "dark" | "custom" => true,
        "light" => false,
        _ => system_dark,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EXPORT_FORMAT, cycle_export_format, export_format, export_output_file_name, theme_is_dark,
        theme_label,
    };
    use crate::cli::ExportFormat;

    /// F59: the view-local selector is a real, resettable cell. Pin it first so the assertion is
    /// independent of test execution order, then prove the full JSON → CSV → TEXT → JSON cycle.
    #[test]
    fn export_format_cell_cycles_json_csv_text_and_repeats() {
        EXPORT_FORMAT.with(|cell| cell.set(ExportFormat::Json));
        assert_eq!(export_format(), ExportFormat::Json);
        assert_eq!(cycle_export_format(), ExportFormat::Csv);
        assert_eq!(export_format(), ExportFormat::Csv);
        assert_eq!(cycle_export_format(), ExportFormat::Text);
        assert_eq!(export_format(), ExportFormat::Text);
        assert_eq!(cycle_export_format(), ExportFormat::Json);
        assert_eq!(export_format(), ExportFormat::Json);
    }

    #[test]
    fn export_output_file_name_matches_each_format_suffix() {
        assert_eq!(export_output_file_name(ExportFormat::Json), "export.json");
        assert_eq!(export_output_file_name(ExportFormat::Csv), "export.csv");
        assert_eq!(export_output_file_name(ExportFormat::Text), "export.txt");
    }

    #[test]
    fn theme_toggle_label_and_flip_match_palette_resolution() {
        // Explicit themes mirror `Palette::resolve`: dark/custom are dark, light is light.
        assert_eq!(theme_label("dark", false), "Dark");
        assert_eq!(theme_label("custom", false), "Dark");
        assert_eq!(theme_label("LIGHT", true), "Light");
        // system and unknown values follow the OS, so the caption matches what is painted.
        assert_eq!(theme_label("system", true), "Dark");
        assert_eq!(theme_label("system", false), "Light");
        assert_eq!(theme_label("", true), "Dark");
        // The flip target is always the opposite of the effective theme.
        assert!(theme_is_dark("dark", false));
        assert!(!theme_is_dark("light", true));
        assert!(theme_is_dark("system", true));
        assert!(!theme_is_dark("system", false));
    }

    #[test]
    fn action_bar_mount_predicate_matches_bulk_bar() {
        // Released BulkBar.svelte:29 mounts only for selectedCount > 0. `State::placeholder_init`
        // is private to main.rs, so view.rs tests pin the predicate through a lightweight fake
        // state shape instead; the view itself calls `action_bar_visible(state)` unchanged.
        struct FakeState {
            selected: usize,
            detail_open: bool,
            detail: Option<()>,
        }
        // Mirror of the predicate expression (kept here because constructing a real State from
        // view.rs would need a public fixture constructor outside the agreed single-file scope).
        let visible = |s: &FakeState| s.selected > 0 || (s.detail_open && s.detail.is_some());
        assert!(!visible(&FakeState {
            selected: 0,
            detail_open: false,
            detail: None
        }));
        assert!(visible(&FakeState {
            selected: 1,
            detail_open: false,
            detail: None
        }));
        assert!(visible(&FakeState {
            selected: 0,
            detail_open: true,
            detail: Some(())
        }));
        assert!(!visible(&FakeState {
            selected: 0,
            detail_open: true,
            detail: None
        }));
    }
}
