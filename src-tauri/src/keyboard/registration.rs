//! OS hotkey registration failure contract and rollback/fallback decisions.
//!
//! The Windows message loop reports every chord `RegisterHotKey` refused
//! synchronously back to the manager. `reconcile_registration` decides what
//! the app does with that refusal: a runtime binding change rolls back to the
//! previous working config, and startup (or a previous config that no longer
//! registers) falls back to the bundled default binding and finally to an
//! explicit empty binding (disabled). The same failure payload is serialized
//! for the `hotkey-registration-failed` event and the keyboard command error.

use std::collections::HashSet;
use std::sync::Mutex;

use serde::Serialize;

use super::config::normalize_and_validate;
use super::{KeyboardConfig, is_global_action};

pub const HOTKEY_REGISTRATION_FAILED_EVENT: &str = "hotkey-registration-failed";
pub const HOTKEY_REGISTRATION_CLEARED_EVENT: &str = "hotkey-registration-cleared";

/// How the backend resolved a refused chord. Serialized as kebab-case in the
/// failure payload so the frontend can localize the outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HotkeyRegistrationFallback {
    /// Restored the previous working configuration (runtime rollback).
    Previous,
    /// Restored the bundled default binding for the action.
    Default,
    /// Cleared the action's binding because no working fallback existed.
    Disabled,
}

/// A chord the OS refused to register. Serialized as the
/// `hotkey-registration-failed` event payload and inside the structured
/// keyboard command error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyRegistrationFailure {
    pub action: String,
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<HotkeyRegistrationFallback>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restored_shortcuts: Option<Vec<String>>,
}

impl HotkeyRegistrationFailure {
    pub fn new(action: impl Into<String>, error: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            error: error.into(),
            fallback: None,
            restored_shortcuts: None,
        }
    }

    pub fn with_outcome(
        mut self,
        fallback: HotkeyRegistrationFallback,
        restored_shortcuts: Vec<String>,
    ) -> Self {
        self.fallback = Some(fallback);
        self.restored_shortcuts = Some(restored_shortcuts);
        self
    }
}

/// Keeps the first failure per action. One action can have several chords in
/// the plan; the rollback decision is per action, so later chords of the same
/// action add no information for the user.
pub fn dedupe_registration_failures(
    failures: Vec<HotkeyRegistrationFailure>,
) -> Vec<HotkeyRegistrationFailure> {
    let mut seen = HashSet::new();
    failures
        .into_iter()
        .filter(|failure| seen.insert(failure.action.clone()))
        .collect()
}

