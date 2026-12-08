//! Storage limits, direct-delete switch, read-only integrity checks and preview-only repair.

use clipboard_core::repair::{IntegrityDetail, RepairReport, check_integrity_file_with_detail};

use crate::{DEFAULT_MAX_ITEM_COUNT, DEFAULT_RETENTION_DAYS, DIRECT_DELETE_KEY, State};

/// Stable, human-readable summary of the extra read-only integrity counts. Kept as a pure
/// formatter so the app can unit-test its exact keys without a damaged database fixture; the SQL
/// producing the counts is covered by `clipboard_core::repair` UTs.
fn integrity_detail_summary(detail: &IntegrityDetail) -> String {
    format!(
        "extra read-only checks: orphan_tags: {} (stale registry: {}), duplicate_hashes: {} (rows: {}), malformed_metadata_json: {}",
        detail.orphan_tags.dangling_associations,
        detail.orphan_tags.stale_registry,
        detail.duplicate_hashes.distinct_hashes,
        detail.duplicate_hashes.rows,
        detail.malformed_metadata_json
    )
}

/// Stable, human-readable summary of one preview repair pass. Pure so the app can pin the exact
/// keys shown in the card without a damaged-database fixture; the SQL is covered by core UTs.
fn repair_report_summary(report: &RepairReport) -> String {
    format!(
        "preview repair: orphan_tags_removed: {}, duplicate_rows_removed: {}, malformed_metadata_cleared: {}",
        report.orphan_tags_removed,
        report.duplicate_rows_removed,
        report.malformed_metadata_cleared
    )
}

impl State {
    /// F27: hydrate the direct-delete switch from the settings store after validation. A missing
    /// key means the recycle bin is on (default false). The key is independent from the inventory
    /// fields, so `validate_store` cannot drop it.
    pub(crate) fn load_direct_delete(&mut self) {
        self.direct_delete = self
            .settings
            .values
            .get(DIRECT_DELETE_KEY, &serde_json::json!(false))
            .as_bool()
            .unwrap_or(false);
    }

    /// F27: flip and persist the direct-delete switch. Persistence errors are surfaced through
    /// `last_action` (the shared status surface) without reverting the in-memory value, matching
    /// the other settings controls' optimistic behaviour.
    pub(crate) fn set_direct_delete(&mut self, enabled: bool) {
        self.direct_delete = enabled;
        self.settings
            .values
            .set(DIRECT_DELETE_KEY, serde_json::json!(enabled));
        if let Err(error) = self.settings.save() {
            self.last_action = Some(format!("direct-delete save failed: {error}"));
        }
    }

    /// F27: read-only view of the switch for the settings toggle card.
    pub(crate) fn direct_delete(&self) -> bool {
        self.direct_delete
    }

