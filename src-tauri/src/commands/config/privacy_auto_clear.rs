//! Optional system-clipboard auto-clear timer.
//!
//! When `privacy.auto_clear_clipboard_minutes` is one of the offered intervals
//! (1/5/15/30 minutes), the worker watches the clipboard revision counter and
//! clears the system clipboard once the interval has passed since the last
//! observed copy. History records and favorites are never deleted by this
//! timer; it only empties the system clipboard.
//!
//! Every clipboard revision change restarts the countdown, and the clear is
//! guarded by the revision number, so content copied after a deadline is
//! kept. Disabled (`0`, the default) leaves the worker idle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::config::ConfigStore;
use crate::platform::{self, PlatformClipboard};

/// How often the worker samples the clipboard revision. The timer operates in
/// whole minutes, so a 500ms poll keeps wakeups cheap while still reacting
/// promptly to copies.
const POLL_INTERVAL: Duration = Duration::from_millis(500);

fn auto_clear_delay_ms(minutes: u32) -> Option<u64> {
    crate::config::AUTO_CLEAR_CLIPBOARD_MINUTES
        .contains(&minutes)
        .then(|| u64::from(minutes) * 60_000)
}

/// Pure timer state. All times are monotonic milliseconds supplied by the
/// caller, which keeps the decisions testable without sleeping.
#[derive(Debug, Default)]
pub(crate) struct AutoClearState {
    tracked_sequence: Option<u32>,
    armed_at_ms: Option<u64>,
    deadline_ms: Option<u64>,
}

impl AutoClearState {
    /// Advances the timer by one observation of the clipboard.
    ///
    /// Returns `Some(sequence)` once when the content observed at `sequence`
    /// has reached its deadline and should now be cleared under that revision
    /// guard. Until the clipboard revision changes again, later polls return
    /// `None`; the caller reports the post-clear revision through
    /// [`Self::mark_cleared`]. A disabled or unsupported interval, or a
    /// platform without a revision counter, resets the timer and returns
    /// `None`.
    pub(crate) fn poll(&mut self, now_ms: u64, sequence: Option<u32>, minutes: u32) -> Option<u32> {
        let Some(delay_ms) = auto_clear_delay_ms(minutes) else {
            self.reset();
            return None;
        };
        let Some(sequence) = sequence else {
            self.reset();
            return None;
        };
        if self.tracked_sequence != Some(sequence) {
            // New (or first observed) clipboard content: start a fresh
            // countdown from this observation.
            self.tracked_sequence = Some(sequence);
            self.armed_at_ms = Some(now_ms);
            self.deadline_ms = Some(now_ms.saturating_add(delay_ms));
            return None;
        }
        // The clipboard was cleared for this revision and nothing new has
        // been copied yet: stay idle instead of re-clearing an empty
        // clipboard on every poll.
        let armed_at_ms = self.armed_at_ms?;
        // The configured interval may change while content sits on the
        // clipboard; measure it from the original observation time.
        let deadline_ms = armed_at_ms.saturating_add(delay_ms);
        self.deadline_ms = Some(deadline_ms);
        if now_ms >= deadline_ms {
            Some(sequence)
        } else {
            None
        }
    }

    /// Records that the clipboard revision is now `post_clear_sequence` after
    /// a successful clear. The timer idles until the revision changes again.
    pub(crate) fn mark_cleared(&mut self, post_clear_sequence: Option<u32>) {
        self.tracked_sequence = post_clear_sequence;
        self.armed_at_ms = None;
        self.deadline_ms = None;
    }

    fn reset(&mut self) {
        self.tracked_sequence = None;
        self.armed_at_ms = None;
        self.deadline_ms = None;
    }
}

/// Runs one worker tick with an already-resolved interval. Returns whether
/// the system clipboard was cleared by this tick.
pub(crate) fn run_auto_clear_tick(
    platform: &dyn PlatformClipboard,
    state: &mut AutoClearState,
    now_ms: u64,
    minutes: Option<u32>,
) -> bool {
    let Some(minutes) = minutes else {
        // Configuration lock unavailable: skip this tick without touching the
        // timer so a transient failure does not restart the countdown.
        return false;
    };
    let Some(sequence) = state.poll(now_ms, platform.read_clipboard_sequence(), minutes) else {
        return false;
    };
    match platform.clear_clipboard_if_sequence(sequence) {
        Ok(true) => {
            state.mark_cleared(platform.read_clipboard_sequence());
            crate::log_event!(
                "[auto-clear] cleared the system clipboard after {minutes} minute(s)"
            );
            true
        }
        // The revision moved on before the clear (a newer copy arrived); the
        // next poll sees the new revision and starts a fresh countdown.
        Ok(false) => false,
        // Leave the timer armed: the clipboard may be held by another
        // application right now, and the next poll retries the guarded clear.
        Err(error) => {
            crate::log_warn!("[auto-clear] failed to clear the system clipboard: {error}");
            false
        }
    }
}

