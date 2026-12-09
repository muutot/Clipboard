//! First-run onboarding domain: persisted completion gate and the State-owned step machine.
//!
//! Mechanically extracted from `super::settings_state` (zero behaviour change).
//! The parent module re-exports the two constants so existing call sites stay untouched.

/// F58: preview-owned settings-store key for persisted onboarding completion. Deliberately not
/// the inventory field `general.replay-onboarding` (`control: "custom"`, read-only in the released
/// settings UI): `SettingsInventory::validate_store` keeps unknown keys, so this dedicated key
/// survives every `load()` and never collides with a generated field id. Mirrors the released
/// camelCase `general.onboardingCompleted` without ever writing the released config (ADR-06).
pub(crate) const ONBOARDING_COMPLETED_KEY: &str = "general.onboardingCompleted";

/// F58 six-step guide: number of steps in the state-driven first-run walkthrough. The view's
/// `ONBOARDING_STEPS` copy table is length-checked against this in its unit tests, so a stray
/// extra/missing step cannot desync the step index from the visible content.
pub(crate) const ONBOARDING_STEP_COUNT: usize = 6;

impl crate::State {
    /// F58: marks the first-run welcome as seen and persists it under the preview data root.
    /// Both the in-memory `PreviewConfig.general.onboarding_completed` field (read by the root
    /// view gate) and the dedicated settings-store key are updated, so a restart that reloads
    /// either source keeps the overlay hidden. ADR-06: only the preview-owned settings store is
    /// written (via `SettingsState::save`'s atomic temp-file rename); the released
    /// `conf/conf.json` is never touched. The in-memory flag flips even if the save fails,
    /// matching the optimistic behaviour of the other settings controls; the outcome is reported
    /// through `last_action`.
    pub(crate) fn complete_onboarding(&mut self) {
        // F58 six-step: Skip / last-step Next / scrim / Escape all close the State-owned step, so
        // the root view gate hides the overlay on the next frame without a view-local thread_local
        // and without needing a window restart.
        self.onboarding_step = None;
        self.config.general.onboarding_completed = true;
        self.settings
            .values
            .set(ONBOARDING_COMPLETED_KEY, serde_json::Value::Bool(true));
        match self.settings.save() {
            Ok(()) => {
                self.last_action = Some("onboarding completed".to_owned());
            }
            Err(error) => {
                self.last_action = Some(format!("onboarding save failed: {error}"));
            }
        }
    }

    /// F58: authoritative gate for the first-run overlay. The released config is read-only and
    /// may already carry `onboardingCompleted: true`; the preview store carries the value this
    /// build wrote via `complete_onboarding`. Either source being true keeps the overlay hidden,
    /// and `SettingsState::load` restores the preview-store key on every startup, so a restart
    /// after dismissal never shows the welcome again — without writing the released config.
    pub(crate) fn onboarding_completed(&self) -> bool {
        self.config.general.onboarding_completed
            || self
                .settings
                .values
                .get(ONBOARDING_COMPLETED_KEY, &serde_json::Value::Bool(false))
                .as_bool()
                .unwrap_or(false)
    }

    /// F58 six-step: the State-owned current step (`None` = overlay closed, `Some(0..6)` = the
    /// visible guide step). The root view gate reads this instead of the old view-local
    /// `ONBOARDING_DISMISSED` thread_local, so a settings-window replay reopens the guide in the
    /// live session and Skip/finish closes it on the following frame.
    pub(crate) fn onboarding_step(&self) -> Option<usize> {
        self.onboarding_step
    }

    /// Advances one step. On the last step (`ONBOARDING_STEP_COUNT - 1`) Next finishes onboarding:
    /// persisted gate flips, the State step clears, and the overlay disappears. A closed guide is
    /// a no-op (the key layer/buttons are gone with the overlay, but defensive anyway).
    pub(crate) fn onboarding_next(&mut self) {
        match self.onboarding_step {
            Some(step) if step + 1 < ONBOARDING_STEP_COUNT => {
                self.onboarding_step = Some(step + 1);
            }
            Some(_) => self.complete_onboarding(),
            None => {}
        }
    }

    /// Steps back, clamped at the first step (mirrors the released guide's disabled Back button).
    pub(crate) fn onboarding_prev(&mut self) {
        if let Some(step) = self.onboarding_step {
            self.onboarding_step = Some(step.min(ONBOARDING_STEP_COUNT - 1).saturating_sub(1));
        }
    }

    /// Skip guide: the same terminal action as finishing — persist completion and close the step.
    pub(crate) fn onboarding_skip(&mut self) {
        self.complete_onboarding();
    }

    /// F58 follow-up: re-arm the first-run welcome from the settings window (inventory
    /// `general.replay-onboarding`, label "User Guide"). Writes the dedicated preview key back to
    /// `false` — rather than deleting it — so `validate_store` keeps it and `onboarding_completed`
    /// reads false after a reload; flips the in-memory field too; persists through the same atomic
    /// temp-file rename; and reports the outcome via `last_action`. ADR-06: the released config is
    /// never written.
    ///
    /// Re-arming also resets the State-owned `onboarding_step` to `Some(0)`: the settings window
    /// and main window share one `State`, so the guide reopens live on the next frame instead of
    /// waiting for a window restart (the old `view.rs` thread_local could not be reached here).
    pub(crate) fn replay_onboarding(&mut self) {
        self.onboarding_step = Some(0);
        self.config.general.onboarding_completed = false;
        self.settings
            .values
            .set(ONBOARDING_COMPLETED_KEY, serde_json::Value::Bool(false));
        match self.settings.save() {
            Ok(()) => {
                self.last_action = Some("onboarding replay armed".to_owned());
            }
            Err(error) => {
                self.last_action = Some(format!("onboarding replay save failed: {error}"));
            }
        }
    }
}
