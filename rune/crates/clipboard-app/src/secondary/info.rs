// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use clipboard_core::auto_tag::{MatchKind, TagRule};
use clipboard_core::update::{is_newer, manifest_urls};
use rune::tok::type_;
use rune::{El, col, edit_access, row, text, text_input};

use super::cards::small_button;
use crate::State;
use crate::app::autostart::AutostartStatus as PlatformAutostartStatus;
use crate::palette::Palette;

/// F55: pure label for the local-manifest version comparison. `is_newer` succeeds only when both
/// versions are valid semver; on a comparison error we say "version comparison unavailable" rather
/// than guessing. Crucially, "newer" refers **only** to the local manifest: it never means "an
/// online update is available".
pub(super) fn update_comparison_label(current: &str, manifest_version: Option<&str>) -> String {
    let Some(version) = manifest_version else {
        return "up to date / no local manifest".into();
    };
    match is_newer(current, version) {
        Ok(true) => "newer version listed in local manifest".into(),
        Ok(false) => "up to date / no local manifest".into(),
        Err(_) => "version comparison unavailable".into(),
    }
}

/// F55: URL text for each of the three manifest mirrors, derived from the manifest version (not
/// from the local file path). These are displayed as text only — never opened, downloaded or
/// verified against the network.
pub(super) fn update_manifest_urls(version: &str) -> Vec<(String, String)> {
    manifest_urls(version)
        .into_iter()
        .map(|(source, url)| (source.as_str().to_owned(), url))
        .collect()
}

/// F51: human-readable byte size for the database-size card, e.g. `1.2 MiB`. Kept as a module-level
/// pure helper (rather than nested in the card) so the formatting rule can be unit-tested directly.
/// Binary (1024-based) units match the released build's storage panel, which reports MiB/GiB.
pub(super) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// F51: value + provenance for one `statistics.memory.*` field, backed by the current process's
/// real Windows memory counters (sampled once per refresh into core's snapshot slot). Only the
/// three fields the process-level probe can honestly answer show a number; process-group totals,
/// system-wide available memory, the WebView JS heap and OCR model size have no local source here
/// and keep the "not measured" label. `None` (non-Windows / failed probe) degrades to the same
/// honest label rather than a fabricated value. Kept as a pure `Option<ProcessMetrics>` function so
/// every branch is unit-testable without an OS probe.
pub(super) fn process_memory_field(
    field_id: &str,
    snapshot: Option<clipboard_core::perf::ProcessMetrics>,
) -> (String, String) {
    let not_measured = |why: &str| ("Preview: not measured".to_owned(), why.to_owned());
    let Some(metrics) = snapshot else {
        return not_measured("No process memory sample available in this session.");
    };
    let measured = |value: u64, what: &str| {
        (
            format_bytes(value),
            format!(
                "{what} Measured from this process once per refresh; not a whole-app or system total."
            ),
        )
    };
    match field_id {
        "statistics.memory.current-working-set" => measured(
            metrics.working_set_bytes,
            "Current process resident (working set) bytes, including shared pages.",
        ),
        "statistics.memory.current-private-bytes" => measured(
            metrics.private_bytes,
            "Current process private commit bytes (not necessarily resident).",
        ),
        "statistics.memory.process-details" => (
            format!(
                "Private commit {} / working set {}",
                format_bytes(metrics.private_bytes),
                format_bytes(metrics.working_set_bytes)
            ),
            "Current process private commit and working set side by side, from one sample. This is the main process only, not a per-child-process breakdown."
                .to_owned(),
        ),
        "statistics.memory.process-group-private-working-set"
        | "statistics.memory.process-group-working-set" => not_measured(
            "No process-group enumeration in this preview; only the current process is probed.",
        ),
        "statistics.memory.system-available" => {
            not_measured("No system-wide memory probe in this preview.")
        }
        "statistics.memory.javascript-heap" => {
            not_measured("No WebView JS-heap probe in this preview.")
        }
        "statistics.memory.ocr-model" => {
            not_measured("No OCR model memory probe in this preview.")
        }
        _ => not_measured("No local data source for this memory field."),
    }
}

