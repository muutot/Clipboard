//! Detail panel lifecycle and the body/title draft editors (F28).

use crate::State;

impl State {
    /// Closes the overlay detail panel without dropping the loaded detail: Tauri's `onclose`
    /// only hides the panel (`detailDisplayMode` stays non-split), it does not clear `detailItem`.
    /// Keeping the data lets the editor and quick actions retain their last state, and a fresh
    /// selection reopens the panel with new content.
    pub(crate) fn close_detail(&mut self) {
        self.detail_open = false;
        // The find query belongs to the open panel; a fresh open starts with an empty filter.
        self.detail_find.clear();
    }

    /// F28: open the detail editor on the selected row. Reads the full body from the read-only
    /// detail (not the bounded list preview), and refuses cleanly when the row is not writable.
    pub(crate) fn begin_detail_edit(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let text = self
            .detail
            .as_ref()
            .map(|detail| detail.text.clone())
            .unwrap_or_default();
        // Fail early on a read-only profile so the UI never offers an editor that cannot save.
        self.ensure_writable()?;
        self.detail_draft.begin(&id, &text, false);
        Ok(())
    }

    pub(crate) fn cancel_detail_edit(&mut self) {
        self.detail_draft.cancel();
    }

    /// Persists the draft through the same write funnel as the other actions, then refreshes the
    /// list/detail so the new title and body are visible immediately.
    pub(crate) fn save_detail_edit(&mut self) -> Result<(), String> {
        let Some(id) = self.detail_draft.active_id().map(str::to_owned) else {
            return Err("no detail being edited".into());
        };
        let text = self.detail_draft.editor.text.clone();
        let result = self
            .ensure_writable()?
            .edit_text(&id, &text)
            .map_err(|error| error.to_string());
        self.report(result);
        self.cancel_detail_edit();
        self.refresh();
        Ok(())
    }

