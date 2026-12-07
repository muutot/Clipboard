//! Global tag rename/delete wrappers (F23) over the preview store.

use crate::State;

impl State {
    // ---- F23: global tag CRUD (settings → tags.manage) --------------------------------------
    //
    // The preview store owns the `tags` / `item_tags` tables, so rename/delete operate on real
    // cross-item associations via `WriteStore::rename_tag` / `delete_tag`. Every method below
    // goes through `ensure_writable` (ADR-06: never the released read-only database) and reports
    // the affected row count through `last_action`.

    /// Starts a rename draft for `tag`: the editor is seeded with the old name so the user can
    /// edit a copy in place. Refuses in the read-only view before opening an editor that cannot
    /// save.
    pub(crate) fn begin_tag_rename(&mut self, tag: &str) -> Result<(), String> {
        self.ensure_writable()?;
        self.tag_draft.begin(tag, tag, false);
        Ok(())
    }

    pub(crate) fn cancel_tag_edit(&mut self) {
        self.tag_draft.cancel();
    }

    /// Commits the rename from the draft's target id (old name) to its current editor text.
    /// Blank target names are rejected by the core `rename_tag`; the draft is cleared either way
    /// so a failed edit never leaves a stale editor behind.
    pub(crate) fn save_tag_rename(&mut self) -> Result<u32, String> {
        let from = self
            .tag_draft
            .active_id()
            .map(str::to_owned)
            .ok_or_else(|| "no tag being renamed".to_owned())?;
        let to = self.tag_draft.editor.text.clone();
        let result = self.ensure_writable().and_then(|store| {
            store
                .rename_tag(&from, &to)
                .map_err(|error| error.to_string())
        });
        match &result {
            Ok(changed) => {
                self.last_action = Some(format!("renamed tag {from} → {to}: {changed} item tags"));
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.cancel_tag_edit();
        result
    }

    /// Deletes `tag` from every item in the preview store. Returns the number of `item_tags`
    /// rows removed; the ADR-06 gate refuses in the released read-only view.
    pub(crate) fn delete_tag_global(&mut self, tag: &str) -> Result<u32, String> {
        let result = self
            .ensure_writable()
            .and_then(|store| store.delete_tag(tag).map_err(|error| error.to_string()));
        match &result {
            Ok(changed) => {
                self.last_action = Some(format!("deleted tag {tag}: {changed} item tags"));
            }
            Err(error) => self.report(Err(error.clone())),
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use crate::{State, test_support};
    use clipboard_core::{Paths, PreviewConfig};
    use rune::TextEdit;

    /// F23: global tag rename/delete wrappers enforce the ADR-06 writable gate, rename drafts
    /// are independent of other editors, and both report the affected row count.
    #[test]
    fn global_tag_crud_wrappers_gate_and_count() {
        let scratch = test_support::scratch("tag-crud-state");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view: no editor can even be opened for a rename.
        assert!(
            state.begin_tag_rename("work").is_err(),
            "ADR-06 gate refuses before the draft opens"
        );
        assert!(state.tag_draft.active_id().is_none());

        state.use_preview = true;
        let store = state.store.as_ref().expect("preview store");
        let a = store.capture("alpha", "test", false).expect("a").id;
        let b = store.capture("beta", "test", false).expect("b").id;
        store.add_tag(&a, "work").expect("tag a");
        store.add_tag(&b, "work").expect("tag b");

        state.begin_tag_rename("work").expect("open draft");
        assert_eq!(state.tag_draft.active_id(), Some("work"));
        assert_eq!(state.tag_draft.editor.text, "work");
        state.tag_draft.editor = TextEdit::new("job");
        assert_eq!(state.save_tag_rename().expect("rename"), 2);
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("renamed tag work → job: 2")),
            "reported: {:?}",
            state.last_action
        );
        assert!(state.tag_draft.active_id().is_none(), "draft cleared");
        assert_eq!(
            state
                .store
                .as_ref()
                .expect("store")
                .all_tags()
                .expect("tags"),
            vec!["job"]
        );

        assert_eq!(state.delete_tag_global("job").expect("delete"), 2);
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("deleted tag job: 2")),
            "reported: {:?}",
            state.last_action
        );
        assert!(
            state
                .store
                .as_ref()
                .expect("store")
                .all_tags()
                .expect("tags")
                .is_empty()
        );
    }
}
