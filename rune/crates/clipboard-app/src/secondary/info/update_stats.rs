// Split from `info.rs`. Function bodies, keys, callbacks and comments are preserved
// byte-for-byte; only the module boundary, visibility and cross-module paths changed.

use crate::State;
use crate::palette::Palette;
use clipboard_core::update::{is_newer, manifest_urls};
use rune::tok::type_;
use rune::{El, col, row, text};

/// F55: pure label for the local-manifest version comparison. `is_newer` succeeds only when both
/// versions are valid semver; on a comparison error we say "version comparison unavailable" rather
/// than guessing. Crucially, "newer" refers **only** to the local manifest: it never means "an
/// online update is available".
pub(in crate::secondary) fn update_comparison_label(
    current: &str,
    manifest_version: Option<&str>,
) -> String {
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
pub(in crate::secondary) fn update_manifest_urls(version: &str) -> Vec<(String, String)> {
    manifest_urls(version)
        .into_iter()
        .map(|(source, url)| (source.as_str().to_owned(), url))
        .collect()
}

/// F51: human-readable byte size for the database-size card, e.g. `1.2 MiB`. Kept as a module-level
/// pure helper (rather than nested in the card) so the formatting rule can be unit-tested directly.
/// Binary (1024-based) units match the released build's storage panel, which reports MiB/GiB.
pub(in crate::secondary) fn format_bytes(bytes: u64) -> String {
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
pub(in crate::secondary) fn process_memory_field(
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
pub(in crate::secondary) fn format_ms(value: Option<f64>) -> Option<String> {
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
pub(in crate::secondary) fn timing_performance_field(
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
pub(in crate::secondary) fn tag_count_label(count: usize) -> String {
    format!("{count} tag{} in use", if count == 1 { "" } else { "s" })
}

pub(in crate::secondary) fn setting_card_with(key: &str, content: El, palette: Palette) -> El {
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
pub(in crate::secondary) fn info_card_parts(
    title: &str,
    description: &str,
    palette: Palette,
) -> El {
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
pub(in crate::secondary) fn update_info_card(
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
pub(in crate::secondary) fn statistics_info_card(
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