/// F-timing: human-readable duration for a statistics.performance.* field. `None` (no datum) and
/// a non-finite value degrade to "not measured" — a real `Instant` duration is always >= 0 and
/// finite, so a fabricated zero is never shown. Sub-millisecond values keep two decimals; larger
/// ones keep one, so a 0.03 ms LIKE query and a 120.4 ms cold startup are both readable.
pub(super) fn format_ms(value: Option<f64>) -> Option<String> {
    match value {
        Some(ms) if ms.is_finite() && ms > 0.0 => Some(if ms < 1.0 {
            format!("{ms:.2} ms")
        } else {
            format!("{ms:.1} ms")
        }),
        _ => None,
    }
}

/// F-timing: value + provenance for one `statistics.performance.*` field, backed by the preview's
/// own `Instant` timing slot. Only the fields the preview actually measures show a number; the
/// startup sub-phases, peak memory and p99 have no local probe and keep the honest label. Kept as a
/// pure `Option<TimingMetrics>` function so every branch is unit-testable without a live process.
pub(super) fn timing_performance_field(
    field_id: &str,
    timing: Option<clipboard_core::perf::TimingMetrics>,
) -> (String, String) {
    let not_measured = |why: &str| ("Preview: not measured".to_owned(), why.to_owned());
    let timed = |value: Option<f64>, what: &str| match format_ms(value) {
        Some(label) => (
            label,
            format!(
                "{what} Measured from this Rune preview process only; local display, never uploaded."
            ),
        ),
        None => not_measured("No timing sample for this field in this session."),
    };
    let Some(timing) = timing else {
        return not_measured("No timing sample available in this session.");
    };
    match field_id {
        "statistics.performance.startup-total" => timed(
            Some(timing.startup_ms),
            "Time from main() entry to State::new completing (initial list loaded).",
        ),
        "statistics.performance.uptime" => timed(
            Some(timing.uptime_ms),
            "Time since this preview process began.",
        ),
        "statistics.performance.search-input" => timed(
            Some(timing.last_search_ms),
            "Most recent settled text query (SQL + in-memory filter/order).",
        ),
        "statistics.performance.search-average" => timed(
            Some(timing.search_average_ms),
            "Mean duration of recent completed text queries.",
        ),
        "statistics.performance.search-p95" => timed(
            Some(timing.search_p95_ms),
            "P95 duration of recent completed text queries (ceil(0.95*n)-1 rule).",
        ),
        "statistics.performance.search-count" => {
            if timing.search_count > 0 {
                (
                    format!("{} searches", timing.search_count),
                    "Completed text-query samples recorded in this session (recent 1,000 window). Local only.".to_owned(),
                )
            } else {
                not_measured("No completed text searches recorded in this session.")
            }
        }
        "statistics.performance.database-open" | "statistics.performance.search-init" => {
            not_measured(
                "No separate startup-phase probe in this preview; only total startup is timed.",
            )
        }
        "statistics.performance.peak-memory" => {
            not_measured("No peak-memory probe in this preview (only per-refresh samples).")
        }
        "statistics.performance.search-p99" => {
            not_measured("No p99 sample in this preview; only p95 is published.")
        }
        _ => not_measured("No local data source for this performance field."),
    }
}

/// Pluralised count line for the read-only tag inventory (kept pure for a focused UT).
pub(super) fn tag_count_label(count: usize) -> String {
    format!("{count} tag{} in use", if count == 1 { "" } else { "s" })
}

pub(super) fn setting_card_with(key: &str, content: El, palette: Palette) -> El {
    row()
        .key(key)
        .w_full()
        // Tauri `.setting-card`: `padding: 6px 13px`, `--settings-card-radius: 9px`.
        .px(13.0)
        .py(6.0)
        .radius(9.0)
        .fill(palette.card_bg)
        .border(1.0, palette.border_subtle)
        .child(content)
}

/// Shared title/description column for the info-style cards. Callers that add buttons or status
/// lines keep their own `col()` and append those children after this content.
pub(super) fn info_card_parts(title: &str, description: &str, palette: Palette) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(
            text(title)
                .font(type_::BODY)
                .color(palette.text_primary)
                .truncate(),
        )
        .child(
            text(description)
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
}