    /// F08: apply the Storage Limits values to the preview store. Both values come from the
    /// inventory-backed settings (falling back to the declared defaults when unset); reading
    /// them through `settings.values` keeps a single source of truth with the steppers.
    /// `ensure_writable` is the ADR-06 gate: the released database is opened read-only and
    /// never reaches `enforce_retention`, which hard-deletes rows.
    ///
    /// Manual entry point for the Storage Limits cleanup. The count reported through
    /// `last_action` is the number of rows hard-deleted from the preview database; favorites and
    /// recycle-bin rows are exempt inside `enforce_retention` itself. Stepper +1 never calls this
    /// directly — only the explicit button and the post-capture auto path do.
    pub(crate) fn apply_retention(&mut self) -> Result<u32, String> {
        let result = self.enforce_retention_now();
        match &result {
            Ok(removed) => {
                self.last_action = Some(format!(
                    "retention applied: {removed} permanently deleted from preview"
                ));
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        result
    }

    /// Shared core of manual and auto retention: read the two Storage Limits values from the
    /// same SettingsStore the steppers write, and run `enforce_retention` against the preview
    /// store. No `refresh` and no `last_action` here so callers control their own reporting.
    pub(crate) fn enforce_retention_now(&self) -> Result<u32, String> {
        let retention_days = self
            .settings
            .values
            .get(
                "storage.retention-period",
                &serde_json::json!(DEFAULT_RETENTION_DAYS),
            )
            .as_u64()
            .unwrap_or(DEFAULT_RETENTION_DAYS as u64)
            .min(u32::MAX as u64) as u32;
        let max_items = self
            .settings
            .values
            .get(
                "storage.max-item-count",
                &serde_json::json!(DEFAULT_MAX_ITEM_COUNT),
            )
            .as_u64()
            .unwrap_or(DEFAULT_MAX_ITEM_COUNT as u64)
            .min(u32::MAX as u64) as u32;
        self.ensure_writable()?
            .enforce_retention(max_items, retention_days)
            .map_err(|error| error.to_string())
    }

    /// F08: after a successful preview capture, apply the same Storage Limits cleanup the manual
    /// button uses. Runs only when `use_preview` is active (ADR-06: the released database is never
    /// written), and a failure is reported through `last_action` without failing the capture —
    /// the caller has already committed the write and refreshed before this runs. `WriteStore`
    /// keeps a single connection for the session, so this adds no per-capture connection cost.
    pub(crate) fn auto_retention_after_capture(&mut self) {
        if !self.use_preview {
            return;
        }
        match self.enforce_retention_now() {
            Ok(removed) => {
                if removed > 0 {
                    let previous = self.last_action.clone().unwrap_or_default();
                    self.last_action = Some(format!(
                        "{previous} — retention: {removed} permanently deleted from preview"
                    ));
                    // The capture path already refreshed; only re-read when rows were removed.
                    self.refresh();
                }
            }
            Err(error) => self.report(Err(error)),
        }
    }

    /// F52: read-only integrity check of the preview database. The connection is opened by
    /// `clipboard_core::repair::check_integrity_file_with_detail` with `SQLITE_OPEN_READ_ONLY` and
    /// `PRAGMA query_only = ON` (mirroring `HistoryReader::open_file`, `history.rs:53-64`), so this
    /// method never writes, VACUUMs or repairs anything. Besides `PRAGMA integrity_check` it reports
    /// the extra read-only counts (orphan tags, duplicate hashes, malformed `metadata_json`) from
    /// `check_integrity_detail`; all are `SELECT`s and degrade to zero on an older/missing table.
    /// It always targets `preview_database_path`, independent of `use_preview`: when the released
    /// database is selected, the check still inspects only the preview copy and the returned text
    /// makes that explicit (ADR-06: the released database is read-only and no write-side repair
    /// belongs in this preview build).
    pub(crate) fn run_integrity_check(&mut self) -> Result<String, String> {
        let path = self.preview_database_path.clone();
        let (report, detail) = check_integrity_file_with_detail(&path)
            .map_err(|error| format!("integrity check failed: {error}"))?;
        let scope = if self.use_preview {
            "preview database (read-only check)"
        } else {
            "preview database only; released database is read-only under ADR-06 and is never written or repaired here"
        };
        let verdict = if report.ok {
            "database integrity ok".to_owned()
        } else {
            format!(
                "database integrity problems:\n{}",
                report.messages.join("\n")
            )
        };
        let text = format!("{scope}: {verdict}\n{}", integrity_detail_summary(&detail));
        self.last_action = Some(text.clone());
        Ok(text)
    }

    /// F52 write side: conservative, preview-only repair of the database the check above inspects.
    /// Calls [`clipboard_core::repair::repair_preview_database`] on `preview_database_path` only,
    /// after the ADR-06 `ensure_writable` gate refuses the released (read-only) view. The helper
    /// deletes orphan `item_tags`, collapses only fully-identical duplicate-hash rows, and clears
    /// invalid `metadata_json` cells — all in one transaction, with no VACUUM and no FTS rebuild.
    /// Success and error text are reported through `last_action`, the shared status surface.
    pub(crate) fn repair_preview_database(&mut self) -> Result<RepairReport, String> {
        // ADR-06 gate: the released database is never handed to the write helper, regardless of
        // path. Mirror `apply_retention`: report the gate error through `last_action` before
        // returning, so the settings card always shows why the repair did not run.
        if let Err(error) = self.ensure_writable() {
            let message = format!("preview repair failed: {error}");
            self.last_action = Some(message.clone());
            return Err(message);
        }
        let path = self.preview_database_path.clone();
        let report = match clipboard_core::repair::repair_preview_database(&path) {
            Ok(report) => report,
            Err(error) => {
                let message = format!("preview repair failed: {error}");
                self.last_action = Some(message.clone());
                return Err(message);
            }
        };
        let text = format!(
            "repaired preview database only; released database is read-only under ADR-06\n{}",
            repair_report_summary(&report)
        );
        self.last_action = Some(text);
        Ok(report)
    }

    /// F52 follow-up: compact the preview database into a **new** file with SQLite's
    /// `VACUUM INTO`. The ADR-06 `ensure_writable` gate refuses the released (read-only) view
    /// before any file is touched. The target is always `<preview data root>/
    /// clipboard-compact.sqlite3`, derived from the same `preview_database_path` the core
    /// validator uses; an existing target is never overwritten (SQLite refuses it), and the
    /// source database is never modified. No in-place `VACUUM` (it would lock the live database)
    /// and no FTS rebuild (Rune has no FTS tables) is performed. Success and error text —
    /// including the output size in bytes — are reported through `last_action`.
    pub(crate) fn compact_preview_database(&mut self) -> Result<u64, String> {
        // ADR-06 gate: mirror `repair_preview_database` so the released database can never be
        // compacted, and report the gate failure through `last_action`.
        if let Err(error) = self.ensure_writable() {
            let message = format!("preview compact failed: {error}");
            self.last_action = Some(message.clone());
            return Err(message);
        }
        // preview_database_path is <root>/storage/database/clipboard.sqlite3; three parents are
        // the preview data root, matching the core validator's derivation.
        let path = self.preview_database_path.clone();
        let target = path
            .parent()
            .and_then(std::path::Path::parent)
            .and_then(std::path::Path::parent)
            .map(|root| root.join("clipboard-compact.sqlite3"))
            .ok_or_else(|| {
                let message = "preview compact failed: preview database path is too shallow";
                self.last_action = Some(message.to_owned());
                message.to_owned()
            })?;
        let size = match clipboard_core::repair::compact_preview_database(&path, &target) {
            Ok(size) => size,
            Err(error) => {
                let message = format!("preview compact failed: {error}");
                self.last_action = Some(message.clone());
                return Err(message);
            }
        };
        let text = format!(
            "compacted preview database only (released database is read-only under ADR-06); output: {} bytes at {}",
            size,
            target.display()
        );
        self.last_action = Some(text);
        Ok(size)
    }
}

#[cfg(test)]
mod tests {
    use crate::app::input::on_key;
    use crate::{DIRECT_DELETE_KEY, State, test_support};
    use clipboard_core::repair::{DuplicateHashCounts, IntegrityDetail, OrphanTagCounts};
    use clipboard_core::{Paths, PreviewConfig};
    use rune::{Key, KeyEvent};

    /// ADR-06 gate: the write-side repair refuses the released (read-only) view before the core
    /// helper is ever called. No preview file is touched and the error is surfaced via last_action.
    #[test]
    fn repair_preview_database_refuses_the_released_database() {
        let scratch = test_support::scratch("repair-read-only");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.use_preview, "default view is the released database");

        let error = state
            .repair_preview_database()
            .expect_err("must refuse to write the released view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("preview repair failed:")),
            "gate error is reported through last_action: {:?}",
            state.last_action
        );
    }

    /// F52 write side: in the preview view a healthy database reports zero removals and the stable
    /// keys are surfaced through last_action.
    #[test]
    fn repair_preview_database_reports_zero_on_a_healthy_preview_database() {
        let scratch = test_support::scratch("repair-preview-healthy");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.capture_test().expect("capture into preview");

        let report = state
            .repair_preview_database()
            .expect("preview repair succeeds");
        assert_eq!(report.orphan_tags_removed, 0);
        assert_eq!(report.duplicate_rows_removed, 0);
        assert_eq!(report.malformed_metadata_cleared, 0);
        assert!(
            state.last_action.as_deref().is_some_and(|text| text
                .contains("preview repair: orphan_tags_removed: 0")
                && text.contains("malformed_metadata_cleared: 0")),
            "report keys are surfaced through last_action: {:?}",
            state.last_action
        );
    }

    /// The report formatter pins exact keys independent of any database fixture.
    #[test]
    fn repair_report_summary_uses_stable_keys() {
        let report = clipboard_core::repair::RepairReport {
            orphan_tags_removed: 2,
            duplicate_rows_removed: 1,
            malformed_metadata_cleared: 3,
        };
        assert_eq!(
            super::repair_report_summary(&report),
            "preview repair: orphan_tags_removed: 2, duplicate_rows_removed: 1, malformed_metadata_cleared: 3"
        );
    }

    /// ADR-06 gate: compaction refuses the released (read-only) view before touching any file,
    /// and the failure is surfaced via `last_action`.
    #[test]
    fn compact_preview_database_refuses_the_released_database() {
        let scratch = test_support::scratch("compact-read-only");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.use_preview, "default view is the released database");

        let error = state
            .compact_preview_database()
            .expect_err("must refuse to compact the released view");
        assert!(
            error.contains("preview compact failed:"),
            "gate error is explicit: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("preview compact failed:")),
            "gate error is reported through last_action: {:?}",
            state.last_action
        );
        // No compact file was created outside the preview data root.
        assert!(!paths.data_root().join("clipboard-compact.sqlite3").exists());
        let _ = std::fs::remove_dir_all(paths.data_root());
    }

