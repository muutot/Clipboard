// Extracted from `secondary.rs` by the single-file <=800-line split.
// Logic is grouped by card domain in four submodules; this root re-exports every `info::*`
// symbol used by existing call sites (`secondary.rs`, `cards.rs`, `fields.rs`, `tags.rs`,
// `source.rs`, `theme.rs`) and by the in-file test module, so paths are unchanged.

pub mod auto_tag;
pub mod autostart;
pub mod ignored;
pub mod update_stats;

// Child items use `pub(in crate::secondary)` (identical effective visibility to the old
// `pub(super)` here), which Rust permits re-exporting through `pub(super) use`.
// Symbols only exercised by the in-file test module are `#[cfg(test)]`-gated.
pub(super) use auto_tag::auto_tag_rules_info_card;
#[cfg(test)]
pub(super) use auto_tag::{AUTO_TAG_KIND_CYCLE, auto_tag_rule_line, cycle_auto_tag_kind};
pub(super) use autostart::autostart_info_card;
#[cfg(test)]
pub(super) use autostart::autostart_status_label;
pub(super) use ignored::ignored_apps_card;
#[cfg(test)]
pub(super) use update_stats::{
    format_bytes, format_ms, process_memory_field, timing_performance_field,
    update_comparison_label, update_manifest_urls,
};
pub(super) use update_stats::{
    info_card_parts, setting_card_with, statistics_info_card, tag_count_label, update_info_card,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::State;
    use crate::app::autostart::AutostartStatus as PlatformAutostartStatus;
    use clipboard_core::auto_tag::{MatchKind, TagRule};
    use rune::El;

    #[test]
    fn format_bytes_uses_binary_units_for_the_statistics_database_card() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        // 1.2 MiB as the spec's example: 1.2 * 1024 * 1024.
        assert_eq!(format_bytes(1_258_291), "1.2 MiB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.0 GiB");
    }

    #[test]
    fn format_ms_formats_real_durations_and_degrades_honestly() {
        assert_eq!(format_ms(Some(0.03)), Some("0.03 ms".to_owned()));
        assert_eq!(format_ms(Some(0.5)), Some("0.50 ms".to_owned()));
        assert_eq!(format_ms(Some(1.0)), Some("1.0 ms".to_owned()));
        assert_eq!(format_ms(Some(120.44)), Some("120.4 ms".to_owned()));
        // No datum, zero, negative or non-finite never become a fabricated number.
        assert_eq!(format_ms(None), None);
        assert_eq!(format_ms(Some(0.0)), None);
        assert_eq!(format_ms(Some(-1.0)), None);
        assert_eq!(format_ms(Some(f64::NAN)), None);
        assert_eq!(format_ms(Some(f64::INFINITY)), None);
    }

    #[test]
    fn timing_performance_field_reports_real_values_only_for_measured_fields() {
        use clipboard_core::perf::TimingMetrics;
        let timing = TimingMetrics {
            startup_ms: 120.4,
            last_search_ms: 0.8,
            search_count: 42,
            search_average_ms: 1.24,
            search_p95_ms: 3.5,
            uptime_ms: 60_000.0,
        };
        let measured = |id: &str| timing_performance_field(id, Some(timing));
        assert_eq!(
            measured("statistics.performance.startup-total").0,
            "120.4 ms"
        );
        assert_eq!(measured("statistics.performance.uptime").0, "60000.0 ms");
        assert_eq!(measured("statistics.performance.search-input").0, "0.80 ms");
        assert_eq!(
            measured("statistics.performance.search-average").0,
            "1.2 ms"
        );
        assert_eq!(measured("statistics.performance.search-p95").0, "3.5 ms");
        assert_eq!(
            measured("statistics.performance.search-count").0,
            "42 searches"
        );
        // Provenance is local-only for every measured field.
        assert!(
            measured("statistics.performance.search-p95")
                .1
                .contains("never uploaded")
        );
    }

    #[test]
    fn timing_performance_field_keeps_unmeasured_fields_honest() {
        use clipboard_core::perf::TimingMetrics;
        let timing = TimingMetrics {
            startup_ms: 10.0,
            last_search_ms: 2.0,
            search_count: 3,
            search_average_ms: 1.0,
            search_p95_ms: 2.0,
            uptime_ms: 100.0,
        };
        // No sample at all: every field stays "not measured".
        for id in [
            "statistics.performance.startup-total",
            "statistics.performance.uptime",
            "statistics.performance.search-input",
            "statistics.performance.search-average",
            "statistics.performance.search-p95",
        ] {
            let (value, provenance) = timing_performance_field(id, None);
            assert_eq!(value, "Preview: not measured", "field={id}");
            assert!(!provenance.is_empty(), "field={id}");
        }
        // Fields with no local probe stay "not measured" even with a populated timing snapshot.
        for id in [
            "statistics.performance.database-open",
            "statistics.performance.search-init",
            "statistics.performance.peak-memory",
            "statistics.performance.search-p99",
        ] {
            assert_eq!(
                timing_performance_field(id, Some(timing)).0,
                "Preview: not measured",
                "field={id}"
            );
        }
        // Zero samples means search-count has no datum, not "0 searches".
        let zero = TimingMetrics::default();
        assert_eq!(
            timing_performance_field("statistics.performance.search-count", Some(zero)).0,
            "Preview: not measured"
        );
    }

    #[test]
    fn process_memory_field_reports_real_values_only_for_measured_fields() {
        use clipboard_core::perf::ProcessMetrics;
        let metrics = ProcessMetrics {
            private_bytes: 2 * 1024 * 1024,
            working_set_bytes: 4 * 1024 * 1024,
            page_fault_count: 42,
        };
        assert_eq!(
            process_memory_field("statistics.memory.current-working-set", Some(metrics)).0,
            "4.0 MiB"
        );
        assert_eq!(
            process_memory_field("statistics.memory.current-private-bytes", Some(metrics)).0,
            "2.0 MiB"
        );
        let (details, provenance) =
            process_memory_field("statistics.memory.process-details", Some(metrics));
        assert_eq!(details, "Private commit 2.0 MiB / working set 4.0 MiB");
        assert!(provenance.contains("main process only"));
        // page_fault_count is deliberately not surfaced as a statistics card value.
    }

    #[test]
    fn process_memory_field_degrades_honestly_without_a_sample() {
        for id in [
            "statistics.memory.current-working-set",
            "statistics.memory.current-private-bytes",
            "statistics.memory.process-details",
            "statistics.memory.process-group-private-working-set",
            "statistics.memory.system-available",
            "statistics.memory.javascript-heap",
            "statistics.memory.ocr-model",
        ] {
            let (value, provenance) = process_memory_field(id, None);
            assert_eq!(value, "Preview: not measured", "field={id}");
            assert!(!provenance.is_empty(), "field={id}");
        }
    }

    #[test]
    fn process_memory_field_keeps_unmeasurable_fields_not_measured_even_when_sampled() {
        use clipboard_core::perf::ProcessMetrics;
        let metrics = ProcessMetrics {
            private_bytes: 1024,
            working_set_bytes: 2048,
            page_fault_count: 1,
        };
        for id in [
            "statistics.memory.process-group-private-working-set",
            "statistics.memory.process-group-working-set",
            "statistics.memory.system-available",
            "statistics.memory.javascript-heap",
            "statistics.memory.ocr-model",
        ] {
            assert_eq!(
                process_memory_field(id, Some(metrics)).0,
                "Preview: not measured",
                "field={id}"
            );
        }
    }

    #[test]
    fn update_comparison_handles_missing_newer_equal_and_invalid() {
        assert_eq!(
            update_comparison_label("2.0.0-rune.0", None),
            "up to date / no local manifest"
        );
        assert_eq!(
            update_comparison_label("2.0.0-rune.0", Some("2.0.0-rune.1")),
            "newer version listed in local manifest"
        );
        assert_eq!(
            update_comparison_label("2.0.0-rune.0", Some("2.0.0-rune.0")),
            "up to date / no local manifest"
        );
        assert_eq!(
            update_comparison_label("2.0.0-rune.0", Some("not-a-version")),
            "version comparison unavailable"
        );
    }

    #[test]
    fn update_manifest_urls_covers_all_three_mirrors() {
        let urls = update_manifest_urls("2.0.0-rune.1");
        let sources: Vec<&str> = urls.iter().map(|(source, _)| source.as_str()).collect();
        assert_eq!(sources, vec!["github", "gitcode", "cdn"]);
        assert!(
            urls.iter()
                .all(|(_, url)| url.contains("v2.0.0-rune.1/latest.json"))
        );
        assert!(urls.iter().all(|(_, url)| url.starts_with("https://")));
    }

    #[test]
    fn autostart_status_label_covers_every_platform_state() {
        assert_eq!(
            autostart_status_label(&PlatformAutostartStatus::Enabled),
            "Enabled"
        );
        assert_eq!(
            autostart_status_label(&PlatformAutostartStatus::Disabled),
            "Disabled"
        );
        assert_eq!(
            autostart_status_label(&PlatformAutostartStatus::Unsupported),
            "Unsupported (autostart registration is Windows-only)"
        );
        // The error branch must keep reg.exe's own diagnostic verbatim — that is the only place
        // an enterprise-policy / permission failure is surfaced to the user.
        assert_eq!(
            autostart_status_label(&PlatformAutostartStatus::Error(
                "Access is denied.".to_owned()
            )),
            "Error: Access is denied."
        );
    }

    #[test]
    fn tag_count_label_pluralises_zero_one_and_many() {
        assert_eq!(tag_count_label(1), "1 tag in use");
        assert_eq!(tag_count_label(0), "0 tags in use");
        assert_eq!(tag_count_label(3), "3 tags in use");
    }

    /// F25 UI: content-kind cycle starts at any, wraps after file, and unknown values normalize to
    /// any on the next press (a hand-edited draft can never persist an arbitrary kind).
    #[test]
    fn auto_tag_kind_cycle_is_stable_and_wraps() {
        assert_eq!(AUTO_TAG_KIND_CYCLE, ["", "text", "link", "image", "file"]);
        for (current, next) in [
            ("", "text"),
            ("text", "link"),
            ("link", "image"),
            ("image", "file"),
            ("file", ""),
            // Uppercase is not a storage kind; it is treated like an unknown value and steps
            // from "any" to the first real kind.
            (" FILE ", "text"),
            ("video", "text"),
        ] {
            assert_eq!(cycle_auto_tag_kind(current), next, "current={current:?}");
        }
    }

    /// F25 UI: the rule display keeps the original wildcard text byte-for-byte and appends
    /// source/kind only when present (F25 conditions become visible in the card).
    #[test]
    fn auto_tag_rule_line_shows_conditions_when_present() {
        let wildcard = TagRule::new("TODO", "task", MatchKind::Contains);
        assert_eq!(
            auto_tag_rule_line(0, &wildcard),
            "1. TODO → task (contains)"
        );
        let conditioned = TagRule::with_conditions(
            "https://",
            "link",
            MatchKind::Regex,
            Some("Chrome".into()),
            Some("link".into()),
        );
        assert_eq!(
            auto_tag_rule_line(2, &conditioned),
            "3. https:// → link (regex) [source: Chrome] [kind: link]"
        );
        let source_only = TagRule::with_conditions(
            "NOTE",
            "note",
            MatchKind::Prefix,
            Some("Notepad".into()),
            None,
        );
        assert_eq!(
            auto_tag_rule_line(0, &source_only),
            "1. NOTE → note (prefix) [source: Notepad]"
        );
    }

    /// F25 UI: headless root that frames the real `auto_tag_rules_info_card` at a given width so
    /// its stable keys and on-window bounds are proven at both 520 and 720 px (same pattern as the
    /// other secondary card mount tests).
    fn auto_tag_card_root(state: &State, cx: &mut rune::Cx<State>) -> El {
        let palette = state.palette(cx.system_dark());
        auto_tag_rules_info_card(state, palette)
    }

    fn assert_auto_tag_card_at_width(width: f32) {
        use rune::{Env, Runtime};
        let mut state = crate::State::placeholder_init();
        // Seed one conditioned rule so the rule row and its display are framed too.
        state.add_auto_tag_rule_with_conditions(
            "TODO",
            "notepad-task",
            MatchKind::Contains,
            Some("Notepad".to_owned()),
            Some("text".to_owned()),
        );
        let mut runtime = Runtime::new(
            state,
            auto_tag_card_root,
            (width, 700.0),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        for key in [
            "auto-tag-rules-info",
            "auto-tag-rules-info-body",
            "auto-tag-rule-0",
            "auto-tag-remove-0",
            "auto-tag-rule-form",
            "auto-tag-pattern-input",
            "auto-tag-tag-input",
            "auto-tag-add-rule",
            "auto-tag-condition-form",
            "auto-tag-condition-source-input",
            "auto-tag-condition-kind-row",
            "auto-tag-condition-kind-cycle",
            "auto-tag-condition-status",
            "auto-tag-add-presets",
            "auto-tag-add-todo-task",
            "auto-tag-add-https-link",
            "auto-tag-add-note-prefix",
            "auto-tag-add-todo-fixme-regex",
            "auto-tag-retag-row",
        ] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "card key {key} mounts once at {width}px");
            assert!(
                found[0].rect[0] >= -0.5 && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                "card key {key} overflows the {width}px window: {:?}",
                found[0].rect
            );
        }
    }

    #[test]
    fn auto_tag_rules_card_mounts_and_fits_520_and_720() {
        assert_auto_tag_card_at_width(520.0);
        assert_auto_tag_card_at_width(720.0);
    }

    /// F44 UI: headless root that frames the real `ignored_apps_card` at a given width so its
    /// stable keys and on-window bounds are proven at both 520 and 720 px (same pattern as the
    /// other secondary card mount tests).
    fn ignored_apps_card_root(state: &State, cx: &mut rune::Cx<State>) -> El {
        let palette = state.palette(cx.system_dark());
        ignored_apps_card(state, palette)
    }

    /// F44 tests must not write into the shared default data root: a custom pattern persisted by
    /// one test would leak into another. Build a State over an isolated scratch root instead.
    fn ignored_apps_test_state(tag: &str) -> crate::State {
        use clipboard_core::{Paths, PreviewConfig};
        let scratch = crate::test_support::scratch(tag);
        let paths = Paths::resolve(None, Some(scratch));
        crate::State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        )
    }

    fn assert_ignored_apps_card_at_width(width: f32) {
        use rune::{Env, Runtime};
        let mut state = ignored_apps_test_state("ignored-apps-card-mount");
        // Seed one custom pattern so its remove row is framed too.
        state.add_ignored_app("MyPasswordVault");
        let mut runtime = Runtime::new(
            state,
            ignored_apps_card_root,
            (width, 700.0),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        for key in [
            "ignored-apps-preview",
            "ignored-apps-body",
            "ignored-apps-list",
            "ignored-apps-edit-form",
            "ignored-apps-input",
            "ignored-apps-edit-actions",
            "ignored-apps-add",
            "ignored-apps-remove",
            // The demo buttons keep their original keys and still mount after the edit UI landed.
            "ignored-apps-demo-buttons",
            "ignored-apps-demo-1password",
            "ignored-apps-demo-notepad",
            "ignored-apps-demo-status",
        ] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "card key {key} mounts once at {width}px");
            assert!(
                found[0].rect[0] >= -0.5 && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                "card key {key} overflows the {width}px window: {:?}",
                found[0].rect
            );
        }
    }

    #[test]
    fn ignored_apps_card_mounts_and_fits_520_and_720() {
        assert_ignored_apps_card_at_width(520.0);
        assert_ignored_apps_card_at_width(720.0);
    }

    /// F44: the seeded default list is shown read-only and the demo buttons still run the capture
    /// gate; adding a pattern does not remove the defaults or break the demo buttons.
    #[test]
    fn ignored_apps_card_keeps_defaults_and_demo_buttons_after_editing() {
        let mut state = ignored_apps_test_state("ignored-apps-card-demo");
        let default_count = state.ignored_apps().len();
        assert!(
            default_count >= 9,
            "release password-manager defaults seeded"
        );
        assert!(state.ignored_apps().iter().any(|app| app == "1Password"));

        state.ignored_app_input = rune::TextEdit::new("MyPasswordVault");
        let typed = state.ignored_app_input.text.clone();
        assert!(state.add_ignored_app(typed.trim()));
        state.ignored_app_input.clear();
        assert_eq!(state.ignored_apps().len(), default_count + 1);
        assert!(state.ignored_apps().iter().any(|app| app == "1Password"));
        assert!(
            state
                .ignored_apps()
                .iter()
                .any(|app| app == "MyPasswordVault")
        );

        // The demo buttons' capture semantics are untouched: 1Password is still ignored, Notepad
        // is still allowed. These are the exact callbacks mounted by `ignored_apps_card`.
        state.use_preview = true;
        state.refresh();
        let before = state.rows.len();
        state
            .run_capture_with_source("1Password")
            .expect("demo ignored source is not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: 1Password")
        );
        assert_eq!(state.rows.len(), before, "demo ignore writes nothing");
        state
            .run_capture_with_source("MyPasswordVault")
            .expect("newly added custom app is ignored");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: MyPasswordVault")
        );
        assert_eq!(state.rows.len(), before, "custom ignore writes nothing");
    }
}
