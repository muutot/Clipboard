//! Lightweight capture skip/failure notices.
//!
//! The worker emits a reason-only `capture-notice` event so the main window
//! can show why a copy was skipped or could not be saved without showing any
//! captured text or raw error detail. Consecutive identical reasons are
//! de-duplicated, and a successful capture resets the state so a later skip
//! with the same reason is shown again.

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::state::CaptureSkipReason;

pub(crate) const CAPTURE_NOTICE_EVENT: &str = "capture-notice";

/// Minimal reason set shared with the frontend service. Keep the camelCase
/// wire names in sync with `src/lib/services/capture-notice.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CaptureNoticeReason {
    Paused,
    IgnoredApp,
    SensitiveContent,
    ClipboardUnstable,
    UnsupportedContent,
    StorageUnavailable,
    SaveFailed,
}

impl From<CaptureSkipReason> for CaptureNoticeReason {
    fn from(reason: CaptureSkipReason) -> Self {
        match reason {
            CaptureSkipReason::Paused => Self::Paused,
            CaptureSkipReason::IgnoredApp => Self::IgnoredApp,
            CaptureSkipReason::SensitiveContent => Self::SensitiveContent,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CaptureNoticePayload {
    reason: CaptureNoticeReason,
}

/// Tracks the last emitted reason so a burst of identical skips or failures
/// produces one notice instead of one per clipboard event.
#[derive(Debug, Default)]
pub(crate) struct CaptureNoticeEmitter {
    last_reason: Option<CaptureNoticeReason>,
}

impl CaptureNoticeEmitter {
    /// Records the reason and returns whether it should be emitted. Exposed
    /// separately from [`Self::emit`] so dedupe/reset behavior is testable
    /// without a Tauri app handle.
    pub(crate) fn should_emit(&mut self, reason: CaptureNoticeReason) -> bool {
        if self.last_reason == Some(reason) {
            return false;
        }
        self.last_reason = Some(reason);
        true
    }

    /// Called after a capture is saved; the next skip or failure is surfaced
    /// again even if it has the same reason as one shown before the success.
    pub(crate) fn reset(&mut self) {
        self.last_reason = None;
    }

    pub(crate) fn emit(&mut self, app_handle: &AppHandle, reason: CaptureNoticeReason) {
        if !self.should_emit(reason) {
            return;
        }
        if let Err(error) = app_handle.emit(CAPTURE_NOTICE_EVENT, CaptureNoticePayload { reason }) {
            crate::log_error!("[clipboard-worker] failed to emit capture-notice: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_identical_reasons_are_emitted_once() {
        let mut emitter = CaptureNoticeEmitter::default();
        assert!(emitter.should_emit(CaptureNoticeReason::Paused));
        assert!(!emitter.should_emit(CaptureNoticeReason::Paused));
        assert!(emitter.should_emit(CaptureNoticeReason::SensitiveContent));
        assert!(!emitter.should_emit(CaptureNoticeReason::SensitiveContent));
    }

    #[test]
    fn a_successful_capture_resets_deduplication() {
        let mut emitter = CaptureNoticeEmitter::default();
        assert!(emitter.should_emit(CaptureNoticeReason::SaveFailed));
        emitter.reset();
        assert!(emitter.should_emit(CaptureNoticeReason::SaveFailed));
    }

    #[test]
    fn skip_reasons_map_to_notice_reasons() {
        assert_eq!(
            CaptureNoticeReason::from(CaptureSkipReason::Paused),
            CaptureNoticeReason::Paused
        );
        assert_eq!(
            CaptureNoticeReason::from(CaptureSkipReason::IgnoredApp),
            CaptureNoticeReason::IgnoredApp
        );
        assert_eq!(
            CaptureNoticeReason::from(CaptureSkipReason::SensitiveContent),
            CaptureNoticeReason::SensitiveContent
        );
    }

    #[test]
    fn payload_serializes_reason_only_in_camel_case() {
        let cases = [
            (CaptureNoticeReason::Paused, "paused"),
            (CaptureNoticeReason::IgnoredApp, "ignoredApp"),
            (CaptureNoticeReason::SensitiveContent, "sensitiveContent"),
            (CaptureNoticeReason::ClipboardUnstable, "clipboardUnstable"),
            (
                CaptureNoticeReason::UnsupportedContent,
                "unsupportedContent",
            ),
            (
                CaptureNoticeReason::StorageUnavailable,
                "storageUnavailable",
            ),
            (CaptureNoticeReason::SaveFailed, "saveFailed"),
        ];
        for (reason, wire) in cases {
            let value = serde_json::to_value(CaptureNoticePayload { reason }).unwrap();
            assert_eq!(value, serde_json::json!({ "reason": wire }));
        }
    }
}
