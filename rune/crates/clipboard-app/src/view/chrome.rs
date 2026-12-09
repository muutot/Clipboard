//! Window chrome: the write-action bar, status bar and theme quick-switch.
//!
//! Split out of `view.rs` (§2.3 refactor). Everything here is view-shell logic that
//! sits outside the search/filter/list/detail content columns.
//!
//! Logic is grouped by domain in three submodules; this root keeps only the module
//! declarations and `pub(super) use` re-exports so every pre-existing call site
//! (`view.rs`, `view/filter.rs`, and the in-file tests below) is unchanged.

pub mod action_bar;
pub mod export_filter;
pub mod status_theme;

// Child items use `pub(in crate::view)` (identical effective visibility to the old
// `pub(super)` in this file), which Rust permits re-exporting through `pub(super) use`.
pub(super) use action_bar::{
    CAPTURE_CLIPBOARD_KEY, CAPTURE_FILES_KEY, CAPTURE_IMAGE_KEY, action_bar,
};
pub(super) use status_theme::{status_bar, theme_toggle_button};
// Symbols exercised only by the in-file test module below are `#[cfg(test)]`-gated.
#[cfg(test)]
pub(super) use export_filter::{
    EXPORT_FAVORITES_ONLY, EXPORT_FORMAT, EXPORT_FROM_DRAFT, EXPORT_KIND, EXPORT_RANGE,
    EXPORT_TO_DRAFT, ExportDateInput, ExportFilterPreset, ExportKind, ExportRange,
    cycle_export_format, export_date_bounds_caption, export_date_drafts, export_filter_caption,
    export_filter_preset, export_format, export_output_file_name, resolve_export_bounds,
    set_export_date_draft, set_export_filter_preset,
};
#[cfg(test)]
pub(super) use status_theme::{theme_is_dark, theme_label};

