mod actions;
mod binding;
mod config;
mod manager;
mod matcher;
mod registration;

pub use actions::{
    ActionScope, GLOBAL_HOTKEY_ACTIONS, HotkeyActionDef, action_bindings, global_action_ids,
    is_global_action,
};

pub use binding::{Modifier, ShortcutBinding, ShortcutParseError};
pub use config::{KeyboardConfig, KeyboardConfigStore};
pub use manager::KeyboardManager;
pub use matcher::{DEFAULT_DOUBLE_TAP_INTERVAL_MS, ShortcutMatcher};
pub use registration::{
    HOTKEY_REGISTRATION_CLEARED_EVENT, HOTKEY_REGISTRATION_FAILED_EVENT, HotkeyFallbackOutcome,
    HotkeyFallbackStep, HotkeyRegistrationFailure, HotkeyRegistrationFallback,
    HotkeyRegistrationStatus, RegistrationReconcileOutcome, annotate_previous_rollback,
    dedupe_registration_failures, fallback_step, reconcile_registration,
};
