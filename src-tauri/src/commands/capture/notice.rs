//! Lightweight capture skip/failure notices.
//!
//! The worker emits a reason-only `capture-notice` event so the main window
//! can show why a copy was skipped or could not be saved without showing any
//! captured text or raw error detail. Sensitive-content skips also carry the
//! matched rule category (`sensitiveKind`) so the notice can name the rule.
//! Consecutive identical payloads are de-duplicated, and a successful capture
//! resets the state so a later skip with the same payload is shown again.

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::privacy::SensitiveContentKind;
use crate::state::CaptureSkipReason;

pub(crate) const CAPTURE_NOTICE_EVENT: &str = "capture-notice";

/// Minimal reason set shared with the frontend service. Keep the camelCase
/// wire names in sync with `src/lib/services/capture-notice.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CaptureNoticeReason {
    Paused,
    SkippedOnce,
    IgnoredApp,
    SensitiveContent,
    ClipboardUnstable,
    UnsupportedContent,
    StorageUnavailable,
    SaveFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CaptureNoticePayload {
    reason: CaptureNoticeReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    sensitive_kind: Option<SensitiveContentKind>,
}

impl From<CaptureNoticeReason> for CaptureNoticePayload {
    fn from(reason: CaptureNoticeReason) -> Self {
        Self {
            reason,
            sensitive_kind: None,
        }
    }
}

impl From<CaptureSkipReason> for CaptureNoticePayload {
    fn from(reason: CaptureSkipReason) -> Self {
        match reason {
            CaptureSkipReason::Paused => Self::from(CaptureNoticeReason::Paused),
            CaptureSkipReason::IgnoredApp => Self::from(CaptureNoticeReason::IgnoredApp),
            CaptureSkipReason::SensitiveContent(kind) => Self {
                reason: CaptureNoticeReason::SensitiveContent,
                sensitive_kind: Some(kind),
            },
        }
    }
}

/// Tracks the last emitted payload so a burst of identical skips or failures
/// produces one notice instead of one per clipboard event. A different
/// sensitive rule category counts as a new notice.
#[derive(Debug, Default)]
pub(crate) struct CaptureNoticeEmitter {
    last: Option<CaptureNoticePayload>,
}

impl CaptureNoticeEmitter {
    /// Records the payload and returns whether it should be emitted. Exposed
    /// separately from [`Self::emit`] so dedupe/reset behavior is testable
    /// without a Tauri app handle.
    pub(crate) fn should_emit(&mut self, payload: &CaptureNoticePayload) -> bool {
        if self.last.as_ref() == Some(payload) {
            return false;
        }
        self.last = Some(payload.clone());
        true
    }

    /// Called after a capture is saved; the next skip or failure is surfaced
    /// again even if it has the same payload as one shown before the success.
    pub(crate) fn reset(&mut self) {
        self.last = None;
    }

    pub(crate) fn emit(
        &mut self,
        app_handle: &AppHandle,
        payload: impl Into<CaptureNoticePayload>,
    ) {
        let payload: CaptureNoticePayload = payload.into();
        if !self.should_emit(&payload) {
            return;
        }
        if let Err(error) = app_handle.emit(CAPTURE_NOTICE_EVENT, payload) {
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
        let paused: CaptureNoticePayload = CaptureNoticeReason::Paused.into();
        let sensitive: CaptureNoticePayload = CaptureNoticeReason::SensitiveContent.into();
        assert!(emitter.should_emit(&paused));
        assert!(!emitter.should_emit(&paused));
        assert!(emitter.should_emit(&sensitive));
        assert!(!emitter.should_emit(&sensitive));
    }

    #[test]
    fn different_sensitive_kinds_emit_new_notices() {
        let mut emitter = CaptureNoticeEmitter::default();
        let card: CaptureNoticePayload =
            CaptureSkipReason::SensitiveContent(SensitiveContentKind::CardNumber).into();
        let jwt: CaptureNoticePayload =
            CaptureSkipReason::SensitiveContent(SensitiveContentKind::Jwt).into();
        assert!(emitter.should_emit(&card));
        assert!(!emitter.should_emit(&card));
        assert!(emitter.should_emit(&jwt));
    }

    #[test]
    fn a_successful_capture_resets_deduplication() {
        let mut emitter = CaptureNoticeEmitter::default();
        let failed: CaptureNoticePayload = CaptureNoticeReason::SaveFailed.into();
        assert!(emitter.should_emit(&failed));
        emitter.reset();
        assert!(emitter.should_emit(&failed));
    }

    #[test]
    fn skip_reasons_map_to_notice_payloads() {
        assert_eq!(
            CaptureNoticePayload::from(CaptureSkipReason::Paused),
            CaptureNoticeReason::Paused.into()
        );
        assert_eq!(
            CaptureNoticePayload::from(CaptureSkipReason::IgnoredApp),
            CaptureNoticeReason::IgnoredApp.into()
        );
        assert_eq!(
            CaptureNoticePayload::from(CaptureSkipReason::SensitiveContent(
                SensitiveContentKind::ApiKey
            )),
            CaptureNoticePayload {
                reason: CaptureNoticeReason::SensitiveContent,
                sensitive_kind: Some(SensitiveContentKind::ApiKey),
            }
        );
    }

    #[test]
    fn payload_serializes_reason_and_optional_sensitive_kind_in_camel_case() {
        let cases = [
            (CaptureNoticeReason::Paused, "paused"),
            (CaptureNoticeReason::SkippedOnce, "skippedOnce"),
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
            let value = serde_json::to_value(CaptureNoticePayload::from(reason)).unwrap();
            assert_eq!(value, serde_json::json!({ "reason": wire }));
        }

        let kinds = [
            (SensitiveContentKind::CardNumber, "cardNumber"),
            (SensitiveContentKind::ApiKey, "apiKey"),
            (SensitiveContentKind::Jwt, "jwt"),
            (SensitiveContentKind::PrivateKey, "privateKey"),
            (SensitiveContentKind::Credential, "credential"),
            (SensitiveContentKind::Ssn, "ssn"),
            (SensitiveContentKind::CustomPattern, "customPattern"),
        ];
        for (kind, wire) in kinds {
            let payload = CaptureNoticePayload {
                reason: CaptureNoticeReason::SensitiveContent,
                sensitive_kind: Some(kind),
            };
            assert_eq!(
                serde_json::to_value(payload).unwrap(),
                serde_json::json!({ "reason": "sensitiveContent", "sensitiveKind": wire })
            );
        }
    }
}