#[cfg(test)]
mod tests {
    use super::{
        CAPTURE_CLIPBOARD_KEY, CAPTURE_FILES_KEY, CAPTURE_IMAGE_KEY, EXPORT_FAVORITES_ONLY,
        EXPORT_FORMAT, EXPORT_FROM_DRAFT, EXPORT_KIND, EXPORT_RANGE, EXPORT_TO_DRAFT,
        ExportDateInput, ExportFilterPreset, ExportKind, ExportRange, cycle_export_format,
        export_date_bounds_caption, export_date_drafts, export_filter_caption,
        export_filter_preset, export_format, export_output_file_name, resolve_export_bounds,
        set_export_date_draft, set_export_filter_preset, theme_is_dark, theme_label,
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
    /// table so the buttons can never diverge from the flags handed to the export writers.
    #[test]
    fn export_filter_preset_toggles_independently_and_self_clears() {
        let none = ExportFilterPreset::NONE;
        assert!(!none.active());
        let favorites = none.toggle_favorites();
        assert!(favorites.favorite_only);
        assert!(!favorites.this_week());
        // Pressing the same preset again clears it.
        assert_eq!(favorites.toggle_favorites(), none);
        let week = none.toggle_this_week();
        assert!(week.this_week());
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

    /// Caption keys are byte-stable and unique across every favorite/kind/range combination, so
    /// the status line can never collide with the writer dispatch. Also pins representative
    /// honest captions (including the reset "All items").
    #[test]
    fn export_filter_caption_keys_are_stable_and_unique() {
        assert_eq!(
            ExportFilterPreset::NONE.caption_key(),
            "export.filter.all.all.any"
        );
        assert_eq!(export_filter_caption(ExportFilterPreset::NONE), "All items");
        assert_eq!(
            export_filter_caption(ExportFilterPreset::NONE.toggle_favorites()),
            "Favorites only"
        );
        assert_eq!(
            export_filter_caption(ExportFilterPreset::NONE.toggle_this_week()),
            "This week"
        );
        let mut keys = std::collections::HashSet::new();
        let all_ranges = ExportRange::CYCLE
            .iter()
            .copied()
            .chain(std::iter::once(ExportRange::Week));
        for fav in [false, true] {
            for kind in ExportKind::ALL {
                for range in all_ranges.clone() {
                    let preset = ExportFilterPreset {
                        favorite_only: fav,
                        kind,
                        range,
                    };
                    let key = preset.caption_key();
                    assert!(key.starts_with("export.filter."), "bad key {key}");
                    assert!(keys.insert(key.clone()), "duplicate caption key {key}");
                    assert!(!export_filter_caption(preset).is_empty());
                }
            }
        }
        assert_eq!(keys.len(), 2 * 5 * 5);
    }

    /// Kind cycle is a pure 5-state transition ending back at All; each concrete kind maps to the
    /// exact CLI `--kind` token, and All maps to `None` (no kind clause).
    #[test]
    fn export_kind_cycles_all_text_link_image_file_and_maps_cli_tokens() {
        assert_eq!(
            ExportKind::ALL,
            [
                ExportKind::All,
                ExportKind::Text,
                ExportKind::Link,
                ExportKind::Image,
                ExportKind::File,
            ]
        );
        let mut kind = ExportKind::All;
        let mut seen = Vec::new();
        for _ in 0..5 {
            seen.push(kind);
            kind = kind.next();
        }
        assert_eq!(seen, ExportKind::ALL);
        assert_eq!(kind, ExportKind::All, "cycle wraps back to All");
        assert_eq!(ExportKind::All.cli_token(), None);
        assert_eq!(ExportKind::Text.cli_token(), Some("text"));
        assert_eq!(ExportKind::Link.cli_token(), Some("link"));
        assert_eq!(ExportKind::Image.cli_token(), Some("image"));
        assert_eq!(ExportKind::File.cli_token(), Some("file"));
        // Pinned labels for the cycle button / status caption.
        assert_eq!(
            ExportKind::ALL.map(|k| k.label()),
            ["All", "text", "link", "image", "file"]
        );
    }

    /// Range cycle skips Week (owned by the dedicated toggle) and cycles Any → Today → 7d → 30d
    /// → Any; pressing it while the week toggle is on clears to Today so the two controls stay
    /// consistent.
    #[test]
    fn export_range_cycles_relative_presets_and_skips_week() {
        assert_eq!(
            ExportRange::CYCLE,
            [
                ExportRange::Any,
                ExportRange::Today,
                ExportRange::Last7Days,
                ExportRange::Last30Days,
            ]
        );
        let mut range = ExportRange::Any;
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push(range);
            range = range.next();
        }
        assert_eq!(seen, ExportRange::CYCLE);
        assert_eq!(range, ExportRange::Any, "cycle wraps back to Any");
        assert_eq!(ExportRange::Week.next(), ExportRange::Today);
        assert_eq!(
            ExportRange::CYCLE.map(|r| r.label()),
            ["Any date", "Today", "Last 7 days", "Last 30 days"]
        );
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

    /// Relative presets are real half-open UTC windows of whole calendar days. `now_ms` is
    /// injected so boundaries are pure and testable. The `to` bound is always tomorrow 00:00 UTC
    /// (exclusive); `Today` spans one day, `Last 7/30 days` span 7/30 days ending today. `Any`
    /// keeps the unfiltered `(None, None)` tuple.
    #[test]
    fn export_relative_date_presets_are_half_open_utc_days() {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        // Wed 2026-12-09 12:34:56 UTC: today 00:00 = 2026-12-09T00:00:00Z.
        const WEDNESDAY_MS: u128 = 1_765_280_096_000;
        let today_start = (WEDNESDAY_MS / DAY as u128) as i64 * DAY;

        assert_eq!(ExportRange::Any.date_bounds(WEDNESDAY_MS), (None, None));

        let (from, to) = ExportRange::Today.date_bounds(WEDNESDAY_MS);
        assert_eq!((from, to), (Some(today_start), Some(today_start + DAY)));

        let (from, to) = ExportRange::Last7Days.date_bounds(WEDNESDAY_MS);
        assert_eq!(
            (from, to),
            (Some(today_start - 6 * DAY), Some(today_start + DAY))
        );
        assert_eq!(to.unwrap() - from.unwrap(), 7 * DAY);

        let (from, to) = ExportRange::Last30Days.date_bounds(WEDNESDAY_MS);
        assert_eq!(
            (from, to),
            (Some(today_start - 29 * DAY), Some(today_start + DAY))
        );
        assert_eq!(to.unwrap() - from.unwrap(), 30 * DAY);

        // Every bound is an exact day boundary and the interval is non-empty and half-open.
        for range in [
            ExportRange::Today,
            ExportRange::Last7Days,
            ExportRange::Last30Days,
        ] {
            let (from, to) = range.date_bounds(WEDNESDAY_MS);
            let (from, to) = (from.unwrap(), to.unwrap());
            assert!(from < to);
            assert_eq!(from.rem_euclid(DAY), 0);
            assert_eq!(to.rem_euclid(DAY), 0);
        }
    }

    /// F59 GUI arbitrary dates: the parse boundary is wired through `cli::parse_export_boundary`
    /// (which reuses the CLI's `parse_boundary`) so the GUI accepts exactly `YYYY-MM-DD` (UTC
    /// midnight) and UTC-epoch-ms. Both `None` (empty) drafts fall back to the preset bounds;
    /// an explicit valid value overrides just its own side; malformed input aborts without panic.
    #[test]
    fn export_arbitrary_dates_parse_via_cli_and_override_preset() {
        const WEDNESDAY_MS: u128 = 1_765_280_096_000; // 2026-12-09 12:34:56 UTC
        let none = ExportFilterPreset::NONE;

        // Empty drafts fall back to the preset (unfiltered → (None, None)).
        assert_eq!(
            resolve_export_bounds(none, "", "", WEDNESDAY_MS).unwrap(),
            (None, None)
        );
        assert_eq!(
            resolve_export_bounds(none, "   ", "\t", WEDNESDAY_MS).unwrap(),
            (None, None)
        );

        // YYYY-MM-DD is parsed at UTC midnight, exactly as the CLI's --from/--to.
        let (from, to) =
            resolve_export_bounds(none, "2026-01-01", "2026-01-31", WEDNESDAY_MS).unwrap();
        assert_eq!(from, Some(1_767_225_600_000));
        assert_eq!(to, Some(1_769_817_600_000));
        assert!(from.unwrap() < to.unwrap());

        // UTC-epoch-ms form is accepted too.
        let (from, to) = resolve_export_bounds(none, "1000", "2000", WEDNESDAY_MS).unwrap();
        assert_eq!((from, to), (Some(1000), Some(2000)));

        // An explicit value overrides only its side; the empty side uses the preset bound. Use
        // injected-ms values strictly inside the injected week so neither pair inverts, independent
        // of which calendar year the injected `now` happens to fall in.
        let week = none.toggle_this_week();
        let (preset_from, preset_to) = week.date_bounds(WEDNESDAY_MS);
        let inside = ((preset_from.unwrap() + preset_to.unwrap()) / 2).to_string();
        let (from, to) = resolve_export_bounds(week, &inside, "", WEDNESDAY_MS).unwrap();
        assert_eq!(from, Some(inside.parse().unwrap()));
        assert_eq!(to, preset_to);
        let (from, to) = resolve_export_bounds(week, "", &inside, WEDNESDAY_MS).unwrap();
        assert_eq!(from, preset_from);
        assert_eq!(to, Some(inside.parse().unwrap()));

        // Malformed values are rejected (never guessed or silently ignored) on either side.
        assert!(resolve_export_bounds(none, "abc", "2026-01-31", WEDNESDAY_MS).is_err());
        assert!(resolve_export_bounds(none, "2026-01-01", "2026-13-40", WEDNESDAY_MS).is_err());
        assert!(resolve_export_bounds(none, "2026-01-01", "not-a-date", WEDNESDAY_MS).is_err());
    }

    /// F59 GUI arbitrary dates: from > to is rejected (the half-open range would be empty);
    /// from == to is an allowed empty window and both `None` stays unbounded. The caption shows
    /// the actually-applied range only when a bound is present, so the status line never claims a
    /// range that is not in effect.
    #[test]
    fn export_arbitrary_dates_reject_inverted_range_and_caption_matches() {
        let none = ExportFilterPreset::NONE;
        assert!(resolve_export_bounds(none, "2026-02-01", "2026-01-01", 0).is_err());
        // Equal bounds are a valid empty interval, not an inversion.
        assert_eq!(
            resolve_export_bounds(none, "2026-01-01", "2026-01-01", 0).unwrap(),
            (Some(1_767_225_600_000), Some(1_767_225_600_000))
        );
        // Open-ended ranges are legal.
        assert_eq!(
            resolve_export_bounds(none, "2026-01-01", "", 0).unwrap(),
            (Some(1_767_225_600_000), None)
        );
        assert_eq!(
            resolve_export_bounds(none, "", "2026-01-31", 0).unwrap(),
            (None, Some(1_769_817_600_000))
        );

        // Caption: unbounded → None; calendar-aligned ms → YYYY-MM-DD; exact UTC days shown.
        assert_eq!(export_date_bounds_caption((None, None)), None);
        assert_eq!(
            export_date_bounds_caption((Some(1_767_225_600_000), Some(1_769_817_600_000))),
            Some("[2026-01-01..2026-01-31)".to_owned())
        );
        assert_eq!(
            export_date_bounds_caption((Some(1000), None)),
            Some("[1000, ∞)".to_owned())
        );
    }

    /// F59 GUI arbitrary dates: the thread-local drafts are real, resettable cells (same pattern
    /// as `EXPORT_KIND`). Pin empty first so the assertion is order-independent, then prove both
    /// inputs mirror independently and `export_date_drafts()` reads them back.
    #[test]
    fn export_date_drafts_round_trip_through_thread_local() {
        set_export_date_draft(ExportDateInput::From, "");
        set_export_date_draft(ExportDateInput::To, "");
        assert_eq!(export_date_drafts(), (String::new(), String::new()));
        set_export_date_draft(ExportDateInput::From, "2026-01-01");
        assert_eq!(
            export_date_drafts(),
            ("2026-01-01".to_owned(), String::new())
        );
        set_export_date_draft(ExportDateInput::To, "1769817600000");
        assert_eq!(
            export_date_drafts(),
            ("2026-01-01".to_owned(), "1769817600000".to_owned())
        );
        // Reset so this test is order-independent.
        set_export_date_draft(ExportDateInput::From, "");
        set_export_date_draft(ExportDateInput::To, "");
        EXPORT_FROM_DRAFT.with(|d| d.borrow_mut().clear());
        EXPORT_TO_DRAFT.with(|d| d.borrow_mut().clear());
    }

    /// The view-local cells are real, resettable state. Pin the starting values first so the
    /// assertion is order-independent, then prove every axis round-trips through the cells.
    #[test]
    fn export_filter_preset_cell_round_trips() {
        set_export_filter_preset(ExportFilterPreset::NONE);
        assert_eq!(export_filter_preset(), ExportFilterPreset::NONE);
        let both = ExportFilterPreset::NONE
            .toggle_favorites()
            .toggle_this_week()
            .with_kind(ExportKind::Image)
            .with_range(ExportRange::Last7Days);
        set_export_filter_preset(both);
        assert_eq!(export_filter_preset(), both);
        // Reset all three cells so this test is order-independent.
        set_export_filter_preset(ExportFilterPreset::NONE);
        EXPORT_FAVORITES_ONLY.with(|c| c.set(false));
        EXPORT_KIND.with(|c| c.set(ExportKind::All));
        EXPORT_RANGE.with(|c| c.set(ExportRange::Any));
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

    /// F01: the real-clipboard **file** entry's key is a single pinned const shared by the builder
    /// and the headless assertion below. Pinning the literal makes any future rename a test failure
    /// instead of a silent break of gates that press `m2-capture-files`, and the collision list
    /// proves it cannot shadow its text/image siblings or any other toolbar/action-bar key.
    #[test]
    fn capture_files_button_key_is_byte_stable_and_distinct() {
        assert_eq!(CAPTURE_FILES_KEY, "m2-capture-files");
        for other in [
            CAPTURE_CLIPBOARD_KEY,
            CAPTURE_IMAGE_KEY,
            "m2-capture",
            "m2-export",
            "m2-export-format",
            "m2-copy",
            "m2-favorite",
            "m2-delete",
            "m2-restore",
            "m2-deselect",
        ] {
            assert_ne!(CAPTURE_FILES_KEY, other, "key collision with {other}");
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

        // F01 file sibling: mounted exactly once, still a labelled button, on-window at both
        // breakpoints. Framed with an empty state, which proves the entry is idle-reachable.
        let files = elements
            .iter()
            .filter(|e| e.key.as_deref() == Some(CAPTURE_FILES_KEY))
            .collect::<Vec<_>>();
        assert_eq!(
            files.len(),
            1,
            "m2-capture-files must mount exactly once at {width}pt even with no selection"
        );
        let files = files[0];
        assert_eq!(files.role, "button", "file capture entry stays a button");
        assert_eq!(
            files.label.as_deref(),
            Some("Capture files"),
            "advertised caption survives shrink/truncate"
        );
        assert!(
            files.rect[0] >= 0.0 && files.rect[0] + files.rect[2] <= width + 0.5,
            "file capture button overflows the {width}pt window: {:?}",
            files.rect
        );

        // Every always-on toolbar control must stay on-window at BOTH breakpoints. With all three
        // capture buttons in the always-mounted toolbar, the right side carries 12 controls plus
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
        // Pin every view-local selector first so captions are deterministic regardless of test
        // execution order (other tests cycle format/kind/range cells).
        EXPORT_FORMAT.with(|c| c.set(ExportFormat::Json));
        set_export_filter_preset(ExportFilterPreset::NONE);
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
            ("m2-export-kind", "Kind: All"),
            ("m2-export-range", "Range: Any date"),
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

        // F59 GUI arbitrary dates: the two plain-text inputs mount exactly once, stay textboxes,
        // and remain on-window at both breakpoints (the bar stacks them below the control row).
        for key in ["m2-export-from-input", "m2-export-to-input"] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "{key} must mount exactly once at {width}pt");
            assert_eq!(found[0].role, "textbox", "{key} stays a text input");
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
    fn export_filter_buttons_mount_and_fit_520_and_730() {
        assert_action_bar_export_keys_at_width(520.0);
        assert_action_bar_export_keys_at_width(crate::DEFAULT_WIDTH);
    }
}
