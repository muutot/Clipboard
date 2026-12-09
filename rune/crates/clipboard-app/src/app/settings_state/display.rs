//! Detail-display-mode domain: persisted settings keys and the State-owned mode controls.
//!
//! Mechanically extracted from `super::settings_state` (zero behaviour change).
//! The parent module re-exports the three constants (test builds only) so existing
//! call sites stay untouched; the two inherent `State` methods need no re-export.

/// F16: preview-owned settings-store key for the detail display mode. Deliberately the camelCase
/// Tauri config name rather than the inventory field `general.detail-display-mode`
/// (`control: "select"`, read-only in the released settings UI): a separate key survives
/// `SettingsInventory::validate_store`, holds the persisted value across launches, and never
/// touches the released config (ADR-06).
pub(crate) const DETAIL_DISPLAY_MODE_KEY: &str = "general.detailDisplayMode";
/// F16: Tauri default for `general.detailDisplayMode` (`settings-inventory.json:519`) — overlay.
pub(crate) const DEFAULT_DETAIL_DISPLAY_MODE: &str = "overlay";
/// F16: the split option of `general.detailDisplayMode` (`settings-inventory.json:518`).
pub(crate) const SPLIT_DETAIL_DISPLAY_MODE: &str = "split";

impl crate::State {
    /// F16: hydrate `detail_display_mode` from the validated preview settings store. A missing,
    /// non-string or unknown value normalizes to the overlay default, so a hand-edited store can
    /// never put the layout into split mode by accident. Call after `SettingsState::load`.
    pub(crate) fn load_detail_display_mode(&mut self) {
        let stored = self
            .settings
            .values
            .get(
                DETAIL_DISPLAY_MODE_KEY,
                &serde_json::json!(DEFAULT_DETAIL_DISPLAY_MODE),
            )
            .as_str()
            .unwrap_or(DEFAULT_DETAIL_DISPLAY_MODE)
            .to_owned();
        self.detail_display_mode = if stored == SPLIT_DETAIL_DISPLAY_MODE {
            SPLIT_DETAIL_DISPLAY_MODE.to_owned()
        } else {
            DEFAULT_DETAIL_DISPLAY_MODE.to_owned()
        };
    }

    /// F16: set and persist the detail display mode. Writes the dedicated camelCase key and saves
    /// through `SettingsState::save`'s atomic temp-file rename (ADR-06: preview root only, never
    /// the released config). The in-memory field updates optimistically; a save failure is
    /// reported through `last_action` without reverting it, matching the other settings controls.
    ///
    /// Called by the settings-window `general.detail-display-mode` select (see
    /// `secondary/fields.rs::advance_select`) and by tests.
    pub(crate) fn set_detail_display_mode(&mut self, mode: &str) {
        let normalized = if mode == SPLIT_DETAIL_DISPLAY_MODE {
            SPLIT_DETAIL_DISPLAY_MODE
        } else {
            DEFAULT_DETAIL_DISPLAY_MODE
        };
        self.detail_display_mode = normalized.to_owned();
        self.settings.values.set(
            DETAIL_DISPLAY_MODE_KEY,
            serde_json::Value::String(normalized.to_owned()),
        );
        if let Err(error) = self.settings.save() {
            self.last_action = Some(format!("detail display mode save failed: {error}"));
        }
    }
}