fn configured_auto_clear_minutes(app: &AppHandle) -> Option<u32> {
    let config = app.try_state::<Mutex<ConfigStore>>()?;
    match config.lock() {
        Ok(config) => Some(config.auto_clear_clipboard_minutes()),
        Err(_) => {
            crate::log_warn!("[auto-clear] configuration lock is poisoned; skipping tick");
            None
        }
    }
}

fn run_auto_clear_loop(
    app: &AppHandle,
    stop_flag: &AtomicBool,
    stop_receiver: &mpsc::Receiver<()>,
) {
    let started = Instant::now();
    let mut state = AutoClearState::default();
    let platform = platform::platform();
    loop {
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }
        let now_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        run_auto_clear_tick(
            platform,
            &mut state,
            now_ms,
            configured_auto_clear_minutes(app),
        );
        if crate::commands::signal::wait_for_stop(stop_receiver, stop_flag, POLL_INTERVAL) {
            break;
        }
    }
}

/// Background worker that applies the optional clipboard auto-clear setting.
/// Mirrors the `CleanupWorker` lifecycle: a stop flag, a wakeup channel so
/// shutdown does not wait out the poll interval, and a bounded join.
pub struct ClipboardAutoClearWorker {
    stop_flag: Arc<AtomicBool>,
    stop_sender: Mutex<Option<mpsc::Sender<()>>>,
    handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl ClipboardAutoClearWorker {
    pub fn start(app: AppHandle) -> Result<Self, String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let worker_flag = Arc::clone(&stop_flag);
        let (stop_sender, stop_receiver) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("clipboard-auto-clear".to_owned())
            .spawn(move || run_auto_clear_loop(&app, &worker_flag, &stop_receiver))
            .map_err(|error| format!("failed to start clipboard auto-clear worker: {error}"))?;

        Ok(Self {
            stop_flag,
            stop_sender: Mutex::new(Some(stop_sender)),
            handle: Mutex::new(Some(handle)),
        })
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(sender) = self
            .stop_sender
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            let _ = sender.send(());
        }

        let handle = self
            .handle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(handle) = handle {
            if handle.thread().id() == thread::current().id() {
                return;
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while !handle.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(50));
            }
            if handle.is_finished() {
                if handle.join().is_err() {
                    crate::log_error!(
                        "[auto-clear] clipboard auto-clear thread terminated with a panic"
                    );
                }
            } else {
                crate::log_error!(
                    "[auto-clear] clipboard auto-clear thread did not finish within 5s of stop; detaching"
                );
            }
        }
    }
}

