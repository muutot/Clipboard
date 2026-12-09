//! Export format, filter-preset and arbitrary-date state and controls.
//!
//! Mechanically split out of `chrome.rs` (single-file <=800-line refactor). Every body is copied
//! verbatim; only visibility changed so the root `chrome` module can re-export the symbols.

use std::cell::{Cell, RefCell};

use chrono::{DateTime, Datelike, Duration as ChronoDuration, NaiveDate};
use rune::tok::type_;
use rune::{El, edit_access, row, text_input};

use crate::State;
use crate::cli::ExportFormat;
use crate::palette::Palette;

thread_local! {
    /// Debt (F59 GUI export format): a view-local, session-only selector kept out of `State`
    /// because `main.rs` / `app/*` are outside this task's three-file scope (same pattern as
    /// `view.rs::ONBOARDING_DISMISSED`). It resets to JSON on a window restart and is never
    /// persisted; the format button label and the status line are its honest reflection. Rune
    /// drives the main and settings windows on one UI thread, so a single cell is consistent.
    pub(in crate::view) static EXPORT_FORMAT: Cell<ExportFormat> = const { Cell::new(ExportFormat::Json) };

    /// Debt (F59 GUI export filter presets): like `EXPORT_FORMAT`, a view-local, session-only
    /// toggle kept out of `State` because `main.rs` / `app/*` are outside this task's three-file
    /// scope. It resets to `All` on a window restart and is never persisted; the filter button
    /// label, the status line and the export call are its honest reflection. Rune drives the main
    /// and settings windows on one UI thread, so a single cell is consistent.
    pub(in crate::view) static EXPORT_FAVORITES_ONLY: Cell<bool> = const { Cell::new(false) };

    /// Debt (F59 follow-up): session-only export kind selector, mirroring the CLI's `--kind
    /// text|link|image|file`. Resets to `All` on restart and is never persisted. Rune has no
    /// dropdown/select widget, so a cycle button (`m2-export-kind`) is the honest control.
    pub(in crate::view) static EXPORT_KIND: Cell<ExportKind> = const { Cell::new(ExportKind::All) };

    /// Debt (F59 follow-up): session-only relative date preset, mirroring the CLI's `--from/--to`
    /// with real, injectable UTC half-open bounds. Rune has no date picker, so only fixed relative
    /// presets are offered (never a fake date input); full ISO dates stay CLI-only.
    pub(in crate::view) static EXPORT_RANGE: Cell<ExportRange> = const { Cell::new(ExportRange::Any) };

    /// F59 GUI arbitrary-date export: authoritative draft strings for the From/To text inputs.
    /// Kept view-local and session-only like `EXPORT_KIND` (out of `State`, which would need
    /// `main.rs` changes beyond the original scope). Rune's `text_input.on_edit` must bind a
    /// State-owned `TextEdit`, so `State::export_from_edit`/`export_to_edit` are the typing carriers
    /// and every input change mirrors its text here through `on_input_change`; Export reads these
    /// drafts, never the transient element. This is a plain text input, NOT a calendar widget. Both
    /// reset to empty on a window restart and are never persisted. Main and settings share one UI
    /// thread, so one cell per draft is consistent.
    pub(in crate::view) static EXPORT_FROM_DRAFT: RefCell<String> = const { RefCell::new(String::new()) };
    pub(in crate::view) static EXPORT_TO_DRAFT: RefCell<String> = const { RefCell::new(String::new()) };
}
pub(in crate::view) fn export_format() -> ExportFormat {
    EXPORT_FORMAT.with(Cell::get)
}

pub(in crate::view) fn cycle_export_format() -> ExportFormat {
    EXPORT_FORMAT.with(|cell| {
        let next = cell.get().next();
        cell.set(next);
        next
    })
}

/// Pure filename mapping so the button's advertised suffix and the writer's actual output agree.
pub(in crate::view) fn export_output_file_name(format: ExportFormat) -> String {
    format!("export.{}", format.extension())
}

/// CLI `--kind` filter values, mirrored as a cycle selector (Rune has no dropdown widget).
/// `All` maps to `None` (no kind clause); the four concrete values are the exact storage kinds
/// the CLI/core accept (`text|link|image|file`). Cycle order is stable and byte-pinned by a UT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::view) enum ExportKind {
    All,
    Text,
    Link,
    Image,
    File,
}

impl ExportKind {
    pub(in crate::view) const ALL: [Self; 5] =
        [Self::All, Self::Text, Self::Link, Self::Image, Self::File];

    pub(in crate::view) fn next(self) -> Self {
        Self::ALL
            .iter()
            .position(|kind| *kind == self)
            .map(|index| Self::ALL[(index + 1) % Self::ALL.len()])
            .unwrap_or(Self::All)
    }

