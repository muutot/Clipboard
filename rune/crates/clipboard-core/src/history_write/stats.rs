//! Read-only store stats, id listings and retention enforcement.

use rusqlite::TransactionBehavior;

use super::{WriteError, now_ms};
use crate::history_write::WriteStore;

/// Read-only snapshot counts for the preview database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StoreStats {
    /// All rows, including soft-deleted ones.
    pub total_items: i64,
    /// Rows with `deleted = 1` (recycle bin).
    pub deleted_items: i64,
    /// Live rows flagged as favorite.
    pub favorite_items: i64,
    /// Sum of `size_bytes` over all rows.
    pub total_bytes: i64,
}

/// Last-activity timestamp used by retention cleanup. Mirrors `LAST_ACTIVITY_SQL` in
/// `src-tauri/src/storage/repository/impls.rs`: `created_at_ms` is frozen on dedup, so age must be
/// judged from the more recent of creation and last use, or a re-captured row ages out prematurely.
pub(in crate::history_write) const LAST_ACTIVITY_SQL: &str =
    "MAX(created_at_ms, COALESCE(last_used_at_ms, created_at_ms))";

impl WriteStore {
    /// Returns read-only counts and total stored bytes from the SQLite table.
    pub fn stats(&self) -> Result<StoreStats, WriteError> {
        self.conn()
            .query_row(
                "SELECT
                    COUNT(*) AS total_items,
                    COALESCE(SUM(CASE WHEN deleted = 1 THEN 1 ELSE 0 END), 0) AS deleted_items,
                    COALESCE(SUM(CASE WHEN deleted = 0 AND is_favorite = 1 THEN 1 ELSE 0 END), 0) AS favorite_items,
                    COALESCE(SUM(size_bytes), 0) AS total_bytes
                 FROM clipboard_items",
                [],
                |row| {
                    Ok(StoreStats {
                        total_items: row.get(0)?,
                        deleted_items: row.get(1)?,
                        favorite_items: row.get(2)?,
                        total_bytes: row.get(3)?,
                    })
                },
            )
            .map_err(|error| WriteError::Query(error.to_string()))
    }

