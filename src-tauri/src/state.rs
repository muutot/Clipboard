use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::thread;
use std::thread::JoinHandle;

use crate::content;
use crate::privacy::PrivacyManager;

/// Shared state for ignored applications list, synced between capture thread and Tauri commands.
/// Capture policy shared by every clipboard ingestion path.
#[derive(Clone)]
pub struct CaptureState {
    pub(crate) pause: Arc<crate::privacy::PauseControl>,
    pub(crate) max_file_copy_size_bytes: Arc<AtomicU64>,
    pub(crate) max_text_capture_bytes: Arc<AtomicU64>,
    pub(crate) ignored_apps: Arc<Mutex<Vec<String>>>,
    pub(crate) policy: Arc<CapturePolicy>,
    pub ingestion_guard: Arc<Mutex<()>>,
    /// Serializes managed-storage tree mutations (record renames) against
    /// orphan-cleanup scans. A rename persists the new paths in the database
    /// before moving the file; without this lock a concurrent cleanup could
    /// judge the not-yet-moved old file an orphan, delete it, and leave the
    /// rolled-back record pointing at a missing file. Deliberately separate
    /// from `ingestion_guard`: a minutes-long cleanup scan must never stall
    /// the capture loop.
    pub storage_maintenance_lock: Arc<Mutex<()>>,
    pub(crate) worker: Arc<Mutex<Option<CaptureWorker>>>,
}

#[derive(Clone)]
pub struct CapturePolicy {
    pub sensitive_patterns: Arc<RwLock<Vec<crate::privacy::SensitivePattern>>>,
    pub auto_tag_rules: Arc<RwLock<Vec<crate::tags::CompiledAutoTagRule>>>,
}

pub struct CaptureWorker {
    pub stop_flag: Arc<AtomicBool>,
    pub stop_sender: Option<mpsc::Sender<()>>,
    pub handle: Option<JoinHandle<()>>,
}

/// Shared state for self-trigger guard to prevent capturing app's own clipboard writes.
#[derive(Clone)]
pub struct SelfTriggerState(pub Arc<Mutex<content::self_trigger::SelfTriggerGuard>>);

impl CaptureState {
    pub fn new(
        privacy: &PrivacyManager,
        ignored_apps: Vec<String>,
        max_file_copy_size_bytes: u64,
        max_text_capture_bytes: u64,
    ) -> Self {
        let sensitive_patterns = privacy.sensitive_patterns.clone();
        Self {
            pause: privacy.pause_control(),
            max_file_copy_size_bytes: Arc::new(AtomicU64::new(max_file_copy_size_bytes)),
            max_text_capture_bytes: Arc::new(AtomicU64::new(max_text_capture_bytes)),
            ignored_apps: Arc::new(Mutex::new(normalize_app_list(&ignored_apps))),
            policy: Arc::new(CapturePolicy {
                sensitive_patterns: Arc::new(RwLock::new(sensitive_patterns)),
                auto_tag_rules: Arc::new(RwLock::new(Vec::new())),
            }),
            ingestion_guard: Arc::new(Mutex::new(())),
            storage_maintenance_lock: Arc::new(Mutex::new(())),
            worker: Arc::new(Mutex::new(None)),
        }
    }

    pub(crate) fn set_paused(&self, paused: bool) {
        self.pause.set_paused_raw(paused);
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.pause.is_paused()
    }

    pub(crate) fn pause_snapshot(&self) -> crate::privacy::PauseSnapshot {
        self.pause.snapshot()
    }

    pub(crate) fn set_skip_next_capture(&self, armed: bool) -> crate::privacy::PauseSnapshot {
        self.pause.set_skip_next_capture(armed)
    }

    pub(crate) fn take_skip_next_capture(&self) -> bool {
        self.pause.take_skip_next_capture()
    }

