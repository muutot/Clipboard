//! Pure, I/O-free OCR queue skeleton for the Rune preview build.
//!
//! This module mirrors the released worker's queue semantics (single worker,
//! 500 ms poll, three passes with 1/2/4 s backoff, same-hash dedupe, and
//! startup requeue of interrupted work) without depending on `ocr.rs`, any
//! engine, threads, or storage. Threads, wakers, and the 500 ms poll loop
//! belong to the application layer; this module only owns state transitions.
//!
//! Contract anchors: `dsh/rune-ocr-contract.md` §1.2 (lines 41-52), §3.3
//! (lines 142-147), §5 P1 (line 172). Released baseline: `ocr/worker.rs`
//! lines 22-29 (`MAX_RECOGNITION_ATTEMPTS` / `retry_backoff`) and 351-379
//! (`handle_recognition_failure`).

use std::collections::HashMap;

/// Single-worker poll cadence in milliseconds.
///
/// The queue itself is passive: the application calls [`OcrQueue::next_due`]
/// on this cadence. Keeping the constant here documents the contract without
/// introducing a timer or a thread.
pub const POLL_INTERVAL_MS: u64 = 500;

/// Total recognition passes for one image, the first attempt included.
/// Mirrors the released `MAX_RECOGNITION_ATTEMPTS` (`ocr/worker.rs:22`).
pub const MAX_ATTEMPTS: u8 = 3;

/// Lifecycle of a queue entry.
///
/// [`OcrJobState::Retrying`] models the released in-memory `PendingRetry`
/// (`ocr/worker.rs:41-45`): the row stays `processing` in the database while
/// the retry waits out its backoff. `next_due` still surfaces it so the
/// application can claim it again once the delay has elapsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrJobState {
    /// Waiting for a worker; claimable once `due_ms` has passed.
    Pending,
    /// Claimed by the worker; recognition is in flight.
    Processing,
    /// A failed pass is waiting out its backoff before the next claim.
    Retrying,
    /// Recognition succeeded (terminal).
    Completed,
    /// Attempt budget exhausted (terminal).
    Dead,
}

impl OcrJobState {
    /// Whether the state can still become work for the worker.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Pending | Self::Processing | Self::Retrying)
    }

    /// Whether no further transition is expected.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Dead)
    }
}

/// Queue payload. Deliberately independent of `ocr.rs`: the P0 data types are
/// owned by another module, so this skeleton uses its own minimal job shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrJob {
    pub id: String,
    pub hash: String,
    /// Number of recognition passes already consumed.
    pub attempts: u8,
}

/// Earliest absolute time (ms) before the next pass after `attempts_made`
/// failures: 1 s / 2 s / 4 s for 0 / 1 / 2.
///
/// Mirrors `retry_backoff(attempts_made) = 1 << attempts_made.min(4)`
/// (`ocr/worker.rs:27-29`); the exponent is capped at 2 because a job never
/// reaches a third retry under [`MAX_ATTEMPTS`].
pub fn retry_backoff_ms(attempts_made: u8) -> u64 {
    1000u64 << u32::from(attempts_made.min(2))
}

#[derive(Debug, Clone)]
struct QueueEntry {
    job: OcrJob,
    state: OcrJobState,
    /// Earliest time at which this entry may be claimed again.
    due_ms: u64,
    /// Insertion order, used to break due-time ties stably.
    seq: u64,
}

/// In-memory queue with pure state transitions: no I/O, no engine, no threads.
#[derive(Debug, Default)]
pub struct OcrQueue {
    entries: HashMap<String, QueueEntry>,
    next_seq: u64,
}