/// F55: read-only update card for `about.update`. Replaces the old "action" badge with the facts
/// the preview actually has: the compile-time current version, the locally loaded manifest's
/// version/notes, the semver comparison, and the three mirror URL texts. Every line is qualified as
/// local-only so nothing here pretends to be a live release check.
pub(super) fn update_info_card(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    let current = env!("CARGO_PKG_VERSION");
    let manifest = state.update_manifest.as_ref();
    let comparison =
        update_comparison_label(current, manifest.map(|manifest| manifest.version.as_str()));
    let mut body = col()
        .key("update-info-body")
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(
            text(&field.label)
                .font(type_::BODY)
                .color(palette.text_primary)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            text(format!("Current version: {current}"))
                .font(type_::LABEL)
                .color(palette.text_primary)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            text(format!("Comparison: {comparison}"))
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        );

    if let Some(manifest) = manifest {
        body = body.child(
            text(format!("Local manifest version: {}", manifest.version))
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        );
        if !manifest.notes.is_empty() {
            body = body.child(
                text(format!("Notes: {}", manifest.notes))
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            );
        }
        for (source, url) in update_manifest_urls(&manifest.version) {
            body = body.child(
                text(format!("{source}: {url}"))
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .min_w(0.0)
                    .wrap(),
            );
        }
    } else if let Some(status) = state.update_status.as_deref() {
        body = body.child(
            text(format!("Local manifest status: {status}"))
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
        );
    }

    body = body.child(
        text("Local manifest only; no network check, download or install in the preview.")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .min_w(0.0)
            .wrap(),
    );
    setting_card_with(&format!("field-{}", field.id), body, palette)
}

/// F51: read-only statistics card for every `statistics.*` info field. Storage fields report real
/// preview facts where a local source exists: whole-database counts from `StoreStats` (taken via
/// `State::stats_snapshot`), the preview database file's byte length, and per-kind counts from the
/// loaded/filtered rows. Three `statistics.memory.*` fields (current-working-set,
/// current-private-bytes, process-details) now show the current process's real Windows counters
/// sampled once per refresh via [`process_memory_field`]. The measured `statistics.performance.*`
/// fields (total startup, uptime, last search, count, average, p95) show this Rune preview's own
/// `Instant` timings via [`timing_performance_field`]; the unmeasured ones (startup sub-phases,
/// peak memory, p99) and search-index size stay honestly "Preview: not measured". No timing,
/// process-group, system-wide or WebView number is fabricated or uploaded. One card is still
/// rendered per field so the 29-section navigation, 163-field count and search hits stay intact.
pub(super) fn statistics_info_card(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    let status = state
        .history_error
        .as_deref()
        .or(state.last_action.as_deref())
        .unwrap_or("none");
    let count_kind = |kind: &str| state.rows.iter().filter(|row| row.kind == kind).count();
    // (primary value, provenance). Two honest sources are wired:
    //  * `stats_snapshot` — whole-database counts from the preview store (`StoreStats::stats()`),
    //    taken off the render path in `State::refresh_store_stats()` only in preview mode; and
    //  * the loaded/filtered `rows` list (capped at PAGE_SIZE) for per-kind counts, which the
    //    full-database `StoreStats` does not expose.
    // The released read-only view may show stale preview stats but is labelled as preview-only;
    // the three measurable memory fields use the process-level probe, everything else stays
    // "not measured" rather than guessing.
    let (value, provenance): (String, String) = match field.id.as_str() {
        "statistics.storage.total-records" => state
            .stats_snapshot
            .map(|stats| {
                (
                    format!("Preview database rows: {}", stats.total_items),
                    format!(
                        "Whole preview store: {} total, {} recycled, {} favorite, {} stored bytes; loaded list: {}. Last status: {status}",
                        stats.total_items,
                        stats.deleted_items,
                        stats.favorite_items,
                        stats.total_bytes,
                        state.rows.len(),
                    ),
                )
            })
            .unwrap_or_else(|| {
                (
                    format!("Loaded history rows: {}", state.rows.len()),
                    format!("Last status: {status}"),
                )
            }),
        "statistics.storage.text" => (
            format!("Loaded text rows: {}", count_kind("text")),
            "Counted from loaded rows (filtered, cap 500).".to_owned(),
        ),
        "statistics.storage.links" => (
            format!("Loaded link rows: {}", count_kind("link")),
            "Counted from loaded rows (filtered, cap 500).".to_owned(),
        ),
        "statistics.storage.images" => (
            format!("Loaded image rows: {}", count_kind("image")),
            "Counted from loaded rows (filtered, cap 500).".to_owned(),
        ),
        "statistics.storage.files" => (
            format!("Loaded file rows: {}", count_kind("file")),
            "Counted from loaded rows (filtered, cap 500).".to_owned(),
        ),
        "statistics.storage.database" => state
            .db_file_size_bytes
            .map(|bytes| {
                (
                    format_bytes(bytes),
                    format!(
                        "File byte length ({}); pure metadata read, no database connection opened.",
                        if state.use_preview {
                            "preview database"
                        } else {
                            "released read-only database"
                        }
                    ),
                )
            })
            .unwrap_or_else(|| {
                (
                    "Preview: not measured".to_owned(),
                    "No database file size available in this session.".to_owned(),
                )
            }),
        "statistics.storage.search-index" => (
            "Preview: not measured".to_owned(),
            "No search-index file in this preview (SQL LIKE, no Tantivy index).".to_owned(),
        ),
        id if id.starts_with("statistics.performance.") => timing_performance_field(
            id,
            clipboard_core::perf::timing_snapshot(),
        ),
        id if id.starts_with("statistics.memory.") => {
            process_memory_field(id, clipboard_core::perf::process_metrics_snapshot())
        },
        _ => (
            "Preview: not measured".to_owned(),
            "No local data source for this field.".to_owned(),
        ),
    };
    setting_card_with(
        &format!("field-{}", field.id),
        col()
            .key(format!("statistics-body-{}", field.id))
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .child(
                text(&field.label)
                    .font(type_::BODY)
                    .color(palette.text_primary)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                text(value)
                    .key(format!("statistics-rows-{}", field.id))
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                text(provenance)
                    .key(format!("statistics-status-{}", field.id))
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                text("Preview-only counts; not a live performance monitor. The released app's telemetry is not wired here.")
                    .key(format!("statistics-note-{}", field.id))
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .min_w(0.0)
                    .wrap(),
            ),
        palette,
    )
}

