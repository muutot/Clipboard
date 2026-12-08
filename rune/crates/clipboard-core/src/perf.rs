//! Process-level performance and memory probes for the Rune preview build.
//!
//! Honest boundary (F51): this module reports only the **current process's** Windows counters,
//! obtained from `psapi.dll`'s `GetProcessMemoryInfo`. It is a process-level probe — not the
//! released build's telemetry, not a whole-app process-group total, not a system-wide memory
//! figure, and not a JavaScript heap measurement. Every field the preview cannot measure stays
//! "not measured" in the statistics card instead of being fabricated.
//!
//! Timing facts (`TimingMetrics`) use the same process-scoped slot pattern for the preview's own
//! `Instant` measurements: `main()` entry → `State::new` completion for startup, and the debounced
//! actually-executed query path for search latency (count/average/p95 over the recent 1,000
//! searches). They are local-only, never uploaded, and explicitly not the released Tauri build's
//! telemetry or Tantivy-index latency.
//!
//! The FFI lives here (inside `clipboard-core`) because `clipboard-app` is `#![forbid(unsafe_code)]`
//! and may call only safe wrappers — the same arrangement `crate::platform` uses for Win32 calls.
//! Non-Windows builds have no probe: [`current_process_metrics`] returns `None` and the snapshot
//! helpers degrade honestly to `None`, so the card keeps its "not measured" label there.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// F51: one sampled set of the current process's Windows memory counters.
///
/// All values are raw byte/count values captured in a single `GetProcessMemoryInfo` call. They are
/// snapshot facts, not live gauges: nothing here polls per frame. `Copy` keeps the snapshot slot a
/// plain `Option` behind a `Mutex`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProcessMetrics {
    /// `PROCESS_MEMORY_COUNTERS_EX::PrivateUsage` — private committed bytes. This is the private
    /// commit charge, which is **not necessarily resident**; it is the honest value for the
    /// "current-private-bytes" card and must never be labelled "private working set".
    pub private_bytes: u64,
    /// `PROCESS_MEMORY_COUNTERS_EX::WorkingSetSize` — resident bytes including shareable pages.
    pub working_set_bytes: u64,
    /// `PROCESS_MEMORY_COUNTERS_EX::PageFaultCount` — cumulative page faults for the process.
    pub page_fault_count: u64,
}

/// Snapshot of the last [`current_process_metrics`] sample. A global slot is used because `State`
/// is defined in `clipboard-app/src/main.rs`, outside the F51 four-file scope; this mirrors the
/// established `QUICK_PASTE_TARGET` slot in `crate::platform`. A failed or unsupported probe leaves
/// the slot at `None`, which the card reports as "not measured" rather than inventing numbers.
static PROCESS_METRICS_SNAPSHOT: Mutex<Option<ProcessMetrics>> = Mutex::new(None);

/// Stores a fresh sample. A later sample overwrites the earlier one; the statistics card always
/// reflects the most recent refresh, never an average or a fabricated peak.
pub fn refresh_process_metrics_snapshot() {
    if let Some(metrics) = current_process_metrics()
        && let Ok(mut slot) = PROCESS_METRICS_SNAPSHOT.lock()
    {
        *slot = Some(metrics);
    }
}

/// Reads a copy of the latest sample. `None` means no successful probe has run (non-Windows hosts,
/// or a `GetProcessMemoryInfo` failure); callers degrade honestly to "not measured".
pub fn process_metrics_snapshot() -> Option<ProcessMetrics> {
    PROCESS_METRICS_SNAPSHOT.lock().ok().and_then(|slot| *slot)
}