impl OcrQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert a fresh job unless its `hash` is already present.
    ///
    /// Same-hash dedupe follows the released behavior: completion by hash is
    /// reused and inference is skipped (`dsh/rune-ocr-contract.md:50`). A
    /// rejected insert leaves the queue untouched.
    pub fn enqueue(&mut self, job: OcrJob) -> bool {
        if self
            .entries
            .values()
            .any(|entry| entry.job.hash == job.hash)
        {
            return false;
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        let id = job.id.clone();
        self.entries.insert(
            id,
            QueueEntry {
                job,
                state: OcrJobState::Pending,
                due_ms: 0,
                seq,
            },
        );
        true
    }

    /// Peek the earliest job whose due time has arrived at `now_ms`.
    ///
    /// `due_ms = 0` for a fresh job means it is claimable on the very next
    /// poll; a failed pass becomes claimable at `failure_time + backoff`.
    /// Ties break by insertion order, matching the released
    /// `created_at_ms ASC` claim order (`dsh/rune-ocr-contract.md:48`).
    /// This is a read-only peek: call [`OcrQueue::mark_processing`] to claim.
    pub fn next_due(&self, now_ms: u64) -> Option<OcrJob> {
        self.entries
            .values()
            .filter(|entry| matches!(entry.state, OcrJobState::Pending | OcrJobState::Retrying))
            .filter(|entry| entry.due_ms <= now_ms)
            .min_by_key(|entry| (entry.due_ms, entry.seq))
            .map(|entry| entry.job.clone())
    }

    /// Claim a pending or retrying job: transition to `Processing`.
    /// Returns `false` if the id is unknown or the job is already claimed/terminal.
    pub fn mark_processing(&mut self, id: &str) -> bool {
        match self.entries.get_mut(id) {
            Some(entry) if matches!(entry.state, OcrJobState::Pending | OcrJobState::Retrying) => {
                entry.state = OcrJobState::Processing;
                true
            }
            _ => false,
        }
    }

    /// Record one failed pass.
    ///
    /// Increments `attempts`, then either exhausts the budget and marks the
    /// job `Dead` (at three passes, matching `attempts_made >= 3` in
    /// `ocr/worker.rs:363`) or schedules another pass after the 1/2/4 s
    /// backoff. Active states are accepted so callers need not perform an
    /// explicit claim; terminal or unknown ids are rejected.
    pub fn mark_failed(&mut self, id: &str, now_ms: u64) -> Option<OcrJobState> {
        let entry = self.entries.get_mut(id)?;
        if !entry.state.is_active() {
            return None;
        }
        let attempts_made = entry.job.attempts;
        entry.job.attempts = attempts_made.saturating_add(1);
        if entry.job.attempts >= MAX_ATTEMPTS {
            entry.state = OcrJobState::Dead;
            entry.due_ms = 0;
        } else {
            entry.due_ms = now_ms.saturating_add(retry_backoff_ms(attempts_made));
            entry.state = OcrJobState::Retrying;
        }
        Some(entry.state)
    }

    /// Record a successful pass (terminal `Completed`).
    pub fn mark_completed(&mut self, id: &str) -> Option<OcrJobState> {
        let entry = self.entries.get_mut(id)?;
        if !entry.state.is_active() {
            return None;
        }
        entry.state = OcrJobState::Completed;
        entry.due_ms = 0;
        Some(entry.state)
    }

    /// Startup crash recovery: reset interrupted work to `Pending`.
    ///
    /// Both `Processing` and `Retrying` are reset because the released design
    /// keeps the database row in `processing` for the whole in-memory retry
    /// window (`dsh/rune-ocr-contract.md:49`); a crash loses the in-memory
    /// retry and `requeue_interrupted_ocr` makes the row immediately claimable
    /// again. Returns the number of entries reset.
    pub fn requeue_interrupted(&mut self) -> usize {
        let mut reset = 0;
        for entry in self.entries.values_mut() {
            if matches!(entry.state, OcrJobState::Processing | OcrJobState::Retrying) {
                entry.state = OcrJobState::Pending;
                entry.due_ms = 0;
                reset += 1;
            }
        }
        reset
    }

    /// Current state of a job, if present.
    pub fn state_of(&self, id: &str) -> Option<OcrJobState> {
        self.entries.get(id).map(|entry| entry.state)
    }

    /// Number of tracked jobs (including terminal ones).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, hash: &str) -> OcrJob {
        OcrJob {
            id: id.to_string(),
            hash: hash.to_string(),
            attempts: 0,
        }
    }

    #[test]
    fn enqueue_dedupes_by_hash() {
        let mut queue = OcrQueue::new();
        assert!(queue.enqueue(job("item-1", "hash-a")));
        assert_eq!(queue.len(), 1);

        // Same hash, different id: rejected, and the original entry survives.
        assert!(!queue.enqueue(job("item-2", "hash-a")));
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.state_of("item-1"), Some(OcrJobState::Pending));
        assert_eq!(queue.state_of("item-2"), None);

        // A different hash is accepted.
        assert!(queue.enqueue(job("item-3", "hash-b")));
        assert_eq!(queue.len(), 2);

        // Terminal jobs still occupy their hash, matching the released
        // "reuse by hash" intent until an explicit regenerate is implemented.
        assert!(queue.mark_completed("item-1").is_some());
        assert!(!queue.enqueue(job("item-4", "hash-a")));
    }

    #[test]
    fn backoff_timing_is_one_two_four_seconds() {
        assert_eq!(retry_backoff_ms(0), 1_000);
        assert_eq!(retry_backoff_ms(1), 2_000);
        assert_eq!(retry_backoff_ms(2), 4_000);
        // The exponent is capped, so larger counts cannot overflow the shift.
        assert_eq!(retry_backoff_ms(3), 4_000);
        assert_eq!(retry_backoff_ms(u8::MAX), 4_000);

        let mut queue = OcrQueue::new();
        assert!(queue.enqueue(job("item", "hash")));

        // Fresh job is claimable on the very next poll.
        assert_eq!(queue.next_due(0).map(|j| j.id), Some("item".to_string()));
        assert!(queue.mark_processing("item"));
        assert_eq!(queue.mark_failed("item", 0), Some(OcrJobState::Retrying));

        // First backoff: 1 s.
        assert_eq!(queue.next_due(999), None);
        assert_eq!(
            queue.next_due(1_000).map(|j| j.id),
            Some("item".to_string())
        );

        // Second backoff: 2 s from the failure time.
        assert!(queue.mark_processing("item"));
        assert_eq!(
            queue.mark_failed("item", 1_000),
            Some(OcrJobState::Retrying)
        );
        assert_eq!(queue.next_due(2_999), None);
        assert_eq!(
            queue.next_due(3_000).map(|j| j.id),
            Some("item".to_string())
        );
    }

    #[test]
    fn three_failures_mark_job_dead() {
        let mut queue = OcrQueue::new();
        assert!(queue.enqueue(job("item", "hash")));

        let first = queue.next_due(0).expect("fresh job is due");
        assert_eq!(first.attempts, 0);
        assert!(queue.mark_processing("item"));
        assert_eq!(queue.mark_failed("item", 0), Some(OcrJobState::Retrying));

        let second = queue.next_due(1_000).expect("due after 1 s backoff");
        assert_eq!(second.attempts, 1);
        assert!(queue.mark_processing("item"));
        assert_eq!(
            queue.mark_failed("item", 1_000),
            Some(OcrJobState::Retrying)
        );

        let third = queue.next_due(3_000).expect("due after 2 s backoff");
        assert_eq!(third.attempts, 2);
        assert!(queue.mark_processing("item"));
        assert_eq!(queue.mark_failed("item", 3_000), Some(OcrJobState::Dead));

        // Budget exhausted: attempts == 3, terminal, never claimable again.
        assert_eq!(queue.state_of("item"), Some(OcrJobState::Dead));
        assert_eq!(queue.len(), 1);
        assert!(queue.next_due(u64::MAX).is_none());
        // Further transitions are rejected.
        assert_eq!(queue.mark_failed("item", 4_000), None);
        assert!(!queue.mark_processing("item"));
    }

    #[test]
    fn requeue_interrupted_resets_processing_and_retrying() {
        let mut queue = OcrQueue::new();
        assert!(queue.enqueue(job("claimed", "hash-a")));
        assert!(queue.enqueue(job("pending", "hash-b")));
        assert!(queue.enqueue(job("retrying", "hash-c")));

        assert!(queue.mark_processing("claimed"));
        assert!(queue.mark_processing("retrying"));
        assert_eq!(
            queue.mark_failed("retrying", 0),
            Some(OcrJobState::Retrying)
        );

        // One job is still untouched, one is in flight, one is in backoff.
        assert_eq!(queue.state_of("claimed"), Some(OcrJobState::Processing));
        assert_eq!(queue.state_of("pending"), Some(OcrJobState::Pending));
        assert_eq!(queue.state_of("retrying"), Some(OcrJobState::Retrying));
        assert_eq!(queue.next_due(0).map(|j| j.id), Some("pending".to_string()));

        // Simulated restart: both interrupted states return to Pending with no
        // remaining delay, while the already-pending job is unchanged.
        assert_eq!(queue.requeue_interrupted(), 2);
        assert_eq!(queue.state_of("claimed"), Some(OcrJobState::Pending));
        assert_eq!(queue.state_of("retrying"), Some(OcrJobState::Pending));
        assert_eq!(queue.next_due(0).map(|j| j.id), Some("claimed".to_string()));

        // Idempotent: nothing is in flight any more.
        assert_eq!(queue.requeue_interrupted(), 0);
    }

    #[test]
    fn next_due_is_stable_fifo_across_equal_due_times() {
        let mut queue = OcrQueue::new();
        assert!(queue.enqueue(job("first", "hash-a")));
        assert!(queue.enqueue(job("second", "hash-b")));
        assert!(queue.enqueue(job("third", "hash-c")));

        assert_eq!(queue.next_due(0).map(|j| j.id), Some("first".to_string()));
        assert!(queue.mark_processing("first"));
        assert_eq!(queue.next_due(0).map(|j| j.id), Some("second".to_string()));
        assert!(queue.mark_processing("second"));
        assert_eq!(queue.next_due(0).map(|j| j.id), Some("third".to_string()));

        assert!(!queue.is_empty());
        assert_eq!(queue.len(), 3);
    }
}
