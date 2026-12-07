//! Base-theme quick switch (G4), theme-pack palette and numeric token editing (F50), plus the
//! local update manifest (F55).

use clipboard_core::update::Manifest;

use crate::{NUMBER_TOKENS_KEY, State, palette, valid_number_token};

/// G4: settings-store key for the toolbar theme toggle's *base* theme. Deliberately not the
/// inventory field `general.theme`: the main-window toolbar owns this write, while the settings
/// window owns the inventory field, and the two sources were never linked (see the old
/// `theme_toggle_button` note). A dedicated key survives `SettingsInventory::validate_store` and
/// keeps the persisted toolbar choice separate from the released config's `general.theme`.
pub(crate) const BASE_THEME_KEY: &str = "theme.baseTheme";

impl State {
    /// Resolves the painted palette from the config theme + the active validated theme pack.
    /// The pack lives in `SettingsState`; the base theme comes from the shared config.
    pub(crate) fn palette(&self, system_dark: bool) -> palette::Palette {
        let mut palette = palette::Palette::resolve(&self.config.general.theme, system_dark);
        palette.apply_pack(&self.settings.theme_pack);
        palette
    }

    /// G4: flip the effective base theme and persist it to the preview settings store so it
    /// survives a restart. Mirrors `view::chrome::theme_is_dark`: `dark`/`custom` are dark,
    /// `light` is light, and `system` (or any unknown value, including the empty string) follows
    /// the OS. The flip target is always the *opposite* of what is currently painted, so a
    /// `system` theme on a light OS flips to `dark` (and vice versa), matching the toolbar label.
    ///
    /// ADR-06: this writes only the preview-owned settings store via the same atomic temp-file
    /// rename as `SettingsState::save`; the released config's `general.theme` is never touched.
    /// The in-memory value is flipped even if the save fails, matching the optimistic behaviour
    /// of the other settings controls; the failure is reported through `last_action`.
    pub(crate) fn toggle_theme_and_persist(&mut self, system_dark: bool) {
        let current = self.config.general.theme.clone();
        // Same mapping as the view's `theme_is_dark`, so the caption and the flip target never
        // disagree: `dark`/`custom` paint dark, `light` paints light, and `system` (or any
        // unknown value) follows the OS. The OS flag comes from the view that mounted the button.
        let effective_dark = match current.trim().to_ascii_lowercase().as_str() {
            "dark" | "custom" => true,
            "light" => false,
            _ => system_dark,
        };
        let next = if effective_dark { "light" } else { "dark" }.to_owned();
        self.config.general.theme = next.clone();
        self.settings
            .values
            .set(BASE_THEME_KEY, serde_json::Value::String(next.clone()));
        if let Err(error) = self.settings.save() {
            self.last_action = Some(format!("theme save failed: {error}"));
        } else {
            self.last_action = Some(format!("theme: {next}"));
        }
    }

    /// G4: restore the persisted base theme after the settings store has been validated. A
    /// missing or malformed value is ignored so the config/startup theme stays in effect; only a
    /// string matching one of the four built-in options is accepted, matching the inventory
    /// `general.theme` select options.
    pub(crate) fn load_base_theme(&mut self) {
        let Some(value) = self.settings.values.values.get(BASE_THEME_KEY) else {
            return;
        };
        let Some(theme) = value.as_str() else {
            return;
        };
        if matches!(theme, "dark" | "light" | "system" | "custom") {
            self.config.general.theme = theme.to_owned();
        }
    }

    /// F50: writes one numeric theme token into the active theme pack and persists the token map.
    /// Validation goes through `NumberTokens::apply`, the same gate the view uses when resolving
    /// tokens for a frame, so a non-finite or non-positive value is rejected instead of producing
    /// an invisible font or a zero-height row. Unknown keys are rejected as well: a typo must not
    /// silently accumulate dead entries in the pack. The pack's colour map and JSON editor text
    /// are left untouched; only `numbers` and its store mirror change.
    pub(crate) fn set_number_token(&mut self, key: &str, value: f32) -> Result<(), String> {
        if !valid_number_token(key, value) {
            return Err(format!("invalid number token: {key}={value}"));
        }
        self.settings
            .theme_pack
            .numbers
            .insert(key.to_owned(), value);
        self.persist_number_tokens()
    }

    /// Persists the numeric token map under `NUMBER_TOKENS_KEY` through the preview settings
    /// store's atomic temp-file rename. A failure is reported to the settings status bar by the
    /// caller; the in-memory pack still carries the edit so the current frame renders correctly.
    pub(crate) fn persist_number_tokens(&mut self) -> Result<(), String> {
        let mut map = serde_json::Map::new();
        for (key, value) in &self.settings.theme_pack.numbers {
            map.insert(key.clone(), serde_json::json!(value));
        }
        self.settings
            .values
            .set(NUMBER_TOKENS_KEY, serde_json::Value::Object(map));
        self.settings.save()
    }