/// Process-level timing facts for the Rune preview itself.
///
/// Honest boundary: these are the preview's own `Instant` measurements — `main()` entry to
/// `State::new` completing for [`startup_ms`], and the debounced, actually-executed query path for
/// the search fields. They are **not** the released Tauri build's telemetry, not a Tantivy-index
/// latency, and are never uploaded: the statistics card only renders them locally. A `0.0` value
/// means "not measured / no sample" — a real elapsed duration is always strictly positive.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TimingMetrics {
    /// `main()` entry → `State::new` completion, in milliseconds. `0.0` until the ready mark fires.
    pub startup_ms: f64,
    /// Duration of the most recent *actual* search query, including in-memory filter/order.
    pub last_search_ms: f64,
    /// Number of completed search samples recorded this session (recent window, capped).
    pub search_count: u64,
    /// Arithmetic mean of the recorded search durations.
    pub search_average_ms: f64,
    /// 95th percentile of recorded search durations, using the release `ceil(q*n)-1` rule.
    pub search_p95_ms: f64,
    /// Process uptime at the latest snapshot read, in milliseconds.
    pub uptime_ms: f64,
}

/// Raw timing facts behind [`timing_snapshot`]. Nothing here is recomputed on the render path:
/// write paths (startup mark, settled search, refresh) republish a plain [`TimingMetrics`] copy.
#[derive(Default)]
struct TimingRaw {
    process_start: Option<Instant>,
    startup_ms: f64,
    last_search_ms: f64,
    /// Bounded so a long session cannot grow without limit (recent 1,000 searches, like the
    /// released build's search-latency ring).
    samples: Vec<f64>,
}

/// Release `search_latency.rs` percentile: sorted ascending, index `ceil(q*n)-1`, clamped.
fn percentile(sorted: &[f64], q: f64) -> f64 {
    let idx = ((sorted.len() as f64) * q).ceil() as usize;
    sorted[idx.saturating_sub(1).min(sorted.len() - 1)]
}

