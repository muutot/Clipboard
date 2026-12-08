//! Process-level performance and memory probes for the Rune preview build.
//!
//! Honest boundary (F51): this module reports only the **current process's** Windows counters,
//! obtained from `psapi.dll`'s `GetProcessMemoryInfo`. It is a process-level probe — not the
//! released build's telemetry, not a whole-app process-group total, not a system-wide memory
//! figure, and not a JavaScript heap measurement. Every field the preview cannot measure stays
//! "not measured" in the statistics card instead of being fabricated.
//!
//! The FFI lives here (inside `clipboard-core`) because `clipboard-app` is `#![forbid(unsafe_code)]`
//! and may call only safe wrappers — the same arrangement `crate::platform` uses for Win32 calls.
//! Non-Windows builds have no probe: [`current_process_metrics`] returns `None` and the snapshot
//! helpers degrade honestly to `None`, so the card keeps its "not measured" label there.

use std::sync::Mutex;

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