    /// Swaps the sensitive-content regex list at runtime. The capture thread
    /// reads the patterns through the same `RwLock`, so the change applies to
    /// the next clipboard event without a worker restart. A poisoned lock is
    /// recovered via `into_inner` rather than silently dropping the update.
    pub(crate) fn set_sensitive_patterns(&self, patterns: Vec<crate::privacy::SensitivePattern>) {
        let mut guard = match self.policy.sensitive_patterns.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = patterns;
    }

    /// Swaps the compiled auto-tag rules at runtime (same lock discipline as
    /// [`Self::set_sensitive_patterns`]).
    pub(crate) fn set_auto_tag_rules(&self, rules: Vec<crate::tags::CompiledAutoTagRule>) {
        let mut guard = match self.policy.auto_tag_rules.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = rules;
    }

    /// Tags whose rules match `text`. A poisoned lock is recovered via
    /// `into_inner` like every other capture lock; tagging is best-effort
    /// enrichment, so recovered stale rules are preferable to silent loss.
    pub(crate) fn match_auto_tags(&self, item: &crate::domain::ClipboardItem) -> Vec<String> {
        let text = if matches!(
            item.kind,
            crate::domain::ClipboardKind::Text | crate::domain::ClipboardKind::Link
        ) {
            item.text_content.as_deref().unwrap_or(&item.title)
        } else {
            &item.title
        };
        let source = item.source_app.as_deref().unwrap_or("");
        match self.policy.auto_tag_rules.read() {
            Ok(rules) => crate::tags::match_auto_tags(&rules, text, source, item.kind),
            Err(poisoned) => {
                crate::tags::match_auto_tags(&poisoned.into_inner(), text, source, item.kind)
            }
        }
    }

    pub(crate) fn set_max_file_copy_size_bytes(&self, value: u64) {
        self.max_file_copy_size_bytes.store(value, Ordering::SeqCst);
    }

    pub(crate) fn max_file_copy_size_bytes(&self) -> u64 {
        self.max_file_copy_size_bytes.load(Ordering::SeqCst)
    }

    pub(crate) fn set_max_text_capture_bytes(&self, value: u64) {
        self.max_text_capture_bytes.store(value, Ordering::SeqCst);
    }

    pub(crate) fn max_text_capture_bytes(&self) -> u64 {
        self.max_text_capture_bytes.load(Ordering::SeqCst)
    }

    pub(crate) fn set_ignored_apps(&self, apps: Vec<String>) -> Vec<String> {
        let normalized = normalize_app_list(&apps);
        match self.ignored_apps.lock() {
            Ok(mut ignored) => {
                *ignored = normalized.clone();
            }
            Err(poisoned) => {
                *poisoned.into_inner() = normalized.clone();
            }
        }
        normalized
    }