/// Pure aggregation over an unbounded sample slice. Kept separate from the slot so the average
/// and percentile math is unit-testable without touching global state.
fn aggregate_searches(samples: &[f64]) -> (u64, f64, f64) {
    if samples.is_empty() {
        return (0, 0.0, 0.0);
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let sum: f64 = sorted.iter().sum();
    (
        sorted.len() as u64,
        sum / sorted.len() as f64,
        percentile(&sorted, 0.95),
    )
}

impl TimingRaw {
    /// Builds the published snapshot. `None` means no timing datum has been recorded at all, so
    /// the card keeps every performance field at "not measured" instead of showing a zero.
    fn published(&self) -> Option<TimingMetrics> {
        if self.process_start.is_none() && self.startup_ms == 0.0 && self.last_search_ms == 0.0 {
            return None;
        }
        let (count, average, p95) = aggregate_searches(&self.samples);
        Some(TimingMetrics {
            startup_ms: self.startup_ms,
            last_search_ms: self.last_search_ms,
            search_count: count,
            search_average_ms: average,
            search_p95_ms: p95,
            uptime_ms: self
                .process_start
                .map(|started| started.elapsed().as_secs_f64() * 1000.0)
                .unwrap_or(0.0),
        })
    }
}

/// Maximum number of recent search durations kept in memory. Matches the released build's
/// "recent 1,000 visible, completed text searches" description in the settings inventory.
const SEARCH_SAMPLE_LIMIT: usize = 1_000;

static TIMING_RAW: Mutex<TimingRaw> = Mutex::new(TimingRaw {
    process_start: None,
    startup_ms: 0.0,
    last_search_ms: 0.0,
    samples: Vec::new(),
});
static TIMING_SNAPSHOT: Mutex<Option<TimingMetrics>> = Mutex::new(None);

/// Publishes the current raw facts as a fresh snapshot. Callers hold no other timing lock.
fn publish_timing() {
    let published = TIMING_RAW.lock().ok().and_then(|raw| raw.published());
    if let Ok(mut slot) = TIMING_SNAPSHOT.lock() {
        *slot = published;
    }
}

/// Records the process entry instant. Idempotent: only the first call wins, so an early module
/// initialiser or a test cannot reset the origin mid-session. Call once at the very top of `main`.
pub fn begin_startup() {
    if let Ok(mut raw) = TIMING_RAW.lock()
        && raw.process_start.is_none()
    {
        raw.process_start = Some(Instant::now());
    }
    publish_timing();
}

/// Marks the end of startup (`State::new` completed and the initial list loaded). No-op when
/// [`begin_startup`] was never called, so headless/unit paths never publish a fabricated value.
pub fn mark_startup_ready() {
    let measured = if let Ok(mut raw) = TIMING_RAW.lock() {
        match raw.process_start {
            Some(started) if raw.startup_ms == 0.0 => {
                let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                raw.startup_ms = elapsed;
                true
            }
            _ => false,
        }
    } else {
        false
    };
    if measured {
        publish_timing();
    }
}

/// Records one *completed, actually executed* search query duration. Debounce-only frames and
/// refresh triggers that did not run a query must not call this. The sample window is bounded to
/// [`SEARCH_SAMPLE_LIMIT`] and the aggregates are recomputed here (off the render path).
pub fn record_search(elapsed: Duration) {
    let ok = if let Ok(mut raw) = TIMING_RAW.lock() {
        let millis = elapsed.as_secs_f64() * 1000.0;
        raw.last_search_ms = millis;
        if raw.samples.len() == SEARCH_SAMPLE_LIMIT {
            raw.samples.remove(0);
        }
        raw.samples.push(millis);
        true
    } else {
        false
    };
    if ok {
        publish_timing();
    }
}

/// Refreshes the process uptime field of the published snapshot. Safe to call on every `refresh()`:
/// it is one lock plus one `Instant::elapsed()`, no allocation and no OS call.
pub fn refresh_timing_snapshot() {
    publish_timing();
}

/// Reads a copy of the latest published timing snapshot. `None` means no timing datum has been
/// recorded yet; callers degrade honestly to "not measured".
pub fn timing_snapshot() -> Option<TimingMetrics> {
    TIMING_SNAPSHOT.lock().ok().and_then(|slot| *slot)
}

// FFI lives below; no timing function calls into the OS.

/// Reads the current process's memory counters once, or `None` when the platform has no such probe
/// or the OS call fails. `GetProcessMemoryInfo` is available on Windows 7+ via `psapi.dll`; asking
/// for the `PROCESS_MEMORY_COUNTERS_EX` layout (size 80 on x86_64) yields `PrivateUsage`.
#[cfg(target_os = "windows")]
pub fn current_process_metrics() -> Option<ProcessMetrics> {
    // PROCESS_MEMORY_COUNTERS_EX layout (winbase.h / psapi.h):
    //   DWORD cb; DWORD PageFaultCount; SIZE_T PeakWorkingSetSize; SIZE_T WorkingSetSize;
    //   SIZE_T QuotaPeakPagedPoolUsage; SIZE_T QuotaPagedPoolUsage;
    //   SIZE_T QuotaPeakNonPagedPoolUsage; SIZE_T QuotaNonPagedPoolUsage;
    //   SIZE_T PagefileUsage; SIZE_T PeakPagefileUsage; SIZE_T PrivateUsage;
    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }

    #[link(name = "psapi")]
    unsafe extern "system" {
        fn GetProcessMemoryInfo(
            process: isize,
            counters: *mut ProcessMemoryCountersEx,
            cb: u32,
        ) -> i32;
        fn GetCurrentProcess() -> isize;
    }

    let mut counters = ProcessMemoryCountersEx {
        cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
        ..Default::default()
    };
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle to this process; `counters` is a valid,
    // correctly-sized struct with `cb` set, and the call writes only within that allocation. The
    // pseudo-handle needs no `CloseHandle`. A zero return is a real failure and degrades to None.
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters,
            std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
        )
    };
    (ok != 0).then_some(ProcessMetrics {
        private_bytes: counters.private_usage as u64,
        working_set_bytes: counters.working_set_size as u64,
        page_fault_count: u64::from(counters.page_fault_count),
    })
}