impl Drop for ClipboardAutoClearWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::clipboard_snapshot::ClipboardContents;
    use crate::platform::{ClipboardImageData, ForegroundApp};
    use std::cell::{Cell, RefCell};
    use std::path::Path;

    const MINUTE_MS: u64 = 60_000;

    #[test]
    fn disabled_or_unsupported_interval_never_arms_or_clears() {
        let mut state = AutoClearState::default();
        assert_eq!(state.poll(0, Some(3), 0), None);
        assert_eq!(state.poll(10 * MINUTE_MS, Some(3), 0), None);
        assert_eq!(state.poll(0, Some(3), 7), None);
        assert_eq!(state.poll(MINUTE_MS, Some(3), 120), None);
        assert_eq!(state.poll(0, None, 1), None);
    }

    #[test]
    fn clears_once_after_the_configured_interval_without_new_copies() {
        let mut state = AutoClearState::default();
        assert_eq!(state.poll(0, Some(3), 5), None);
        assert_eq!(state.poll(5 * MINUTE_MS - 1, Some(3), 5), None);
        assert_eq!(state.poll(5 * MINUTE_MS, Some(3), 5), Some(3));
        // Still armed until the caller acknowledges the clear.
        assert_eq!(state.poll(5 * MINUTE_MS + 500, Some(3), 5), Some(3));
        state.mark_cleared(Some(4));
        // Idle after the clear until a new revision appears.
        assert_eq!(state.poll(6 * MINUTE_MS, Some(4), 5), None);
        assert_eq!(state.poll(30 * MINUTE_MS, Some(4), 5), None);
    }

    #[test]
    fn every_new_clipboard_revision_restarts_the_countdown() {
        let mut state = AutoClearState::default();
        assert_eq!(state.poll(0, Some(3), 1), None);
        assert_eq!(state.poll(30_000, Some(3), 1), None);
        // A new copy arrives before the deadline: restart from this moment.
        assert_eq!(state.poll(40_000, Some(4), 1), None);
        assert_eq!(state.poll(MINUTE_MS, Some(4), 1), None);
        assert_eq!(state.poll(40_000 + MINUTE_MS, Some(4), 1), Some(4));
    }

    #[test]
    fn changing_the_interval_measures_from_the_original_observation() {
        let mut state = AutoClearState::default();
        assert_eq!(state.poll(0, Some(3), 30), None);
        // Shortening the interval after 4 minutes clears on the next poll
        // rather than waiting a fresh 1 minute from the change.
        assert_eq!(state.poll(4 * MINUTE_MS, Some(3), 1), Some(3));
        // Lengthening it postpones the deadline.
        let mut state = AutoClearState::default();
        assert_eq!(state.poll(0, Some(3), 1), None);
        assert_eq!(state.poll(MINUTE_MS, Some(3), 15), None);
        assert_eq!(state.poll(15 * MINUTE_MS, Some(3), 15), Some(3));
    }

    #[test]
    fn disabling_the_timer_forgets_the_observed_revision() {
        let mut state = AutoClearState::default();
        assert_eq!(state.poll(0, Some(3), 1), None);
        assert_eq!(state.poll(MINUTE_MS, Some(3), 0), None);
        // Re-enabling restarts the countdown from the moment it was enabled.
        assert_eq!(state.poll(2 * MINUTE_MS, Some(3), 1), None);
        assert_eq!(state.poll(3 * MINUTE_MS - 1, Some(3), 1), None);
        assert_eq!(state.poll(3 * MINUTE_MS, Some(3), 1), Some(3));
    }

    struct FakeClipboard {
        sequence: Cell<Option<u32>>,
        clear_result: RefCell<Result<bool, String>>,
        cleared_for: RefCell<Vec<u32>>,
        bump_sequence_on_clear: bool,
    }

    impl FakeClipboard {
        fn new(sequence: u32) -> Self {
            Self {
                sequence: Cell::new(Some(sequence)),
                clear_result: RefCell::new(Ok(true)),
                cleared_for: RefCell::new(Vec::new()),
                bump_sequence_on_clear: true,
            }
        }
    }

    impl PlatformClipboard for FakeClipboard {
        fn read_clipboard_sequence(&self) -> Option<u32> {
            self.sequence.get()
        }
        fn read_clipboard_text(&self) -> Option<String> {
            None
        }
        fn read_clipboard_image(&self) -> Option<(ClipboardImageData, u32, u32)> {
            None
        }
        fn read_clipboard_file_paths(&self) -> Vec<String> {
            Vec::new()
        }
        fn read_clipboard_contents(&self) -> ClipboardContents {
            ClipboardContents::default()
        }
        fn clear_clipboard_if_sequence(&self, expected: u32) -> Result<bool, String> {
            let result = self.clear_result.borrow().clone();
            if result == Ok(true) {
                if self.sequence.get() != Some(expected) {
                    return Ok(false);
                }
                self.cleared_for.borrow_mut().push(expected);
                if self.bump_sequence_on_clear {
                    self.sequence.set(expected.checked_add(1));
                }
            }
            result
        }
        fn get_foreground_app(&self) -> ForegroundApp {
            ForegroundApp::empty()
        }
        fn write_clipboard_text_with_self_trigger(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn extract_app_icon(&self, _: &Path, _: &str, _: &str) -> Option<String> {
            None
        }
    }

    #[test]
    fn tick_clears_the_clipboard_once_and_waits_for_the_next_copy() {
        let clipboard = FakeClipboard::new(10);
        let mut state = AutoClearState::default();
        assert!(!run_auto_clear_tick(&clipboard, &mut state, 0, Some(1)));
        assert!(!run_auto_clear_tick(
            &clipboard,
            &mut state,
            MINUTE_MS - 1,
            Some(1)
        ));
        assert!(run_auto_clear_tick(
            &clipboard,
            &mut state,
            MINUTE_MS,
            Some(1)
        ));
        assert_eq!(*clipboard.cleared_for.borrow(), vec![10]);
        // The clear bumped the revision to 11; nothing new was copied, so the
        // timer stays idle instead of clearing again.
        assert!(!run_auto_clear_tick(
            &clipboard,
            &mut state,
            3 * MINUTE_MS,
            Some(1)
        ));
        assert_eq!(*clipboard.cleared_for.borrow(), vec![10]);

        // A new copy at revision 12 starts a fresh countdown.
        clipboard.sequence.set(Some(12));
        assert!(!run_auto_clear_tick(
            &clipboard,
            &mut state,
            4 * MINUTE_MS,
            Some(1)
        ));
        assert!(run_auto_clear_tick(
            &clipboard,
            &mut state,
            5 * MINUTE_MS,
            Some(1)
        ));
        assert_eq!(*clipboard.cleared_for.borrow(), vec![10, 12]);
    }

    #[test]
    fn tick_retries_after_a_failed_clear_and_skips_when_config_unavailable() {
        let clipboard = FakeClipboard::new(5);
        let mut state = AutoClearState::default();
        *clipboard.clear_result.borrow_mut() = Err("clipboard busy".to_owned());
        assert!(!run_auto_clear_tick(&clipboard, &mut state, 0, Some(1)));
        assert!(!run_auto_clear_tick(
            &clipboard,
            &mut state,
            MINUTE_MS,
            Some(1)
        ));
        assert!(clipboard.cleared_for.borrow().is_empty());
        *clipboard.clear_result.borrow_mut() = Ok(true);
        assert!(run_auto_clear_tick(
            &clipboard,
            &mut state,
            MINUTE_MS + 500,
            Some(1)
        ));
        assert_eq!(*clipboard.cleared_for.borrow(), vec![5]);

        // A tick where the config could not be read must not disturb the
        // armed countdown.
        let clipboard = FakeClipboard::new(7);
        let mut state = AutoClearState::default();
        assert!(!run_auto_clear_tick(&clipboard, &mut state, 0, Some(1)));
        assert!(!run_auto_clear_tick(
            &clipboard,
            &mut state,
            MINUTE_MS / 2,
            None
        ));
        assert!(run_auto_clear_tick(
            &clipboard,
            &mut state,
            MINUTE_MS,
            Some(1)
        ));
        assert_eq!(*clipboard.cleared_for.borrow(), vec![7]);
    }

    #[test]
    fn tick_skips_a_revision_that_changed_before_the_clear() {
        let mut clipboard = FakeClipboard::new(5);
        clipboard.bump_sequence_on_clear = false;
        let mut state = AutoClearState::default();
        assert!(!run_auto_clear_tick(&clipboard, &mut state, 0, Some(1)));
        // A newer copy lands right at the deadline: the guarded clear
        // observes revision 6 and refuses to erase it.
        clipboard.sequence.set(Some(6));
        assert!(!run_auto_clear_tick(
            &clipboard,
            &mut state,
            MINUTE_MS,
            Some(1)
        ));
        assert!(clipboard.cleared_for.borrow().is_empty());
        // The new revision 6 is now tracked from this observation.
        assert!(!run_auto_clear_tick(
            &clipboard,
            &mut state,
            MINUTE_MS + 10,
            Some(1)
        ));
        assert!(run_auto_clear_tick(
            &clipboard,
            &mut state,
            MINUTE_MS + 10 + MINUTE_MS,
            Some(1)
        ));
        assert_eq!(*clipboard.cleared_for.borrow(), vec![6]);
    }

    #[test]
    fn tick_on_platform_without_sequence_never_clears() {
        let clipboard = FakeClipboard::new(1);
        clipboard.sequence.set(None);
        let mut state = AutoClearState::default();
        assert!(!run_auto_clear_tick(&clipboard, &mut state, 0, Some(1)));
        assert!(!run_auto_clear_tick(
            &clipboard,
            &mut state,
            10 * MINUTE_MS,
            Some(1)
        ));
        assert!(clipboard.cleared_for.borrow().is_empty());
    }
}