    pub(crate) fn ignored_apps(&self) -> Vec<String> {
        match self.ignored_apps.lock() {
            Ok(apps) => apps.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Why the capture loop would skip this clipboard change, or `None` when
    /// it may proceed. Used both by the skip decision and by the lightweight
    /// capture notice so the UI can name the reason without seeing content.
    pub(crate) fn skip_reason(
        &self,
        source_app: Option<&str>,
        text: Option<&str>,
    ) -> Option<CaptureSkipReason> {
        if self.is_paused() {
            return Some(CaptureSkipReason::Paused);
        }

        let ignored = match self.ignored_apps.lock() {
            Ok(apps) => apps,
            Err(poisoned) => poisoned.into_inner(),
        };
        self.policy.skip_reason(&ignored, source_app, text)
    }

    #[cfg(test)]
    pub(crate) fn should_skip(&self, source_app: Option<&str>, text: Option<&str>) -> bool {
        self.skip_reason(source_app, text).is_some()
    }

    /// Privacy gate for the manual text-ingestion paths (CLI paste and the
    /// local API `POST /paste`), which write to the database directly instead
    /// of going through the clipboard-worker pipeline. Without this check a
    /// paused or sensitive-filtered capture could still be persisted by
    /// invoking those entry points. Returns the rejection reason, or `None`
    /// when the text may be stored.
    pub(crate) fn reject_manual_text(&self, text: &str) -> Option<ManualTextRejection> {
        if self.is_paused() {
            return Some(ManualTextRejection::CapturePaused);
        }
        if text.len() as u64 > self.max_text_capture_bytes() {
            return Some(ManualTextRejection::TextTooLarge);
        }
        // No source app exists for a manual paste, so only the text rules
        // apply; an empty ignore list keeps the app branch inert.
        if let Some(CaptureSkipReason::SensitiveContent(kind)) =
            self.policy.skip_reason(&[], None, Some(text))
        {
            return Some(ManualTextRejection::SensitiveContent(kind));
        }
        None
    }

    pub fn install_worker(&self, worker: CaptureWorker) {
        self.stop_worker();
        let mut slot = self
            .worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = Some(worker);
    }

    pub fn stop_worker(&self) {
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(mut worker) = worker {
            worker.stop();
        }
    }

    pub fn worker_running(&self) -> bool {
        self.worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|worker| worker.handle.as_ref())
            .is_some_and(|handle| !handle.is_finished())
    }
}

impl CapturePolicy {
    fn skip_reason(
        &self,
        ignored_apps: &[String],
        source_app: Option<&str>,
        text: Option<&str>,
    ) -> Option<CaptureSkipReason> {
        // The user-managed ignore list (seeded with known password managers
        // by default) always wins.
        if source_app.is_some_and(|app| app_matches(app, ignored_apps)) {
            return Some(CaptureSkipReason::IgnoredApp);
        }

        let sensitive = text.and_then(|text| {
            // Privacy filtering must fail closed: if the lock was poisoned by
            // a panicking writer, still evaluate the recovered pattern list
            // instead of letting sensitive content through.
            let patterns = match self.sensitive_patterns.read() {
                Ok(patterns) => patterns,
                Err(poisoned) => poisoned.into_inner(),
            };
            crate::privacy::detect_sensitive_content(text, &patterns)
        });
        sensitive.map(CaptureSkipReason::SensitiveContent)
    }
}

/// Why the capture loop skipped a clipboard change before persistence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureSkipReason {
    Paused,
    IgnoredApp,
    SensitiveContent(crate::privacy::SensitiveContentKind),
}

/// Why a manual text-ingestion path (CLI paste, local API `POST /paste`)
/// refused to store a text. These paths bypass the clipboard-worker pipeline,
/// so they enforce the same privacy rules themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManualTextRejection {
    CapturePaused,
    TextTooLarge,
    SensitiveContent(crate::privacy::SensitiveContentKind),
}

impl ManualTextRejection {
    pub(crate) fn message(&self) -> &'static str {
        match self {
            Self::CapturePaused => "clipboard capture is paused",
            Self::TextTooLarge => "text exceeds the configured maximum capture size",
            Self::SensitiveContent(kind) => match kind {
                crate::privacy::SensitiveContentKind::CardNumber => {
                    "clipboard text matches a sensitive-content rule (card number)"
                }
                crate::privacy::SensitiveContentKind::ApiKey => {
                    "clipboard text matches a sensitive-content rule (API key)"
                }
                crate::privacy::SensitiveContentKind::Jwt => {
                    "clipboard text matches a sensitive-content rule (JWT)"
                }
                crate::privacy::SensitiveContentKind::PrivateKey => {
                    "clipboard text matches a sensitive-content rule (private key)"
                }
                crate::privacy::SensitiveContentKind::Credential => {
                    "clipboard text matches a sensitive-content rule (credential)"
                }
                crate::privacy::SensitiveContentKind::Ssn => {
                    "clipboard text matches a sensitive-content rule (SSN)"
                }
                crate::privacy::SensitiveContentKind::CustomPattern => {
                    "clipboard text matches a sensitive-content pattern"
                }
            },
        }
    }

    pub(crate) fn http_status(&self) -> u16 {
        match self {
            Self::TextTooLarge => 413,
            _ => 403,
        }
    }
}