    /// Short label for the cycle button and the status caption.
    pub(in crate::view) fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Text => "text",
            Self::Link => "link",
            Self::Image => "image",
            Self::File => "file",
        }
    }

    /// Exact `--kind` token the CLI/core expect, or `None` for the unfiltered path.
    pub(in crate::view) fn cli_token(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Text => Some("text"),
            Self::Link => Some("link"),
            Self::Image => Some("image"),
            Self::File => Some("file"),
        }
    }
}

/// Relative date presets that mirror the CLI's `--from/--to` with *real* UTC half-open bounds.
/// Rune has no date picker, so only fixed relative windows are offered — no fake date input and
/// no arbitrary ISO range (those stay CLI-only). Cycle order is stable and byte-pinned by a UT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::view) enum ExportRange {
    Any,
    Today,
    Last7Days,
    Last30Days,
    Week,
}

impl ExportRange {
    /// The cycle deliberately skips [`Self::Week`]: that preset is owned by the pre-existing
    /// `m2-export-week` toggle, so two buttons never claim "This week" at once.
    pub(in crate::view) const CYCLE: [Self; 4] =
        [Self::Any, Self::Today, Self::Last7Days, Self::Last30Days];

    pub(in crate::view) fn next(self) -> Self {
        // Pressing the range cycle while the dedicated week toggle is on clears it, so the two
        // controls stay consistent instead of fighting over one cell.
        if self == Self::Week {
            return Self::Today;
        }
        Self::CYCLE
            .iter()
            .position(|range| *range == self)
            .map(|index| Self::CYCLE[(index + 1) % Self::CYCLE.len()])
            .unwrap_or(Self::Any)
    }

    pub(in crate::view) fn label(self) -> &'static str {
        match self {
            Self::Any => "Any date",
            Self::Today => "Today",
            Self::Last7Days => "Last 7 days",
            Self::Last30Days => "Last 30 days",
            Self::Week => "This week",
        }
    }

    /// Resolve the half-open `[from, to)` UTC-ms window for this preset. `now_ms` is injected so
    /// the boundary arithmetic is pure and unit-testable.
    ///
    /// - `Any` → `(None, None)`, reproducing the CLI's unfiltered tuple.
    /// - `Week` → midnight UTC of the most recent Monday to the next Monday (ISO week).
    /// - `Today` / `LastNDays` → `[start_of_today - (n-1) days, start_of_today + 1 day)`, i.e.
    ///   whole UTC calendar days including today, so "Today" is exactly one day and "Last 7
    ///   days" covers today plus the six preceding days.
    pub(in crate::view) fn date_bounds(self, now_ms: u128) -> (Option<i64>, Option<i64>) {
        let day_ms: i64 = 24 * 60 * 60 * 1000;
        let start_of_today_ms = (now_ms / (day_ms as u128)) as i64 * day_ms;
        let midnight = |offset_days: i64| start_of_today_ms + offset_days * day_ms;
        match self {
            Self::Any => (None, None),
            Self::Today => (Some(midnight(0)), Some(midnight(1))),
            Self::Last7Days => (Some(midnight(-6)), Some(midnight(1))),
            Self::Last30Days => (Some(midnight(-29)), Some(midnight(1))),
            Self::Week => {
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
    }
}

/// F59 GUI filter presets, mirroring the CLI's `--favorite` / `--kind` / `--from` / `--to` tuple.
/// Kept as a small copyable struct so the toggle/cycle logic, the status caption and the writer
/// dispatch all read one value; no date picker is faked (relative presets only, full ISO dates
/// stay CLI-only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::view) struct ExportFilterPreset {
    pub(in crate::view) favorite_only: bool,
    pub(in crate::view) kind: ExportKind,
    pub(in crate::view) range: ExportRange,
}

impl ExportFilterPreset {
    /// The reset state: no filters, reproducing the exact unfiltered `run_export` path.
    pub(in crate::view) const NONE: Self = Self {
        favorite_only: false,
        kind: ExportKind::All,
        range: ExportRange::Any,
    };

    /// Pure toggle: pressing the same preset again clears it (favorites is an independent axis).
    pub(in crate::view) fn toggle_favorites(self) -> Self {
        Self {
            favorite_only: !self.favorite_only,
            ..self
        }
    }

    /// Legacy "This week" toggle: on sets the Week preset, off clears back to `Any`. Kept so the
    /// pre-existing `m2-export-week` button keeps its exact press-to-toggle semantics.
    pub(in crate::view) fn toggle_this_week(self) -> Self {
        Self {
            range: if self.range == ExportRange::Week {
                ExportRange::Any
            } else {
                ExportRange::Week
            },
            ..self
        }
    }

    pub(in crate::view) fn with_kind(self, kind: ExportKind) -> Self {
        Self { kind, ..self }
    }

