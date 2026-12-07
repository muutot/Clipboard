//! Settings-window state: text drafts, load/save, theme JSON validation/export.

use clipboard_core::settings::SettingsStore;
use clipboard_core::settings_search::SearchIndex;
use rune::TextEdit;

use crate::{SettingsState, State, ThemePack};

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
}