impl CaptureWorker {
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(sender) = self.stop_sender.take() {
            let _ = sender.send(());
        }

        if let Some(handle) = self.handle.take() {
            if handle.thread().id() != thread::current().id() {
                if handle.join().is_err() {
                    crate::log_error!("[clipboard-worker] capture thread terminated with a panic");
                }
            } else {
                self.handle = Some(handle);
            }
        }
    }
}

impl Drop for CaptureWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

fn normalize_app_list(apps: &[String]) -> Vec<String> {
    let mut normalized: Vec<String> = Vec::new();
    for app in apps {
        let app = app.trim().to_owned();
        if !app.is_empty()
            && !normalized
                .iter()
                .any(|existing| normalize_app_name(existing) == normalize_app_name(&app))
        {
            normalized.push(app);
        }
    }
    normalized
}

fn app_matches(app: &str, candidates: &[String]) -> bool {
    let app = normalize_app_name(app);
    !app.is_empty()
        && candidates
            .iter()
            .map(|candidate| normalize_app_name(candidate))
            .any(|candidate| candidate == app)
}

fn normalize_app_name(app: &str) -> String {
    let trimmed = app.trim();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let path_name = Path::new(leaf)
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| leaf.to_owned());
    path_name.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_ignored(apps: Vec<&str>) -> CaptureState {
        let privacy = PrivacyManager::new();
        let state = CaptureState::new(
            &privacy,
            apps.into_iter().map(str::to_owned).collect(),
            0,
            100_000,
        );
        state.set_sensitive_patterns(vec![
            crate::privacy::SensitivePattern::compile("secret-token").unwrap(),
        ]);
        state
    }

    #[test]
    fn skip_reason_prefers_pause_then_ignored_app_then_sensitive_text() {
        use crate::privacy::SensitiveContentKind;
        let state = state_with_ignored(vec!["KeePass"]);
        state.set_paused(true);
        assert_eq!(
            state.skip_reason(Some("KeePass"), Some("secret-token")),
            Some(CaptureSkipReason::Paused)
        );

        state.set_paused(false);
        assert_eq!(
            state.skip_reason(Some("KeePass"), Some("secret-token")),
            Some(CaptureSkipReason::IgnoredApp)
        );

        assert_eq!(
            state.skip_reason(Some("Notepad"), Some("my secret-token")),
            Some(CaptureSkipReason::SensitiveContent(
                SensitiveContentKind::CustomPattern
            ))
        );
        assert_eq!(
            state.skip_reason(Some("Notepad"), Some("card 4111 1111 1111 1111")),
            Some(CaptureSkipReason::SensitiveContent(
                SensitiveContentKind::CardNumber
            ))
        );
        assert_eq!(
            state.skip_reason(Some("Notepad"), Some("ordinary note")),
            None
        );
        assert!(!state.should_skip(Some("Notepad"), Some("ordinary note")));
    }

    #[test]
    fn capture_state_shares_pause_and_consumes_skip_next_once() {
        let mut manager = PrivacyManager::new();
        let state = CaptureState::new(&manager, vec![], 0, 100_000);

        manager.pause_until(12_345);
        assert!(state.is_paused());
        assert_eq!(state.pause_snapshot().pause_until_ms, Some(12_345));

        manager.set_skip_next_capture(true);
        assert!(state.pause_snapshot().skip_next_capture);
        assert!(state.take_skip_next_capture());
        assert!(!state.take_skip_next_capture());
        assert!(!manager.pause_snapshot().skip_next_capture);

        manager.resume_pause();
        assert!(!state.is_paused());
        assert_eq!(state.pause_snapshot().pause_until_ms, None);
    }
}