/// F25 UI: the ordered content-kind cycle values for the condition form. `""` is the first entry
/// and means "any" (wildcard), matching `TagRule::content_kind = None`; the four storage kinds are
/// exactly the lowercase strings `apply_rules_for` compares against a row's `kind`.
pub(super) const AUTO_TAG_KIND_CYCLE: [&str; 5] = ["", "text", "link", "image", "file"];

/// F25 UI: next value in the content-kind cycle (wraps). Kept pure so the button's visible label
/// and the condition it persists are unit-testable without a Rune runtime.
pub(super) fn cycle_auto_tag_kind(current: &str) -> &'static str {
    let trimmed = current.trim();
    let index = AUTO_TAG_KIND_CYCLE
        .iter()
        .position(|value| *value == trimmed)
        .unwrap_or(0);
    AUTO_TAG_KIND_CYCLE[(index + 1) % AUTO_TAG_KIND_CYCLE.len()]
}

/// F25 UI: one rule's visible line. The optional conditions are appended only when present, so a
/// wildcard rule keeps the original `N. pattern → tag (kind)` text byte-for-byte (zero preset
/// regression). Kept pure for a focused UT.
pub(super) fn auto_tag_rule_line(index: usize, rule: &TagRule) -> String {
    let kind = match rule.kind {
        MatchKind::Contains => "contains",
        MatchKind::Prefix => "prefix",
        MatchKind::Regex => "regex",
    };
    let mut line = format!("{}. {} → {} ({kind})", index + 1, rule.pattern, rule.tag);
    if let Some(source) = &rule.source_app {
        line.push_str(&format!(" [source: {source}]"));
    }
    if let Some(kind) = &rule.content_kind {
        line.push_str(&format!(" [kind: {kind}]"));
    }
    line
}

