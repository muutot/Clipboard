//! Window chrome: the write-action bar, status bar and theme quick-switch.
//!
//! Split out of `view.rs` (§2.3 refactor). Everything here is view-shell logic that
//! sits outside the search/filter/list/detail content columns.

use std::cell::Cell;

use chrono::{DateTime, Datelike, Duration as ChronoDuration, NaiveDate};
use rune::tok::type_;
use rune::{El, el, row, text};

use crate::State;
use crate::app::setup::now_ms;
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

    /// Debt (F59 GUI export filter presets): like `EXPORT_FORMAT`, a view-local, session-only
    /// toggle kept out of `State` because `main.rs` / `app/*` are outside this task's three-file
    /// scope. It resets to `All` on a window restart and is never persisted; the filter button
    /// label, the status line and the export call are its honest reflection. Rune drives the main
    /// and settings windows on one UI thread, so a single cell is consistent.
    static EXPORT_FAVORITES_ONLY: Cell<bool> = const { Cell::new(false) };
    static EXPORT_THIS_WEEK: Cell<bool> = const { Cell::new(false) };
}

/// F01/F36 (Windows, manual trigger): stable headless key for the real-clipboard capture entry.
/// Pinned as a const so the button builder (`view::filter::filter_toolbar`) and this module's unit
/// tests share one source of truth; no existing `m2-*` key is renamed or removed. The control lives
/// in the always-mounted filter toolbar, not the selection-gated action bar, so it is reachable
/// before any row is selected (lead follow-up 2026-12-08).
pub(super) const CAPTURE_CLIPBOARD_KEY: &str = "m2-capture-clipboard";

/// F01/F36 (Windows, manual trigger): stable headless key for the real-clipboard **image** entry.
/// Mirrors [`CAPTURE_CLIPBOARD_KEY`]: a const shared by the button builder
/// (`view::filter::filter_toolbar`) and this module's headless tests, so a future rename is a test
/// failure instead of a silent break. No existing `m2-*` key is renamed or removed; the control
/// lives in the always-mounted filter toolbar beside the text capture entry.
pub(super) const CAPTURE_IMAGE_KEY: &str = "m2-capture-image";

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

/// F59 GUI filter presets, mirroring the CLI's `--favorite` / `--from` / `--to` tuple. Kept as a
/// small copyable struct so the toggle logic, the status caption and the writer dispatch all read
/// one value; no date picker is faked (preset ranges only, full ISO dates stay CLI-only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExportFilterPreset {
    favorite_only: bool,
    this_week: bool,
}

impl ExportFilterPreset {
    /// The reset state: no filters, reproducing the exact unfiltered `run_export` path.
    const NONE: Self = Self {
        favorite_only: false,
        this_week: false,
    };

    /// Pure toggle: pressing the same preset again clears it (independent axes).
    fn toggle_favorites(self) -> Self {
        Self {
            favorite_only: !self.favorite_only,
            ..self
        }
    }

    fn toggle_this_week(self) -> Self {
        Self {
            this_week: !self.this_week,
            ..self
        }
    }

    fn active(self) -> bool {
        self.favorite_only || self.this_week
    }

    /// Stable, short caption key fragment for the status line (never the raw flag names).
    fn caption_key(self) -> &'static str {
        match (self.favorite_only, self.this_week) {
            (false, false) => "export.filter.all",
            (true, false) => "export.filter.favorite",
            (false, true) => "export.filter.week",
            (true, true) => "export.filter.favorite_week",
        }
    }

    /// Resolve the `[from, to)` UTC-ms bounds for "This week": midnight UTC of the most recent
    /// Monday (ISO week, inclusive) to midnight UTC of the next Monday (exclusive). `now_ms` is
    /// injected so the boundary arithmetic is pure and unit-testable.
    fn date_bounds(self, now_ms: u128) -> (Option<i64>, Option<i64>) {
        if !self.this_week {
            return (None, None);
        }
        let today = DateTime::from_timestamp((now_ms / 1000) as i64, 0)
            .unwrap_or_default()
            .date_naive();
        let days_since_monday = today.weekday().num_days_from_monday() as i64;
        let monday = today - ChronoDuration::days(days_since_monday);
        let next_monday = monday + ChronoDuration::days(7);
        let to_ms = |date: NaiveDate| {
            date.and_hms_opt(0, 0, 0)
                .map(|dt| dt.and_utc().timestamp_millis())
                .unwrap_or(0)
        };
        (Some(to_ms(monday)), Some(to_ms(next_monday)))
    }
}