    pub(in crate::view) fn cycle_kind(self) -> Self {
        self.with_kind(self.kind.next())
    }

    pub(in crate::view) fn with_range(self, range: ExportRange) -> Self {
        Self { range, ..self }
    }

    pub(in crate::view) fn cycle_range(self) -> Self {
        self.with_range(self.range.next())
    }

    /// Whether any CLI-backed filter is active (any of the four axes differs from its reset).
    pub(in crate::view) fn active(self) -> bool {
        self.favorite_only || self.kind != ExportKind::All || self.range != ExportRange::Any
    }

    pub(in crate::view) fn this_week(self) -> bool {
        self.range == ExportRange::Week
    }

    /// Stable, unique caption key fragment for the status line (never the raw flag names).
    /// Encodes favorite/kind/range axes into one stable key so the status line can never disagree
    /// with the writer dispatch.
    pub(in crate::view) fn caption_key(self) -> String {
        let fav = if self.favorite_only { "fav" } else { "all" };
        let kind = match self.kind {
            ExportKind::All => "all",
            ExportKind::Text => "text",
            ExportKind::Link => "link",
            ExportKind::Image => "image",
            ExportKind::File => "file",
        };
        let range = match self.range {
            ExportRange::Any => "any",
            ExportRange::Today => "today",
            ExportRange::Last7Days => "7d",
            ExportRange::Last30Days => "30d",
            ExportRange::Week => "week",
        };
        format!("export.filter.{fav}.{kind}.{range}")
    }

    /// Resolve the `[from, to)` UTC-ms bounds from the active range preset. `now_ms` is injected so
    /// the boundary arithmetic is pure and unit-testable.
    pub(in crate::view) fn date_bounds(self, now_ms: u128) -> (Option<i64>, Option<i64>) {
        self.range.date_bounds(now_ms)
    }
}

pub(in crate::view) fn export_filter_preset() -> ExportFilterPreset {
    let favorite_only = EXPORT_FAVORITES_ONLY.with(Cell::get);
    let kind = EXPORT_KIND.with(Cell::get);
    let range = EXPORT_RANGE.with(Cell::get);
    if !favorite_only && kind == ExportKind::All && range == ExportRange::Any {
        // Single canonical reset value; keeps the no-filter path byte-identical to the original
        // `run_export` dispatch and gives `NONE` a production use.
        ExportFilterPreset::NONE
    } else {
        ExportFilterPreset {
            favorite_only,
            kind,
            range,
        }
    }
}

pub(in crate::view) fn set_export_filter_preset(preset: ExportFilterPreset) {
    EXPORT_FAVORITES_ONLY.with(|f| f.set(preset.favorite_only));
    EXPORT_KIND.with(|k| k.set(preset.kind));
    EXPORT_RANGE.with(|r| r.set(preset.range));
}

/// F59 GUI arbitrary-date export: read the two view-local drafts (trimmed) from the UI thread.
pub(in crate::view) fn export_date_drafts() -> (String, String) {
    (
        EXPORT_FROM_DRAFT.with(|d| d.borrow().clone()),
        EXPORT_TO_DRAFT.with(|d| d.borrow().clone()),
    )
}

/// F59 GUI arbitrary-date export: mirror a `text_input` edit into its authoritative draft cell.
/// The `on_edit` closure writes `State::export_*_edit`; `on_input_change` calls this so the draft
/// always tracks what the user typed, frame after frame (never a transient element snapshot).
pub(in crate::view) fn set_export_date_draft(which: ExportDateInput, value: &str) {
    let cell = match which {
        ExportDateInput::From => &EXPORT_FROM_DRAFT,
        ExportDateInput::To => &EXPORT_TO_DRAFT,
    };
    cell.with(|d| {
        let mut d = d.borrow_mut();
        d.clear();
        d.push_str(value);
    });
}

/// Which of the two arbitrary-date inputs a mirror write targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::view) enum ExportDateInput {
    From,
    To,
}

/// Resolve the final `[from, to)` bounds from the preset plus the two arbitrary-date drafts.
/// Explicit, valid input overrides the corresponding preset bound; an empty draft falls back to
/// the preset; a malformed value is an error (no export, surfaced in `last_action`); and the pair
/// is rejected when `from > to`. Parsing goes through the CLI's `parse_boundary` so the GUI accepts
/// exactly `YYYY-MM-DD` (UTC midnight) or UTC-epoch milliseconds, with no second implementation.
pub(in crate::view) fn resolve_export_bounds(
    preset: ExportFilterPreset,
    from_draft: &str,
    to_draft: &str,
    now_ms: u128,
) -> Result<(Option<i64>, Option<i64>), String> {
    let (preset_from, preset_to) = preset.date_bounds(now_ms);
    let parse = |value: &str, name: &'static str| -> Result<Option<i64>, String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            Ok(None)
        } else {
            crate::cli::parse_export_boundary(trimmed, name).map(Some)
        }
    };
    let from = parse(from_draft, "--from")?.or(preset_from);
    let to = parse(to_draft, "--to")?.or(preset_to);
    if let (Some(a), Some(b)) = (from, to)
        && a > b
    {
        return Err(format!(
            "export date range is invalid: from ({a}) is after to ({b})"
        ));
    }
    Ok((from, to))
}