/// F25 preset action: with blank condition drafts it delegates to the original
/// `State::add_auto_tag_rule` so the four fixed buttons remain byte-for-byte identical to the
/// pre-F25-UI behaviour. With a condition typed above, it calls the conditioned helper instead.
/// Kept as a module function so both paths are unit-testable without a Rune runtime.
fn add_preset_rule(state: &mut crate::State, pattern: &str, tag: &str, kind: MatchKind) {
    let source = state.auto_tag_source_draft.editor.text.trim().to_owned();
    let content_kind = state.auto_tag_kind_draft.editor.text.trim().to_owned();
    let (source_app, content_kind) =
        crate::State::normalize_auto_tag_condition(&source, &content_kind);
    if source_app.is_none() && content_kind.is_none() {
        state.add_auto_tag_rule(pattern, tag, kind);
    } else {
        state.add_auto_tag_rule_with_conditions(pattern, tag, kind, source_app, content_kind);
    }
}

/// F25: rule-management card for the preview's auto-tag rules. `State` owns four dedicated
/// `DraftEdit` fields (main.rs) for the free-text pattern/tag/source/kind form, so a user can
/// create a fully conditioned rule without hand-editing settings JSON. The card still reads the
/// persisted list back from the settings store on every render through `State::load_auto_tag_rules`,
/// and Add/Remove run the same CRUD methods the persistence tests exercise. The four fixed presets
/// are preserved: with blank conditions they call the original `add_auto_tag_rule` unchanged.
pub(super) fn auto_tag_rules_info_card(state: &State, palette: Palette) -> El {
    let rules = state.load_auto_tag_rules();
    let mut body = info_card_parts(
        state.t("tags.autoTagTitle"),
        "Release: ordered regex rules edited in Tags → Auto-tag rules. Preview: rules live in the settings store; Contains/Prefix keep literal case-insensitive semantics while Regex matches case-sensitively like the release.",
        palette,
    )
    .key("auto-tag-rules-info-body")
    .gap(4.0);

    if rules.is_empty() {
        body = body.child(
            text("No rules saved yet. Add a preset below.")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        );
    } else {
        for (index, rule) in rules.iter().enumerate() {
            body = body.child(
                row()
                    .key(format!("auto-tag-rule-{index}"))
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .child(
                        text(auto_tag_rule_line(index, rule))
                            .font(type_::LABEL)
                            .color(palette.text_primary)
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(small_button(
                        format!("auto-tag-remove-{index}"),
                        state.t("general.sortRemoveRule"),
                        palette,
                        move |state: &mut crate::State| {
                            state.remove_auto_tag_rule(index);
                        },
                        false,
                    )),
            );
        }
    }

    // F25 UI: free-text rule form. Four dedicated drafts keep pattern/tag/source/kind from
    // sharing editing state. All fields are full-width and shrinkable, and the action row wraps,
    // so the form stays inside the 352pt settings scroll at 520px and the 720px detail pane.
    body = body
        .child(
            text("Add a rule — type a pattern and tag (prefix pattern with `regex:` for case-sensitive regex mode); source/kind conditions are optional.")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            col()
                .key("auto-tag-rule-form")
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .child(
                    text_input(&state.auto_tag_pattern_draft.editor, type_::BODY)
                        .key("auto-tag-pattern-input")
                        .label("Pattern (prefix `regex:` for regex mode)")
                        .w_full()
                        .shrink()
                        .h(28.0)
                        .on_edit(edit_access(|state: &mut crate::State| {
                            state.auto_tag_pattern_draft.editor_mut()
                        })),
                )
                .child(
                    text_input(&state.auto_tag_tag_draft.editor, type_::BODY)
                        .key("auto-tag-tag-input")
                        .label("Tag")
                        .w_full()
                        .shrink()
                        .h(28.0)
                        .on_edit(edit_access(|state: &mut crate::State| {
                            state.auto_tag_tag_draft.editor_mut()
                        })),
                )
                .child(
                    row()
                        .key("auto-tag-rule-form-actions")
                        .w_full()
                        .min_w(0.0)
                        .gap(8.0)
                        .flex_wrap()
                        .child(small_button(
                            "auto-tag-add-rule",
                            "Add rule",
                            palette,
                            |state: &mut crate::State| {
                                state.add_auto_tag_rule_from_drafts();
                            },
                            true,
                        )),
                ),
        );

    // F25 UI: optional conditions. Both inputs bind their own State-owned draft so the source
    // text and the content-kind cycle never share editing state. Full-width + shrink/limit keep
    // the form inside the 352pt settings scroll at 520px and the 720px detail pane.
    let kind_draft = state.auto_tag_kind_draft.editor.text.clone();
    let kind_value = kind_draft.trim();
    body = body
        .child(
            text("Optional conditions (applied to the rule above and to any preset you add; blank = any):")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            col()
                .key("auto-tag-condition-form")
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .child(
                    text_input(&state.auto_tag_source_draft.editor, type_::BODY)
                        .key("auto-tag-condition-source-input")
                        .label("Source app contains (blank = any)")
                        .w_full()
                        .shrink()
                        .h(28.0)
                        .on_edit(edit_access(|state: &mut crate::State| {
                            state.auto_tag_source_draft.editor_mut()
                        })),
                )
                .child(
                    row()
                        .key("auto-tag-condition-kind-row")
                        .w_full()
                        .min_w(0.0)
                        .gap(8.0)
                        .flex_wrap()
                        .child(
                            text(format!(
                                "Content kind: {}",
                                if kind_value.is_empty() {
                                    "any"
                                } else {
                                    kind_value
                                }
                            ))
                            .key("auto-tag-condition-kind-label")
                            .font(type_::LABEL)
                            .color(palette.text_primary)
                            .min_w(0.0)
                            .wrap(),
                        )
                        .child(small_button(
                            "auto-tag-condition-kind-cycle",
                            "Cycle kind",
                            palette,
                            |state: &mut crate::State| {
                                let current = state.auto_tag_kind_draft.editor.text.clone();
                                let next = cycle_auto_tag_kind(&current).to_owned();
                                state.set_auto_tag_condition_draft(
                                    &state.auto_tag_source_draft.editor.text.clone(),
                                    &next,
                                );
                            },
                            false,
                        )),
                )
                .child(
                    text(state.last_action.as_deref().unwrap_or(""))
                        .key("auto-tag-condition-status")
                        .font(type_::LABEL)
                        .color(palette.text_faint)
                        .min_w(0.0)
                        .wrap(),
                ),
        );

    body = body
        .child(
            text("Add preset rule — with blank conditions above these are byte-for-byte the original presets; any typed source/kind condition is attached to the preset you add.")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            row()
                .key("auto-tag-add-presets")
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                // Four preset buttons (three literal + one regex) exceed the 352pt
                // settings-scroll at the declared 520x400 minimum (setup.rs:315); `flex_wrap`
                // puts the overflow on a second line instead of pushing a button past the edge.
                .flex_wrap()
                .child(small_button(
                    "auto-tag-add-todo-task",
                    "TODO → task",
                    palette,
                    move |state: &mut crate::State| add_preset_rule(
                        state, "TODO", "task", MatchKind::Contains,
                    ),
                    false,
                ))
                .child(small_button(
                    "auto-tag-add-https-link",
                    "https:// → link",
                    palette,
                    move |state: &mut crate::State| add_preset_rule(
                        state, "https://", "link", MatchKind::Contains,
                    ),
                    false,
                ))
                .child(small_button(
                    "auto-tag-add-note-prefix",
                    "NOTE → note (prefix)",
                    palette,
                    move |state: &mut crate::State| add_preset_rule(
                        state, "NOTE", "note", MatchKind::Prefix,
                    ),
                    false,
                ))
                .child(small_button(
                    "auto-tag-add-todo-fixme-regex",
                    "TODO|FIXME → task (regex)",
                    palette,
                    move |state: &mut crate::State| add_preset_rule(
                        state, "TODO|FIXME", "task", MatchKind::Regex,
                    ),
                    false,
                )),
        )
        .child(
            text("Boundary: Contains/Prefix stay case-insensitive literal checks; a `regex:` pattern uses regex_lite case-sensitively like the release (invalid patterns are skipped). Source app is a case-insensitive substring; content kind is one of text/link/image/file, compared exactly. Blank conditions are wildcards.")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            text("User rules are applied to new captures; use the Retag action to apply them to existing preview rows.")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            row()
                .key("auto-tag-retag-row")
                .w_full()
                .min_w(0.0)
                .child(small_button(
                    "auto-tag-retag",
                    "Retag preview rows",
                    palette,
                    |state: &mut crate::State| {
                        let _ = state.retag_existing_history();
                    },
                    false,
                )),
        );
    setting_card_with("auto-tag-rules-info", body, palette)
}

/// F77: pure status-line mapping from the platform layer's observable Run-key state. Kept as a
/// module-level helper so every branch — including the graceful-error text — can be unit-tested
/// without touching the registry. The text is intentionally English (no i18n key exists for a
/// live OS-registration state in this preview).
pub(super) fn autostart_status_label(status: &PlatformAutostartStatus) -> String {
    match status {
        PlatformAutostartStatus::Enabled => "Enabled".to_owned(),
        PlatformAutostartStatus::Disabled => "Disabled".to_owned(),
        PlatformAutostartStatus::Unsupported => {
            "Unsupported (autostart registration is Windows-only)".to_owned()
        }
        PlatformAutostartStatus::Error(detail) => format!("Error: {detail}"),
    }
}

/// F77: real autostart toggle card. Unlike the old read-only explanation, this queries the OS
/// through `app::autostart::autostart_status()` on every render and writes through
/// `set_autostart(bool)` on press. The registry state — not the persisted
/// `general.launch-at-startup` preference — is authoritative for the status line and button;
/// after a successful write the next frame re-queries and shows the new state. Feedback (including
/// a failed write) is reported through `State::last_action`, the shared settings status surface.
pub(super) fn autostart_info_card(_state: &State, palette: Palette) -> El {
    let status = crate::app::autostart::autostart_status();
    let label = autostart_status_label(&status);
    // A known Windows state can always be toggled, and an Error is also actionable: reg.exe may
    // have failed for a transient reason, so let the user retry enabling. Only `Unsupported` is
    // omitted — on a non-Windows host there is no Run key to write at all.
    let enabled = matches!(status, PlatformAutostartStatus::Enabled);
    let actionable = !matches!(status, PlatformAutostartStatus::Unsupported);

    let mut body = info_card_parts(
        "Autostart registration",
        "Windows login item via HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run. \\
         Toggling writes only the ClipboardRune value and re-queries on the next frame.",
        palette,
    )
    .key("autostart-info-body")
    .gap(6.0)
    .child(
        text(label)
            .key("autostart-status")
            .font(type_::LABEL)
            .color(if matches!(status, PlatformAutostartStatus::Error(_)) {
                palette.danger
            } else {
                palette.text_muted
            })
            .min_w(0.0)
            .wrap(),
    );

    if actionable {
        let button_label = if enabled { "Turn off" } else { "Turn on" };
        body = body.child(
            row()
                .key("autostart-toggle")
                .role("button")
                .label(button_label)
                .w_full()
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .center()
                .radius(5.0)
                .fill(if enabled {
                    palette.accent
                } else {
                    palette.surface_bg
                })
                .hover_fill(if enabled {
                    palette.accent
                } else {
                    palette.hover_bg
                })
                .border(1.0, palette.border_color)
                .on_press(
                    move |state: &mut crate::State| match crate::app::autostart::set_autostart(
                        !enabled,
                    ) {
                        Ok(()) => {
                            state.last_action = Some(format!(
                                "autostart {}; next frame re-queries the registry",
                                if enabled { "disabled" } else { "enabled" }
                            ));
                        }
                        Err(error) => {
                            state.last_action = Some(format!("autostart change failed: {error}"));
                        }
                    },
                )
                .focusable(true)
                .child(
                    text(button_label)
                        .font(type_::LABEL)
                        .color(palette.text_primary),
                ),
        );
    }

    setting_card_with("autostart-info", body, palette)
}

/// F44 ignored-application settings card. The release exposes a manageable ignore list under
/// Settings → Capture → Ignored Applications; this card now owns the same edit model: the seeded
/// password-manager defaults are still shown read-only, while a State-owned `text_input` plus Add /
/// Remove buttons manage user-supplied patterns. Each addition is written straight into
/// `state.ignored_apps` — the exact list `write.rs:725` reads — and persisted to the preview
/// settings store, so it gates capture on the very next attempt. The two demo buttons still run
/// `State::run_capture_with_source` so the gate can be observed without editing the list. This is
/// a *rule-model preview only*: there is no OS capture thread in Rune, so nothing is intercepted
/// at the platform layer.
pub(super) fn ignored_apps_card(state: &State, palette: Palette) -> El {
    let apps = state.ignored_apps();
    let description = format!("{}: {}", state.t("capture.ignoredApps"), apps.join(", "));
    // Released label "Ignored Applications" (capture.title) with the preview-only qualifier kept
    // as an English suffix; the El key and card layout are unchanged.
    let title = format!("{} (preview gate)", state.t("capture.title"));
    // Default management rows keep the seeded list visible; every row is shrinkable and the
    // action row wraps so the card never exceeds the 520 px / 720 px detail pane.
    let rows = if apps.is_empty() {
        col()
            .key("ignored-apps-list-empty")
            .w_full()
            .min_w(0.0)
            .child(
                text("No ignored applications — every source is captured.")
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .min_w(0.0)
                    .wrap(),
            )
    } else {
        col()
            .key("ignored-apps-list")
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .children(apps.iter().enumerate().map(|(index, app)| {
                row()
                    .key(format!("ignored-apps-item-{index}"))
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        text(app.clone())
                            .key(format!("ignored-apps-item-{index}-label"))
                            .font(type_::LABEL)
                            .color(palette.text_primary)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(small_button(
                        format!("ignored-apps-remove-{index}"),
                        state.t("general.sortRemoveRule"),
                        palette,
                        move |state: &mut crate::State| {
                            if state.remove_ignored_app(index) {
                                state.last_action = Some("ignored app removed".into());
                            }
                        },
                        false,
                    ))
            }))
    };
    setting_card_with(
        "ignored-apps-preview",
        info_card_parts(&title, &description, palette)
            .key("ignored-apps-body")
            .gap(6.0)
            .child(
                text(
                    "Preview gate only; OS-level app-name interception requires the platform layer.",
                )
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
            )
            .child(rows)
            .child(
                col()
                    .key("ignored-apps-edit-form")
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .child(
                        text("Add an app name or path to ignore its capture.")
                            .font(type_::LABEL)
                            .color(palette.text_muted)
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(
                        text_input(&state.ignored_app_input, type_::BODY)
                            .key("ignored-apps-input")
                            .role("textbox")
                            .label("Ignored app name or path")
                            .placeholder("App name or path", palette.text_faint)
                            .single_line()
                            .w_full()
                            .min_w(0.0)
                            .h(28.0)
                            .px(6.0)
                            .fill(palette.input_bg)
                            .color(palette.text_primary)
                            .on_edit(edit_access(|state: &mut crate::State| {
                                &mut state.ignored_app_input
                            })),
                    )
                    .child(
                        row()
                            .key("ignored-apps-edit-actions")
                            .w_full()
                            .min_w(0.0)
                            .gap(8.0)
                            .flex_wrap()
                            .child(small_button(
                                "ignored-apps-add",
                                "Add",
                                palette,
                                |state: &mut crate::State| {
                                    let raw = state.ignored_app_input.text.clone();
                                    if state.add_ignored_app(&raw) {
                                        state.ignored_app_input.clear();
                                        state.last_action =
                                            Some(format!("ignored app added: {}", raw.trim()));
                                    } else {
                                        state.last_action =
                                            Some("ignored app name is blank or already listed".into());
                                    }
                                },
                                true,
                            ))
                            .child(small_button(
                                "ignored-apps-remove",
                                "Remove",
                                palette,
                                |state: &mut crate::State| {
                                    let raw = state.ignored_app_input.text.clone();
                                    if state.remove_ignored_app_by_name(&raw) {
                                        state.ignored_app_input.clear();
                                        state.last_action =
                                            Some(format!("ignored app removed: {}", raw.trim()));
                                    } else {
                                        state.last_action =
                                            Some("ignored app not found in the list".into());
                                    }
                                },
                                false,
                            )),
                    ),
            )
            .child(
                row()
                    .key("ignored-apps-demo-buttons")
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .flex_wrap()
                    .child(small_button(
                        "ignored-apps-demo-1password",
                        "1Password",
                        palette,
                        |state: &mut crate::State| {
                            let _ = state.run_capture_with_source("1Password");
                        },
                        false,
                    ))
                    .child(small_button(
                        "ignored-apps-demo-notepad",
                        "Notepad",
                        palette,
                        |state: &mut crate::State| {
                            let _ = state.run_capture_with_source("Notepad");
                        },
                        false,
                    )),
            )
            .child(
                text(state.last_action.as_deref().unwrap_or(""))
                    .key("ignored-apps-demo-status")
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            ),
        palette,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
