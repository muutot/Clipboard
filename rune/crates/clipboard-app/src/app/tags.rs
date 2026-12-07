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

    // ---- F23 round 4: bulk tag CRUD (settings → tags.manage bulk bar) --------------------------
    //
    // Every method below goes through `ensure_writable` (ADR-06) exactly like the single-tag
    // wrappers, then reports the summed count through `last_action`. The core writer keeps the
    // whole batch in one transaction: any invalid pair rolls every earlier pair back.

    pub(crate) fn bulk_rename_tags(&mut self, pairs: &[(String, String)]) -> Result<u32, String> {
        let count = pairs.len();
        let result = self.ensure_writable().and_then(|store| {
            store
                .bulk_rename_tags(pairs)
                .map_err(|error| error.to_string())
        });
        match &result {
            Ok(changed) => {
                self.last_action = Some(format!("bulk renamed {count} tags: {changed} item tags"));
            }
            Err(error) => self.report(Err(error.clone())),
        }
        result
    }

    /// Renames every selected tag to the target text already held in the existing rename draft.
    /// Reusing `tag_draft` keeps one text editor for both single and bulk rename; the draft is
    /// cleared after the attempt, just like `save_tag_rename`.
    pub(crate) fn bulk_rename_selected(&mut self, tags: &[String]) -> Result<u32, String> {
        let to = self.tag_draft.editor.text.clone();
        let pairs: Vec<(String, String)> =
            tags.iter().map(|tag| (tag.clone(), to.clone())).collect();
        let result = self.bulk_rename_tags(&pairs);
        self.cancel_tag_edit();
        result
    }

    pub(crate) fn bulk_set_tag_colors(
        &mut self,
        pairs: &[(String, Option<String>)],
    ) -> Result<u32, String> {
        let count = pairs.len();
        let result = self.ensure_writable().and_then(|store| {
            store
                .bulk_set_tag_colors(pairs)
                .map_err(|error| error.to_string())
        });
        match &result {
            Ok(changed) => {
                self.last_action = Some(format!("bulk recoloured {count} tags: {changed} rows"));
            }
            Err(error) => self.report(Err(error.clone())),
        }
        result
    }

    pub(crate) fn bulk_delete_tags(&mut self, tags: &[String]) -> Result<u32, String> {
        let count = tags.len();
        let result = self.ensure_writable().and_then(|store| {
            store
                .bulk_delete_tags(tags)
                .map_err(|error| error.to_string())
        });
        match &result {
            Ok(changed) => {
                self.last_action = Some(format!("bulk deleted {count} tags: {changed} item tags"));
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

    /// F23 round 4: every bulk wrapper enforces the ADR-06 writable gate; in preview mode the
    /// rename target comes from the existing draft editor and counts flow through `last_action`.
    #[test]
    fn bulk_tag_wrappers_gate_and_count() {
        let scratch = test_support::scratch("tag-bulk-state");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        let rename_pairs = vec![("work".to_owned(), "job".to_owned())];
        let colour_pairs = vec![("work".to_owned(), Some("#1a6ae8".to_owned()))];
        let delete_tags = vec!["work".to_owned()];
        assert!(
            state.bulk_rename_tags(&rename_pairs).is_err(),
            "ADR-06 gate"
        );
        assert!(
            state.bulk_set_tag_colors(&colour_pairs).is_err(),
            "ADR-06 gate"
        );
        assert!(state.bulk_delete_tags(&delete_tags).is_err(), "ADR-06 gate");

        state.use_preview = true;
        let store = state.store.as_ref().expect("preview store");
        let a = store.capture("alpha", "test", false).expect("a").id;
        let b = store.capture("beta", "test", false).expect("b").id;
        store.add_tag(&a, "work").expect("tag a");
        store.add_tag(&b, "work").expect("tag b");
        store.add_tag(&b, "keep").expect("tag b keep");

        state.tag_draft.editor = TextEdit::new("job");
        let selected = vec!["work".to_owned(), "keep".to_owned()];
        assert_eq!(
            state.bulk_rename_selected(&selected).expect("bulk rename"),
            3
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("bulk renamed 2 tags: 3")),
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

        let colours = vec![("job".to_owned(), Some("Red".to_owned()))];
        assert_eq!(state.bulk_set_tag_colors(&colours).expect("bulk colour"), 1);
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("bulk recoloured 1 tags: 1")),
            "reported: {:?}",
            state.last_action
        );

        // A core validation error is surfaced through the wrapper's last_action too.
        let bad = vec![("job".to_owned(), Some("rgb(1,2,3)".to_owned()))];
        assert!(state.bulk_set_tag_colors(&bad).is_err());
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("invalid tag colour")),
            "reported: {:?}",
            state.last_action
        );

        assert_eq!(
            state
                .bulk_delete_tags(&["job".to_owned()])
                .expect("bulk delete"),
            2
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("bulk deleted 1 tags: 2")),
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
