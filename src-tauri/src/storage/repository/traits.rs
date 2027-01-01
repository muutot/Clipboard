use crate::domain::ClipboardItem;
use crate::domain::ClipboardKind;
use crate::storage::StorageError;

pub(super) const ITEM_COLUMNS: &str = "
    id,
    kind,
    title,
    text_content,
    html_content,
    rtf_content,
    resource_path,
    preview_path,
    content_hash,
    source_app,
    size_bytes,
    created_at_ms,
    last_used_at_ms,
    is_favorite,
    icon_path,
    metadata_json
";
pub(super) const ITEM_LOOKUP_CHUNK_SIZE: usize = 500;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct StorageFileReferences {
    pub resource_paths: Vec<String>,
    pub preview_paths: Vec<String>,
    pub icon_paths: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindDeleteScope {
    pub include_favorites: bool,
    pub include_deleted: bool,
}

impl KindDeleteScope {
    /// Includes active records, favorites, and records already in the recycle bin.
    pub const fn all() -> Self {
        Self {
            include_favorites: true,
            include_deleted: true,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct KindStorageStats {
    pub item_count: u64,
    pub size_bytes: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct KindDeleteResult {
    pub stats: KindStorageStats,
    pub deleted_ids: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TagInfo {
    pub name: String,
    pub count: u64,
    pub color: String,
}

/// Keyset (cursor) pagination anchor for the active-history listing. Captures
/// both components of `last_used_at_ms DESC, id DESC` from the last row of the
/// previous page. Promoting a row above the cursor cannot displace or replay
/// rows below it, unlike OFFSET pagination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryCursor {
    /// Stored usage timestamp, initialized to creation time on insert.
    pub last_used_at_ms: i64,
    /// `id` of the anchor row (final ordering tiebreaker).
    pub id: String,
}

/// Optional filters for paginated active-history listing. Every field is
/// applied in the SQL `WHERE` clause so each page returns the latest
/// matching records instead of filtering an already-loaded set.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HistoryFilter {
    pub kind: Option<ClipboardKind>,
    pub favorite_only: bool,
    pub tag: Option<String>,
    pub source_app: Option<String>,
    pub date_from_ms: Option<i64>,
    pub date_to_ms: Option<i64>,
    /// When set, `offset` is ignored and the listing resumes strictly after
    /// this anchor (keyset pagination). See `HistoryCursor`.
    pub cursor: Option<HistoryCursor>,
}

pub struct TextItemUpdate<'a> {
    pub id: &'a str,
    pub kind: ClipboardKind,
    pub title: &'a str,
    pub text_content: &'a str,
    pub content_hash: &'a str,
    pub size_bytes: u64,
    /// Only this metadata field belongs to text editing. Other keys retain
    /// their current database values, including later tag/language changes.
    pub custom_title: Option<bool>,
    /// `None` keeps the stored HTML fragment; `Some` replaces it in the same
    /// UPDATE. Plain-text edits pass a rebuilt snapshot only when the record
    /// already carried rich content, so format paste stays available.
    pub html_content: Option<&'a str>,
    /// RTF counterpart of [`Self::html_content`].
    pub rtf_content: Option<&'a str>,
}

/// Outcome of a text edit that would collide with another record carrying the
/// same `(kind, content_hash)`: the edited row is removed and the existing
/// record survives, refreshed as if the content had just been captured again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextItemMerge {
    /// Id of the surviving record that received the usage bump.
    pub survivor_id: String,
    /// Id of the edited record that was soft-deleted by the merge.
    pub merged_id: String,
}

pub trait ClipboardRepository {
    fn save_item(&self, item: &ClipboardItem) -> Result<String, StorageError>;
    /// Returns whether any record (including soft-deleted ones) already has the
    /// given kind/content hash. This matches the `UNIQUE(kind, content_hash)`
    /// upsert key so duplicate imports can count pre-existing rows as skipped
    /// instead of re-importing them.
    fn content_exists(&self, kind: ClipboardKind, content_hash: &str)
    -> Result<bool, StorageError>;
    /// Returns the id of the (unique, by constraint) record carrying the given
    /// `(kind, content_hash)`, including soft-deleted rows.
    fn find_id_by_content(
        &self,
        kind: ClipboardKind,
        content_hash: &str,
    ) -> Result<Option<String>, StorageError>;
    /// Returns whether the (unique, by constraint) record carrying the given
    /// `(kind, content_hash)` is currently soft-deleted. Absent content
    /// returns `None` so callers can distinguish "recycled" from "missing".
    fn content_is_deleted(
        &self,
        kind: ClipboardKind,
        content_hash: &str,
    ) -> Result<Option<bool>, StorageError>;
    /// Atomically replaces the textual payload of an active text/link item.
    ///
    /// Keeping this operation in the repository ensures the content hash and
    /// byte count are updated together with the text.  SQLite's UNIQUE(kind,
    /// content_hash) constraint rejects an edit that would collide with a
    /// different history record without partially updating either row.
    /// Existing `html_content`/`rtf_content` are preserved unless the update
    /// supplies replacement snapshots, so a plain-text edit no longer drops
    /// the format-paste representation.
    /// An optional custom-title flag is merged into current object metadata
    /// in the same UPDATE; callers never replace a stale metadata snapshot.
    fn update_text_item(&self, update: &TextItemUpdate<'_>) -> Result<bool, StorageError>;
    /// Merges an edited record into the record that already stores the edited
    /// `(kind, content_hash)`, in one transaction.
    ///
    /// The edited row is soft-deleted (its triggers fire: search delete,
    /// sync tombstone, tag cascade), and the surviving row is refreshed the
    /// same way a re-capture is: `last_used_at_ms` is stamped so the merged
    /// content reappears at the top of the history. The survivor may sit in
    /// the recycle bin (the unique key covers soft-deleted rows): it is then
    /// restored first, matching the capture-dedup resurrection rule. A
    /// favorite flag transfers to the survivor (`MAX(old, new)`, mirroring the
    /// capture upsert), so merging never strands a favorite on the recycled
    /// row or drops favorite protection silently. Titles and other metadata of
    /// the survivor are untouched — the edit's title is discarded because the
    /// content is identical, so the survivor's existing (possibly custom)
    /// title stays authoritative.
    fn merge_text_item(&self, merge: &TextItemMerge) -> Result<bool, StorageError>;
    fn get_item(&self, id: &str) -> Result<Option<ClipboardItem>, StorageError>;
    fn get_items_by_ids(&self, ids: &[String]) -> Result<Vec<ClipboardItem>, StorageError>;
    fn list_recent(
        &self,
        limit: u32,
        offset: u32,
        filter: &HistoryFilter,
    ) -> Result<Vec<ClipboardItem>, StorageError>;
    /// Lists soft-deleted records for the recycle-bin view.
    fn list_deleted(&self, limit: u32, offset: u32) -> Result<Vec<ClipboardItem>, StorageError>;
    fn list_source_applications(&self) -> Result<Vec<String>, StorageError>;
    fn list_source_applications_with_icons(
        &self,
    ) -> Result<Vec<(String, Option<String>)>, StorageError>;
    fn set_favorite(&self, id: &str, is_favorite: bool) -> Result<bool, StorageError>;
    /// Record that a record was reused by the user (copied/pasted out from
    /// history). Updates `last_used_at_ms` without touching the capture time so
    /// the optional `LastUsedAt` search sort reflects actual usage.
    fn set_last_used(&self, id: &str) -> Result<bool, StorageError>;
    /// Replace the tag list for a record. Tags are stored inside `metadata_json`
    /// under the `tags` key; an empty list removes the key.
    fn set_tags(&self, id: &str, tags: &[String]) -> Result<bool, StorageError>;
    /// Appends tags to every requested active record atomically, preserving
    /// existing tags and other metadata. Returns `false` without changing any
    /// record when the id or tag list is empty or any id is missing/deleted.
    fn add_tags_batch(&self, ids: &[String], tags: &[String]) -> Result<bool, StorageError>;
    /// Set or clear the manual code-language override for a record. Stored
    /// inside `metadata_json` under the `codeLanguage` key; `None` removes it.
    fn set_code_language(&self, id: &str, language: Option<&str>) -> Result<bool, StorageError>;
    /// Returns every distinct tag name used by active records with its usage
    /// count and any globally assigned color from the `tags` registry.
    fn list_all_tags(&self) -> Result<Vec<TagInfo>, StorageError>;
    /// Returns non-empty `(name, color)` registry rows for tags currently used
    /// by active records, for portable backup metadata.
    fn list_active_tag_colors(&self) -> Result<Vec<(String, String)>, StorageError>;
    /// Renames a tag across every active record and migrates its registry
    /// color. Returns the number of records updated.
    fn rename_tag(&self, old: &str, new: &str) -> Result<u64, StorageError>;
    /// Removes a tag from every active record and deletes its registry entry.
    /// Returns the number of records updated.
    fn delete_tag(&self, name: &str) -> Result<u64, StorageError>;
    /// Assigns (or clears, when `color` is empty) the global color for a tag.
    fn set_tag_color(&self, name: &str, color: &str) -> Result<bool, StorageError>;
    /// Update the favorite flag for all requested records atomically.
    ///
    /// The operation returns `false` and makes no changes when any requested
    /// id does not exist. An empty id list is a no-op and also returns `false`.
    fn set_favorite_batch(&self, ids: &[String], is_favorite: bool) -> Result<bool, StorageError>;
    fn delete_item(&self, id: &str) -> Result<bool, StorageError>;
    fn item_count(&self) -> Result<u64, StorageError>;
    /// Counts active records that capacity cleanup is allowed to evict
    /// (non-favorites). Favorites are protected from cleanup, so callers
    /// that predict cleanup must use this instead of [`item_count`].
    fn evictable_item_count(&self) -> Result<u64, StorageError>;
    fn delete_older_than(&self, days: u32) -> Result<Vec<String>, StorageError>;
    fn enforce_capacity_limit(&self, max_items: u64) -> Result<Vec<String>, StorageError>;
    fn soft_delete(&self, id: &str) -> Result<bool, StorageError>;
    /// Soft-delete all requested active records atomically.
    ///
    /// A favorite active record aborts the whole operation with the same
    /// `FavoriteMustBeRemoved` error as the single-record API. Already deleted
    /// records are treated as idempotent; unknown ids return `false` without
    /// changing any record.
    fn soft_delete_batch(&self, ids: &[String]) -> Result<bool, StorageError>;
    fn restore_deleted(&self, id: &str) -> Result<bool, StorageError>;
    /// Restores all requested soft-deleted records atomically.
    fn restore_deleted_batch(&self, ids: &[String]) -> Result<bool, StorageError>;
    /// Permanently removes one already soft-deleted record.
    fn permanently_delete(&self, id: &str) -> Result<bool, StorageError>;
    /// Permanently removes requested soft-deleted records atomically.
    fn permanently_delete_batch(&self, ids: &[String]) -> Result<bool, StorageError>;
    /// Permanently deletes expired recycle-bin records and returns the ids
    /// removed by this commit.
    fn permanently_delete_expired(&self, days: u32) -> Result<Vec<String>, StorageError>;
    fn clear_all_non_favorite_items(&self) -> Result<Vec<String>, StorageError>;
    /// Permanently deletes every active non-favorite record in one commit.
    /// Favorites are preserved. Returns the ids removed by this commit.
    fn delete_all_non_favorite_items(&self) -> Result<Vec<String>, StorageError>;
    /// Permanently deletes every record in the recycle bin, including
    /// recycled favorites (the same rule an explicit permanent delete uses).
    /// Returns the ids removed by this commit.
    fn empty_recycle_bin(&self) -> Result<Vec<String>, StorageError>;
    /// Content hashes of every active non-favorite record that clearing the
    /// history would remove. Read before the clearing commit so the caller
    /// can check whether the system clipboard still holds one of them.
    fn active_non_favorite_content_hashes(&self) -> Result<Vec<String>, StorageError>;
    /// Content hashes of every record currently in the recycle bin.
    fn deleted_content_hashes(&self) -> Result<Vec<String>, StorageError>;
    /// Content hashes of every record matching one kind and explicit scope.
    /// Uses the same predicate as [`Self::permanently_delete_by_kind`].
    fn kind_content_hashes(
        &self,
        kind: ClipboardKind,
        scope: KindDeleteScope,
    ) -> Result<Vec<String>, StorageError>;
    fn count_by_kind(&self, kind: &str) -> Result<u64, StorageError>;
    fn size_by_kind(&self, kind: &str) -> Result<u64, StorageError>;
    /// Returns the count and logical byte size for one kind and explicit scope.
    fn kind_storage_stats(
        &self,
        kind: ClipboardKind,
        scope: KindDeleteScope,
    ) -> Result<KindStorageStats, StorageError>;
    /// Permanently deletes every record matching one kind and explicit scope.
    ///
    /// `include_favorites` controls whether favorite records may be removed and
    /// `include_deleted` controls whether records already in the recycle bin
    /// are included. `KindDeleteScope::all()` therefore deletes the complete
    /// category, including favorites and recycle-bin records. The returned
    /// statistics and sorted ids are derived from the rows actually deleted.
    ///
    /// SQLite's delete trigger queues a search-index delete for every removed
    /// row, while the OCR foreign key removes associated OCR data. Filesystem
    /// resources must subsequently be reclaimed by the ownership-aware orphan
    /// cleanup after this transaction commits.
    fn permanently_delete_by_kind(
        &self,
        kind: ClipboardKind,
        scope: KindDeleteScope,
    ) -> Result<KindDeleteResult, StorageError>;
    /// Deletes a category only when its current statistics still match the
    /// values shown in the destructive confirmation dialog.
    fn permanently_delete_by_kind_if_stats_match(
        &self,
        kind: ClipboardKind,
        scope: KindDeleteScope,
        expected: KindStorageStats,
    ) -> Result<KindDeleteResult, StorageError>;
    /// Returns every filesystem reference still owned by a database record.
    ///
    /// Soft-deleted records remain recoverable, so their resources must stay
    /// referenced until the record is permanently removed.
    fn list_storage_file_references(&self) -> Result<StorageFileReferences, StorageError>;
    /// Returns how many records (including soft-deleted ones) reference `path`
    /// as their resource or preview, excluding `exclude_id`. A value greater
    /// than zero means another record shares the file, so callers must not
    /// rename or delete it.
    fn resource_reference_count(&self, path: &str, exclude_id: &str) -> Result<u64, StorageError>;
    /// The most recently created active file record whose resource metadata
    /// references `storage_path`, excluding `exclude_id`. Content-storage
    /// dedup makes that the same underlying file captured later, so copy
    /// writes inherit its latest recorded `originalPath` (the last copied
    /// name) when the current record's own original file is gone.
    fn latest_file_record_referencing_storage(
        &self,
        storage_path: &str,
        exclude_id: &str,
    ) -> Result<Option<ClipboardItem>, StorageError>;
}