/// Stable status caption for the resolved date bounds: only shown when a bound is actually in
/// effect (explicit input or an active preset), so the status line never claims a range that is
/// not applied. Uses UTC `YYYY-MM-DD` for calendar-aligned values and raw ms otherwise.
pub(in crate::view) fn export_date_bounds_caption(
    bounds: (Option<i64>, Option<i64>),
) -> Option<String> {
    let (from, to) = bounds;
    if from.is_none() && to.is_none() {
        return None;
    }
    let fmt = |ms: i64| {
        const DAY_MS: i64 = 24 * 60 * 60 * 1000;
        if ms.rem_euclid(DAY_MS) == 0 {
            DateTime::from_timestamp_millis(ms)
                .map(|dt| dt.format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| ms.to_string())
        } else {
            ms.to_string()
        }
    };
    Some(match (from, to) {
        (Some(a), Some(b)) => format!("[{}..{})", fmt(a), fmt(b)),
        (Some(a), None) => format!("[{}, ∞)", fmt(a)),
        (None, Some(b)) => format!("(−∞, {})", fmt(b)),
        (None, None) => unreachable!(),
    })
}

/// Stable human-readable caption for the active preset, composed from the same fields that drive
/// the writer dispatch so the status line can never disagree with what gets exported. Every axis
/// that differs from its reset contributes one labelled segment.
pub(in crate::view) fn export_filter_caption(preset: ExportFilterPreset) -> String {
    // Derive the reset branch from the same stable key the uniqueness UT pins, so the key stays
    // load-bearing in production (not just test code) and the caption cannot drift from it.
    if preset.caption_key() == ExportFilterPreset::NONE.caption_key() {
        return "All items".to_owned();
    }
    let mut parts: Vec<&str> = Vec::new();
    if preset.favorite_only {
        parts.push("Favorites only");
    }
    if preset.kind != ExportKind::All {
        parts.push(preset.kind.label());
    }
    if preset.range != ExportRange::Any {
        parts.push(preset.range.label());
    }
    parts.join(" · ")
}

/// F59 GUI arbitrary-date export: the two plain-text date inputs. Both are `text_input`s bound to
/// State-owned `TextEdit` carriers (`on_edit`) and mirror every change into the thread-local drafts
/// (`on_input_change`), so the value survives the per-frame element rebuild. They are NOT a
/// calendar widget: Rune has no date picker; the labels advertise the accepted text formats. Keys
/// `m2-export-from-input` / `m2-export-to-input` are new and stable (byte-pinned by a UT), and the
/// row is elastic so 520/730 keep every control on-window.
pub(in crate::view) fn export_date_inputs(state: &State, palette: Palette) -> El {
    row()
        .key("m2-export-date-row")
        .h(28.0)
        .gap(6.0)
        .shrink_by(0.0)
        .child(
            text_input(&state.export_from_edit, type_::LABEL)
                .key("m2-export-from-input")
                .role("textbox")
                .label("From YYYY-MM-DD / UTC-ms")
                .placeholder("From (YYYY-MM-DD)", palette.text_faint)
                .single_line()
                .h(26.0)
                .w(120.0)
                .min_w(0.0)
                .px(6.0)
                .fill(palette.input_bg)
                .color(palette.text_primary)
                .on_edit(edit_access(|state: &mut State| &mut state.export_from_edit))
                .on_input_change(|state: &mut State, _| {
                    let value = state.export_from_edit.text.clone();
                    set_export_date_draft(ExportDateInput::From, &value);
                }),
        )
        .child(
            text_input(&state.export_to_edit, type_::LABEL)
                .key("m2-export-to-input")
                .role("textbox")
                .label("To YYYY-MM-DD / UTC-ms")
                .placeholder("To (YYYY-MM-DD)", palette.text_faint)
                .single_line()
                .h(26.0)
                .w(120.0)
                .min_w(0.0)
                .px(6.0)
                .fill(palette.input_bg)
                .color(palette.text_primary)
                .on_edit(edit_access(|state: &mut State| &mut state.export_to_edit))
                .on_input_change(|state: &mut State, _| {
                    let value = state.export_to_edit.text.clone();
                    set_export_date_draft(ExportDateInput::To, &value);
                }),
        )
}