    /// Restores numeric token overrides written by `set_number_token`. Malformed values are
    /// skipped rather than aborting startup; each accepted key is checked through the same
    /// `NumberTokens::apply` gate used at render time.
    pub(crate) fn load_number_tokens(&mut self) {
        let Some(value) = self.settings.values.values.get(NUMBER_TOKENS_KEY) else {
            return;
        };
        let Some(entries) = value.as_object() else {
            return;
        };
        let mut accepted = std::collections::BTreeMap::new();
        for (key, value) in entries {
            let Some(number) = value.as_f64() else {
                continue;
            };
            let number = number as f32;
            if valid_number_token(key, number) {
                accepted.insert(key.clone(), number);
            }
        }
        self.settings.theme_pack.numbers = accepted;
    }

    /// F55: load the optional local `data_root/conf/latest.json` manifest once at startup.
    ///
    /// This is a *local file read only*: there is no network check, download or installer in the
    /// preview. A missing file is normal (`"no local manifest"`); a present-but-malformed file is
    /// reported through `update_status` and leaves `update_manifest` as `None` without panicking.
    /// `Manifest::load` parses and validates (semver version, https asset URLs, hex sha256, unique
    /// targets), so a hand-edited bad file can never produce a half-valid manifest.
    pub(crate) fn load_local_update_manifest(&mut self) {
        let path = std::path::Path::new(&self.data_root)
            .join("conf")
            .join("latest.json");
        if !path.is_file() {
            self.update_manifest = None;
            self.update_status = Some("no local manifest".into());
            return;
        }
        match Manifest::load(&path) {
            Ok(manifest) => {
                self.update_status = Some(format!("local manifest v{}", manifest.version));
                self.update_manifest = Some(manifest);
            }
            Err(error) => {
                self.update_manifest = None;
                self.update_status = Some(format!("local manifest rejected: {error}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{State, test_support, tokens};
    use clipboard_core::{Paths, PreviewConfig};

    /// G4: the toolbar toggle must flip the effective theme, write the base theme under its own
    /// preview settings-store key (atomic save), report `last_action`, and survive a fresh State
    /// that re-loads the store — without ever touching the released config file.
    #[test]
    fn theme_toggle_persists_and_reloads() {
        let scratch = test_support::scratch("theme-toggle-persist");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let config = PreviewConfig::default(); // theme = "system"
        let mut state = State::new(config.clone(), String::new(), scratch, &paths);
        // The released config file path (out of the preview data root) must not be written.
        let released_conf = paths.existing_config_file();
        let released_before = std::fs::read(&released_conf).ok();

        // On a light OS, `system` paints light and must flip to dark.
        state.toggle_theme_and_persist(false);
        assert_eq!(
            state.config.general.theme, "dark",
            "field flipped in memory"
        );
        assert_eq!(
            state
                .settings
                .values
                .get(BASE_THEME_KEY, &serde_json::json!("")),
            serde_json::json!("dark"),
            "base theme persisted under its dedicated settings-store key"
        );
        assert_eq!(
            state.last_action.as_deref(),
            Some("theme: dark"),
            "toggle reported through the shared status surface"
        );
        let settings_path = paths.data_root().join("conf").join("settings.json");
        assert!(
            settings_path.is_file(),
            "atomic save landed the settings file under the preview data root"
        );
        assert_eq!(
            std::fs::read(&released_conf).ok(),
            released_before,
            "ADR-06: the released config was not written"
        );

        // A fresh State starting from the same config picks the persisted theme up on load.
        let mut reloaded = State::new(
            config,
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_base_theme();
        assert_eq!(
            reloaded.config.general.theme, "dark",
            "persisted base theme survives a restart"
        );
        // A second flip goes dark -> light.
        reloaded.toggle_theme_and_persist(false);
        assert_eq!(reloaded.config.general.theme, "light");
        let _ = std::fs::remove_dir_all(paths.data_root());
    }

    /// G4: `system`/unknown values follow the OS, and `dark`/`custom` are dark, matching the
    /// view's `theme_is_dark`. The flip target is always the opposite of what is painted.
    #[test]
    fn theme_toggle_flips_the_effective_theme() {
        let scratch = test_support::scratch("theme-toggle-flip");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut config = PreviewConfig::default();
        config.general.theme = "system".to_owned();
        let mut state = State::new(config, String::new(), scratch, &paths);
        state.toggle_theme_and_persist(true);
        assert_eq!(
            state.config.general.theme, "light",
            "system on a dark OS paints dark and flips to light"
        );
        state.config.general.theme = "custom".to_owned();
        state.toggle_theme_and_persist(false);
        assert_eq!(state.config.general.theme, "light", "custom paints dark");
        let _ = std::fs::remove_dir_all(paths.data_root());
    }

    /// G4: `load_base_theme` is defensive — only one of the four built-in string values is
    /// accepted; a missing or malformed value leaves the startup theme untouched.
    #[test]
    fn load_base_theme_ignores_missing_or_malformed_values() {
        let scratch = test_support::scratch("theme-load-guard");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut config = PreviewConfig::default();
        config.general.theme = "system".to_owned();
        let mut state = State::new(config.clone(), String::new(), scratch, &paths);
        state.load_base_theme();
        assert_eq!(
            state.config.general.theme, "system",
            "missing key keeps config theme"
        );
        state
            .settings
            .values
            .set(super::BASE_THEME_KEY, serde_json::json!(42));
        state.load_base_theme();
        assert_eq!(
            state.config.general.theme, "system",
            "non-string key is ignored"
        );
        state
            .settings
            .values
            .set(super::BASE_THEME_KEY, serde_json::json!("bogus"));
        state.load_base_theme();
        assert_eq!(
            state.config.general.theme, "system",
            "unknown theme is ignored"
        );
        let _ = std::fs::remove_dir_all(paths.data_root());
    }

    /// F50: a token set through `State::set_number_token` must reach `theme_pack.numbers` (the map
    /// `view::number_tokens` reads), survive a persist/reload cycle through the settings store,
    /// and drive `NumberTokens::apply` afterwards. Invalid and unknown tokens must be refused so
    /// no dead/invisible value can reach a frame.
    #[test]
    fn number_token_set_persists_and_applies() {
        let scratch = test_support::scratch("number-token-set");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state
            .set_number_token("font-size-cardTitle", 18.0)
            .expect("valid token is accepted");
        assert_eq!(
            state.settings.theme_pack.numbers.get("font-size-cardTitle"),
            Some(&18.0)
        );
        assert!(
            state.set_number_token("density", 0.0).is_err(),
            "non-positive values are rejected"
        );
        assert!(
            state.set_number_token("font-size-unknown", 12.0).is_err(),
            "unknown keys are rejected"
        );

        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_number_tokens();
        assert_eq!(
            reloaded
                .settings
                .theme_pack
                .numbers
                .get("font-size-cardTitle"),
            Some(&18.0),
            "token survived the settings-store round trip"
        );
        let mut tokens = tokens::NumberTokens::default();
        tokens
            .apply(&reloaded.settings.theme_pack.numbers)
            .expect("apply number tokens");
        assert_eq!(tokens.font_size_card_title, 18.0);
        let _ = std::fs::remove_dir_all(paths.data_root());
    }

    /// Valid local manifest bytes reusing the core crate's known-good sample shape.
    fn valid_manifest_bytes() -> Vec<u8> {
        let mut bytes = b"{\"version\":\"2.0.0-rune.1\",\"prerelease\":true,\"notes\":\"preview notes\",\"assets\":[{\"target\":\"windows-x86_64\",\"url\":\"https://example.com/app.exe\",\"sha256\":\"".to_vec();
        bytes.extend_from_slice("a".repeat(64).as_bytes());
        bytes.extend_from_slice(b"\",\"size_bytes\":1024}]}");
        bytes
    }

    #[test]
    fn local_update_manifest_loads_and_reports_its_version() {
        let root = test_support::scratch("update-manifest-valid");
        std::fs::create_dir_all(root.join("conf")).expect("conf dir");
        std::fs::write(
            root.join("conf").join("latest.json"),
            valid_manifest_bytes(),
        )
        .expect("write manifest");
        let state = State::new(
            PreviewConfig::default(),
            String::new(),
            root.clone(),
            &Paths::resolve(None, None),
        );
        let manifest = state.update_manifest.as_ref().expect("manifest loaded");
        assert_eq!(manifest.version, "2.0.0-rune.1");
        assert_eq!(manifest.notes, "preview notes");
        assert_eq!(
            state.update_status.as_deref(),
            Some("local manifest v2.0.0-rune.1")
        );
    }

    #[test]
    fn local_update_manifest_missing_degrades_honestly() {
        let root = test_support::scratch("update-manifest-missing");
        let state = State::new(
            PreviewConfig::default(),
            String::new(),
            root.clone(),
            &Paths::resolve(None, None),
        );
        assert!(state.update_manifest.is_none());
        assert_eq!(state.update_status.as_deref(), Some("no local manifest"));
    }

    #[test]
    fn local_update_manifest_malformed_does_not_panic() {
        let root = test_support::scratch("update-manifest-malformed");
        std::fs::create_dir_all(root.join("conf")).expect("conf dir");
        std::fs::write(root.join("conf").join("latest.json"), b"not json {")
            .expect("write malformed manifest");
        let state = State::new(
            PreviewConfig::default(),
            String::new(),
            root.clone(),
            &Paths::resolve(None, None),
        );
        assert!(state.update_manifest.is_none());
        assert!(
            state
                .update_status
                .as_deref()
                .is_some_and(|status| status.starts_with("local manifest rejected:")),
            "malformed file is rejected, not silently accepted: {:?}",
            state.update_status
        );
    }
}
