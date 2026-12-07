//! Settings-window state: text drafts, load/save, theme JSON validation/export.

use clipboard_core::settings::SettingsStore;
use clipboard_core::settings_search::SearchIndex;
use rune::TextEdit;

use crate::{SettingsState, State, ThemePack};

/// F58: preview-owned settings-store key for persisted onboarding completion. Deliberately not
/// the inventory field `general.replay-onboarding` (`control: "custom"`, read-only in the released
/// settings UI): `SettingsInventory::validate_store` keeps unknown keys, so this dedicated key
/// survives every `load()` and never collides with a generated field id. Mirrors the released
/// camelCase `general.onboardingCompleted` without ever writing the released config (ADR-06).
pub(crate) const ONBOARDING_COMPLETED_KEY: &str = "general.onboardingCompleted";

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

impl State {
    /// F58: marks the first-run welcome as seen and persists it under the preview data root.
    /// Both the in-memory `PreviewConfig.general.onboarding_completed` field (read by the root
    /// view gate) and the dedicated settings-store key are updated, so a restart that reloads
    /// either source keeps the overlay hidden. ADR-06: only the preview-owned settings store is
    /// written (via `SettingsState::save`'s atomic temp-file rename); the released
    /// `conf/conf.json` is never touched. The in-memory flag flips even if the save fails,
    /// matching the optimistic behaviour of the other settings controls; the outcome is reported
    /// through `last_action`.
    pub(crate) fn complete_onboarding(&mut self) {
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

    /// F58 follow-up: re-arm the first-run welcome from the settings window (inventory
    /// `general.replay-onboarding`, label "User Guide"). Writes the dedicated preview key back to
    /// `false` — rather than deleting it — so `validate_store` keeps it and `onboarding_completed`
    /// reads false after a reload; flips the in-memory field too; persists through the same atomic
    /// temp-file rename; and reports the outcome via `last_action`. ADR-06: the released config is
    /// never written.
    ///
    /// Gap (not owned here): `view.rs` caches a session-only `ONBOARDING_DISMISSED` thread_local
    /// that also gates the overlay. This method cannot reset it, so on a live session the welcome
    /// stays hidden until the window is restarted; the settings card description states that
    /// honestly instead of promising an immediate replay.
    pub(crate) fn replay_onboarding(&mut self) {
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
    /// Currently called from tests and reserved for the settings-window select control; the
    /// `general.detail-display-mode` inventory field still has no UI binding in the preview.
    #[allow(dead_code)]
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

impl SettingsState {
    /// Opens the shared text editor on one text setting. The inventory default is used when the
    /// field has never been overridden; the editor is bound to `TextEdit` in the view, so IME
    /// composition works without a per-field input widget.
    pub(crate) fn begin_text_edit(&mut self, id: &str, current: &str) {
        self.text_draft.begin(id, current, true);
    }

    pub(crate) fn cancel_text_edit(&mut self) {
        self.text_draft.cancel();
    }

    /// Loads the preview's own settings overrides. A missing file is normal and yields defaults.
    pub(crate) fn load(&mut self) {
        if let Ok(bytes) = std::fs::read(&self.path)
            && let Ok(store) = serde_json::from_slice::<SettingsStore>(&bytes)
        {
            let (clean, rejected) = self.inventory.validate_store(&store);
            self.values = clean;
            if !rejected.is_empty() {
                // Persist the cleaned store once, so a bad hand-edit does not produce the same
                // warning on every startup. If persistence itself fails, say so: the in-memory
                // values are safe but the next launch will warn again.
                let not_persisted = self.save().is_err();
                self.theme_status = Some(format!(
                    "{} invalid setting value(s) dropped on load{}",
                    rejected.len(),
                    if not_persisted {
                        " (not persisted)"
                    } else {
                        ""
                    }
                ));
            }
        }
        // The generated inventory is a build-time artifact in the repo; the preview reads it
        // from beside its own settings file if present, otherwise the registry fallback stays.
        let index_path = self.path.with_file_name("search-index.json");
        if let Ok(bytes) = std::fs::read(&index_path)
            && let Ok(index) = SearchIndex::load_from_json(&bytes)
            && !index.entries.is_empty()
        {
            self.index = index;
        }
    }

    /// Persists settings overrides under the preview data root (ADR-06: never the released dir).
    pub(crate) fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let bytes = serde_json::to_vec_pretty(&self.values).map_err(|error| error.to_string())?;
        let temp = self.path.with_extension("json.tmp");
        std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
        std::fs::rename(&temp, &self.path).map_err(|error| error.to_string())
    }

    /// Validates the JSON in the theme editor and installs it as the active preview pack.
    /// A malformed pack is rejected without changing the current one.
    pub(crate) fn apply_theme_json(&mut self) {
        match serde_json::from_str::<ThemePack>(&self.theme_json.text) {
            Ok(pack) => {
                if pack.colors.values().any(|value| value.starts_with(".")) {
                    self.theme_status = Some("rejected: selector-like value".into());
                    return;
                }
                self.theme_pack = pack;
                self.theme_status = Some(format!("applied {}", self.theme_pack.name));
            }
            Err(error) => self.theme_status = Some(format!("invalid JSON: {error}")),
        }
    }

    pub(crate) fn export_theme_json(&mut self, tx: &mut rune::Tx) {
        let json = serde_json::to_string_pretty(&self.theme_pack).unwrap_or_else(|_| "{}".into());
        self.theme_json = TextEdit::new(json.clone());
        tx.copy_then(json, |_: &mut State, _, _| {});
        self.theme_status = Some("exported to clipboard".into());
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_DETAIL_DISPLAY_MODE, DETAIL_DISPLAY_MODE_KEY, ONBOARDING_COMPLETED_KEY,
        SPLIT_DETAIL_DISPLAY_MODE,
    };
    use crate::State;
    use clipboard_core::{Paths, PreviewConfig};
    use rune::TextEdit;
    use std::path::PathBuf;

    #[test]
    fn text_editor_is_reused_and_cleared_between_fields() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        assert!(state.settings.text_draft.active_id().is_none());

        state
            .settings
            .begin_text_edit("capture.sensitive-patterns", "first");
        assert_eq!(
            state.settings.text_draft.active_id(),
            Some("capture.sensitive-patterns")
        );
        assert_eq!(state.settings.text_draft.editor.text, "first");

        // Re-entering the same field must not discard in-progress typing.
        state.settings.text_draft.editor = TextEdit::new("typing in progress");
        state
            .settings
            .begin_text_edit("capture.sensitive-patterns", "first");
        assert_eq!(state.settings.text_draft.editor.text, "typing in progress");

        state.settings.begin_text_edit("another.field", "second");
        assert_eq!(state.settings.text_draft.active_id(), Some("another.field"));
        assert_eq!(state.settings.text_draft.editor.text, "second");

        state.settings.cancel_text_edit();
        assert!(state.settings.text_draft.active_id().is_none());
        assert!(state.settings.text_draft.editor.text.is_empty());
    }

    /// F58: dismissing onboarding must flip the in-memory gate, persist under the preview root
    /// (atomic settings save + dedicated key), report the outcome, and keep the released config
    /// byte-for-byte untouched (ADR-06).
    #[test]
    fn complete_onboarding_persists_under_preview_root_without_touching_released_config() {
        let scratch = crate::test_support::scratch("onboarding-complete");
        // Pin both roots inside scratch so the "released config" fixture is a safe local file,
        // never the real AppData config (Paths::resolve with no exe dir would use that path).
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        assert!(
            !state.onboarding_completed(),
            "first run must show the overlay"
        );

        // Seed a released config so the "not written" assertion is meaningful rather than
        // comparing two missing files.
        let released_conf = paths.existing_config_file();
        std::fs::create_dir_all(released_conf.parent().unwrap()).expect("create released conf dir");
        let released_bytes = br#"{ "general": { "theme": "dark" } }"#;
        std::fs::write(&released_conf, released_bytes).expect("write released conf");

        state.complete_onboarding();

        assert!(
            state.config.general.onboarding_completed,
            "in-memory field flipped"
        );
        assert!(state.onboarding_completed(), "gate now hides the overlay");
        assert_eq!(
            state.last_action.as_deref(),
            Some("onboarding completed"),
            "outcome reported through the shared status surface"
        );
        assert_eq!(
            state
                .settings
                .values
                .get(ONBOARDING_COMPLETED_KEY, &serde_json::json!(false)),
            serde_json::json!(true),
            "persisted under the dedicated settings-store key"
        );
        let settings_path = paths.data_root().join("conf").join("settings.json");
        assert!(
            settings_path.is_file(),
            "atomic save landed under the preview root"
        );
        assert!(
            !settings_path.with_extension("json.tmp").exists(),
            "no temp file left"
        );
        assert_eq!(
            std::fs::read(&released_conf).expect("read released conf"),
            released_bytes,
            "ADR-06: the released config was not written"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F58: a fresh State starting from a first-run config must hide the overlay after reloading
    /// the persisted preview-store key — the restart never shows the welcome again.
    #[test]
    fn onboarding_gate_stays_hidden_after_reload() {
        let scratch = crate::test_support::scratch("onboarding-reload");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        state.complete_onboarding();

        // Simulate a restart: a fresh State with the same first-run config (field still false)
        // and the persisted settings store on disk.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        assert!(
            !reloaded.config.general.onboarding_completed,
            "released config still says first run"
        );
        assert!(
            reloaded.onboarding_completed(),
            "persisted preview-store key keeps the overlay hidden after restart"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F58 follow-up: replay must flip the gate back to first-run, clear the persisted preview
    /// key, save under the preview root, report the outcome, and leave the released config
    /// byte-for-byte untouched (ADR-06). A fresh State reloading that store must see gate=false.
    #[test]
    fn replay_onboarding_clears_key_and_gate_without_touching_released_config() {
        let scratch = crate::test_support::scratch("onboarding-replay");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        // Start from the dismissed state so "replay" is meaningful.
        state.complete_onboarding();
        assert!(state.onboarding_completed(), "seeded as dismissed");

        // Seed a released config carrying onboardingCompleted: true so the "gate now false" and
        // "not written" assertions are meaningful: that file must neither keep the overlay hidden
        // nor be modified by replay.
        let released_conf = paths.existing_config_file();
        std::fs::create_dir_all(released_conf.parent().unwrap()).expect("create released conf dir");
        let released_bytes = br#"{ "general": { "theme": "dark", "onboardingCompleted": true } }"#;
        std::fs::write(&released_conf, released_bytes).expect("write released conf");

        state.replay_onboarding();

        assert!(
            !state.config.general.onboarding_completed,
            "in-memory field cleared back to first run"
        );
        assert!(!state.onboarding_completed(), "gate now shows the overlay");
        assert_eq!(
            state
                .settings
                .values
                .get(ONBOARDING_COMPLETED_KEY, &serde_json::json!(true)),
            serde_json::json!(false),
            "dedicated key exists and is false (default true here proves the write landed)"
        );
        assert_eq!(
            state.last_action.as_deref(),
            Some("onboarding replay armed"),
            "outcome reported through the shared status surface"
        );
        let settings_path = paths.data_root().join("conf").join("settings.json");
        assert!(
            settings_path.is_file(),
            "atomic save landed under the preview root"
        );
        assert!(
            !settings_path.with_extension("json.tmp").exists(),
            "no temp file left"
        );
        assert_eq!(
            std::fs::read(&released_conf).expect("read released conf"),
            released_bytes,
            "ADR-06: the released config was not written"
        );

        // Simulate a window restart: a fresh State reloading the persisted preview-store key.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        assert!(
            !reloaded.config.general.onboarding_completed,
            "in-memory config starts first-run; the released file is never read into it"
        );
        assert!(
            !reloaded.onboarding_completed(),
            "reloaded gate is false — welcome returns after restart"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F16: a first-run store has no `general.detailDisplayMode` key, so hydration must keep the
    /// overlay default; an unknown hand-edited value must normalize to overlay too (never split).
    #[test]
    fn detail_display_mode_defaults_to_overlay() {
        let scratch = crate::test_support::scratch("detail-mode-default");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), data_root, &paths);
        state.settings.load();
        state.load_detail_display_mode();
        assert_eq!(
            state.detail_display_mode, DEFAULT_DETAIL_DISPLAY_MODE,
            "missing key keeps the Tauri overlay default"
        );

        // A non-string or unknown stored value is normalized on the next load.
        state.settings.values.set(
            DETAIL_DISPLAY_MODE_KEY,
            serde_json::json!("unexpected-mode"),
        );
        state.load_detail_display_mode();
        assert_eq!(
            state.detail_display_mode, DEFAULT_DETAIL_DISPLAY_MODE,
            "unknown mode falls back to overlay"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F16: setting split must flip the State field, persist the dedicated key, and survive a
    /// restart (`settings.load()` + `load_detail_display_mode()`), while leaving the released
    /// config byte-for-byte untouched (ADR-06).
    #[test]
    fn detail_display_mode_split_persists_and_hydrates_after_reload() {
        let scratch = crate::test_support::scratch("detail-mode-persist");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        state.settings.load();
        state.load_detail_display_mode();
        assert_eq!(state.detail_display_mode, DEFAULT_DETAIL_DISPLAY_MODE);

        // Seed a released config so the "not written" assertion is meaningful.
        let released_conf = paths.existing_config_file();
        std::fs::create_dir_all(released_conf.parent().unwrap()).expect("create released conf dir");
        let released_bytes = br#"{ "general": { "theme": "dark" } }"#;
        std::fs::write(&released_conf, released_bytes).expect("write released conf");

        state.set_detail_display_mode(SPLIT_DETAIL_DISPLAY_MODE);
        assert_eq!(
            state.detail_display_mode, SPLIT_DETAIL_DISPLAY_MODE,
            "in-memory field flipped"
        );
        assert_eq!(
            state
                .settings
                .values
                .get(DETAIL_DISPLAY_MODE_KEY, &serde_json::json!("")),
            serde_json::json!(SPLIT_DETAIL_DISPLAY_MODE),
            "persisted under the dedicated camelCase key"
        );
        let settings_path = paths.data_root().join("conf").join("settings.json");
        assert!(
            settings_path.is_file(),
            "atomic save landed under preview root"
        );
        assert!(
            !settings_path.with_extension("json.tmp").exists(),
            "no temp file left"
        );

        // Simulate a restart: a fresh State reading back the validated store.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_detail_display_mode();
        assert_eq!(
            reloaded.detail_display_mode, SPLIT_DETAIL_DISPLAY_MODE,
            "split mode survives a restart"
        );
        assert_eq!(
            std::fs::read(&released_conf).expect("read released conf"),
            released_bytes,
            "ADR-06: the released config was not written"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