/// Annotates runtime failures with the restored previous bindings.
pub fn annotate_previous_rollback(
    previous: &KeyboardConfig,
    failures: Vec<HotkeyRegistrationFailure>,
) -> Vec<HotkeyRegistrationFailure> {
    dedupe_registration_failures(failures)
        .into_iter()
        .map(|failure| {
            let restored = previous
                .shortcuts
                .get(&failure.action)
                .cloned()
                .unwrap_or_default();
            failure.with_outcome(HotkeyRegistrationFallback::Previous, restored)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyFallbackOutcome {
    pub action: String,
    pub fallback: HotkeyRegistrationFallback,
    pub restored_shortcuts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HotkeyFallbackStep {
    pub config: KeyboardConfig,
    pub outcomes: Vec<HotkeyFallbackOutcome>,
}

/// Computes the next configuration to try after `failures` on `attempted`:
/// each failed global action moves to its bundled default when that differs
/// and validates without conflicts, otherwise to an explicit empty binding.
/// Returns `None` when no failed action can change further.
pub fn fallback_step(
    attempted: &KeyboardConfig,
    failures: &[HotkeyRegistrationFailure],
) -> Option<HotkeyFallbackStep> {
    let defaults = KeyboardConfig::default();
    let mut candidate = attempted.clone();
    let mut outcomes = Vec::new();
    let mut changed = false;

    for failure in dedupe_registration_failures(failures.to_vec()) {
        let action = failure.action;
        if !is_global_action(&action) {
            continue;
        }
        let current = candidate
            .shortcuts
            .get(&action)
            .cloned()
            .unwrap_or_default();
        let default_bindings = defaults.shortcuts.get(&action).cloned().unwrap_or_default();
        if !default_bindings.is_empty() && default_bindings != current {
            let mut trial = candidate.clone();
            trial
                .shortcuts
                .insert(action.clone(), default_bindings.clone());
            if normalize_and_validate(&mut trial).is_ok() {
                candidate = trial;
                outcomes.push(HotkeyFallbackOutcome {
                    action,
                    fallback: HotkeyRegistrationFallback::Default,
                    restored_shortcuts: default_bindings,
                });
                changed = true;
                continue;
            }
        }
        if !current.is_empty() {
            candidate.shortcuts.insert(action.clone(), Vec::new());
            changed = true;
        }
        outcomes.push(HotkeyFallbackOutcome {
            action,
            fallback: HotkeyRegistrationFallback::Disabled,
            restored_shortcuts: Vec::new(),
        });
    }

    changed.then_some(HotkeyFallbackStep {
        config: candidate,
        outcomes,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct RegistrationReconcileOutcome {
    /// Configuration matching the last applied and persisted plan.
    pub config: KeyboardConfig,
    /// Failures to surface to the user, annotated with the final fallback.
    pub failures: Vec<HotkeyRegistrationFailure>,
    /// True when rollback or fallback replaced the attempted configuration.
    pub config_changed: bool,
    /// Diagnostic when persisting a rollback/fallback configuration failed.
    pub persistence_error: Option<String>,
}

/// Reconciles an applied plan whose OS registration produced
/// `initial_failures`. A runtime change (`attempted != previous`) first tries
/// the previous working configuration; when that also fails (or there is no
/// previous configuration, as at startup) failed actions fall back to their
/// bundled defaults and then to disabled. Persistence and plan application are
/// injected so the control flow is unit-testable without a Tauri app or real
/// OS hotkeys.
pub fn reconcile_registration<Apply, Persist>(
    attempted: &KeyboardConfig,
    previous: &KeyboardConfig,
    initial_failures: Vec<HotkeyRegistrationFailure>,
    mut apply: Apply,
    mut persist: Persist,
) -> RegistrationReconcileOutcome
where
    Apply: FnMut(&KeyboardConfig) -> Vec<HotkeyRegistrationFailure>,
    Persist: FnMut(&KeyboardConfig) -> Result<(), String>,
{
    let initial_failures = dedupe_registration_failures(initial_failures);
    if initial_failures.is_empty() {
        return RegistrationReconcileOutcome {
            config: attempted.clone(),
            failures: Vec::new(),
            config_changed: false,
            persistence_error: None,
        };
    }

    let rollback_possible = attempted != previous;
    let mut reported = initial_failures.clone();
    let mut current = attempted.clone();
    let mut failures;

    if rollback_possible {
        if let Err(error) = persist(previous) {
            return RegistrationReconcileOutcome {
                config: attempted.clone(),
                failures: initial_failures,
                config_changed: false,
                persistence_error: Some(error),
            };
        }
        let rollback_failures = dedupe_registration_failures(apply(previous));
        if rollback_failures.is_empty() {
            return RegistrationReconcileOutcome {
                config: previous.clone(),
                failures: annotate_previous_rollback(previous, initial_failures),
                config_changed: true,
                persistence_error: None,
            };
        }
        current = previous.clone();
        reported.extend(rollback_failures.iter().cloned());
        reported = dedupe_registration_failures(reported);
        failures = rollback_failures;
    } else {
        failures = initial_failures;
    }

    let mut outcomes: Vec<HotkeyFallbackOutcome> = Vec::new();
    let mut persistence_error = None;
    for _ in 0..3 {
        let Some(step) = fallback_step(&current, &failures) else {
            break;
        };
        if let Err(error) = persist(&step.config) {
            persistence_error = Some(error);
            break;
        }
        let next_failures = dedupe_registration_failures(apply(&step.config));
        outcomes.extend(step.outcomes);
        current = step.config;
        failures = next_failures;
        if failures.is_empty() {
            break;
        }
    }

    let still_failing: HashSet<String> = failures
        .iter()
        .map(|failure| failure.action.clone())
        .collect();
    let final_failures = reported
        .into_iter()
        .map(|mut failure| {
            if let Some(outcome) = outcomes
                .iter()
                .rev()
                .find(|outcome| outcome.action == failure.action)
            {
                failure =
                    failure.with_outcome(outcome.fallback, outcome.restored_shortcuts.clone());
            } else if still_failing.contains(&failure.action) {
                failure.fallback = None;
                failure.restored_shortcuts = None;
            } else if rollback_possible {
                let restored = previous
                    .shortcuts
                    .get(&failure.action)
                    .cloned()
                    .unwrap_or_default();
                failure = failure.with_outcome(HotkeyRegistrationFallback::Previous, restored);
            }
            failure
        })
        .collect();

    RegistrationReconcileOutcome {
        config: current.clone(),
        failures: final_failures,
        config_changed: current != *attempted,
        persistence_error,
    }
}

/// Last unresolved OS registration failures. Stored in managed app state so
/// a window that mounts after an event was emitted (startup failures happen
/// before WebView listeners attach) can still show the persistent notice.
#[derive(Default)]
pub struct HotkeyRegistrationStatus {
    failures: Mutex<Vec<HotkeyRegistrationFailure>>,
}

impl HotkeyRegistrationStatus {
    pub fn snapshot(&self) -> Vec<HotkeyRegistrationFailure> {
        self.failures
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Replaces the unresolved set with the outcome of one full registration
    /// rebuild. A rebuild re-registers the whole plan, so an action that no
    /// longer appears in `failures` registered successfully and must drop out
    /// of the notice.
    pub fn replace(&self, failures: &[HotkeyRegistrationFailure]) {
        if let Ok(mut guard) = self.failures.lock() {
            *guard = dedupe_registration_failures(failures.to_vec());
        }
    }

    pub fn upsert(&self, failure: HotkeyRegistrationFailure) {
        if let Ok(mut guard) = self.failures.lock() {
            if let Some(existing) = guard
                .iter_mut()
                .find(|entry| entry.action == failure.action)
            {
                *existing = failure;
            } else {
                guard.push(failure);
            }
        }
    }

    /// Clears every recorded failure; returns whether any were present.
    pub fn clear(&self) -> bool {
        self.failures
            .lock()
            .map(|mut guard| {
                let had_failures = !guard.is_empty();
                guard.clear();
                had_failures
            })
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use super::*;

    fn config(pairs: &[(&str, &[&str])]) -> KeyboardConfig {
        let shortcuts = pairs
            .iter()
            .map(|(action, chords)| {
                (
                    (*action).to_owned(),
                    chords.iter().map(|chord| (*chord).to_owned()).collect(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        KeyboardConfig::from_shortcuts(shortcuts)
    }

    #[test]
    fn failure_payload_serializes_camel_case_and_kebab_fallback() {
        let failure = HotkeyRegistrationFailure::new("toggleWindow", "RegisterHotKey failed")
            .with_outcome(HotkeyRegistrationFallback::Previous, vec!["Alt+C".into()]);
        let payload = serde_json::to_value(&failure).unwrap();
        assert_eq!(
            payload,
            serde_json::json!({
                "action": "toggleWindow",
                "error": "RegisterHotKey failed",
                "fallback": "previous",
                "restoredShortcuts": ["Alt+C"],
            })
        );
        let raw =
            serde_json::to_value(HotkeyRegistrationFailure::new("toggleWindow", "denied")).unwrap();
        assert_eq!(
            raw,
            serde_json::json!({"action": "toggleWindow", "error": "denied"})
        );
    }

    #[test]
    fn dedupe_keeps_the_first_failure_per_action() {
        let failures = dedupe_registration_failures(vec![
            HotkeyRegistrationFailure::new("toggleWindow", "first"),
            HotkeyRegistrationFailure::new("toggleFloatPanel", "other"),
            HotkeyRegistrationFailure::new("toggleWindow", "second"),
        ]);
        assert_eq!(failures.len(), 2);
        assert_eq!(failures[0].error, "first");
        assert_eq!(failures[1].action, "toggleFloatPanel");
    }

    #[test]
    fn runtime_rollback_restores_previous_bindings_and_annotates_failures() {
        let previous = config(&[("toggleWindow", &["Alt+C"])]);
        let attempted = config(&[("toggleWindow", &["Alt+Space"])]);
        let persisted = RefCell::new(Vec::<KeyboardConfig>::new());
        let applied = RefCell::new(Vec::<KeyboardConfig>::new());
        let outcome = reconcile_registration(
            &attempted,
            &previous,
            vec![HotkeyRegistrationFailure::new("toggleWindow", "occupied")],
            |config| {
                applied.borrow_mut().push(config.clone());
                if config == &previous {
                    Vec::new()
                } else {
                    vec![HotkeyRegistrationFailure::new("toggleWindow", "occupied")]
                }
            },
            |config| {
                persisted.borrow_mut().push(config.clone());
                Ok(())
            },
        );

        assert_eq!(outcome.config, previous);
        assert!(outcome.config_changed);
        assert_eq!(outcome.persistence_error, None);
        assert_eq!(
            outcome.failures,
            vec![
                HotkeyRegistrationFailure::new("toggleWindow", "occupied")
                    .with_outcome(HotkeyRegistrationFallback::Previous, vec!["Alt+C".into()])
            ]
        );
        assert_eq!(*persisted.borrow(), vec![previous.clone()]);
        assert_eq!(*applied.borrow(), vec![previous]);
    }

    #[test]
    fn runtime_rollback_of_previously_unbound_action_reports_unbound_state() {
        let previous = config(&[("toggleWindow", &[])]);
        let attempted = config(&[("toggleWindow", &["Alt+Space"])]);
        let outcome = reconcile_registration(
            &attempted,
            &previous,
            vec![HotkeyRegistrationFailure::new("toggleWindow", "occupied")],
            |_| Vec::new(),
            |_| Ok(()),
        );
        assert_eq!(
            outcome.failures[0],
            HotkeyRegistrationFailure::new("toggleWindow", "occupied")
                .with_outcome(HotkeyRegistrationFallback::Previous, Vec::new())
        );
    }

    #[test]
    fn startup_failure_falls_back_to_the_bundled_default_binding() {
        let attempted = config(&[("toggleWindow", &["Alt+Space"])]);
        let persisted = RefCell::new(Vec::<KeyboardConfig>::new());
        let outcome = reconcile_registration(
            &attempted,
            &attempted,
            vec![HotkeyRegistrationFailure::new("toggleWindow", "occupied")],
            |config| {
                if config.shortcuts["toggleWindow"] == ["Alt+C"] {
                    Vec::new()
                } else {
                    vec![HotkeyRegistrationFailure::new("toggleWindow", "occupied")]
                }
            },
            |config| {
                persisted.borrow_mut().push(config.clone());
                Ok(())
            },
        );

        assert_eq!(outcome.config.shortcuts["toggleWindow"], vec!["Alt+C"]);
        assert!(outcome.config_changed);
        assert_eq!(
            outcome.failures,
            vec![
                HotkeyRegistrationFailure::new("toggleWindow", "occupied")
                    .with_outcome(HotkeyRegistrationFallback::Default, vec!["Alt+C".into()])
            ]
        );
        assert_eq!(persisted.borrow().len(), 1);
    }

    #[test]
    fn startup_fallback_disables_when_the_default_also_fails() {
        let attempted = config(&[("toggleWindow", &["Alt+Space"])]);
        let persisted = RefCell::new(Vec::<KeyboardConfig>::new());
        let outcome = reconcile_registration(
            &attempted,
            &attempted,
            vec![HotkeyRegistrationFailure::new("toggleWindow", "occupied")],
            |config| {
                if config.shortcuts["toggleWindow"].is_empty() {
                    Vec::new()
                } else {
                    vec![HotkeyRegistrationFailure::new("toggleWindow", "occupied")]
                }
            },
            |config| {
                persisted.borrow_mut().push(config.clone());
                Ok(())
            },
        );

        assert!(outcome.config.shortcuts["toggleWindow"].is_empty());
        assert_eq!(
            outcome.failures[0].fallback,
            Some(HotkeyRegistrationFallback::Disabled)
        );
        assert_eq!(outcome.failures[0].restored_shortcuts, Some(Vec::new()));
        // First the default is tried and persisted, then the explicit empty binding.
        assert_eq!(persisted.borrow().len(), 2);
        assert_eq!(
            persisted.borrow()[0].shortcuts["toggleWindow"],
            vec!["Alt+C"]
        );
        assert!(persisted.borrow()[1].shortcuts["toggleWindow"].is_empty());
    }

    #[test]
    fn fallback_skips_a_default_that_conflicts_with_another_action() {
        let attempted = config(&[
            ("toggleWindow", &["Alt+Space"]),
            ("toggleFloatPanel", &["Alt+C"]),
        ]);
        let step = fallback_step(
            &attempted,
            &[HotkeyRegistrationFailure::new("toggleWindow", "occupied")],
        )
        .unwrap();
        assert!(step.config.shortcuts["toggleWindow"].is_empty());
        assert_eq!(
            step.outcomes[0].fallback,
            HotkeyRegistrationFallback::Disabled
        );
        assert_eq!(step.config.shortcuts["toggleFloatPanel"], vec!["Alt+C"]);
    }

    #[test]
    fn failed_rollback_disables_a_failed_previous_binding_and_reports_both_actions() {
        let previous = config(&[
            ("toggleWindow", &["Alt+C"]),
            ("toggleFloatPanel", &["Alt+V"]),
        ]);
        let attempted = config(&[
            ("toggleWindow", &["Alt+Space"]),
            ("toggleFloatPanel", &["Alt+V"]),
        ]);
        let outcome = reconcile_registration(
            &attempted,
            &previous,
            vec![HotkeyRegistrationFailure::new("toggleWindow", "occupied")],
            |config| {
                if config == &previous {
                    vec![HotkeyRegistrationFailure::new(
                        "toggleFloatPanel",
                        "occupied",
                    )]
                } else {
                    Vec::new()
                }
            },
            |_| Ok(()),
        );
        // The rollback re-registers the previous config; its float binding is
        // also refused, and since the previous binding already is the bundled
        // default, the fallback disables it.
        assert_eq!(outcome.config.shortcuts["toggleWindow"], vec!["Alt+C"]);
        assert!(outcome.config.shortcuts["toggleFloatPanel"].is_empty());
        assert_eq!(outcome.failures.len(), 2);
        let window = outcome
            .failures
            .iter()
            .find(|failure| failure.action == "toggleWindow")
            .unwrap();
        assert_eq!(window.fallback, Some(HotkeyRegistrationFallback::Previous));
        assert_eq!(window.restored_shortcuts, Some(vec!["Alt+C".into()]));
        let float = outcome
            .failures
            .iter()
            .find(|failure| failure.action == "toggleFloatPanel")
            .unwrap();
        assert_eq!(float.fallback, Some(HotkeyRegistrationFallback::Disabled));
        assert_eq!(float.restored_shortcuts, Some(Vec::new()));
    }

    #[test]
    fn persistence_failure_keeps_the_attempted_config_and_reports_raw_failure() {
        let previous = config(&[("toggleWindow", &["Alt+C"])]);
        let attempted = config(&[("toggleWindow", &["Alt+Space"])]);
        let outcome = reconcile_registration(
            &attempted,
            &previous,
            vec![HotkeyRegistrationFailure::new("toggleWindow", "occupied")],
            |_| Vec::new(),
            |_| Err("disk unavailable".into()),
        );
        assert_eq!(outcome.config, attempted);
        assert!(!outcome.config_changed);
        assert_eq!(
            outcome.persistence_error.as_deref(),
            Some("disk unavailable")
        );
        assert_eq!(outcome.failures[0].fallback, None);
        assert_eq!(outcome.failures[0].restored_shortcuts, None);
    }

    #[test]
    fn no_failures_leave_the_attempted_config_untouched() {
        let previous = config(&[("toggleWindow", &["Alt+C"])]);
        let attempted = config(&[("toggleWindow", &["Ctrl+Space"])]);
        let outcome = reconcile_registration(
            &attempted,
            &previous,
            Vec::new(),
            |_| panic!("apply must not run without failures"),
            |_| panic!("persist must not run without failures"),
        );
        assert_eq!(outcome.config, attempted);
        assert!(!outcome.config_changed);
        assert!(outcome.failures.is_empty());
    }

    #[test]
    fn status_replaces_upserts_and_clears_failures() {
        let status = HotkeyRegistrationStatus::default();
        assert!(status.snapshot().is_empty());
        assert!(!status.clear());
        status.replace(&[
            HotkeyRegistrationFailure::new("toggleWindow", "first"),
            HotkeyRegistrationFailure::new("toggleWindow", "duplicate"),
            HotkeyRegistrationFailure::new("toggleFloatPanel", "other"),
        ]);
        assert_eq!(status.snapshot().len(), 2);
        assert_eq!(status.snapshot()[0].error, "first");
        status.replace(&[HotkeyRegistrationFailure::new("toggleWindow", "replaced")]);
        assert_eq!(status.snapshot().len(), 1);
        assert_eq!(status.snapshot()[0].action, "toggleWindow");
        status.upsert(
            HotkeyRegistrationFailure::new("toggleWindow", "updated")
                .with_outcome(HotkeyRegistrationFallback::Previous, vec!["Alt+C".into()]),
        );
        assert_eq!(status.snapshot().len(), 1);
        assert_eq!(status.snapshot()[0].error, "updated");
        assert_eq!(
            status.snapshot()[0].fallback,
            Some(HotkeyRegistrationFallback::Previous)
        );
        assert!(status.clear());
        assert!(status.snapshot().is_empty());
    }
}
