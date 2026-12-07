//! Writable-store mutations: capture, delete/restore, favorites and batch actions.
//!
//! Every write goes through `ensure_writable` (ADR-06): the released database
//! is opened read-only and is never written.

use clipboard_core::history::HistoryReader;
use clipboard_core::history_write::WriteStore;
use clipboard_core::ignored_apps::is_ignored;

use crate::State;
use crate::app::setup::now_ms;

impl State {
    /// Switches between the released read-only view (M1) and the preview's own writable store
    /// (M2). ADR-06 forbids writing the released database, so writes are only possible here.
    pub(crate) fn toggle_preview(&mut self) -> Result<(), String> {
        if self.store.is_none() {
            return Err("preview store unavailable".into());
        }
        self.use_preview = !self.use_preview;
        self.clear_selection_cascade();
        self.last_action = Some(if self.use_preview {
            "preview database (writable)".into()
        } else {
            "released database (read-only)".into()
        });
        self.refresh();
        Ok(())
    }

    pub(crate) fn ensure_writable(&self) -> Result<&WriteStore, String> {
        if !self.use_preview {
            return Err("switch to the preview database before writing".into());
        }
        self.store
            .as_ref()
            .ok_or_else(|| "preview store unavailable".into())
    }

    pub(crate) fn capture_test(&mut self) -> Result<(), String> {
        let store = self.ensure_writable()?;
        let text = format!("Rune preview capture {}", now_ms());
        let outcome = store
            .capture(&text, "rune-preview", false)
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!(
            "{} {}",
            if outcome.inserted {
                "captured"
            } else {
                "reused"
            },
            outcome.id
        ));
        self.refresh();
        self.auto_retention_after_capture();
        Ok(())
    }

    /// F44 preview gate: reuse the `capture_test` write path with a caller-supplied source name,
    /// but first check it against the ignored-application patterns. This is an honest *rule-model*
    /// demo only — the preview has no OS capture thread, so nothing is intercepted at the system
    /// level; a real password-manager window can still fill the OS clipboard here.
    ///
    /// An ignored source short-circuits with a status message and performs **no** database write.
    /// An allowed source goes through exactly the same `store.capture` + `refresh` as `capture_test`.
    /// `capture_test` itself is kept untouched (fixed "rune-preview" source) so existing tests and
    /// the toolbar demo keep their original behaviour.
    pub(crate) fn run_capture_with_source(&mut self, source: &str) -> Result<(), String> {
        if is_ignored(source, &self.ignored_apps) {
            self.last_action = Some(format!("ignored source: {source}"));
            return Ok(());
        }
        let store = self.ensure_writable()?;
        let text = format!("Rune preview capture {}", now_ms());
        let outcome = store
            .capture(&text, source, false)
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!(
            "{} {}",
            if outcome.inserted {
                "captured"
            } else {
                "reused"
            },
            outcome.id
        ));
        self.refresh();
        self.auto_retention_after_capture();
        Ok(())
    }

    pub(crate) fn toggle_favorite_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let favorite = self
            .rows
            .get(self.selected.expect("selected_id checked"))
            .is_some_and(|row| row.is_favorite);
        let store = self.ensure_writable()?;
        store
            .set_favorite(&id, !favorite)
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!("favorite {} = {}", id, !favorite));
        self.refresh();
        Ok(())
    }

    pub(crate) fn delete_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let store = self.ensure_writable()?;
        store.soft_delete(&id).map_err(|error| error.to_string())?;
        self.last_action = Some(format!("moved {id} to recycle bin"));
        self.clear_selection_cascade();
        self.refresh();
        Ok(())
    }

    pub(crate) fn restore_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let store = self.ensure_writable()?;
        store.restore(&id).map_err(|error| error.to_string())?;
        self.last_action = Some(format!("restored {id}"));
        self.refresh();
        Ok(())
    }

    /// F27: hard-delete the selected row, skipping the recycle bin (发布版"直接删除") and also
    /// usable from the recycle bin view ("彻底删除"). `ensure_writable` is the ADR-06 hard gate:
    /// the released read-only database can never reach `delete_permanently`, which destroys rows.
    /// The soft-delete / restore paths above are left untouched. Reported through `last_action`
    /// and refreshed like the other write actions; the view layer owns the entry point (button /
    /// context menu) and decides whether to surface a confirmation first.
    pub(crate) fn delete_permanently_selected(&mut self) -> Result<(), String> {
        // ADR-06 gate first: even with no selection, the read-only view must refuse a destructive
        // request before any selection logic can mask the reason.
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
        let result = self.ensure_writable().and_then(|store| {
            store
                .delete_permanently(&id)
                .map_err(|error| error.to_string())
        });
        match &result {
            Ok(()) => {
                self.last_action = Some(format!("permanently deleted {id} from preview"));
                self.clear_selection_cascade();
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        result
    }

    /// F27: empty the preview's recycle bin — hard-delete every `deleted = 1` row and return the
    /// number removed (发布版"清空回收站"). Same ADR-06 gate as every other destructive action:
    /// `ensure_writable` refuses while the released database is selected. Live rows (favorites
    /// included) are never touched; only the preview store's recycled rows disappear. Reported
    /// and refreshed in one place; the view layer owns the confirm button / menu entry.
    pub(crate) fn empty_recycle_bin(&mut self) -> Result<u32, String> {
        let result = self
            .ensure_writable()
            .and_then(|store| store.empty_recycle_bin().map_err(|error| error.to_string()));
        match &result {
            Ok(removed) => {
                self.last_action = Some(format!(
                    "emptied recycle bin: {removed} permanently deleted from preview"
                ));
                self.clear_selection_cascade();
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        result
    }

    /// F-multi batch operations. Each one walks the stable-id set and calls the same single-row
    /// `WriteStore` path used by the toolbar buttons, then refreshes exactly once. Failures never
    /// abort the batch: every id is attempted and the action bar reports success/failure counts.
    /// An empty selection is a no-op with an explicit message rather than a silent write.
    pub(crate) fn batch_write(
        &mut self,
        label: &str,
        mut action: impl FnMut(&WriteStore, &str) -> Result<(), String>,
    ) {
        if self.selected_ids.is_empty() {
            self.last_action = Some(format!("{label}: no rows selected"));
            return;
        }
        // Writable gate shared with the single-row paths (ADR-06: never the released DB).
        if self.ensure_writable().is_err() {
            self.report(Err("switch to the preview database before writing".into()));
            return;
        }
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        let mut ok = 0usize;
        let mut failed = 0usize;
        for id in &ids {
            // Re-borrow the store per id; `action` is an FnMut so it can capture per-row state.
            match action(self.store.as_ref().expect("writable gate checked"), id) {
                Ok(()) => ok += 1,
                Err(_) => failed += 1,
            }
        }
        self.clear_selection_cascade();
        self.refresh();
        self.last_action = Some(format!(
            "{label}: {ok} ok, {failed} failed ({} selected)",
            ids.len()
        ));
    }

    pub(crate) fn delete_selected_ids(&mut self) {
        self.batch_write("delete", |store, id| {
            store.soft_delete(id).map_err(|error| error.to_string())
        });
    }

    /// F27: batch hard-delete of the checked ids, skipping the recycle bin. Reuses `batch_write`
    /// so the same ADR-06 writable gate, per-id failure tolerance and single refresh apply; only
    /// the underlying store action differs from `delete_selected_ids`.
    pub(crate) fn delete_permanently_selected_ids(&mut self) {
        self.batch_write("permanent delete", |store, id| {
            store
                .delete_permanently(id)
                .map_err(|error| error.to_string())
        });
    }

    pub(crate) fn toggle_favorite_selected_ids(&mut self) {
        // Compute the desired state per row from the currently loaded list (a favorite toggle is
        // not idempotent, unlike delete/restore), then apply the same `set_favorite` write path.
        let targets: Vec<(String, bool)> = self
            .rows
            .iter()
            .filter(|row| self.selected_ids.contains(&row.id))
            .map(|row| (row.id.clone(), !row.is_favorite))
            .collect();
        self.batch_write("favorite", move |store, id| {
            let favorite = targets
                .iter()
                .find(|(target, _)| target == id)
                .is_none_or(|(_, favorite)| *favorite);
            store
                .set_favorite(id, favorite)
                .map_err(|error| error.to_string())
        });
    }

    pub(crate) fn restore_selected_ids(&mut self) {
        self.batch_write("restore", |store, id| {
            store.restore(id).map_err(|error| error.to_string())
        });
    }

    /// Copies the text of each checked row to one clipboard text, newest-first queue order. Rows
    /// whose detail cannot be loaded are counted as failures but do not cancel the rest. This is
    /// a read-only batch action: it uses the same database path as the single-row copy, not the
    /// writable store, so it needs no preview switch.
    pub(crate) fn copy_selected_ids(&mut self, tx: &mut rune::Tx) {
        if self.selected_ids.is_empty() {
            self.last_action = Some("copy: no rows selected".into());
            return;
        }
        let path = if self.use_preview {
            &self.preview_database_path
        } else {
            &self.database_path
        };
        let mut parts = Vec::new();
        let mut failed = 0usize;
        for id in self.selected_ids.iter() {
            match HistoryReader::open_file(path).and_then(|reader| reader.detail(id)) {
                Ok(Some(detail)) => parts.push(detail.text),
                Ok(None) => failed += 1,
                Err(_) => failed += 1,
            }
        }
        let copied = parts.len();
        if copied > 0 {
            let text = parts.join("\n");
            tx.copy_then(text, |_: &mut State, _, _| {});
        }
        self.last_action = Some(format!("copy: {copied} ok, {failed} failed"));
    }
}

#[cfg(test)]
mod tests {
    use crate::{State, test_support};
    use clipboard_core::{Paths, PreviewConfig, history::HistoryRow};
    use std::path::PathBuf;

    #[test]
    fn multi_selection_uses_stable_ids_and_select_all() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = vec![
            HistoryRow {
                id: "row-a".into(),
                kind: "text".into(),
                title: "A".into(),
                preview: "a".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 1,
                tags: Vec::new(),
            },
            HistoryRow {
                id: "row-b".into(),
                kind: "text".into(),
                title: "B".into(),
                preview: "b".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 2,
                last_used_at_ms: 2,
                size_bytes: 1,
                tags: Vec::new(),
            },
        ];
        assert!(state.selected_ids().is_empty());
        state.toggle_selected_id("row-a");
        assert!(state.is_selected_id("row-a"));
        state.toggle_selected_id("row-b");
        assert_eq!(state.selected_ids().len(), 2);
        // Toggle again removes; no duplicate ids.
        state.toggle_selected_id("row-a");
        assert!(!state.is_selected_id("row-a"));
        assert_eq!(state.selected_ids().len(), 1);
        // Ctrl+A checks every loaded row, irrespective of order.
        state.select_all_ids();
        assert_eq!(state.selected_ids().len(), 2);
        assert!(state.is_selected_id("row-a") && state.is_selected_id("row-b"));
        state.clear_selected_ids();
        assert!(state.selected_ids().is_empty());
    }

    #[test]
    fn batch_delete_walks_the_checked_ids_and_clears_them() {
        let scratch = test_support::scratch("batch-delete");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        // Seed two distinct rows directly through the store: `capture_test` stamps text with
        // milliseconds and two rapid calls can hash-collide into a single row.
        let store = state.store.as_ref().expect("preview store");
        let a = store
            .capture("batch-a", "test", false)
            .expect("capture a")
            .id;
        let b = store
            .capture("batch-b", "test", false)
            .expect("capture b")
            .id;
        state.refresh();
        let ids: Vec<String> = state.rows.iter().map(|row| row.id.clone()).collect();
        assert!(
            ids.contains(&a) && ids.contains(&b),
            "seeded rows are listed"
        );
        state.toggle_selected_id(&a);
        state.toggle_selected_id(&b);

        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("delete: 2 ok, 0 failed")),
            "batch reported: {:?}",
            state.last_action
        );
        assert!(
            state.selected_ids().is_empty(),
            "selection cleared after batch"
        );
        // The deleted rows are gone from the live list (now in the recycle bin).
        assert!(!state.rows.iter().any(|row| row.id == a));
        assert!(!state.rows.iter().any(|row| row.id == b));
    }

    #[test]
    fn batch_delete_empty_selection_is_a_noop() {
        let scratch = test_support::scratch("batch-empty");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("no rows selected")),
            "empty batch: {:?}",
            state.last_action
        );
    }

    /// The selection cascade must leave neither `selected` nor `selected_ids` populated after a
    /// failed query or a single-row delete. Both branches used to forget one field: the query
    /// failure left `selected` set, and `delete_selected` left `selected_ids` populated.
    #[test]
    fn failed_query_and_delete_clear_both_selection_fields() {
        let scratch = test_support::scratch("cascade-clear");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Seed a real row through the preview store, then select it and check a second id so both
        // selection fields are non-empty before the delete.
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        assert!(!state.rows.is_empty(), "capture produced a row");
        state.select(0);
        state.toggle_selected_id("extra-checked-id");
        assert!(state.selected.is_some());
        assert!(!state.selected_ids.is_empty());

        // Single-row delete goes through the cascade and clears both fields.
        state
            .delete_selected()
            .expect("soft-delete the selected row");
        assert!(state.selected.is_none(), "delete clears the index");
        assert!(
            state.selected_ids.is_empty(),
            "delete clears the batch id set"
        );

        // Now force the query-failure branch: a zero-byte file is a valid read-only SQLite
        // database, so `open_file` succeeds but `list_filtered` fails with "no such table".
        // Repopulate both fields, point the released-DB path at that file, and switch back.
        state.selected = Some(0);
        state.toggle_selected_id("extra-checked-id");
        state.use_preview = false;
        let broken = test_support::scratch("cascade-clear-broken-db").join("clipboard.sqlite3");
        std::fs::create_dir_all(broken.parent().expect("file has a parent"))
            .expect("create broken-db directory");
        std::fs::write(&broken, b"").expect("create empty sqlite file");
        state.database_path = broken;
        state.refresh();
        assert!(state.history_error.is_some(), "query failure is reported");
        assert!(state.selected.is_none(), "query failure clears the index");
        assert!(
            state.selected_ids.is_empty(),
            "query failure clears the batch id set"
        );
    }

    #[test]
    fn batch_delete_counts_mixed_success_and_failure() {
        let scratch = test_support::scratch("batch-mixed");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.capture_test().expect("one real row");
        let real_id = state.rows[0].id.clone();
        // One real id plus one nonexistent id: the batch attempts both and sums 1 ok / 1 failed.
        state.toggle_selected_id(&real_id);
        state.toggle_selected_id("definitely-missing-id");
        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("delete: 1 ok, 1 failed")),
            "mixed batch: {:?}",
            state.last_action
        );
        assert!(state.selected_ids().is_empty());
    }

    #[test]
    fn selection_moves_are_clamped() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = vec![
            HistoryRow {
                id: "a".into(),
                kind: "text".into(),
                title: "A".into(),
                preview: "a".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 1,
                tags: Vec::new(),
            },
            HistoryRow {
                id: "b".into(),
                kind: "text".into(),
                title: "B".into(),
                preview: "b".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 2,
                last_used_at_ms: 2,
                size_bytes: 1,
                tags: Vec::new(),
            },
        ];
        state.move_selection(1);
        assert_eq!(state.selected, Some(0));
        state.move_selection(1);
        assert_eq!(state.selected, Some(1));
        state.move_selection(1);
        assert_eq!(state.selected, Some(1), "selection stays at the last row");
        state.move_selection(-5);
        assert_eq!(state.selected, Some(0), "selection stays at the first row");
    }

    /// F44 preview gate: an ignored source sets `last_action` and writes nothing; an allowed
    /// source goes through the same write path as `capture_test`. No OS interception is implied.
    #[test]
    fn run_capture_with_source_gates_ignored_and_allows_normal() {
        let scratch = test_support::scratch("ignored-capture");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        // `State::new` loaded the released database into `rows` while still in read-only
        // view. Re-read against the freshly created (empty) preview store so the list below
        // reflects only the preview database this test writes to, not the user's real history.
        state.refresh();
        assert!(
            state.rows.is_empty(),
            "preview store starts empty: {:?}",
            state.rows
        );
        assert!(
            state.ignored_apps().iter().any(|app| app == "1Password"),
            "seeded from the release's password-manager defaults"
        );

        // A password manager is ignored: no row written, explicit status.
        state
            .run_capture_with_source("1Password")
            .expect("ignored source is not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: 1Password")
        );
        assert!(state.rows.is_empty(), "ignored capture performs no write");

        // A normal source is allowed and writes through the same path as capture_test.
        state
            .run_capture_with_source("Notepad")
            .expect("allowed source writes");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured")),
            "allowed capture reports an id: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "allowed source wrote one row");
        // Path normalization: a full path with extension is also ignored.
        state
            .run_capture_with_source(r"C:\Tools\KeePass.exe")
            .expect("ignored by normalized path");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: C:\\Tools\\KeePass.exe")
        );
        assert_eq!(state.rows.len(), 1, "second ignored capture wrote nothing");
    }

    /// F27: the single-row hard delete refreshes the list, clears the selection cascade, reports
    /// through `last_action`, and is gated by ADR-06 — the released read-only DB is refused.
    #[test]
    fn delete_permanently_selected_hard_deletes_and_respects_the_writable_gate() {
        let scratch = test_support::scratch("perm-selected");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view: the gate must refuse before any row can be touched.
        let error = state
            .delete_permanently_selected()
            .expect_err("must refuse in read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );

        // Preview view: seed one row and hard-delete it through the State method.
        state.use_preview = true;
        state.capture_test().expect("capture into preview");
        assert_eq!(state.rows.len(), 1);
        state.select(0);
        state.delete_permanently_selected().expect("hard delete");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("permanently deleted")),
            "reported: {:?}",
            state.last_action
        );
        assert!(state.selected.is_none(), "selection cascade cleared");
        assert_eq!(state.rows.len(), 0, "list refreshed after hard delete");
        let stats = state
            .store
            .as_ref()
            .expect("preview store")
            .stats()
            .expect("stats");
        assert_eq!(stats.total_items, 0, "row is gone, not soft-deleted");
    }

    /// F27: emptying the recycle bin returns the count of removed rows, keeps live rows, reports
    /// and refreshes, and is gated by ADR-06 like every other destructive action.
    #[test]
    fn empty_recycle_bin_removes_only_deleted_rows_and_respects_the_writable_gate() {
        let scratch = test_support::scratch("empty-bin-state");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view: refuse before touching the store.
        let error = state
            .empty_recycle_bin()
            .expect_err("must refuse in read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );

        state.use_preview = true;
        let store = state.store.as_ref().expect("preview store");
        let live = store.capture("keep", "test", false).expect("live row").id;
        let trash = store.capture("trash", "test", false).expect("trash row").id;
        store.soft_delete(&trash).expect("soft delete trash");

        let removed = state.empty_recycle_bin().expect("empty bin");
        assert_eq!(removed, 1);
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("emptied recycle bin: 1")),
            "reported: {:?}",
            state.last_action
        );
        assert_eq!(
            state.rows.len(),
            1,
            "only the live row survives the refresh"
        );
        assert_eq!(state.rows[0].id, live);
        let stats = state
            .store
            .as_ref()
            .expect("preview store")
            .stats()
            .expect("stats");
        assert_eq!(stats.total_items, 1);
        assert_eq!(stats.deleted_items, 0);
    }
}