    /// F28: save the current detail as a brand-new row. `WriteStore::save_as_new` skips capture
    /// dedup with a UUID-style unique id suffix, so saving an unchanged body creates a second
    /// entry instead of merging onto the source row. The source is the current selection's full
    /// detail (title + text), not the bounded list preview. `ensure_writable` is the ADR-06 hard
    /// gate: the released read-only database is never written. Reports through `last_action`,
    /// refreshes the list and closes the overlay detail panel.
    pub(crate) fn save_detail_as_new(&mut self) -> Result<(), String> {
        // Gate first: even with no selection, the read-only view must refuse before selection
        // logic can mask the reason (same ordering as `delete_permanently_selected`).
        if let Err(error) = self.ensure_writable() {
            self.report(Err(error.clone()));
            return Err(error);
        }
        let id = match self.selected_id() {
            Ok(id) => id,
            Err(error) => {
                self.report(Err(error.clone()));
                return Err(error);
            }
        };
        let (title, text) = self
            .detail
            .as_ref()
            .map(|detail| (detail.title.clone(), detail.text.clone()))
            .unwrap_or_default();
        let result = {
            let store = self.ensure_writable()?;
            store
                .save_as_new(&id, &title, &text)
                .map(|_| ())
                .map_err(|error| error.to_string())
        };
        match &result {
            Ok(()) => self.last_action = Some("saved detail as new item".into()),
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        self.close_detail();
        result
    }

    /// Starts a title rename on the selected row using the dedicated draft editor. The current
    /// title comes from the full detail, and the read-only released DB refuses early.
    pub(crate) fn begin_title_edit(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let title = self
            .detail
            .as_ref()
            .map(|detail| detail.title.clone())
            .unwrap_or_default();
        self.ensure_writable()?;
        self.title_draft.begin(&id, &title, false);
        Ok(())
    }

    pub(crate) fn cancel_title_edit(&mut self) {
        self.title_draft.cancel();
    }

    /// Persists the renamed title through `WriteStore::rename_title`, which flags the title as
    /// custom so a later re-capture keeps it, then refreshes the list/detail like the body editor.
    pub(crate) fn save_title_edit(&mut self) -> Result<(), String> {
        let Some(id) = self.title_draft.active_id().map(str::to_owned) else {
            return Err("no title being edited".into());
        };
        let title = self.title_draft.editor.text.clone();
        let result = self
            .ensure_writable()?
            .rename_title(&id, &title)
            .map_err(|error| error.to_string());
        self.report(result);
        self.cancel_title_edit();
        self.refresh();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::{DraftEdit, State, test_support};
    use clipboard_core::{Paths, PreviewConfig};
    use rune::TextEdit;
    use std::path::PathBuf;

    #[test]
    fn detail_title_and_settings_drafts_are_independent() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.detail_draft.begin("row-a", "body", false);
        state.title_draft.begin("row-b", "title", false);
        state.settings.text_draft.begin("field-c", "setting", true);

        // editor_mut borrows one instance; the other two keep their own text and ids.
        *state.detail_draft.editor_mut() = TextEdit::new("body typed");
        assert_eq!(state.detail_draft.active_id(), Some("row-a"));
        assert_eq!(state.detail_draft.editor.text, "body typed");
        assert_eq!(state.title_draft.active_id(), Some("row-b"));
        assert_eq!(state.title_draft.editor.text, "title");
        assert_eq!(state.settings.text_draft.active_id(), Some("field-c"));
        assert_eq!(state.settings.text_draft.editor.text, "setting");

        // Cancelling one owner never cancels the others.
        state.detail_draft.cancel();
        assert!(state.detail_draft.active_id().is_none());
        assert!(state.detail_draft.editor.text.is_empty());
        assert_eq!(state.title_draft.active_id(), Some("row-b"));
        assert_eq!(state.settings.text_draft.active_id(), Some("field-c"));
    }

    #[test]
    fn draft_reentry_policy_resets_detail_but_preserves_settings() {
        // Detail/title pass preserve=false: re-entering the same id resets to loaded text.
        let mut detail = DraftEdit::default();
        detail.begin("id", "initial", false);
        detail.editor = TextEdit::new("typed");
        detail.begin("id", "fresh", false);
        assert_eq!(detail.editor.text, "fresh");
        assert_eq!(detail.active_id(), Some("id"));

        // A different id always starts fresh, regardless of the flag.
        detail.begin("other", "other text", false);
        assert_eq!(detail.active_id(), Some("other"));
        assert_eq!(detail.editor.text, "other text");

        // Settings pass preserve=true: same id keeps in-progress typing.
        let mut settings = DraftEdit::default();
        settings.begin("id", "initial", true);
        settings.editor = TextEdit::new("typed");
        settings.begin("id", "fresh", true);
        assert_eq!(settings.editor.text, "typed");
        settings.begin("other", "other text", true);
        assert_eq!(settings.active_id(), Some("other"));
        assert_eq!(settings.editor.text, "other text");
    }

    /// F28: the ADR-06 gate refuses "save as new" while the released (read-only) database is
    /// selected. No row can be written because `ensure_writable` rejects before any selection
    /// logic or store call.
    #[test]
    fn save_detail_as_new_refuses_the_read_only_released_database() {
        let scratch = test_support::scratch("save-as-new-read-only");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.use_preview, "default view is the released database");

        let error = state
            .save_detail_as_new()
            .expect_err("must refuse to write in read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("error:")),
            "the error is reported through last_action: {:?}",
            state.last_action
        );
    }

    /// F28: in the preview store "save as new" creates a second live row with the source title
    /// and text (bypassing capture dedup), refreshes the list, reports through `last_action` and
    /// closes the overlay detail panel.
    #[test]
    fn save_detail_as_new_creates_a_second_row_in_preview() {
        let scratch = test_support::scratch("save-as-new-preview");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture the source row into preview");
        assert_eq!(state.rows.len(), 1);
        let source_id = state.rows[0].id.clone();
        state.select(0);
        assert!(state.detail.is_some(), "detail loaded for the source row");
        assert!(state.detail_open, "selection opens the overlay detail");
        let source = state.detail.as_ref().expect("source detail");
        let source_title = source.title.clone();
        let source_text = source.text.clone();

        state
            .save_detail_as_new()
            .expect("save source detail as a new row");

        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("saved detail as new")),
            "reported: {:?}",
            state.last_action
        );
        assert!(!state.detail_open, "overlay detail panel is closed");
        assert_eq!(state.rows.len(), 2, "a second live row was created");
        let new_id = state
            .rows
            .iter()
            .find(|row| row.id != source_id)
            .map(|row| row.id.clone())
            .expect("new row has a distinct id");
        assert_ne!(new_id, source_id, "save-as-new bypasses dedup");
        let detail = state
            .store
            .as_ref()
            .expect("preview store")
            .stats()
            .expect("stats");
        assert_eq!(detail.total_items, 2);
        // The new row carries the source title and text verbatim.
        state.select_by_id(&new_id);
        let new_detail = state.detail.as_ref().expect("new row detail");
        assert_eq!(new_detail.title, source_title);
        assert_eq!(new_detail.text, source_text);
    }
}
