//! Structured quick-paste delivery failures shared with the frontend.
//!
//! The OS write has already succeeded when these errors are returned, so the
//! frontend keeps the copied fallback and only chooses an explanation toast.
//! Error messages stay diagnostic: they never include the target application
//! name, which must not appear in user-facing paste failure notices.

use std::fmt;

use serde::Serialize;

/// Why restoring or injecting into the previous application failed.
///
/// Serialized as `{ kind, message }` with kebab-case kinds so the frontend can
/// choose a localized explanation without parsing platform prose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "kebab-case")]
pub enum PasteDeliveryError {
    /// Windows UIPI blocked synthesized input into an elevated target window.
    ElevatedTarget(String),
    /// The previous window could not regain or keep foreground focus.
    FocusLost(String),
    /// Modifier keys stayed held longer than the paste wait window.
    ModifierHeld(String),
    /// macOS requires Accessibility permission before synthesizing input.
    AccessibilityPermission(String),
    /// This desktop has no quick-paste backend.
    Unsupported(String),
    /// Any other paste delivery error.
    Failed(String),
}

impl PasteDeliveryError {
    pub fn elevated_target(message: impl Into<String>) -> Self {
        Self::ElevatedTarget(message.into())
    }

    pub fn focus_lost(message: impl Into<String>) -> Self {
        Self::FocusLost(message.into())
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }

    /// Classifies a platform or adapter error string into a stable reason.
    ///
    /// The platform layer still returns `Result<(), String>`; this keeps the
    /// command contract typed while retaining compatibility with existing
    /// messages and tests.
    pub fn from_message(message: impl Into<String>) -> Self {
        let message = message.into();
        let lower = message.to_lowercase();
        if lower.contains("accessibility permission") {
            return Self::AccessibilityPermission(message);
        }
        if lower.contains("wayland quick paste requires")
            || lower.contains("quick paste is only implemented on windows")
            || lower.contains("quick paste is not supported")
        {
            return Self::Unsupported(message);
        }
        if lower.contains("uipi")
            || lower.contains("running as administrator")
            || lower.contains("higher integrity")
            || lower.contains("higher-integrity")
            || lower.contains("windows error 5)")
        {
            return Self::ElevatedTarget(message);
        }
        if lower.contains("release keys")
            || lower.contains("release modifier")
            || lower.contains("modifier keys")
        {
            return Self::ModifierHeld(message);
        }
        if lower.contains("focus")
            || lower.contains("foreground")
            || lower.contains("owner changed")
            || lower.contains("no owning process")
            || lower.contains("no longer available")
        {
            return Self::FocusLost(message);
        }
        Self::Failed(message)
    }
}

impl fmt::Display for PasteDeliveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::ElevatedTarget(message)
            | Self::FocusLost(message)
            | Self::ModifierHeld(message)
            | Self::AccessibilityPermission(message)
            | Self::Unsupported(message)
            | Self::Failed(message) => message,
        };
        f.write_str(message)
    }
}

impl std::error::Error for PasteDeliveryError {}

impl From<String> for PasteDeliveryError {
    fn from(message: String) -> Self {
        Self::from_message(message)
    }
}

impl From<&str> for PasteDeliveryError {
    fn from(message: &str) -> Self {
        Self::from_message(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_known_paste_failures() {
        assert!(matches!(
            PasteDeliveryError::from(
                "Windows blocked the paste input because the target window is running as administrator (UIPI)"
            ),
            PasteDeliveryError::ElevatedTarget(_)
        ));
        assert!(matches!(
            PasteDeliveryError::from("failed to send Ctrl+V input (Windows error 5)"),
            PasteDeliveryError::ElevatedTarget(_)
        ));
        assert!(matches!(
            PasteDeliveryError::from("failed to restore the previous foreground window"),
            PasteDeliveryError::FocusLost(_)
        ));
        assert!(matches!(
            PasteDeliveryError::from("paste target lost focus or changed owner"),
            PasteDeliveryError::FocusLost(_)
        ));
        assert!(matches!(
            PasteDeliveryError::from("release keys before pasting"),
            PasteDeliveryError::ModifierHeld(_)
        ));
        assert!(matches!(
            PasteDeliveryError::from("Accessibility permission is required for quick paste"),
            PasteDeliveryError::AccessibilityPermission(_)
        ));
        assert!(matches!(
            PasteDeliveryError::from("quick paste is only implemented on Windows"),
            PasteDeliveryError::Unsupported(_)
        ));
        assert!(matches!(
            PasteDeliveryError::from("fixture denied focus"),
            PasteDeliveryError::FocusLost(_)
        ));
        assert!(matches!(
            PasteDeliveryError::from("something unexpected"),
            PasteDeliveryError::Failed(_)
        ));
    }

    #[test]
    fn serializes_reason_kind_and_preserves_diagnostic_message() {
        let value = serde_json::to_value(PasteDeliveryError::focus_lost(
            "failed to restore the previous foreground window",
        ))
        .expect("serialize paste failure");
        assert_eq!(value["kind"], "focus-lost");
        assert_eq!(
            value["message"],
            "failed to restore the previous foreground window"
        );

        let elevated = PasteDeliveryError::elevated_target("UIPI blocked SendInput");
        assert_eq!(elevated.to_string(), "UIPI blocked SendInput");
        assert_eq!(
            serde_json::to_value(&elevated).expect("serialize elevated failure")["kind"],
            "elevated-target"
        );
    }
}