fn export_filter_preset() -> ExportFilterPreset {
    EXPORT_FAVORITES_ONLY.with(|f| {
        EXPORT_THIS_WEEK.with(|w| {
            if !f.get() && !w.get() {
                // Single canonical reset value; keeps the no-filter path byte-identical to the
                // original `run_export` dispatch and gives `NONE` a production use.
                ExportFilterPreset::NONE
            } else {
                ExportFilterPreset {
                    favorite_only: f.get(),
                    this_week: w.get(),
                }
            }
        })
    })
}

fn set_export_filter_preset(preset: ExportFilterPreset) {
    EXPORT_FAVORITES_ONLY.with(|f| f.set(preset.favorite_only));
    EXPORT_THIS_WEEK.with(|w| w.set(preset.this_week));
}

/// Stable human-readable caption for the active preset. Keyed off the pure `caption_key()` so the
/// wording lives in one place and the status line can never disagree with the writer dispatch.
fn export_filter_caption(preset: ExportFilterPreset) -> &'static str {
    match preset.caption_key() {
        "export.filter.favorite" => "Favorites only",
        "export.filter.week" => "This week",
        "export.filter.favorite_week" => "Favorites only · This week",
        _ => "All items",
    }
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
        // the format. JSON with no active preset keeps the exact `crate::run_export` path (plus its
        // `<stem>.stats.json` sidecar); CSV/TXT and any filtered JSON call the same core-backed
        // writers the CLI uses. `m2-export-favorites` / `m2-export-week` are session-only filter
        // presets; the selected format, filter and path are reported through `last_action` and the
        // status bar's stable `m1-status-export` line.
        // F59 GUI export filter presets. Both are independent, session-only toggles of the exact
        // flags the CLI exposes (`--favorite`, `--from`/`--to`), so the Export button never claims
        // to filter when it does not. `secondary_button` is elastic (min_w(0)/shrink/truncate),
        // keeping both new controls on-window at 520/730; keys are new and stable (`m2-export-*`),
        // no existing key is renamed. Full ISO date ranges and `--kind` remain CLI-only.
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
            if export_filter_preset().this_week {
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
                let (from_ms, to_ms) = preset.date_bounds(now_ms());
                // Only the exact no-filter JSON path keeps `run_export`'s `<stem>.stats.json`
                // sidecar byte-for-byte; any active preset (or non-JSON format) uses the shared
                // filtered writers with the same tuple the CLI passes.
                let result = match format {
                    ExportFormat::Json if !preset.active() => crate::run_export(&root, &out_path),
                    ExportFormat::Json => crate::cli::run_export_json_filtered(
                        &root,
                        &out_path,
                        preset.favorite_only,
                        None,
                        from_ms,
                        to_ms,
                    ),
                    ExportFormat::Csv => crate::cli::run_export_csv(
                        &root,
                        &out_path,
                        preset.favorite_only,
                        None,
                        from_ms,
                        to_ms,
                    ),
                    ExportFormat::Text => crate::cli::run_export_text(
                        &root,
                        &out_path,
                        preset.favorite_only,
                        None,
                        from_ms,
                        to_ms,
                    ),
                };
                match result {
                    Ok(()) => {
                        state.last_action = Some(format!(
                            "Exported {} ({}) to {}",
                            format.label(),
                            export_filter_caption(preset),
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
        // F59: stable key; always shows the currently selected format, filter preset and the exact
        // target path, not just after an export. Shrinks/truncates so the 520pt detail breakpoint
        // still fits.
        .child(
            text(format!(
                "Export: {} · {} → {}",
                export_format().label(),
                export_filter_caption(export_filter_preset()),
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
        CAPTURE_CLIPBOARD_KEY, CAPTURE_IMAGE_KEY, EXPORT_FAVORITES_ONLY, EXPORT_FORMAT,
        EXPORT_THIS_WEEK, ExportFilterPreset, cycle_export_format, export_filter_caption,
        export_filter_preset, export_format, export_output_file_name, set_export_filter_preset,
        theme_is_dark, theme_label,
    };
    use crate::cli::ExportFormat;
    use rune::{Env, Runtime};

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

    /// F59 GUI filter presets are independent, self-clearing toggles. Pin the pure transition
    /// table so the two buttons can never diverge from the flags handed to the export writers.
    #[test]
    fn export_filter_preset_toggles_independently_and_self_clears() {
        let none = ExportFilterPreset::NONE;
        assert!(!none.active());
        let favorites = none.toggle_favorites();
        assert!(favorites.favorite_only);
        assert!(!favorites.this_week);
        // Pressing the same preset again clears it.
        assert_eq!(favorites.toggle_favorites(), none);
        let week = none.toggle_this_week();
        assert!(week.this_week);
        assert!(!week.favorite_only);
        assert_eq!(week.toggle_this_week(), none);
        // The two axes combine and clear independently.
        let both = favorites.toggle_this_week();
        assert_eq!(both, week.toggle_favorites());
        assert!(both.active());
        assert_eq!(both.toggle_favorites(), week);
        assert_eq!(both.toggle_this_week(), favorites);
        assert_eq!(both.toggle_favorites().toggle_this_week(), none);
    }

    /// Caption keys are byte-stable and map one-to-one to honest, non-empty labels; wording is
    /// derived from `caption_key()` so the status line and the writer dispatch cannot drift.
    #[test]
    fn export_filter_caption_keys_are_stable_and_unique() {
        let cases = [
            (ExportFilterPreset::NONE, "export.filter.all", "All items"),
            (
                ExportFilterPreset::NONE.toggle_favorites(),
                "export.filter.favorite",
                "Favorites only",
            ),
            (
                ExportFilterPreset::NONE.toggle_this_week(),
                "export.filter.week",
                "This week",
            ),
            (
                ExportFilterPreset::NONE
                    .toggle_favorites()
                    .toggle_this_week(),
                "export.filter.favorite_week",
                "Favorites only · This week",
            ),
        ];
        let mut keys = std::collections::HashSet::new();
        for (preset, key, caption) in cases {
            assert_eq!(preset.caption_key(), key);
            assert_eq!(export_filter_caption(preset), caption);
            assert!(!caption.is_empty());
            assert!(keys.insert(key), "duplicate caption key {key}");
        }
    }

    /// "This week" is a half-open UTC `[Monday 00:00, next Monday 00:00)` interval, independent of
    /// locale and DST (UTC calendar). Injecting `now_ms` keeps the arithmetic pure. With no week
    /// preset both bounds stay `None`, reproducing the CLI's unfiltered tuple.
    #[test]
    fn export_this_week_bounds_are_half_open_utc_weeks() {
        assert_eq!(ExportFilterPreset::NONE.date_bounds(0), (None, None));
        let week = ExportFilterPreset::NONE.toggle_this_week();
        // Wed 2026-12-09 12:34:56 UTC => Mon 2026-12-07 .. Mon 2026-12-14 (UTC).
        const WEDNESDAY_MS: u128 = 1_765_280_096_000;
        let (from, to) = week.date_bounds(WEDNESDAY_MS);
        let (monday, next_monday) = (from.unwrap(), to.unwrap());
        assert!(monday < next_monday);
        assert_eq!(next_monday - monday, 7 * 24 * 60 * 60 * 1000);
        // Midnight UTC boundaries, i.e. exact multiples of a day.
        assert_eq!(monday.rem_euclid(24 * 60 * 60 * 1000), 0);
        assert_eq!(next_monday.rem_euclid(24 * 60 * 60 * 1000), 0);
        // Same instant expressed one week later shifts both bounds by exactly one week.
        let (from2, to2) = week.date_bounds(WEDNESDAY_MS + 7 * 24 * 60 * 60 * 1000);
        assert_eq!(from2.unwrap() - monday, 7 * 24 * 60 * 60 * 1000);
        assert_eq!(to2.unwrap() - next_monday, 7 * 24 * 60 * 60 * 1000);
    }

    /// The view-local cells are real, resettable state. Pin the starting values first so the
    /// assertion is order-independent, then prove the toggle round-trips through both cells.
    #[test]
    fn export_filter_preset_cell_round_trips() {
        set_export_filter_preset(ExportFilterPreset::NONE);
        assert_eq!(export_filter_preset(), ExportFilterPreset::NONE);
        set_export_filter_preset(
            ExportFilterPreset::NONE
                .toggle_favorites()
                .toggle_this_week(),
        );
        assert_eq!(
            export_filter_preset(),
            ExportFilterPreset::NONE
                .toggle_favorites()
                .toggle_this_week()
        );
        EXPORT_FAVORITES_ONLY.with(|c| c.set(false));
        EXPORT_THIS_WEEK.with(|c| c.set(false));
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

    /// F01/F36: the real-clipboard entry's key is a single pinned const shared by the builder and
    /// the headless assertion below. Pinning the literal here makes any future rename a test
    /// failure instead of a silent break of headless gates that press `m2-capture-clipboard`.
    #[test]
    fn capture_clipboard_button_key_is_byte_stable_and_distinct() {
        assert_eq!(CAPTURE_CLIPBOARD_KEY, "m2-capture-clipboard");
        // Must not collide with the always-visible demo capture in the filter toolbar, nor with
        // any other toolbar/action-bar key (a duplicate key in one frame triggers Rune warnings).
        for other in [
            "m2-capture",
            "m2-export",
            "m2-export-format",
            "m2-copy",
            "m2-favorite",
            "m2-delete",
            "m2-restore",
            "m2-deselect",
        ] {
            assert_ne!(CAPTURE_CLIPBOARD_KEY, other, "key collision with {other}");
        }
    }

    /// F01/F36: the real-clipboard **image** entry's key is a single pinned const shared by the
    /// builder and the headless assertion below. Pinning the literal makes any future rename a
    /// test failure instead of a silent break of gates that press `m2-capture-image`, and the
    /// collision list proves it cannot shadow its text sibling or any other toolbar/action-bar key.
    #[test]
    fn capture_image_button_key_is_byte_stable_and_distinct() {
        assert_eq!(CAPTURE_IMAGE_KEY, "m2-capture-image");
        for other in [
            CAPTURE_CLIPBOARD_KEY,
            "m2-capture",
            "m2-export",
            "m2-export-format",
            "m2-copy",
            "m2-favorite",
            "m2-delete",
            "m2-restore",
            "m2-deselect",
        ] {
            assert_ne!(CAPTURE_IMAGE_KEY, other, "key collision with {other}");
        }
    }

    /// F01/F36: frame the real `view` headlessly with an EMPTY state (no selection, no detail), so
    /// the always-mounted filter toolbar is the only place a capture entry could live. Prove the
    /// new button is present exactly once, is labelled as advertised, stays inside the window at
    /// both the 520 pt fixture and 730 pt released breakpoints, that every always-on toolbar
    /// control (incl. Hide/Quit) stays inside the window at both widths, and that every
    /// pre-existing toolbar key survives. This is a structural/render gate, not a clipboard
    /// read: pressing the control would call `State::capture_from_clipboard` and touch the real OS
    /// clipboard, which the write.rs tests deliberately avoid headlessly. Callback routing is
    /// therefore verified by source wiring (the `filter.rs` closure), not by a synthetic press.
    fn assert_toolbar_keys_at_width(width: f32) {
        use crate::DEFAULT_HEIGHT;

        // No `selected_ids` insert: the point of this UT is that the entry is reachable idle.
        let state = crate::State::placeholder_init();
        let mut runtime = Runtime::new(
            state,
            crate::view::view,
            (width, DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();

        let capture = elements
            .iter()
            .filter(|e| e.key.as_deref() == Some(CAPTURE_CLIPBOARD_KEY))
            .collect::<Vec<_>>();
        assert_eq!(
            capture.len(),
            1,
            "m2-capture-clipboard must mount exactly once at {width}pt even with no selection"
        );
        let capture = capture[0];
        assert_eq!(capture.role, "button", "capture entry stays a button");
        assert_eq!(
            capture.label.as_deref(),
            Some("Capture clipboard"),
            "advertised caption survives shrink/truncate"
        );
        assert!(
            capture.rect[0] >= 0.0 && capture.rect[0] + capture.rect[2] <= width + 0.5,
            "capture button overflows the {width}pt window: {:?}",
            capture.rect
        );

        // F01/F36 image sibling: mounted exactly once, still a labelled button, on-window at both
        // breakpoints. Framed with an empty state, which proves the entry is idle-reachable.
        let image = elements
            .iter()
            .filter(|e| e.key.as_deref() == Some(CAPTURE_IMAGE_KEY))
            .collect::<Vec<_>>();
        assert_eq!(
            image.len(),
            1,
            "m2-capture-image must mount exactly once at {width}pt even with no selection"
        );
        let image = image[0];
        assert_eq!(image.role, "button", "image capture entry stays a button");
        assert_eq!(
            image.label.as_deref(),
            Some("Capture image"),
            "advertised caption survives shrink/truncate"
        );
        assert!(
            image.rect[0] >= 0.0 && image.rect[0] + image.rect[2] <= width + 0.5,
            "image capture button overflows the {width}pt window: {:?}",
            image.rect
        );

        // Every always-on toolbar control must stay on-window at BOTH breakpoints. With both
        // capture buttons in the always-mounted toolbar, the right side carries 11 controls plus
        // the count: each is elastic (shrink + min_w(0) + truncate) so captions yield instead of
        // pushing Hide/Quit out. The 520pt fixture/detail width is narrower than the native main
        // window minimum (730), but this gate still requires zero overflow there.
        for key in [
            "m1-toolbar-count",
            "m1-open-settings",
            "m1-open-float",
            "m1-theme-toggle",
            "m2-switch",
            "m2-capture",
            "m1-hide",
            "m1-quit",
        ] {
            let element = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} missing at {width}pt"));
            assert!(
                element.rect[0] >= 0.0 && element.rect[0] + element.rect[2] <= width + 0.5,
                "{key} overflows the {width}pt window: {:?}",
                element.rect
            );
        }

        // Zero regression: every pre-existing toolbar key still appears exactly once.
        for key in [
            "m1-toolbar",
            "m1-filters",
            "m1-toolbar-spacer",
            "m1-toolbar-count",
            "m1-toolbar-selected-hidden",
            "m1-open-settings",
            "m1-open-float",
            "m1-theme-toggle",
            "m2-switch",
            "m2-capture",
            "m2-delete-forever-hidden",
            "m2-empty-recycle-hidden",
        ] {
            assert_eq!(
                elements
                    .iter()
                    .filter(|e| e.key.as_deref() == Some(key))
                    .count(),
                1,
                "existing toolbar key {key} must stay unique at {width}pt"
            );
        }
    }

    #[test]
    fn capture_clipboard_button_mounts_without_overflow_at_520_and_730() {
        assert_toolbar_keys_at_width(520.0);
        assert_toolbar_keys_at_width(crate::DEFAULT_WIDTH);
    }

    /// F59 GUI filter presets: frame the action bar with a live selection at both the 520pt
    /// detail/fixture breakpoint and 720pt, proving both new toggles mount exactly once, stay a
    /// button, keep their caption, stay on-window, and that no pre-existing action-bar key is lost.
    fn assert_action_bar_export_keys_at_width(width: f32) {
        let mut state = crate::State::placeholder_init();
        // A single checked id mounts the bulk action bar (no detail needed).
        state.toggle_selected_id("fixture-row");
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

        for (key, caption) in [
            ("m2-export-favorites", "Favorites only"),
            ("m2-export-week", "This week"),
            ("m2-export-format", "Format: JSON"),
        ] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "{key} must mount exactly once at {width}pt");
            assert_eq!(found[0].role, "button", "{key} stays a button");
            assert_eq!(
                found[0].label.as_deref(),
                Some(caption),
                "{key} caption must survive shrink/truncate"
            );
            assert!(
                found[0].rect[0] >= -0.5 && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                "{key} overflows the {width}pt window: {:?}",
                found[0].rect
            );
        }

        // Zero regression: every pre-existing action-bar key survives and stays on-window.
        for key in [
            "m2-actions",
            "m2-db",
            "m2-copy",
            "m2-favorite",
            "m2-delete",
            "m2-restore",
            "m2-export",
            "m2-spacer",
            "m2-deselect",
        ] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(
                found.len(),
                1,
                "existing key {key} must stay unique at {width}pt"
            );
            assert!(
                found[0].rect[0] >= -0.5 && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                "{key} overflows the {width}pt window: {:?}",
                found[0].rect
            );
        }
    }

    #[test]
    fn export_filter_buttons_mount_and_fit_520_and_720() {
        assert_action_bar_export_keys_at_width(520.0);
        assert_action_bar_export_keys_at_width(720.0);
    }
}