    pub fn list_live(&self) -> Result<Vec<String>, WriteError> {
        let connection = self.conn();
        let mut statement = connection
            .prepare("SELECT id FROM clipboard_items WHERE deleted = 0 ORDER BY last_used_at_ms DESC, id DESC")
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map([], |row| row.get(0))
            .map_err(|error| WriteError::Query(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| WriteError::Query(error.to_string()))
    }

    pub fn list_deleted(&self) -> Result<Vec<String>, WriteError> {
        let connection = self.conn();
        let mut statement = connection
            .prepare(
                "SELECT id FROM clipboard_items WHERE deleted = 1
                 ORDER BY COALESCE(deleted_at_ms, created_at_ms) DESC, id DESC",
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map([], |row| row.get(0))
            .map_err(|error| WriteError::Query(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| WriteError::Query(error.to_string()))
    }

    /// Applies the release's history-retention policy to the preview's **own** database.
    ///
    /// Mirrors `src-tauri/src/commands/cleanup.rs::enforce_history_cleanup_with_policy` (the three
    /// repository calls it makes) and `src-tauri/src/storage/repository/impls.rs`:
    ///
    /// - `max_age_days` (`delete_older_than`): hard-delete active, non-favorite rows whose last
    ///   activity is strictly older than `now - max_age_days`. `days == 0` disables this pass.
    /// - `max_items` (`enforce_capacity_limit`): count only evictable (active, non-favorite) rows
    ///   and hard-delete the oldest by last activity down to the cap. `0` disables this pass.
    ///
    /// Both passes share one `BEGIN IMMEDIATE` transaction so the count and the delete cannot race
    /// another writer, exactly as the release guards the capacity pass. Age uses last activity
    /// (`MAX(created_at_ms, COALESCE(last_used_at_ms, created_at_ms))`), matching the release's
    /// `LAST_ACTIVITY_SQL`: a row re-captured recently is not evicted by its frozen creation time.
    /// Favorites and soft-deleted (recycle-bin) rows are never touched: the release protects
    /// favorites on every cleanup path and ages rows out as a **hard** delete (`DELETE FROM
    /// clipboard_items`), not a soft one. Returns the number of rows removed.
    pub fn enforce_retention(&self, max_items: u32, max_age_days: u32) -> Result<u32, WriteError> {
        // `days == 0` in the release short-circuits to Ok(0) (a loaded 0 would wipe the whole
        // non-favorite history). A zero cap is likewise a no-op there. Skip the transaction when
        // both passes are disabled.
        if max_items == 0 && max_age_days == 0 {
            return Ok(0);
        }
        let mut connection = self.conn();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let mut removed = 0u32;

        if max_age_days > 0 {
            let cutoff_ms = now_ms() - i64::from(max_age_days) * 86_400_000;
            let deleted = transaction
                .execute(
                    &format!(
                        "DELETE FROM clipboard_items
                          WHERE is_favorite = 0
                            AND deleted = 0
                            AND {LAST_ACTIVITY_SQL} < ?1"
                    ),
                    [cutoff_ms],
                )
                .map_err(|error| WriteError::Query(error.to_string()))?;
            removed += u32::try_from(deleted).unwrap_or(u32::MAX);
        }

        if max_items > 0 {
            // Count only evictable rows: favorites are protected, so counting them would report a
            // phantom excess and evict more than intended when the library is mostly favorites.
            let count: i64 = transaction
                .query_row(
                    "SELECT COUNT(*) FROM clipboard_items WHERE deleted = 0 AND is_favorite = 0",
                    [],
                    |row| row.get(0),
                )
                .map_err(|error| WriteError::Query(error.to_string()))?;
            if count > i64::from(max_items) {
                let excess = count - i64::from(max_items);
                let deleted = transaction
                    .execute(
                        &format!(
                            "DELETE FROM clipboard_items WHERE id IN (
                              SELECT id FROM clipboard_items
                              WHERE is_favorite = 0 AND deleted = 0
                              ORDER BY {LAST_ACTIVITY_SQL} ASC
                              LIMIT ?1
                          )"
                        ),
                        [excess],
                    )
                    .map_err(|error| WriteError::Query(error.to_string()))?;
                removed += u32::try_from(deleted).unwrap_or(u32::MAX);
            }
        }

        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_write::test_support::*;

    #[test]
    fn retention_evicts_only_the_oldest_rows_above_the_cap() {
        let (_root, store) = store("retention-cap");
        let now = now_ms();
        let oldest = seed(&store, "cap-oldest", now - 30 * DAY_MS, None);
        let middle = seed(&store, "cap-middle", now - 20 * DAY_MS, None);
        let newest = seed(&store, "cap-newest", now - DAY_MS, None);
        // Age-only disabled so this exercises the capacity pass alone.
        assert_eq!(store.enforce_retention(2, 0).expect("retention"), 1);
        assert_eq!(live_ids(&store), vec![middle, newest]);
        assert!(
            store.stats().expect("stats").total_items == 2,
            "capacity eviction must be a hard delete, not a soft one"
        );
        assert!(!live_ids(&store).contains(&oldest));
    }

    #[test]
    fn retention_hard_deletes_rows_older_than_the_age_window() {
        let (_root, store) = store("retention-age");
        let now = now_ms();
        let expired = seed(&store, "age-expired", now - 31 * DAY_MS, None);
        let kept = seed(&store, "age-kept", now - 29 * DAY_MS, None);
        // Capacity disabled so this exercises the age pass alone.
        assert_eq!(store.enforce_retention(0, 30).expect("retention"), 1);
        assert_eq!(live_ids(&store), vec![kept]);
        assert!(
            store.list_deleted().expect("recycle bin").is_empty(),
            "retention must hard-delete, not move rows into the recycle bin"
        );
        assert!(!live_ids(&store).contains(&expired));
    }

    #[test]
    fn retention_preserves_favorites_and_recycle_bin_rows() {
        let (_root, store) = store("retention-favorites");
        let now = now_ms();

        // An old favorite must survive the age pass.
        let old_favorite = seed(&store, "fav-old", now - 90 * DAY_MS, None);
        store
            .set_favorite(&old_favorite, true)
            .expect("favorite old row");

        // Six old non-favorites, aged out by the age pass.
        for index in 0..6 {
            seed(&store, &format!("old-{index}"), now - 60 * DAY_MS, None);
        }
        // A soft-deleted row must be left untouched even though it is old.
        let recycled = seed(&store, "recycled", now - 60 * DAY_MS, None);
        store.soft_delete(&recycled).expect("soft delete");

        let removed = store.enforce_retention(0, 30).expect("age pass");
        assert_eq!(removed, 6, "six old non-favorite rows must be aged out");
        assert_eq!(live_ids(&store), vec![old_favorite.clone()]);
        let stats = store.stats().expect("stats");
        assert_eq!(stats.deleted_items, 1, "recycle-bin rows must be untouched");
        assert!(
            !store.list_live().expect("live").contains(&recycled),
            "recycled row stays soft-deleted"
        );

        // Favorites are also excluded from the capacity count: a single favorite below a cap of
        // 2 must not be reported as a phantom excess and evicted.
        assert_eq!(store.enforce_retention(2, 0).expect("cap pass"), 0);
        assert_eq!(live_ids(&store), vec![old_favorite]);
    }

    #[test]
    fn retention_judges_age_by_last_activity_not_frozen_creation() {
        let (_root, store) = store("retention-reuse");
        let now = now_ms();
        // Created long ago, but re-captured (usage) recently: must survive.
        let recopied = seed(&store, "reused", now - 90 * DAY_MS, Some(now - DAY_MS));
        let stale = seed(&store, "stale", now - 90 * DAY_MS, None);
        assert_eq!(store.enforce_retention(0, 30).expect("retention"), 1);
        assert_eq!(live_ids(&store), vec![recopied]);
        assert!(!live_ids(&store).contains(&stale));
    }

    #[test]
    fn retention_is_at_boundary_and_noop_when_disabled_or_empty() {
        // Empty database: nothing to remove, no error.
        let (_root, empty) = store("retention-empty");
        assert_eq!(empty.enforce_retention(10, 30).expect("empty"), 0);

        // Zero values disable each pass independently (release semantics).
        let (_root, boundary_store) = store("retention-boundary");
        let now = now_ms();
        seed(&boundary_store, "one", now - 40 * DAY_MS, None);
        assert_eq!(
            boundary_store
                .enforce_retention(0, 0)
                .expect("both disabled"),
            0
        );
        assert_eq!(boundary_store.enforce_retention(1, 0).expect("cap only"), 0);
        assert_eq!(
            boundary_store.enforce_retention(0, 30).expect("age only"),
            1
        );
        assert!(live_ids(&boundary_store).is_empty());

        // Inside the window by a full day is retained (the strict `<` comparison with a
        // freshly read `now` cannot be raced at a one-day margin).
        let (_root, boundary) = store("retention-cutoff");
        let now = now_ms();
        let inside = seed(&boundary, "inside", now - 29 * DAY_MS, None);
        assert_eq!(boundary.enforce_retention(0, 30).expect("cutoff"), 0);
        assert_eq!(live_ids(&boundary), vec![inside]);

        // Exact cap is retained; cap+1 evicts exactly one (the oldest by last activity).
        let (_root, cap) = store("retention-cap-boundary");
        let now = now_ms();
        let c1 = seed(&cap, "c1", now - 3 * DAY_MS, None);
        let c2 = seed(&cap, "c2", now - 2 * DAY_MS, None);
        assert_eq!(cap.enforce_retention(2, 0).expect("exact cap"), 0);
        assert_eq!(live_ids(&cap).len(), 2);
        let c3 = seed(&cap, "c3", now - DAY_MS, None);
        assert_eq!(cap.enforce_retention(2, 0).expect("cap+1"), 1);
        assert_eq!(live_ids(&cap), vec![c2, c3]);
        assert!(!live_ids(&cap).contains(&c1), "oldest row must be evicted");
    }
}