    /// In the preview view compaction writes `<preview data root>/clipboard-compact.sqlite3`,
    /// leaves the source untouched, and reports the output byte size through `last_action`.
    #[test]
    fn compact_preview_database_writes_a_new_file_and_reports_size() {
        let scratch = test_support::scratch("compact-preview");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.capture_test().expect("capture into preview");

        let source = state.preview_database_path.clone();
        let source_bytes_before = std::fs::metadata(&source).unwrap().len();
        let size = state
            .compact_preview_database()
            .expect("preview compact succeeds");
        assert!(size > 0, "compacted file has bytes");

        let target = paths.data_root().join("clipboard-compact.sqlite3");
        assert_eq!(
            std::fs::metadata(&target).unwrap().len(),
            size,
            "reported size matches the actual output file"
        );
        assert_eq!(
            std::fs::metadata(&source).unwrap().len(),
            source_bytes_before,
            "source database is never modified"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("compacted preview database only")
                    && text.contains("bytes")),
            "size and ADR-06 scope are reported through last_action: {:?}",
            state.last_action
        );
        let _ = std::fs::remove_dir_all(paths.data_root());
    }

    /// F27 (USER_GUIDE:121): with the direct-delete switch on in the writable preview store,
    /// Delete hard-deletes (skips the recycle bin) for both the single-row and the batch path.
    /// With the switch off, or in the released read-only view, the original soft-delete applies.
    #[test]
    fn direct_delete_switch_routes_delete_to_permanent_removal() {
        let scratch = test_support::scratch("direct-delete");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        let mut tx = rune::Tx::default();

        // Default: switch off, single-row Delete soft-deletes into the recycle bin.
        assert!(!state.direct_delete(), "default is recycle bin on");
        state.use_preview = true;
        state.capture_test().expect("capture row");
        state.select(0);
        assert!(on_key(&mut state, &KeyEvent::from(Key::Delete), &mut tx));
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("recycle bin")),
            "switch off still soft-deletes: {:?}",
            state.last_action
        );
        let stats = state.store.as_ref().expect("store").stats().expect("stats");
        assert_eq!(stats.deleted_items, 1, "row is in the recycle bin");
        state.empty_recycle_bin().expect("clean slate");

        // Switch on: single-row Delete hard-deletes.
        state.set_direct_delete(true);
        assert!(state.direct_delete());
        std::thread::sleep(std::time::Duration::from_millis(2)); // distinct capture hash
        state.capture_test().expect("capture second row");
        state.select(0);
        assert!(on_key(&mut state, &KeyEvent::from(Key::Delete), &mut tx));
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("permanently deleted")),
            "switch on hard-deletes: {:?}",
            state.last_action
        );
        let stats = state.store.as_ref().expect("store").stats().expect("stats");
        assert_eq!(stats.total_items, 0, "row is gone, not recycled");

        // Batch path: switch on hard-deletes both checked ids.
        let store = state.store.as_ref().expect("store");
        let a = store.capture("batch-a", "test", false).expect("a").id;
        let b = store.capture("batch-b", "test", false).expect("b").id;
        state.refresh();
        state.toggle_selected_id(&a);
        state.toggle_selected_id(&b);
        assert!(on_key(&mut state, &KeyEvent::from(Key::Delete), &mut tx));
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("permanent delete: 2 ok")),
            "batch hard-delete reported: {:?}",
            state.last_action
        );
        let stats = state.store.as_ref().expect("store").stats().expect("stats");
        assert_eq!(stats.total_items, 0, "both rows hard-deleted");
        assert_eq!(stats.deleted_items, 0, "none landed in recycle bin");

        // Read-only view: the switch alone never grants write permission — the hard-delete path
        // still refuses through the ADR-06 `ensure_writable` gate.
        state.use_preview = false;
        state.set_direct_delete(true);
        let error = state
            .delete_permanently_selected()
            .expect_err("switch does not bypass the writable gate");
        assert!(
            error.contains("preview database"),
            "ADR-06 gate holds: {error}"
        );
        let stats = state.store.as_ref().expect("store").stats().expect("stats");
        assert_eq!(
            stats.total_items, 0,
            "no row written or deleted in read-only view"
        );
    }

    /// F27: the switch round-trips through the settings store under its independent key.
    #[test]
    fn direct_delete_persists_and_hydrates() {
        let scratch = test_support::scratch("direct-delete-persist");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.direct_delete());
        state.set_direct_delete(true);

        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_direct_delete();
        assert!(reloaded.direct_delete(), "switch survives a restart");
        assert_eq!(
            reloaded
                .settings
                .values
                .get(DIRECT_DELETE_KEY, &serde_json::json!(false)),
            serde_json::json!(true)
        );
    }

    /// ADR-06 gate: the destructive cleanup refuses to run while the released (read-only)
    /// database is selected. No row can be deleted because `ensure_writable` rejects first.
    #[test]
    fn apply_retention_refuses_the_read_only_released_database() {
        let scratch = test_support::scratch("retention-read-only");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.use_preview, "default view is the released database");
        let error = state.apply_retention().expect_err("must refuse to write");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_none_or(|text| text.contains("error:")),
            "the error is reported through last_action"
        );
    }

    /// Manual wiring: the stored Storage Limits values are passed to `enforce_retention` and the
    /// actual deleted count is reported. `max-item-count` is tightened below the two captures so
    /// the age pass (30-day default) cannot be the cause of deletion.
    #[test]
    fn apply_retention_deletes_preview_rows_and_reports_count() {
        let scratch = test_support::scratch("retention-preview");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.capture_test().expect("capture first row");
        state.capture_test().expect("capture second row");
        state
            .settings
            .values
            .set("storage.max-item-count", serde_json::json!(1));
        assert_eq!(state.rows.len(), 2, "two rows before cleanup");

        let removed = state.apply_retention().expect("retention applied");
        assert_eq!(removed, 1, "one row over the cap is hard-deleted");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("1 permanently deleted")),
            "the count is reported through last_action"
        );
        assert_eq!(state.rows.len(), 1, "the list refreshes after deletion");
    }

    /// F08: a successful preview capture automatically applies retention using the same stored
    /// SettingsStore values as the manual button, keeps the capture status in `last_action`, and
    /// does not run when the released (read-only) database is the active view.
    #[test]
    fn capture_auto_applies_retention_in_preview_only() {
        let scratch = test_support::scratch("capture-auto-retention");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        // Keep the cap above the default 10_000 so the first captures are not evicted. Tighten
        // to 1 only after seeding a row, then capture again to trigger the auto pass.
        state.use_preview = true;
        state.capture_test().expect("seed row");
        std::thread::sleep(std::time::Duration::from_millis(2)); // distinct now_ms() text/hash
        state.capture_test().expect("second row");
        state
            .settings
            .values
            .set("storage.max-item-count", serde_json::json!(1));
        assert_eq!(
            state.rows.len(),
            2,
            "two rows before the triggering capture"
        );

        state
            .capture_test()
            .expect("capture that triggers auto retention");
        assert_eq!(
            state.rows.len(),
            1,
            "auto retention hard-deleted the excess"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("captured") && text.contains("retention:")),
            "capture status is preserved and retention reported: {:?}",
            state.last_action
        );

        // Read-only view: auto retention must not even attempt to write.
        state.use_preview = false;
        let before = state.last_action.clone();
        // toggle_preview-style capture is gated by ensure_writable, so call the auto helper
        // directly to prove the use_preview guard short-circuits.
        state.auto_retention_after_capture();
        assert_eq!(
            state.last_action, before,
            "no write/status change in read-only view"
        );
    }

    /// F52: a healthy preview database is reported as ok. The check opens only the preview path
    /// read-only, so it works even while the released (read-only) database is the active view.
    #[test]
    fn run_integrity_check_reports_ok_on_a_healthy_preview_database() {
        let scratch = test_support::scratch("integrity-check");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.use_preview, "default view is the released database");

        // The preview store is created on State::new; one capture proves the file is a valid DB.
        state.use_preview = true;
        state.capture_test().expect("capture into preview");
        state.use_preview = false;

        let text = state.run_integrity_check().expect("integrity check ok");
        assert!(
            text.contains("database integrity ok"),
            "ok reported: {text}"
        );
        assert!(
            text.contains("preview database only"),
            "scope is explicit even when the released DB is active: {text}"
        );
        assert!(
            text.contains("extra read-only checks: orphan_tags: 0"),
            "extra counts are appended: {text}"
        );
        assert!(
            text.contains("malformed_metadata_json: 0"),
            "malformed metadata count is appended: {text}"
        );
        assert_eq!(
            state.last_action.as_deref(),
            Some(text.as_str()),
            "the result is surfaced through last_action"
        );
    }

    /// F52: the app-facing detail summary uses stable keys. The SQL that produces the counts is
    /// covered in `clipboard_core::repair`; this pins only the string contract shown in the card.
    #[test]
    fn integrity_detail_summary_uses_stable_keys() {
        let detail = IntegrityDetail {
            orphan_tags: OrphanTagCounts {
                dangling_associations: 2,
                stale_registry: 1,
            },
            duplicate_hashes: DuplicateHashCounts {
                distinct_hashes: 3,
                rows: 7,
            },
            malformed_metadata_json: 4,
        };
        assert_eq!(
            super::integrity_detail_summary(&detail),
            "extra read-only checks: orphan_tags: 2 (stale registry: 1), duplicate_hashes: 3 (rows: 7), malformed_metadata_json: 4"
        );
    }
}
