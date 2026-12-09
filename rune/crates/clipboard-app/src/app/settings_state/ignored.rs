//! Ignored-application patterns domain: store codec and the State-owned list controls.
//!
//! Mechanically extracted from `super::settings_state` (zero behaviour change).
//! All eight `State` methods are inherent, so no parent re-export is needed: existing
//! call sites (`secondary/info`, `secondary/info/ignored`, `app/history`, tests) stay untouched.

use crate::IGNORED_APPS_KEY;
use clipboard_core::ignored_apps::is_ignored;
use clipboard_core::settings::SettingsStore;

impl crate::State {
    // ---- F44: user-editable ignored-application patterns -------------------------------------
    //
    // The capture gate reads `self.ignored_apps` directly (`write.rs:725`), so every mutation here
    // takes effect on the very next capture without a refresh. The same list is encoded to
    // `IGNORED_APPS_KEY` in the preview settings store and rehydrated at startup (see
    // `load_ignored_apps`). The key is unknown to the 163-field inventory, so
    // `validate_store` keeps it and it survives `SettingsState::load`.

    /// Decodes an ignored-apps value from the preview settings store. `None` means the key is
    /// missing or malformed (keep the seeded defaults); `Some(list)` is the author's list, and an
    /// empty array is a deliberate "ignore nothing" choice that stays empty.
    fn decode_ignored_apps(value: Option<&serde_json::Value>) -> Option<Vec<String>> {
        let entries = value?.as_array()?;
        Some(
            entries
                .iter()
                .filter_map(|entry| entry.as_str())
                .filter(|name| !name.trim().is_empty())
                .map(str::to_owned)
                .collect(),
        )
    }

    /// Rebuilds `ignored_apps` from the in-memory settings store. Call after `SettingsState::load`.
    /// A missing or non-array value keeps the seeded password-manager defaults.
    ///
    /// Reserved for the startup wiring in `app::setup` (owned by the main thread) and for tests;
    /// `State::new` uses the disk-only [`Self::hydrate_ignored_apps_from_disk`] instead so the list
    /// is active before the full settings load without touching that file.
    #[allow(dead_code)]
    pub(crate) fn load_ignored_apps(&mut self) {
        if let Some(decoded) =
            Self::decode_ignored_apps(self.settings.values.values.get(IGNORED_APPS_KEY))
        {
            self.ignored_apps = decoded;
        }
    }

    /// Startup hydration from the settings file on disk, independent of `SettingsState::load`.
    /// Called from `State::new` so a persisted ignore list is active from the first capture even
    /// though the full settings load happens later in `app::setup`. A missing/malformed file leaves
    /// the seeded defaults in place; a non-array value is ignored rather than wiping the list.
    pub(crate) fn hydrate_ignored_apps_from_disk(&mut self) {
        let Ok(bytes) = std::fs::read(&self.settings.path) else {
            return;
        };
        let Ok(store) = serde_json::from_slice::<SettingsStore>(&bytes) else {
            return;
        };
        if let Some(decoded) = Self::decode_ignored_apps(store.values.get(IGNORED_APPS_KEY)) {
            self.ignored_apps = decoded;
        }
    }

    /// Replaces the whole ignored-app list, persists it and saves. The value is written to
    /// `self.ignored_apps` directly — the field the capture gate reads — so the new patterns are
    /// active immediately. A save failure is surfaced through `last_action` without reverting the
    /// in-memory list, matching the other settings controls' optimistic behaviour.
    #[allow(dead_code)]
    pub(crate) fn set_ignored_apps(&mut self, apps: Vec<String>) {
        self.ignored_apps = apps;
        let result = self.persist_ignored_apps();
        self.report(result);
    }

    /// Appends one app name after trimming. Rejects blank names and exact duplicates (the list is
    /// compared case-insensitively after normalization, the same key `is_ignored` uses). Returns
    /// whether a pattern was actually added; persistence errors are reported via `last_action`.
    pub(crate) fn add_ignored_app(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        // `is_ignored` applies the capture gate's exact normalization (case-folded, extension and
        // directory stripped), so a re-add that differs only in case/path is rejected as a dup.
        if trimmed.is_empty() || is_ignored(trimmed, &self.ignored_apps) {
            return false;
        }
        self.ignored_apps.push(trimmed.to_owned());
        let result = self.persist_ignored_apps();
        self.report(result);
        true
    }

    /// Removes the app at `index`. Returns `false` (no mutation) when the index is out of range.
    /// Persistence errors are reported via `last_action`.
    pub(crate) fn remove_ignored_app(&mut self, index: usize) -> bool {
        if index >= self.ignored_apps.len() {
            return false;
        }
        self.ignored_apps.remove(index);
        let result = self.persist_ignored_apps();
        self.report(result);
        true
    }

    /// Removes the first entry matching `name` under the capture gate's exact normalization
    /// (case-folded, extension and directory stripped). Returns whether an entry was removed.
    pub(crate) fn remove_ignored_app_by_name(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(index) = self
            .ignored_apps
            .iter()
            .position(|entry| is_ignored(trimmed, std::slice::from_ref(entry)))
        else {
            return false;
        };
        self.remove_ignored_app(index)
    }

    /// Serializes the current list into the preview settings store under `IGNORED_APPS_KEY` and
    /// writes through the atomic temp-file rename in `SettingsState::save`.
    pub(crate) fn persist_ignored_apps(&mut self) -> Result<(), String> {
        let entries = self
            .ignored_apps
            .iter()
            .map(|name| serde_json::Value::String(name.clone()))
            .collect::<Vec<_>>();
        self.settings
            .values
            .set(IGNORED_APPS_KEY, serde_json::Value::Array(entries));
        self.settings.save()
    }

    /// Whether the given app is ignored by the current list. Delegates to core's `is_ignored`, the
    /// exact predicate the capture gate uses, so the settings card and the gate can never disagree.
    #[allow(dead_code)]
    pub(crate) fn is_app_ignored(&self, app: &str) -> bool {
        is_ignored(app, &self.ignored_apps)
    }
}