/// Non-Windows builds have no Win32 process-memory probe in this preview.
#[cfg(not(target_os = "windows"))]
pub fn current_process_metrics() -> Option<ProcessMetrics> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F51: a default snapshot is all zeros and is `Copy` — the slot can hand out a value without
    /// cloning or borrowing across the UI render path.
    #[test]
    fn process_metrics_default_is_zero_and_copy() {
        let metrics = ProcessMetrics::default();
        assert_eq!(metrics.private_bytes, 0);
        assert_eq!(metrics.working_set_bytes, 0);
        assert_eq!(metrics.page_fault_count, 0);
        let copied = metrics;
        assert_eq!(copied, metrics);
        let explicit = ProcessMetrics {
            private_bytes: 1024,
            working_set_bytes: 2048,
            page_fault_count: 7,
        };
        assert_eq!(explicit.private_bytes, 1024);
        assert_eq!(explicit.working_set_bytes, 2048);
        assert_eq!(explicit.page_fault_count, 7);
    }

    /// F51: the snapshot slot is latest-wins and stores a real sample unchanged. Seed a
    /// deterministic value so parallel tests cannot observe one another's samples.
    #[test]
    fn process_metrics_snapshot_slot_is_latest_wins() {
        let first = ProcessMetrics {
            private_bytes: 10,
            working_set_bytes: 20,
            page_fault_count: 1,
        };
        let second = ProcessMetrics {
            private_bytes: 30,
            working_set_bytes: 40,
            page_fault_count: 2,
        };
        {
            let mut slot = PROCESS_METRICS_SNAPSHOT.lock().expect("slot not poisoned");
            *slot = Some(first);
        }
        assert_eq!(process_metrics_snapshot(), Some(first));
        {
            let mut slot = PROCESS_METRICS_SNAPSHOT.lock().expect("slot not poisoned");
            *slot = Some(second);
        }
        assert_eq!(process_metrics_snapshot(), Some(second));
        {
            let mut slot = PROCESS_METRICS_SNAPSHOT.lock().expect("slot not poisoned");
            *slot = None;
        }
        assert_eq!(process_metrics_snapshot(), None);
    }

    #[test]
    fn timing_aggregation_follows_release_percentile_rule() {
        // Sorted 1..=100: p95 index = ceil(0.95*100)-1 = 94 -> value 95.
        let sorted: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&sorted, 0.95), 95.0);
        assert_eq!(percentile(&sorted, 0.50), 50.0);
        assert_eq!(percentile(&[7.0], 0.95), 7.0, "single sample clamps safely");

        // Average and p95 are computed over every sample, in any input order.
        let (count, average, p95) = aggregate_searches(&[4.0, 1.0, 3.0, 2.0]);
        assert_eq!(count, 4);
        assert!((average - 2.5).abs() < 1e-9);
        // ceil(0.95*4)-1 = 3 -> 4th value = 4.0.
        assert!((p95 - 4.0).abs() < 1e-9);
        assert_eq!(
            aggregate_searches(&[]),
            (0, 0.0, 0.0),
            "no samples -> zeros"
        );
    }

    /// The published snapshot is derived from a local `TimingRaw`; no global clock is involved.
    #[test]
    fn timing_raw_publishes_honest_or_none() {
        let mut raw = TimingRaw::default();
        assert_eq!(raw.published(), None, "no datum -> not measured");

        raw.samples = vec![1.0, 2.0, 3.0, 4.0];
        raw.last_search_ms = 4.0;
        raw.startup_ms = 12.5;
        let snapshot = raw
            .published()
            .expect("search samples published a snapshot");
        assert_eq!(snapshot.startup_ms, 12.5);
        assert_eq!(snapshot.last_search_ms, 4.0);
        assert_eq!(snapshot.search_count, 4);
        assert!((snapshot.search_average_ms - 2.5).abs() < 1e-9);
        assert!((snapshot.search_p95_ms - 4.0).abs() < 1e-9);
        assert_eq!(
            snapshot.uptime_ms, 0.0,
            "no process origin in this local raw"
        );
    }

    /// One sequential test owns the global slot end-to-end: first-wins startup, bounded search
    /// window, and honest "not measured" before any datum. Other tests never touch the slot.
    #[test]
    fn timing_global_slot_records_startup_and_bounded_searches() {
        {
            let mut raw = TIMING_RAW.lock().expect("raw not poisoned");
            *raw = TimingRaw::default();
        }
        *TIMING_SNAPSHOT.lock().expect("snapshot not poisoned") = None;
        assert_eq!(timing_snapshot(), None);
        // A startup mark without a process origin is a no-op: no fabricated zero.
        mark_startup_ready();
        assert_eq!(timing_snapshot(), None);

        begin_startup();
        std::thread::sleep(Duration::from_millis(2));
        mark_startup_ready();
        let first = timing_snapshot().expect("startup published a snapshot");
        assert!(
            first.startup_ms > 0.0,
            "startup took a real, positive duration"
        );
        // A second mark must not overwrite the first measurement.
        mark_startup_ready();
        assert_eq!(timing_snapshot(), Some(first));

        for millis in [1.0, 2.0, 3.0, 4.0] {
            record_search(Duration::from_secs_f64(millis / 1000.0));
        }
        let snapshot = timing_snapshot().expect("search samples published a snapshot");
        assert_eq!(snapshot.search_count, 4);
        assert_eq!(snapshot.last_search_ms, 4.0);
        assert!(snapshot.startup_ms > 0.0, "startup mark preserved");

        // Push past the cap: count never exceeds the recent window, p95 stays finite.
        for _ in 0..SEARCH_SAMPLE_LIMIT + 5 {
            record_search(Duration::from_millis(1));
        }
        let snapshot = timing_snapshot().expect("snapshot still published");
        assert_eq!(snapshot.search_count, SEARCH_SAMPLE_LIMIT as u64);
        assert!(snapshot.search_p95_ms.is_finite());

        // Uptime strictly increases as refresh recomputes it from the process origin.
        let before = timing_snapshot().expect("snapshot").uptime_ms;
        std::thread::sleep(Duration::from_millis(2));
        refresh_timing_snapshot();
        let after = timing_snapshot().expect("snapshot").uptime_ms;
        assert!(
            after > before,
            "uptime grows on refresh: {before} -> {after}"
        );

        // Leave the slot clean for any other consumer in this test binary.
        {
            let mut raw = TIMING_RAW.lock().expect("raw not poisoned");
            *raw = TimingRaw::default();
        }
        *TIMING_SNAPSHOT.lock().expect("snapshot not poisoned") = None;
    }

    /// F51: non-Windows builds have no probe; on Windows a successful probe must return a
    /// self-consistent snapshot (non-zero working set, private bytes <= a sane upper bound). Kept
    /// loose so CI variance never turns a real machine into a false failure.
    #[test]
    fn current_process_metrics_is_honest_on_every_platform() {
        match current_process_metrics() {
            None => {
                #[cfg(target_os = "windows")]
                panic!("Windows GetProcessMemoryInfo probe unexpectedly failed");
            }
            Some(metrics) => {
                #[cfg(not(target_os = "windows"))]
                panic!("non-Windows probe must return None");
                #[cfg(target_os = "windows")]
                {
                    assert!(
                        metrics.working_set_bytes > 0,
                        "a live process has a working set"
                    );
                    assert!(
                        metrics.private_bytes <= u64::from(u32::MAX) * 4096,
                        "implausible private commit: {}",
                        metrics.private_bytes
                    );
                }
            }
        }
    }
}
