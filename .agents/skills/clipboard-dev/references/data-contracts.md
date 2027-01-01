# Data, Configuration, IPC, and Event Contracts

Use this reference whenever a value crosses TypeScript, Tauri, Rust, SQLite, JSON config, the filesystem, or a WebviewWindow boundary.

## Configuration write concurrency

`GeneralConfig.theme` and `GeneralSettings.theme` default to `system` when missing;
the frontend accepts system/dark/light/custom. Explicit legacy choices are
preserved. Native `theme_background(system_dark)` and frontend resolution ignore
saved `themeColors` while following the system; unavailable preference information
falls back to light. No configuration migration rewrites a saved dark choice.

`ConfigStore` tracks a SHA-256 revision of the exact loaded/saved bytes. Startup
creation/quarantine and every save hold an exclusive OS lock on `conf.json.lock`.
A save compares the on-disk revision while holding that lock, then atomically
replaces the file and advances the revision only on success. Another instance's
save, external edit or deletion rejects a stale writer; existing setter rollback
preserves its prior local state. The error instructs the user to restart Clipboard
before saving again. The store does not merge or silently adopt other instances'
runtime privacy/storage settings. `load_existing` remains strictly read-only and
creates no lock file. No JSON/IPC fields changed. Advisory locking coordinates
Clipboard instances; an external editor that bypasses the lock can still race a
save. Matching platform CI is required beyond the Windows UTs.

## Clipboard record contract

The local API `POST /paste` returns the canonical saved record, including values
retained by content dedup. `Database::save_item_returning` reads that row before
committing the shared immediate save transaction; result-read errors roll back
the write. Ordinary `ClipboardRepository::save_item` still returns only the ID
without an additional row read. Schema, dedup rules and HTTP payload fields are
unchanged.

Sync treats `metadata_json.originalPath` and every nested `originalPath` as
device-local fields: outgoing preparation and incoming deferred/eager paths
remove them, including fields received from older peers. File `name` and
canonical resource identities remain portable. When canonical body references
are unchanged, remote edits preserve this device's local original paths with
its materialized storage paths. Existing/locally imported metadata can still
contain originals; copy reuses a separate original (including one inherited
from another row) only after a bounded byte comparison with the stored body.
Mismatches/errors use the stored body, and original-only entries are unusable.
Local same-path file/directory pass-through captures remain references. A
modified original no longer replaces the captured bytes. Wire DTO layout and
IPC/schema contracts remain unchanged; comparison does not lock out later
external file modifications.

Frontend `ClipboardItem.ocrBlocks?: OcrTextBlock[]` comes from the existing
`get_clipboard_item_ocr` result's `blocks` array, preserving text/confidence/left/top/width/height.
Coordinates refer to original image pixels. This is derived UI state, not a new
clipboard-row column or sync DTO field. `OcrItemRecord` in `src/lib/types/clipboard.ts`
is the shared camelCase shape of that result (`fullText`, `blocks`, `status`,
`errorMessage`) used by `DetailOcrTab` and the card `copyOcrText` action;
`OcrRecordStatus` is the backend job state and `ClipboardItem.ocrStatus` adds the
frontend-only `"none"` sentinel. The card action reuses `get_clipboard_item_ocr`
and adds no new IPC command.

Failed OCR list/batch retry contract: `list_failed_ocr` returns `FailedOcrTask[]`
with camelCase `itemId`, `title`, and `errorMessage`; `retry_failed_ocr(ids?: string[] | null)`
returns the number of failed rows queued (`null` or omitted retries every failed
row). Both are registered Tauri commands; the settings panel mocks them in its
mounted tests and `scripts/ipc-contract.test.mjs` checks registration.
`get_ocr_status` exposes `usableEngine` (camelCase of `usable_engine`), which mirrors
startup fallback: the configured PP-OCR variant is installed, Tesseract is available, or
Windows OS OCR is available on Windows. `hasEngine` also counts Windows OS OCR; `engineAvailable`
still reports only the configured engine. No new IPC fields were added for the Windows fallback.
`regenerate_clipboard_item_ocr` returns `false` without queuing when
`OcrWorkerManager::engine_available()` is false, so no engine does not manufacture a
failed OCR row. It is also the on-demand entry point for supported raster image file
entries (SQL-validated from `files[0].mimeType`/extension or `resource_path` extension);
automatic `enqueue_ocr`/`enqueue_missing_ocr`/`requeue_unavailable_engine_ocr` remain
`kind = 'image'` only, so file entries never run OCR automatically.

| Layer              | Source                                                                           | Role                                                            |
| ------------------ | -------------------------------------------------------------------------------- | --------------------------------------------------------------- |
| Rust domain        | `src-tauri/src/domain/clipboard_item.rs`                                         | persisted/backend `ClipboardItem` and lowercase `ClipboardKind` |
| SQLite mapping     | `src-tauri/src/storage/repository/`                                              | row conversion, CRUD, dedup, favorite/delete semantics          |
| Frontend raw type  | `PersistedClipboardItem` in `src/lib/types/clipboard.ts`                         | camelCase Tauri payload                                         |
| Frontend view type | `ClipboardItem` in the same file                                                 | display-enriched item used by cards/routes                      |
| Mapping            | `toClipboardItem` and `parseResourceMetadata` in `services/clipboard/mapping.ts` | raw payload → view state and metadata                           |

Rust payload structs sent to the frontend use `#[serde(rename_all = "camelCase")]`. `ClipboardKind` serializes as `text`, `link`, `image`, or `file`. Text records may also carry optional rich-text fragments for paste-by-format: `html_content`/`htmlContent` (the CF_HTML fragment on Windows or `public.html` on macOS) and `rtf_content`/`rtfContent` (the registered `Rich Text Format` payload on Windows, `public.rtf` NSData on macOS, and `text/rtf` on Linux; macOS raw binary runs are skipped). Both rich fragments are dropped when larger than the configurable `maxTextCaptureBytes` (default 500_000; see `settings-reference.md`) and are `#[serde(default)]` so older records and imports stay compatible. Plain text above the limit is truncated on a UTF-8 boundary and saved with `metadata_json.truncated = true` and `metadata_json.originalSizeBytes`; a rich-only capture (HTML/RTF without plain text) stores the rich payload plus a plain-text fallback derived by `commands/capture/capture_text.rs`. `toClipboardItem` parses both keys into `ClipboardItem.truncated`/`originalSizeBytes`. `writeClipboardHtml(html, plainText?, rtf?)` writes `text/html` plus optional `text/plain` and `text/rtf`, so office suites that prefer RTF keep formatted paste; Windows desktop uses the native `write_clipboard_html` adapter, while unsupported desktop adapters and the browser preview use `navigator.clipboard.write`. When fields change, update all four layers plus imports/exports and tests.

### Active-history listing filters

Active `list_clipboard_items` and `search_clipboard_items` return flattened
`ClipboardListItem` records with `contentLoaded: false`. SQLite limits text/link previews
to 2048 Unicode characters and replaces HTML/RTF bodies with empty presence sentinels.
Titles, file-path JSON and resource/tag metadata remain complete for sorting and card rendering.
`search_clipboard_items` additionally attaches an optional `searchMatch`
(`SearchMatch` in `src-tauri/src/search/snippet.rs`; camelCase `{ field, excerpt, terms }`)
to each item in the returned page, omitted when absent. `field` is one of
`title`/`text`/`ocr`/`source`/`tag` (field priority order), `excerpt` is the best matched
line trimmed to 120 characters around the hit with `…` boundaries, and `terms` are the
parsed query terms (or required n-grams when only n-grams match). Only `completed` OCR
text contributes; date-only queries omit `searchMatch`; a source-read failure logs and
omits excerpts instead of failing search. `toClipboardItem` preserves the field as
`ClipboardItem.searchMatch`. Excerpts are computed only for the requested page from
SQLite via `get_search_match_sources`, leaving the cached sorted result summary-only.
`get_clipboard_item(id)` returns the full domain record or null; it never modifies data.
The domain, export and sync wire contracts remain unchanged. Recycle-bin lists retain full
content (`contentLoaded: true`) because their keyword matching remains client-side.

`list_clipboard_items` paginates active history with an optional `filter` argument (camelCase `HistoryFilterArgs` in `commands/clipboard/types.rs`, mirroring `HistoryFilter` in the storage layer): `kind` (`text`/`link`/`image`/`file`), `favorite`, `tag`, `sourceApp`, `dateFromMs`, `dateToMs`, and `cursor`. All fields are optional; an omitted or empty payload returns unfiltered pages. Each filter is applied in the `list_recent` SQL `WHERE` clause (tags use an `EXISTS` lookup in `item_tags`) so every page returns matching records rather than filtering a loaded set. Default ordering is directly `last_used_at_ms DESC, id DESC`: creation is not a sort key, and ID only stabilizes equal usage timestamps. The cursor is `{ lastUsedAtMs, id }` from the last returned row; `(last_used_at_ms, id) < (?, ?)` seeks through the matching index and ignores `offset`. The `buildHistoryFilterArgs` helper (`utils/search/history-filter.ts`) maps the toolbar filters onto this payload; the main route resets history pagination when any filter changes and `filteredItems` still re-applies the predicates client-side. `utils/search/date-query.ts::extractDateQuery` mirrors the backend relative-date parser: it strips date phrases before local keyword matching and intersects the parsed range with any toolbar date range in `filterHistoryItems` and browser-preview search.

`icon_path` currently carries an icon file key in the intended frontend path: `ClipboardCard` joins it with `iconsDir`. Do not reintroduce arbitrary absolute icon paths without re-auditing import validation, migration, cleanup, and `convertFileSrc` use.

### Import summary and truncation warning

`ImportSummary` (used by `import_from_file` and `import_clipboard_items`) carries `importedCount`, `skippedCount`, `errors`, plus `pendingTruncation` and `maxItems` (both `#[serde(default)]`; default 0). The file import command `import_from_file` resolves the managed database/config/paths from an injected `AppHandle`, reads `max_items`, and reports `pendingTruncation = active_count.saturating_sub(max_items)` after importing so the settings UI can warn that the oldest non-favorite items will be removed by the next scheduled capacity cleanup. Both `import_from_file` and `export_to_file` call `tauri::async_runtime::spawn_blocking` and only inject `AppHandle`, so their blocking SQLite/file work never occupies an async worker; the frontend call arguments are unchanged. File and IPC import payloads are capped at 256 MiB before reading/parsing, so an oversized JSON/CSV/text file cannot force an unbounded allocation. JSON `resourcePath`/`previewPath` values intentionally remain usable for local-machine migration: `sanitize_imported_path` rejects empty paths and any `..` component, and accepts only a path that currently resolves to a regular file. It does not restrict existing absolute paths to managed roots; that is a deliberate product choice, not an unfinished validation path. The same rule now also covers the path-valued keys inside a record's `metadata_json` (`$.resourcePath`, `$.storagePath`, `$.originalPath` and `$.files[].storagePath|path|originalPath`), which the file-copy path reads in preference to `resource_path`: a crafted backup could otherwise plant an arbitrary local path there, and the same JSON would make that path a live resource reference that the orphan cleanup can never reclaim. A metadata path that does not exist on this machine, or that contains a `..` component, is dropped; other metadata (tags, dimensions) is kept. Every importer funnels through `Database::save_items_transactional`, which validates each row before inserting it and reports a rejected row in `ImportSummary.errors` instead of failing the batch: `created_at_ms` must lie in `[0, now + MAX_IMPORT_FUTURE_SKEW_MS]` (24 h) and the text/html/rtf payloads and title must fit `MAX_IMPORT_TEXT_BYTES` (10 MB) and `MAX_IMPORT_TITLE_BYTES` (4 KiB). The text ceiling matches `ConfigStore::max_text_capture_bytes`'s own 10 MB clamp, so an import is never stricter than what capture itself accepts and the configured limit can never be widened past what the import funnel admits. The timestamp bound exists because `created_at_ms` _is_ the replication version: a row at `i64::MAX` sorts to the top of `list_recent`, falls outside every relative-date range, and pins `modified_at_ms` where no peer can update or delete it. The two sync outbox triggers therefore also saturate with `MIN(9223372036854775807, … + 1)` — SQLite promotes an overflowing INTEGER sum to REAL, and a REAL version is unreadable as `i64` by `sync_state::winning_local_version`, so one poisoned row aborted every later sync apply. Verified directly: pre-fix, `i64::MAX` plus one watched-column update turns the column REAL; post-fix it saturates and stays INTEGER. Capacity is enforced by the history-cleanup worker (`enforce_capacity_limit`), not by the import itself; the import only reports the risk. `enforce_capacity_limit` reads the evictable-row count and deletes down to it inside a single `TransactionBehavior::Immediate` transaction: the scheduled worker and the manual cleanup command hold separate `Database` handles with their own connections, so as two autocommit statements both would read the same pre-trim count and each delete the full excess, evicting about twice the configured amount and destroying records the user still had room for. Because `conf.json` is hand-editable and restorable, the read getters (`max_items`, `retention_days`, `recycle_bin_days`, `max_file_copy_size_bytes`) clamp to the same ranges as their setters before any cleanup path uses them; a loaded `maxItems: 1`, `retentionDays: 0`, or file limit `0` must never reach capacity/retention cleanup or the capture worker.

The 256 MiB file-import ceiling is enforced during reading as well as by an early
metadata check. The opened handle supplies both metadata and content, and the
reader accepts only the ceiling plus one sentinel byte before rejecting overflow;
UTF-8 decoding and importer execution happen only after the byte check. Valid
input bytes, IPC payload limits and importer row validation remain unchanged.

If file import or portable restore has committed, a failed capacity diagnostic
is included in `ImportSummary.errors` while retaining `importedCount` and
`skippedCount`. It must not turn that result into a command rejection or prevent
the history invalidation after a nonempty import. Unknown capacity remains the
summary's default zero values; this is no assertion that cleanup is unnecessary.

### Plain-text export/import

Nonempty generated plain-text files carry a first-line
`\clipboard-plain-text-v1` header, with LF output. Its LF/CRLF ending declares
exact separator framing: remove only the newline inserted before each `---`
delimiter, then unescape content. Leading/trailing CR/LF and nonempty whitespace
records retain their bytes and content hashes. A final bare CR on a `---` content
line is escaped so it cannot combine with framing LF into a delimiter. Literal
header/backslash lines are escaped normally. Headerless old/handwritten files
retain boundary trimming; new files require a current importer. Empty text/media
without text stay omitted; JSON/CSV/binary backup contracts do not change.

### CSV export/import

Exports append a `clipboard_text_encoding` column with the value `apostrophe-v1`. Text cells whose first non-whitespace character is `=`, `+`, `-`, or `@` receive a leading apostrophe before CSV quoting, so a CSV consumer does not see a formula-leading cell; original leading apostrophes are doubled for reversibility. `import_from_csv` removes one leading apostrophe only on rows with that exact encoding marker, preserving literal apostrophes and compatibility with older/external CSV files. Regression tests parse the exported cells and round-trip formulas, whitespace, and literal apostrophes through the real importer. Spreadsheet-specific display and re-save behavior still require native consumer testing.

`export_items` writes `id,kind,title,text_content,source_app,created_at_ms,is_favorite,content_hash,clipboard_text_encoding`. `import_from_csv` maps columns by header name and prefers the exported `content_hash`; media rows carry no `text_content`, so deriving the hash from text alone would give every image/file row the same `(kind, content_hash)` and the `UNIQUE(kind, content_hash)` upsert would collapse them into a single row. Older CSVs without the `content_hash` column fall back to the derived hash. CSV carries no binary resources, so image/file rows import as metadata placeholders.

### PPaste backup import

The embedded database is created only after an exclusive private temporary
directory succeeds (Unix mode 0700, Windows protected current-user DACL). An owned
`ExtractedDatabase` keeps native PathBuf paths, removes its directory and SQLite
sidecars on drop/error, and is dropped before image materialization/row persistence.
Public temp-parent permissions cannot authorize its files. This changes temporary
storage only; mappings, summary, managed images and batch dedup remain unchanged.
Cleanup remains best-effort on OS deletion errors or abrupt process exit.

`import_from_file` routes `.Pastebackup` files (a ZIP) to `export::ppaste::import_from_ppaste_backup` (see `src-tauri/src/export/ppaste.rs`). It reads the embedded `PPaste2.db3` plus `PasteData/*.png`, maps `PPaste_Main` rows into `ClipboardItem` (Text/UnicodeText/HtmlText/RtfText/Json/Color → `text`; Links → `link`; Image → `image` with PNG bytes written atomically (repairing a previously truncated file) to the managed images dir and inline image `metadata_json`), and persists the prepared batch via `Database::save_items_transactional` so the `(kind, content_hash)` dedup and search outbox triggers apply. Non-portable `Files` rows (absolute-path references to the source machine) are skipped and counted in `skipped_count`, with a single friendly error note explaining that their content is not included in the backup. Rows with an unknown `(TYPE, TYPE_CHILD)` combination and undecodable database rows are likewise counted in `skipped_count` with an "unknown type" note instead of vanishing silently. Timestamps parse PPaste's local-time string as UTC, preserving relative order. The `zip` crate reads the archive. The import dialog accepts the `.pastebackup` extension; `BACKUP_EXTENSION` is exported from `export::mod`.

PPaste backups made on Windows store zip entry names with backslashes (e.g. `PasteData\1745.png`); `read_zip_entry` tries both `/` and `\` separators so images are found regardless of the archive's separator convention. Each entry is read with a decompressed-size cap (`MAX_PPASTE_ENTRY_BYTES`) so a crafted archive cannot force unbounded allocation. PPaste datetimes are parsed as UTC with range validation (fields and a sane year range) and saturating arithmetic, so malformed or adversarial timestamps are rejected or clamped instead of wrapping.

Duplicate imports are not double-counted: `import_rows` first materializes all resources (file I/O outside the write transaction), then hands every row to `Database::save_items_transactional`, which inside ONE transaction checks `(kind, content_hash)` existence (matching the `UNIQUE(kind, content_hash)` upsert key, includes soft-deleted rows) and counts an existing row as skipped instead of re-upserting. Per-row insert failures are collected in the summary instead of aborting the batch; a hard database error rolls the whole import back and surfaces as a single error. The single-item `save_item`/`content_exists` trait methods share the same SQL helpers (`insert_item_row` / `content_exists_on_connection` in `repository/helpers.rs`) and remain the path for other callers.

`insert_item_row` scopes its upsert explicitly with `ON CONFLICT (kind, content_hash) DO UPDATE`. A bare `ON CONFLICT` would also match an `id` primary-key collision, so an imported record that reuses an existing `id` with a different content hash silently rewrote and un-deleted the unrelated victim row (the SET list deliberately omits `kind`/`content_hash`). With the explicit target, an `id` collision is a normal constraint error: the transactional import counts it as a per-row skip, and `save_item` returns it to the caller instead of corrupting a row.

Short repository read-modify-write transactions (`save_item`, `save_items_transactional`, `set_tags`, `add_tags_batch`, `rename_tag`, `delete_tag`, `delete_kind_records`, the batch soft-delete/restore/permanent-delete paths, and the migration path rewrite) begin with `BEGIN IMMEDIATE`. The app opens several independent connections (main, OCR, thumbnail, cleanup, search-sync, local API) to the same WAL database; a DEFERRED transaction that reads first and upgrades to a write returns `SQLITE_BUSY_SNAPSHOT` when another connection commits in between, which `busy_timeout` cannot resolve. Sync pack application folds decoded batches lazily inside its rollback-safe transaction; it does not collect the whole pack before applying. See the pack memory/lock tradeoff below.

## SQLite schema

Recovery, backup refresh and schema-reset backup deletion coordinate through a
persistent `<canonical database path>.backup.lock` sibling. Recovery holds it from
inspection through final installation validation; refresh holds it through
temporary-file/rotation/rollback; discard holds it across generation deletion.
Busy or unavailable locks return an error before modifying database/generations.
The empty lock file contains no clipboard data and is not part of portable
archives, the SQLite schema or IPC. These APIs never remove it; handle closure
releases ownership. Ordinary SQL writers, schema initialization and data-directory
migration have their separate coordination; this lock does not fence them.

`storage/repository/transactions.rs::validate_clipboard_text` owns the shared UTF-8 byte bounds: title ≤4,096; text, HTML and RTF each ≤10,000,000. `save_item`, `update_text_item`, imports and portable archive validation use it. Both editor commands validate before hashing or constructing a new record; oversized inputs return an error without changing rows, metadata or the search outbox. The reported `size_bytes` is not trusted for this validation. Boundary tests cover multi-byte payloads and a successful `.clipbackup` creation/preview after an edit at the limits.

`src-tauri/src/storage/schema.rs::initialize` is authoritative. Schema v1 is the clean baseline:
`PRAGMA user_version = 0`/pre-v1 input is transactionally reset only for this redesign. From v1
forward, every schema bump must register exactly one adjacent migration in
`storage/migrations.rs`; the entire chain runs in one transaction, advances `user_version` after
each step, validates foreign keys, and rolls back all steps on failure. A database newer than the
binary's current schema is rejected without modification rather than downgraded or reset.

Reset/upgrade decisions use `user_version` re-read inside the immediate SQLite
writer transaction, after any competing opener has finished. A completed baseline
reset/backfill is not replayed; a newly unsupported version is rejected before
effects. The shared migration transaction helper uses RAII rollback for action or
commit failures and restores foreign keys after releasing the transaction.
Current-version ordinary opens do not acquire this reset/upgrade reservation.
No schema-version, config or IPC change accompanies this concurrency fix.

Device identity initialization similarly reserves the SQLite writer and re-reads
missing/invalid `sync_metadata.device_id` before generating a UUID. A concurrent
opener's valid committed UUID wins. Already-valid identities remain read-only, so
current databases can open during a storage migration writer reservation. Writer
refusal leaves the missing/invalid value unchanged and can be retried; no schema
or identity format changes accompany this initialization fix.

Sync state read-modify-write transactions use BEGIN IMMEDIATE before reading
publication/cursor/initialization/resource state. This prevents unrelated capture
or usage commits from invalidating a deferred WAL snapshot before its first
write. A sync-run lease alone does not exclude those ordinary writers. Read-only
snapshot export and outbox comparison transactions remain deferred; rollback,
cursor/version checks, echo suppression and wire/schema fields are unchanged.

Current schema v2 fills only NULL `last_used_at_ms` values with each row's
`created_at_ms`, preserving existing usage timestamps and all content. It creates
`clipboard_items_deleted_last_used_idx` on `(deleted, last_used_at_ms DESC, id DESC)`
and `clipboard_items_favorite_last_used_idx` on
`(deleted, is_favorite, last_used_at_ms DESC, id DESC)` in the same migration transaction.
The backfill does not enqueue search/sync events or change replication versions.
New captures, CLI inserts, duplicates, and save-as-new records initialize usage to
creation time. The shared insert helper fills missing legacy/import values at write
time; explicit imported usage values are preserved. The domain/JSON field remains
optional for import and wire compatibility, but application-persisted rows have a
usage timestamp. Sorting reads that value directly without MAX/MIN/COALESCE.

- `clipboard_items`: ID, kind, title/text/html/rtf/resource/preview, `content_hash`, source/icon, size/time, favorite, soft-delete fields, and metadata JSON. `(kind, content_hash)` is unique. Sync v1 stores `modified_at_ms` plus `sync_writer_device_id`; together they form the deterministic `(timestamp, writer UUID)` conflict version. `last_used_at_ms` and `preview_path` remain device-local: changing either does not create a sync outbox row or advance the replicated record version; wire export clears them as applicable, a remote insert initializes `last_used_at_ms` from `created_at_ms`, and a remote update preserves the receiver's local values. The current schema is created with all columns present; there is no historical column migration.
- `ocr_results`: one row per item, status/engine/model/language/text/blocks/image hash/timestamps/error, with cascade deletion. Windows OS OCR stores `engine = "windows-ocr"`, an empty `model_version`, line-level blocks in original-image pixels with `confidence = 0.0`, and the OS recognizer language tag. `Database::enqueue_missing_ocr()` inserts pending rows for active image items that have `resource_path` and no OCR row; `Database::requeue_unavailable_engine_ocr()` resets failed rows whose stored error matches a missing/unavailable engine (including missing PP-OCR model files and unavailable Tesseract) back to pending. Startup and successful OCR runtime applies invoke both as best-effort bookkeeping before starting/restarting the worker. `Database::regenerate_ocr()` additionally accepts supported raster image file entries for manual detail-panel OCR; automatic enqueue paths remain image-kind only.
- `search_outbox`: ordered `upsert`/`delete` operations populated by clipboard and OCR triggers. Its `sequence` is an `INTEGER PRIMARY KEY` (implicit index), so no redundant sequence index is created.
- `sync_metadata`: key/value store. `device_id` is a random v4 UUID created by `Database::from_connection` and persisted for the lifetime of the local database; any missing or non-UUID value is replaced directly and no historical identity alias is retained. `sync_enabled` gates v1 outbox triggers, while `sync_suppress_changelog` is a transaction-local echo guard. Search triggers do not read the guard, so received items still enter `search_outbox`. Keys below `sync_head_cache:{remote_scope}:{device_id}` are disposable JSON hints containing the last validated head's listing ETag/size/time and logical epoch/snapshot/sequence. They are cleared by first v1 initialization, ignored when malformed, and are never authoritative: skipping a head GET additionally requires an exact match with current `sync_publication_state` or `sync_cursors`.
- `sync_item_aliases`: local convergence map from a remote text or link `alias_id` to the retained local `clipboard_items.id` (foreign key with cascade delete). When an exact id is absent, snapshot/segment apply uses `(kind, content_hash)` once to discover an independently captured equivalent row and persists the alias; subsequent updates/deletes resolve by alias, so text edits remain attached to the same entity even after their content hash changes. Image/file rows do not use this fallback because their capture ids are already content-derived.
- `sync_outbox`: compact local mutation queue containing only sequence, item id, upsert/delete operation, kind/hash and version metadata; it never duplicates text payloads or resource bytes. `get_sync_outbox_batch` reads a bounded sequence range, coalesces repeated ids, and batch-loads their current rows/tombstones. `acknowledge_sync_outbox` deletes only a successfully published prefix while SQLite's AUTOINCREMENT high-water remains the snapshot sequence.
- `sync_tombstones`: one compact winning delete version per id. A soft delete creates/updates it and enqueues the replicated delete; restore removes it. Permanently purging an already-deleted row retains the tombstone without another sync outbox row, preventing local or remote recycle-bin cleanup from echoing the same delete. A direct hard delete of an active row still creates and queues a tombstone. Snapshot export returns all active versioned rows plus these tombstones in deterministic id order. **Tombstones are intentionally not pruned by age or cursor:** checkpoint/snapshot apply is a merge (there is no local `DELETE FROM clipboard_items`), `winning_local_version` treats the tombstone as the only guard for a permanently purged row, the table carries no per-tombstone sequence, and a peer restored from an old backup can regress without the author detecting it — so a naive prune could resurrect a permanently deleted item on another device. Any future pruning must first give checkpoint apply authoritative (replace) semantics and track a durable per-tombstone coverage generation, with multi-device tests; do not add an age- or cursor-based delete to this table in isolation.
- `sync_publication_state`, `sync_cursors`, `sync_checkpoint_state`, `sync_checkpoint_cursors`, `sync_resource_scopes`, and `sync_item_resources`: provider-scope-local publication state, per-device applied cursors, the last atomically applied/published global checkpoint generation and digest, its compact baseline vector, and compact per-item remote resource references (`image`, ordered `file`, or `icon`). The scope table stores each remote scope once; the item table stores a 32-byte SHA-256 digest, extension, slot, and file ordinal without duplicating the full S3 key on every row. Incoming packs strip remote keys from the local clipboard row and commit these references in the same transaction as the winning mutation and cursor/checkpoint; normal pull therefore performs no resource download. Scope-aware snapshot/outbox export restores the canonical keys so an unmaterialized item can be forwarded or compacted without a local file. Local resource-path/content changes and deletion clear stale references, while preview-only changes do not. Applying a checkpoint validates unique canonical cursors, applies every winning mutation, replaces both the scope cursor vector and checkpoint baseline, and records generation/digest in one transaction; mutation replay is version-idempotent, while a forced same-generation recovery may deliberately re-establish the checkpoint cursor vector before retrying missing increments. Equal generation with a different digest is rejected, and any mutation failure rolls the whole operation back. The engine uses the baseline vector to skip checkpoint pointer/body I/O on idle runs and schedules compaction for a missing baseline, 50,000 aggregate new-history units, a known-device removal, or an existing-device epoch change/regression. A newly observed device contributes the larger of its trusted bootstrap record count and published sequence; an empty peer therefore does not immediately rewrite the full checkpoint. Each run lists heads once; an unchanged listing ETag/size plus a cache/state-or-cursor match skips the corresponding body GET, while missing listing identity or any mismatch falls back to GET. A local epoch is stable until `reset_sync_remote_state`; bootstrap/segment publication commits the snapshot/segment pointer and acknowledges only the covered outbox prefix in the same transaction. Before either publication path, the engine reconciles the same device's remote head through that safe cache-or-GET path. Missing or divergent state is reconciled into SQLite, then reset to a fresh epoch and republished as a complete snapshot, so a restored database cannot regress the remote head. Bootstrap publication is rejected until the configured remote has been prepared by exact deletion of obsolete objects, and neither publication path may advance past the local AUTOINCREMENT high-water.

`crates/clipboard-sync/src/v1/repository.rs` owns the provider-neutral sync persistence DTOs and `SyncRepository` transaction contract. `storage/sync_repository.rs` is the SQLite adapter: it creates the point-in-time database copy used by streamed export and maps crate-level string errors to `StorageError` only at the database boundary. `Database::initialize_sync` initializes the first and only supported sync protocol. It preserves every `clipboard_items` row as first-snapshot input, assigns missing versions to the current database UUID, rebuilds recycle-bin tombstones, clears only current v1 transient state, and sets `sync_enabled=1`. It does not read or convert baseline/oplog state, and repeated calls are idempotent. Both manual and automatic S3 runs enter it through `sync::v1::sync_database`.

`apply_sync_snapshot` may replace a device epoch; `apply_sync_segment` requires the already-applied epoch and a strictly advancing sequence/key pair. Both validate canonical UUID versions, suppress sync echo, apply the entire upsert/tombstone batch, maintain `sync_item_aliases` and the derived `item_tags` mirror, and advance the per-device cursor in one transaction. Conflict order is lexicographic `(modified_at_ms, writer_device_id)`; equal/older mutations are no-ops, replaying the same segment key returns zero, and any SQL/constraint failure rolls back rows, tombstones, suppression state and cursor together. Segment discovery tolerates non-canonical keys under a device prefix (directory markers, foreign objects) by skipping them, matching garbage collection, so one stray object cannot abort a peer's pull forever.

Core invariants:

- Deduplication returns/reuses the database record ID; event producers must emit that saved ID.
- Text/link dedup upserts replace `metadata_json.web` as one capture-owned value alongside the newest `source_app`. An absent incoming `web` removes the old attribution, including when incoming metadata is NULL; a new page without SourceURL cannot inherit the previous URL/domain. Root metadata still merges so user tags, `customTitle` and other user keys survive, with `item_tags` mirrored in the same transaction. Image/file metadata keeps its existing merge policy.
- Re-capturing content that already exists as a soft-deleted row resurrects that row (`deleted=0`, `deleted_at_ms=NULL`) so the copied item reappears in the active list instead of silently staying hidden.
- Re-capturing existing content freezes `created_at_ms` and stamps `last_used_at_ms` instead, so a repeated copy promotes the entry by recency without rewriting its capture time; `last_used_at_ms` is device-local and unwatched by the sync triggers, so a pure re-copy emits no sync traffic. Saves that echo the stored timestamp (rename, rollback) leave both fields untouched. The same conflict branch keeps a user-authored title: `title` follows the newest capture unless the stored `metadata_json` carries `customTitle`, in which case the renamed title is kept. Without that rule a re-capture overwrote the rename with the first characters of the text while the `customTitle` flag still claimed the title was custom.
- Favorites are protected from normal deletion and history cleanup until explicitly unfavorited.
- Single and batch recycle-bin restore refresh both creation (retention baseline) and last-use (history order) to the same restore timestamp. Batch members share one timestamp; ID stabilizes ties.
- Soft-delete and permanent-delete paths must keep OCR, search outbox/index, resource references, and frontend invalidation consistent.
- Binary image/file content lives in managed files; SQLite stores paths and metadata, not blobs.
- File-kind clipboard records may also reference existing directories. Copy resolves both files and directories without recursively materializing a directory; image-kind resources must remain regular files. Missing resources still reject copy.
- Tantivy is derived and rebuildable; SQLite plus owned resource files are the primary data.

Schema changes require a deliberate new schema marker, one registered adjacent migration, row mapping, migration and repository tests, recovery/backup consideration, derived-data behavior, and an update to this reference. Pre-v1 historical readers remain intentionally out of scope; that one-time reset boundary must not be reused for changes after v1.

Sync interruption acknowledgement must use
`SyncRepository::sync_outbox_range_matches_mutations(remote_scope, after, through, mutations)`.
One read snapshot compares the range's affected IDs plus current complete mutations,
versions, tombstones and canonical resource references. Deferred normalization removes
local-only previews/cache paths without I/O; resource refs are compared separately.
Equal IDs/count/range are insufficient after backup restore. A mismatch preserves work
through live orphan republish or published-head pull/reset/bootstrap recovery. Later
same-item edits may conservatively prevent adoption. No SQLite schema, v1 bincode field
order or desktop IPC change accompanies this repository-boundary update.

`SyncRepository::acquire_sync_run` returns an opaque RAII `SyncRunLease` held for
the complete engine pass. The SQLite adapter uses `storage/sync_run.rs`: a
canonical `.sync-run.lock` sibling coordinates file-DB connections/processes,
and a database mutex coordinates in-memory runs. A busy/unavailable lease fails
before sync initialization and any remote I/O. Migration reserves the same file
lock before its source SQLite writer reservation, retaining it until restart on
success. Drop/failure/crash releases leases without unlinking the lock file.
This contract adds no schema, config, IPC or wire fields. Different DB paths are
independent; cloned remote device identities require separate coordination.

Data migration forks the independent target's sync identity after path rewriting.
`fork_sync_identity_for_migration` atomically assigns a fresh UUID and resets all
scope publication snapshots/sequences/epochs to uninitialized. It keeps source
identity, sync_enabled, existing row versions, pending outbox, peer/checkpoint
cursors, preparation flags and canonical resource references intact. The next run
publishes a complete target snapshot under a different device prefix; subsequent
restarts retain that new UUID. A failed reset rolls back identity and publication
together and fails migration. No schema/wire/IPC change is required. Migration
causes a new metadata bootstrap and retains the old remote namespace for recovery.

## Configuration contracts

`privacy.localOnly` gates every desktop S3 entry (manual/automatic sync, connection
test and resource materialization). Saving it true cancels registered active
transfers; switching it off permits new runs without restarting the worker.
The extra cancellation state is injected by Tauri, with no new frontend arguments.

`sync_metadata` keys `sync_namespace:<stable-scope>` cache the public version-1
namespace descriptor (scope and optional HMAC key check). They contain no secrets,
survive sync initialization and preserve legacy resource/cursor scope identities.
Each sync validates the remote binding/password before using any warm head cache;
materialization uses the cached binding and retains legacy lookup before upgrade.

### `conf/conf.json`

`src-tauri/src/config.rs` owns `AppConfig` groups: storage, history, privacy, permissions, window, general, export, OCR, sync, tags, and source-mapping. Config structs use `#[serde(default, rename_all = "camelCase")]`; several also flatten unknown fields so newer frontend settings survive round-trips. The `tags` group holds `autoTagRules` (`{pattern, tag, sourceApp, kind}` rules, default empty): `set_auto_tag_rules` trims, drops blanks/duplicates, and caps at 100 rules after up-front regex validation; capture applies conjunctive regex/source/type rules to every kind (media use titles) via additive `Database::add_tags`. Sample and history preview commands share validation; history apply uses a single transaction, preserving manual tags and metadata. Matching uses a separate WAL snapshot and a file-backed temporary plan of IDs, input identities and tags; it does not hold the GUI connection or SQLite writer lock while scanning. Apply verifies kind/title/content hash/source, preserves concurrent manual tags, and writes one atomic transaction. Changed matching inputs abort the entire application. Row/phase progress callbacks can cancel with rollback, including at EOF, then successful writes invalidate history and tag views. The `sourceMapping` group holds `rules` (`{domain, titleKeyword, name}` rules, default empty): `set_source_mapping_rules` trims, lowercases domains, drops rules without a matcher or display name and duplicates, and caps at 100 rules; `get/set_source_mapping_rules` (`commands/config/misc.rs`) are the only accessors — rules are read by the frontend for card/detail display naming.

`ConfigStore` loads and saves `<project>/conf/conf.json`. Preserve the responsibility boundary: changing the data directory must not move `conf/`. An unparsable configuration is moved to a unique `conf.json.corrupt-<uuid>` before defaults are loaded. If quarantine fails, loading returns an error and preserves the original; it must never delete the only recovery copy or claim defaults were saved. Successful quarantine writes fresh defaults. Every setter that does not manage extra state persists through `mutate_and_save`, which snapshots the config and restores it when the write fails, so a failed save cannot leave the running app on an unpersisted value; `set_general_settings`, `set_ocr_settings`, and `set_sync_config` keep their own snapshot/restore because they also touch `general_settings_present` or encrypt secrets. `window.floatPanelBounds` (`Option<WindowPosition>` in `WindowConfig`, serde `{x, y, width, height}`) stores the float panel's last outer bounds; `ConfigStore::float_panel_bounds()`/`set_float_panel_bounds()` expose them through `mutate_and_save`, and `save_float_panel_bounds` (registered in `lib.rs`) writes them from the float page. `commands/float.rs::position_float_panel` restores them clamped by `geometry::clamp_window_bounds_to_work_areas` onto the nearest monitor work area (see `backend-architecture.md`).

`privacy.pauseUntilMs` (`Option<u64>`, epoch ms) stores a timed-pause deadline beside `privacy.paused`. `ConfigStore::set_privacy_pause(paused, pause_until_ms)` persists both together and clears the deadline whenever `paused` is false or the deadline is absent; `set_privacy_paused` delegates with `None`. Startup calls `normalize_privacy_pause(now_ms)` before `PrivacyManager::sync_with_config`, resuming expired timed pauses and clearing stale deadlines without rewriting a healthy active pause. `sync_with_config` mirrors indefinite, active timed and expired paused config into the shared runtime `PauseControl` (the same `Arc` is held by `CaptureState`) and preserves a separately armed one-shot skip. The one-shot skip is session-only and is not persisted.

`privacy.autoClearClipboardMinutes` (`u32`, allowed `0`/`1`/`5`/`15`/`30`, default `0` = off) configures the optional system-clipboard auto-clear timer. `ConfigStore::auto_clear_clipboard_minutes()` normalizes an unknown stored value to `0` without rewriting the file, and `set_auto_clear_clipboard_minutes()` rejects values outside the offered intervals with `StorageError::InvalidAutoClearMinutes`. `get_privacy_settings`, `set_privacy_settings` and `apply_privacy_settings` expose the camelCase `autoClearClipboardMinutes` field; the save/apply path validates it before persisting and returns the updated snapshot. The timer only empties the system clipboard and never deletes history records or favorites; see `backend-architecture.md` for its worker contract.

`export.autoBackup` (camelCase serde, flattened extras preserved) holds the scheduled local encrypted backup settings: `enabled` (default false), `intervalHours` (allowed `1/6/12/24/72/168`, default 24; other values normalize to 24), `directory` (`Option<String>`, trimmed, blank → null), `keepCount` (clamped 1–20, default 3), `password` (`Option<String>`, write-only, max 1,024 UTF-8 bytes), and worker-owned `enabledAtMs`/`lastRunMs`/`lastStatus` (`success|failed`, unknown → null)/`lastPath`/`lastError`. The legacy `scheduleAutoExport` key is ignored and preserved through the flattened map; there is no migration or auto-enable. `AutoBackupConfig::validate()` requires an absolute directory when present, rejects an existing non-directory path, rejects a password above the byte cap, and requires directory + password while enabled. `ConfigStore::auto_backup_settings()` returns the normalized settings with the password left as its at-rest envelope/marker for the worker's cheap poll (no OS credential-store access); `auto_backup_config()` decrypts it for a run; `set_auto_backup_config(next, now_ms)` preserves the worker-owned `last*` fields, sets `enabledAtMs` on the disabled→enabled transition, clears it on disable, protects a changed password through the shared `protect_stored_secret` helper under the `export.autoBackup.password` secret account (unchanged values reuse their existing envelope/marker, OS-store failures fall back to plaintext with a prominent log, failed saves roll back and discard prepared secret generations), and `record_auto_backup_result(run_ms, status, path, error)` persists only the last-run fields and rejects statuses other than `success`/`failed`. `get_export_config` returns camelCase `ExportConfigInfo { autoBackup }` where `AutoBackupConfigInfo` is `{enabled, intervalHours, directory, keepCount, hasPassword, lastRunMs, lastStatus, lastPath, lastError, nextRunMs}` (never the password); `set_export_config({ update })` accepts `{enabled, intervalHours, directory, keepCount, password?}` (blank/omitted password keeps the stored one), validates before persisting, emits `export-config-changed` with an empty payload after releasing the config lock (emit failures logged), and returns the refreshed info. `run_auto_backup_now` runs the same encrypted export path as the worker on the blocking pool through the Backup background-operation slot and returns camelCase `AutoBackupRunResult { path, byteCount, rotatedCount, ranAtMs }`. The 30-second `AutoBackupWorker` treats `lastRunMs` (else `enabledAtMs`) as the schedule anchor, runs when `now >= anchor + interval` (an enabled schedule with no anchor is due immediately), skips ticks while the Backup slot is busy without consuming the schedule, throttles retries after a failed attempt whose last-run timestamp could not be persisted, and does not record a shutdown cancellation as a failed run. Scheduled files are named `clipboard-auto-YYYYMMDD-HHMMSS[-N].clipbackup` in local time (collision suffix `-2`, `-3`, …); rotation deletes only matching scheduled files beyond the newest `keepCount`, leaving other backups in the folder untouched. Each run writes CLIPENC2 ciphertext through the atomic output path and records `lastRunMs`/`lastStatus`/`lastPath` or `lastError`; see `docs/ENCRYPTED_BACKUP_DESIGN.md`.

Source mapping is a separate config group: `set_source_mapping_rules` takes an
injected `AppHandle` and emits `source-mapping-rules-changed` with a null payload
after normalized rules are durably saved and the config lock is released. Failed
saves retain the previous rules and emit nothing; emit failures are logged without
reversing a successful save. The event invalidates every window's cache, which
re-reads `get_source_mapping_rules` instead of applying an event or save-response
snapshot. Root-layout initialization subscribes before hydration and teardown
discards pending reads/releases listeners, including late registrations.

### Sensitive-content defaults

`privacy.sensitivePatterns` remains a user-owned string array with six default entries (SSN shape, case-insensitive password/secret/api-key/token assignments, generalized PEM private key header). Built-in structured detection always runs independently: Luhn-valid 13–19 digit card numbers starting 3–6, common API key prefixes (OpenAI/Anthropic, Stripe, GitHub, GitLab, AWS, Google, Slack) and JWTs; no high-entropy detection. Loading upgrades only exact ordered legacy or previous seven-entry defaults to the current list; empty/custom/partial/reordered arrays are not rewritten. Healthy loading changes runtime policy without writing the file; the next successful config save persists the upgrade with the existing file-revision guard. Default regexes are heuristic; custom regex semantics are unchanged.

### History settings

The separate `set_history_config(maxItems?, retentionDays?, recycleBinDays?)`
command forwards one request to `ConfigStore::set_history_config`. Supplied fields
are clamped and persisted together through one revision check and atomic file
replacement; failures restore all previous in-memory fields. Omitted fields remain
unchanged, and an all-omitted request remains a no-op. Read-only cleanup loaders
can see the complete old or new policy, never a partly saved request. JSON/IPC
names, defaults and ranges are unchanged.

### General settings

`customCssEnabled: boolean` and `customCss: string` default to false/empty and are typed
in Rust, rather than depending on flattened extras. They use existing nested settings
patches, `set_general_settings`, `general-settings-changed` and startup hydration.
The backend rejects source over 65,536 UTF-16 units before mutation. The toggle and the
recovery shortcut disable application while preserving the source; drafts are local until
save. This is local appearance configuration, not replicated clipboard content.

`savedSearches` is a frontend-owned flattened general setting, defaulting to an empty
array. Each entry carries id/name/query/activeFilter/tagFilter/sourceAppFilter/dateFilter/
sortRules. The existing config patch serializer preserves it; frontend normalization
bounds and validates the entries. No timestamps or clipboard record bodies are stored.
`config/saved_searches.rs` mirrors the frontend normalization in Rust (`GeneralConfig::saved_searches`/`set_saved_searches`) so portable backups can strictly validate saved searches and merge them local-first via `ConfigStore::merge_restored_preferences` without trusting raw JSON.

`set_general_settings` accepts exactly one of `{settings: GeneralConfig}` (explicit replacement) or `{patch: object}` (normal frontend edits). Patches recursively merge into the current saved config; arrays replace and `null` removes a key. The worker-state mutex serializes merge, persistence, runtime application, and broadcast, while the config mutex is released before worker start/stop. Invalid patches fail before persistence. The backend also bounds `display.searchPageSize` by the candidate cap after merging, covering independent windows changing either field. Save failure preserves the previous config/worker and leaves frontend pending edits available for retry. `settings-persistence.test.ts` covers concurrent windows, nested edits, hydration, optional clearing, migration failure, and edits arriving during a final refresh.

The frontend `GeneralSettings` type/defaults/normalizer are richer than the explicit Rust `GeneralConfig` fields. Extra frontend keys are preserved through Rust's flattened map. Therefore a setting change must be checked in both places even when it appears to survive through `extra`: explicit Rust fields provide typed/defaulted backend behavior; flattened-only keys remain frontend-defined.

`searchPlaceholder` is a flattened-only frontend string (default `""`, trimmed to 80 chars). It is not an explicit `GeneralConfig` member: the main search box uses `searchPlaceholder.trim() || localized app.searchPlaceholder` as its `placeholder`/`aria-label`, so an empty value falls back to the language-aware default. No backend change is needed for it.

`colorIcons` is a flattened-only frontend boolean (default `true`) consumed solely by `AppIcon.svelte` (renders per-icon colors when enabled). `iconColors` is a flattened-only frontend `IconColors` map (`Partial<Record<IconName, string>>`, default `{}`) holding optional per-icon hex overrides; `AppIcon.svelte` resolves `iconColors[name] ?? DEFAULT_ICON_COLORS[name]` (the built-in palette from `src/lib/types/clipboard.ts`) while `colorIcons` is enabled, otherwise it falls back to `currentColor`. Neither key has an explicit Rust member or backend behavior; no Rust change is needed for them.

`search_index_sync_mode` is an explicit `GeneralConfig` member (values `"lazy"`/`"background"`, default `"lazy"`) with a typed `SearchIndexSyncMode` enum in `config/types.rs`; unknown values parse as `Lazy`. It selects between lazy outbox draining inside `search_clipboard_items` and a managed `SearchSyncWorker`. Settings start/stop it live with rollback on spawn/save failure; queries inspect the running worker instead of the saved preference.

`update_source` is an explicit `GeneralConfig` member (values `"github"`/`"gitcode"`, default `"gitcode"`) with a typed `UpdateSource` enum in `config/types.rs`; unknown values parse as `Gitcode`. The About-panel update check (`check_for_update` in `commands/update.rs`) reads `ConfigStore::update_source()` at call time to pick the release source and release page URL, so the dropdown takes effect without a restart. GitHub uses `/releases/latest`; GitCode requests the release list newest-first and selects the highest stable SemVer tag locally, because its `/latest` endpoint can keep returning an older mirror entry after concurrent backfills.

`max_text_capture_bytes` is an explicit `GeneralConfig` member (`u64` bytes, default `500_000`); `ConfigStore::max_text_capture_bytes()` clamps to 10000–10000000. The capture loop reads the value per iteration from `CaptureState` (an `Arc<AtomicU64>` seeded at startup and pushed by `set_general_settings`), so it bounds plain-text, HTML, and RTF captures live without a restart. Plain text above the limit is truncated and marked (`truncated`, `originalSizeBytes`); HTML/RTF above the limit are dropped while a rich-only capture below the limit still stores a derived plain-text fallback.

`clearSearchOnBlur` / `clearSearchOnBlurSeconds` are explicit `GeneralConfig` members (`bool`, default `false`; `u32` seconds, default `5`). The main route clears the search box N seconds after `onFocusChanged(false)` — hiding a focused window also fires the focus-lost event — via `createSearchAutoClear` (`utils/search/search-auto-clear.ts`); the backend stores the values but has no behavior beyond serde defaults.

`log_level` is an explicit `GeneralConfig` member (values `"error"`/`"warn"`/`"info"`/`"debug"`, default `"info"`) with a typed `LogLevel` enum in `logging.rs`; unknown/empty values parse as `Info`. `ConfigStore::log_level()` reads it, `logging::init` seeds the threshold before config load and `lib.rs` re-applies it after load, and `set_general_settings` calls `logging::set_level` so the dropdown applies live. Each log line is tagged `[LEVEL]`; lines below the threshold are dropped. See `backend-architecture.md` for the logging channel.

### Keyboard settings

`src-tauri/src/keyboard/config.rs` and `KeyboardManager` own `<project>/conf/keyboard.json`. Each action maps to an array of shortcut strings. Do not merge keyboard configuration into `GeneralSettings` or `conf.json`.

Binding save/delete/reset use `KeyboardConfigStore::replace_and_save` to restore
the previous complete config if persistence fails. `KeyboardManager` updates the
runtime matcher only after a successful store operation; failed edits cannot
appear in `get_keyboard_config` or be committed by a later unrelated action save.

After a global hotkey fails to register on Windows, `refresh_hotkey_registrations`
calls `keyboard::registration::reconcile_registration` and persists the effective
config through `KeyboardManager::restore_config` (`KeyboardConfigStore::replace_config`
validates, replaces and saves). A refused runtime change rolls back to the
previous config and re-applies it; if the rollback also fails, or at startup
(attempted == persisted), each refused action falls back to the bundled default
(when non-empty, different and valid) or to an explicit empty binding list
(disabled). The effective config is what `get_keyboard_config` returns and what
`keyboard-config-changed` broadcasts. The process-wide `HotkeyRegistrationStatus`
holds the current failures for `get_hotkey_registration_failures` /
`dismiss_hotkey_registration_failures`; every global-action rebuild replaces it
with that rebuild's failures, a successful global-action rebuild clears it, and
window-action saves leave it untouched. Dismissal clears it and emits
`hotkey-registration-cleared`. Failure payloads are
`HotkeyRegistrationFailure` (`{action, error, fallback?, restoredShortcuts?}`,
camelCase, `fallback` one of `previous|default|disabled`); `error` is diagnostic
only — UI text comes from localized `keyboard.registration*` messages keyed by
`fallback` and `restoredShortcuts`.

`KeyboardConfigStore` records a SHA-256 revision of the loaded/saved bytes.
Creation, quarantine, missing-default merges and saves hold `keyboard.json.lock`
exclusively across Clipboard instances. Saving stale bytes rejects before
replacement and restores the previous config/matcher; the error requests a
restart. Explicit reload permits a new save. This guards persistence only and
does not synchronize another process's currently registered hotkeys. Concurrent
initialization and same-revision save UTs exercise the real file protocol.

`KeyboardConfigStore::load` moves an unparsable or schema-invalid file (including a duplicate-chord conflict) to a unique `keyboard.json.corrupt-<uuid>`, logs successful quarantine, and then writes bundled defaults. A failed move returns an error and retains the original; recovery never deletes the only damaged copy or reports that defaults loaded while the corrupt input remains. `set_action_shortcuts` rejects a chord whose key has no global-hotkey mapping only for OS-global actions (`is_global_action`); window actions such as `focusSearch` may keep non-registrable keys like the shipped `/` default, which the webview dispatches. Conflict detection compares the resolved OS chord (aliases like `Esc`/`Escape` unify) rather than the canonical spelling. `delete_action` writes an explicit empty binding list instead of removing the key, so the load-time default merge cannot re-add it.

Defaults include positional group-switch actions `switchFilter1`..`switchFilter7` bound to `Alt+1`..`Alt+7`, plus `toggleWindow` (`Alt+C`) and `toggleFloatPanel` (`Alt+V`, empty disables). The item-action defaults are `favoriteItem: Ctrl+G` (migrated from the legacy Ctrl+F default) and `findInDetail: Ctrl+F` (the detail-panel find, claimed unconditionally so the WebView2 native find bar never appears). The canonical default table lives in exactly one place — `keyboard-defaults.json` at the repository root: Rust embeds it via `include_str!` in `keyboard/config.rs`, and the frontend reads it through `src/lib/keyboard-defaults.ts::defaultShortcutsFor` (route fallbacks, settings-panel display, settings-search hints). Never hardcode a default binding elsewhere; pin changed values in `keyboard/config.rs` tests and `keyboard-registry.test.ts`. The full layer map, registries, add-shortcut flow, and availability constraints live in `hotkey-architecture.md` — read it before touching any hotkey path. The main route (`+page.svelte`) reads `get_keyboard_config` via `services/keyboard.ts` on mount and on window focus, applies `keyboard-config-changed` broadcasts directly (a request id retires any focus-time read still in flight, so an older snapshot cannot overwrite the broadcast), and resolves each `switchFilter<N>` action to `filters[N-1]` (all, text, link, image, file, favorite, optional deleted); an absent action falls back to `Alt+<N>`, while an action explicitly configured to empty disables that group's shortcut. The shortcut string format is the Rust canonical form (modifier order Ctrl/Alt/Shift/Meta, then key: single-char keys upper-cased, multi-char keys like `Arrowright`/`Space` first-upper rest-lower); `src/lib/utils/keyboard/keyboard.ts::shortcutMatchesEvent` matches a canonical binding against a keydown event with an exact modifier set. On Windows, `toggleWindow` and `toggleFloatPanel` chords share one message loop (`HotkeyManager`, float ids from `FLOAT_HOTKEY_ID_BASE`, double-tap stays toggle-only); macOS/X11 use native global chord backends and Wayland uses authorized portal sessions, with runtime availability determined by platform capabilities and permissions.

### Sync settings

New OS-store markers use `oskey1:<account>:<uuid>` immutable generations; legacy
`oskey1:<account>` markers still load. Preparing changed secrets cannot overwrite
another config or backup's credential. Unchanged values reuse their existing
protected representation. Failed config saves discard only generations created
by that save, while successful saves retain older generations for copied configs
and backups. Windows DPAPI keeps its existing envelope format and has no external
credential object to discard. Mock-store tests initialize one process-wide store;
they do not touch the user's Keychain or Secret Service.

`SyncConfig` in `config/types.rs` is a member of `AppConfig.sync` (`#[serde(default, rename_all = "camelCase")]`). `SyncProvider` has only `off` and `s3`. The current fields are endpoint, object prefix (`remote_path`), S3 region/bucket/access key/secret key, optional `sync_password`, explicit plaintext-upload opt-in (`allow_plaintext_upload`, default false), last-run status, last-run skipped resource count (`last_sync_skipped_resources`, default 0), auto-sync interval, `segment_max_entries`, `resource_gc_mode`, and image/file byte limits. `SyncConfig::requires_plaintext_confirmation()` is true when `sync_password` is absent or empty and `allow_plaintext_upload` is false; without a password every uploaded pack and resource is plaintext in the bucket, so both manual and automatic runs refuse to upload until the user either sets an encryption password or explicitly opts in. `run_sync_cancellable` rejects the run with `PLAINTEXT_UPLOAD_CONFIRMATION_REQUIRED` (`plaintext upload requires explicit confirmation`) after privacy registration and before the engine starts; the auto worker checks `ConfigStore::sync_run_needs_plaintext_confirmation()` and skips the due tick without advancing `last_sync_ms` or emitting a run event. Namespace rotation persists `allow_plaintext_upload` from whether the new password is empty, so choosing an empty password is the explicit plaintext opt-in and adding a password clears it. The default prefix is `clipboard-sync`, the default region is `us-east-1`, the default segment limit is 512, and the default resource GC mode is `off`; the other values are `referenceScan` and `manifest`. `set_sync_config` and the connection test reject a plaintext `http://` endpoint unless the parsed host is loopback (`localhost`/`127.0.0.1`/`::1`), reject any endpoint with userinfo/password, and normalize an explicit scheme case before storing it; string-splitting the authority let `http://127.0.0.1:80@evil.com` pass the loopback check while the transport connected to `evil.com`. Removed provider and oplog policy fields are not flattened back into the current config. SigV4 embeds the access key and region verbatim in the `Authorization` header and the credential scope, so `s3/signing.rs` validates both as non-empty visible ASCII (`validate_signing_component`) before signing and builds every header through the fallible `insert_header`. `HeaderValue::from_str` accepts non-ASCII as opaque octets, which silently produces a signature the endpoint cannot match, and rejects control characters outright; the previous `unwrap()` turned that rejection into a panic on the auto-sync worker thread, which never restarts.

`get_sync_config` returns camelCase current settings (including `resourceGcMode`, `allowPlaintextUpload` and `lastSyncSkippedResources`) plus `pendingEntries`, `hasS3SecretKey`, and `hasSyncPassword`; it never returns either secret. `set_sync_config` accepts the same current fields (including the required `allowPlaintextUpload`), preserves an already-stored secret when its optional input is omitted, keeps the backend-managed `last_sync_skipped_resources`, clamps the interval to 10–86400 seconds and the segment limit to 16–10000, and has no historical field aliases. At rest, `s3_secret_key`/`sync_password` are stored as Windows DPAPI envelopes (`dpapi1:<hex>`) or OS-store markers (`oskey1:<account>`, no secret material in `conf.json`) behind the `platform/secret_store.rs` facade (Windows backend: `platform/windows/dpapi.rs`; macOS backend: login Keychain via `apple-native-keyring-store`; Linux backend: Secret Service via `dbus-secret-service-keyring-store` with `crypto-rust`+`vendored` so no extra system packages are needed): `ConfigStore::set_sync_config` encrypts before saving (an unreachable OS store keeps plaintext with a prominent log event instead of locking the user out (a failed store initialization is retried on the next call, not cached for the whole process)), `sync_config()` decrypts on read (an envelope that cannot be decrypted on this machine/user is dropped with a prominent log event instead of being handed to the S3 client as ciphertext), and legacy plaintext values keep working until their next save upgrades them. `test_sync_connection` tests the persisted S3 settings and returns a typed camelCase `S3TestResult`. `sync_now` is the only manual run command; its typed `SyncRunResult` includes `failedPeers`, `skippedResources`, and `pendingEntries`. Zero failed peers records `lastSyncStatus = "success"`; one or more isolated remote-head failures records `"partial"` while returning counters for work completed against healthy peers. Remote listing/download/verification/compaction commands are not registered. When `set_sync_config` changes the normalized endpoint/region/bucket/prefix scope, it resets the new target's local publication state so the next run bootstraps the complete local state; the outbox is shared, and without this reset a change acknowledged by one target would never reach the other and switching back could skip a sequence range.

`commands/sync/mod.rs` snapshots the config once, releases its mutex, rejects unconfirmed plaintext uploads, computes a stable SHA-256 namespace lookup scope from the normalized S3 endpoint/region/bucket/prefix (access-key changes do not fork it), retains the account-inclusive legacy scope only for compatibility lookup, derives at most one `SessionKey`, builds one scoped `S3ObjectStore`, and calls `sync::v1::sync_database`. Automatic sync uses the same `run_sync_cancellable` entry point and global run lock. A successful remote apply emits `clipboard-history-invalidated`; last-run status and `lastSyncSkippedResources` are persisted after success or failure. After every manual or automatic run finishes (including failures and cancellations) it emits `sync-run-finished` with `{status, source, timestampMs, error, ...camelCase SyncRunResult counters}` — statuses `success|partial|cancelled|failed`, sources `manual|auto`; `error` is diagnostic text only and never carries clipboard content or secrets, and emit failures are logged. In-memory S3 GETs, list pages, and error bodies are hard-capped (`read_body_bounded`), so a broken or hostile endpoint cannot force an unbounded buffer before validation.

Optional encryption is owned by `crates/clipboard-sync/src/v1/wire/crypto.rs`: PBKDF2-HMAC-SHA256 derives a remote-scope-specific AES-256-GCM key once per run, and `SessionKey` zeroizes its 32-byte key on drop (`zeroize`); `SyncSettings` zeroizes its in-memory secret key/password and `S3ObjectStore` zeroizes its secret key on drop; DPAPI protection scrubs its plaintext input on both the success and failure paths. Immutable metadata-object nonces are derived from the authenticated header plus compressed plaintext, making retries byte-identical. Encrypted and plaintext metadata envelopes are mutually exclusive for the configured scope. Before an uninitialized database publishes, the engine authenticates existing canonical device/checkpoint pointers when the v1 namespace is non-empty, so adding, removing, or changing a password cannot publish a mixed namespace. Password rotation is never an in-place setting edit: `rotate_sync_namespace(new_password: String)` (empty = disable encryption) runs `commands/sync::perform_namespace_rotation`, which materializes every referenced resource of the old scope, claims a fresh derived prefix `{old}-rotated-{unix_ms}` with the new key, republishes the complete local state, writes the create-only `rotated-to` tombstone (new prefix + key check + device id) at the old prefix root, saves the new prefix/password to local config, and only then deletes the old `v1/` objects. Failures before local-config save retain the old settings; an already-published tombstone can still refuse old-prefix runs. Local-config persistence is retried three times after publication; a persistent failure leaves the old config and reports the new prefix/password recovery action because the tombstone already refuses old-prefix runs. After the tombstone is durable, late cancellation does not interrupt these bounded local-config retries; cancellation is checked again before deleting old objects. Deletion failure/cancellation after a successful config save leaves the new binding configured and old objects for later cleanup. It is registered as a Sync-kind background operation (progress/cancel) and refuses when the old prefix already carries a tombstone. A missing/wrong password, authentication failure, or corruption is a hard error; there is no raw-plaintext fallback.

Sync resource paths are untrusted canonical keys below `v1/resources/{image|file|icon}/`. `crates/clipboard-sync/src/v1/resources/` (`store.rs` single-resource transfer, `mutations.rs` mutation-batch planning) receives only explicit image/file/icon roots from the desktop adapter; it does not know the project, database, search-index, or cleanup layout. Uploads canonicalize regular files below those managed roots, enforce byte limits, hash with streaming reads, and clear unavailable local references rather than publishing machine paths. Without a password the object identity is the plaintext SHA-256. With a password it is `HMAC-SHA256(session_key, plaintext_sha256)`, preserving same-scope/password dedup without exposing the raw hash or reusing keys across password changes. Encrypted resources use the `CLPSYNC1` v1 resource kind without compression: a 20-byte header plus one 16-byte AES-256-GCM tag per non-empty fixed 1 MiB plaintext chunk. Encryption/decryption uses temporary files and one-chunk memory; nonce/AAD bind the canonical key, header and chunk index, and traffic counters use stored ciphertext bytes. Preview images are derived local state: storage export and v1 packs clear `preview_path` and every `previewPath` metadata key and never upload a preview object. Normal snapshot/segment/checkpoint pull only registers remote references and leaves local resource fields absent; no resource `GET` occurs until `materialize_clipboard_item` is invoked for an operation that needs a local path. Materialization verifies a matching existing local path first, coalesces concurrent downloads by remote scope/object key, streams to a bounded ciphertext temporary file, authenticates/decrypts to a plaintext temporary file when needed, verifies the canonical keyed digest, and atomically renames only verified content. It writes all paths for one record back in one changelog-suppressed SQLite transaction while retaining the canonical references. A single-file record keeps `text_content = NULL`; ordered path JSON is only used for multi-file records. An empty ordered-path array is treated as no portable list, so the record falls back to its `resource_path` instead of dropping the file resource. Image completion is queued to the local thumbnail worker so previews are rebuilt without sync traffic.

Resource reference checking is opt-in per sync run (`sync.resourceGcMode`, unchanged `off`/`referenceScan`/`manifest` values). It runs only after checkpoint pointer read-back verification and scans surviving checkpoints, snapshots and segments. `referenceScan` decodes those packs; `manifest` reads create-only `v1/resource-refs/<generation>-<checkpoint-sha>.json` sidecars, falling back to pack decoding when absent or invalid. **All v1 resource bodies are retained**, including old unreferenced objects: concurrent HEAD reuse followed by publication cannot be fenced against unconditional deletion in this protocol. Settings explain this space-reclamation limit. Sidecars remain additive and outside the frozen wire layout; only an absent checkpoint's sidecar below the verified head generation is deleted. Invalid keys, partial packs and scan failures still abort reference checking. Body reclamation must wait for an explicit publication/deletion protocol.

### Sync wire-format evolution rules

The only wire namespace is `v1/`, and every object has the `CLPSYNC1` magic plus format version `1`. `crates/clipboard-sync/src/v1/wire/` is authoritative for the protocol-owned (`types.rs` DTOs, `crypto.rs` envelope, `packs.rs` chunked packs) `SyncItem`/`SyncItemKind` DTOs, `DeviceHead`, `Segment`, checkpoint records, mutation batches, the compressed envelope, size limits, and exact bincode consumption. `src/sync/v1/mod.rs` is the application adapter between those DTOs and the desktop `ClipboardItem`/`ClipboardKind`; a byte-for-byte compatibility test locks the original v1 positional layout.

- There is one canonical layout per object kind and no reader fallback chain.
- The decoder rejects unknown flags, wrong kinds/versions, trailing bytes, oversized stored or expanded payloads, authentication failure, and malformed identifiers.
- Because bincode is positional, an incompatible protocol DTO change requires an intentional new protocol namespace; application-domain fields may evolve independently only through explicit adapter logic that leaves the v1 DTO layout unchanged. Do not silently reinterpret v1 objects or add historical-layout decoders.
- Snapshot/checkpoint v1 objects use one authenticated internal chunk stream: a fixed-int identity header plus deterministic mutation batches (target 2,048 records, 16 MiB decoded chunk target, with a lone record allowed up to the global 1 GiB uncompressed limit), each independently bincode+zstd encoded and optionally AES-256-GCM authenticated. They are written/read through temporary files with one S3 PUT/GET, while segment and pointer objects retain the small single-envelope layout. Applying all chunks and the final cursor/checkpoint marker remains one SQLite transaction, so any late failure rolls back every earlier chunk.
- Re-run the v1 wire round-trip, corruption, wrong-password, retry-determinism, and size-bound tests for every wire change.

## Tauri command contract

`mark_self_triggered(text)` and `mark_self_triggered_image(resourcePath?,
contentHash?)` return `string[]` opaque registration receipts. Their matching
`unmark_self_triggered` / `unmark_self_triggered_image` commands accept only
`{registrations: string[]}` and roll back those attempts, never all hashes for
the supplied content. Identical overlapping writes retain independent ownership;
image rollback does not read the resource again. A failed registration provides
no receipt and must not trigger cleanup. UUID receipts are process-local and
expire with the existing five-second markers; no schema/config/wire field changes.

OCR configuration application (`set_ocr_config`, `restart_ocr_engine`, and post-install activation) shares the manager's operation mutex across clones. Partial updates resolve against the latest preceding applied configuration, and save/restart stay in one operation. Engine probing and worker joins do not hold `Mutex<ConfigStore>`; a save failure leaves the old configuration and worker unchanged and releases the operation gate. `OcrConfig.idleReleaseSecs` (serde default 600) participates in the same partial-update flow: `OcrConfigUpdate.idleReleaseSecs` is optional, `ResolvedOcrSettings` carries it to `PpOcrEngine::new` through the restart path, and `OcrConfigResponse.idleReleaseSecs` echoes the normalized value. The store getter `ocr_idle_release_secs` normalizes unknown values to 600 and accepts exactly `0 / 30 / 60 / 180 / 300 / 600 / u64::MAX` (never); the engine threshold is `u32`, so `lib.rs` and `commands/ocr.rs` map `u64::MAX` through `u32::try_from(...).unwrap_or(OCR_IDLE_RELEASE_NEVER)`.

Commands are registered in `src-tauri/src/lib.rs` with `tauri::generate_handler!`. Frontend wrappers live primarily under `src/lib/services/`.

`scripts/ipc-contract.test.mjs` scans frontend literal `invoke`/`invokeTauri`/`invokeTauriRequired` call sites and asserts every command name appears in `generate_handler!` (using the last path segment for qualified handlers). Keep command names as string literals at call sites so the check can see them; the dynamic wrapper helpers themselves are exempt. The test runs as part of `npm run test` in CI and `npm run verify`.

`read_clipboard_text` (registered in `lib.rs`, returns `Option<String>`, no arguments) exposes the active `platform::platform()` adapter's clipboard text read so the editor context menu can Paste without depending on the WebView granting `navigator.clipboard.readText`. It only reads; unlike the copy paths it writes nothing and registers no self-trigger. `services/clipboard.ts::readClipboardText()` wraps it (empty string when the clipboard holds no text) and falls back to `navigator.clipboard.readText()` outside Tauri.

`write_clipboard_text` (registered in `lib.rs`, takes `{text}`, returns `Result<(), String>`) writes through the same platform adapter, which attaches the native self-trigger marker before touching the system clipboard. Desktop text writes use it because the WebView's `navigator.clipboard.writeText` rejects with `NotAllowedError` once the window is hidden — the bulk-paste flow hides the window after each delivered item and still has to stage the next one. The browser preview keeps the `navigator.clipboard.writeText` fallback; the browser preview keeps the same fallback for HTML.

`write_clipboard_html` (registered in `lib.rs`, takes `{html, plainText, rtf}`, returns `Result<(), String>`) stages a rich-text payload through the platform adapter on Windows: CF_HTML from `html`, the plain-text form as `CF_UNICODETEXT`, the optional RTF form, and the native self-trigger marker derived from the plain text — the same marker the text writer attaches, so the monitor suppresses the staged write without any hash-receipt round-trip. Windows desktop format writes (paste "format" mode, bulk paste) use it because `navigator.clipboard.write` rejects with `NotAllowedError` once the window is hidden; macOS/Linux adapters return the unsupported-platform error and `writeClipboardHtml` falls back to `navigator.clipboard.write` (as does the browser preview). The image writer still uses the `mark_self_triggered_image` hash-receipt commands.

`get_os_locale` (registered in `lib.rs`, returns `Option<String>`, no arguments) reports the OS UI locale name (`zh-CN`, `en-US`, …) through `platform::os_locale_name()`: Windows uses `GetUserDefaultLocaleName`, macOS uses `CFLocaleCopyCurrentLocale`/`CFLocaleGetIdentifier` (`platform/macos/locale.rs`), and Linux parses `LC_ALL`/`LC_MESSAGES`/`LANG` in shell precedence order. It exists because the webview can only report `navigator.language`, which follows the Chromium accepted-language list instead of the OS display language — a Chinese Windows with an English preferred-language list opened `language: "system"` in English. The name is passed through raw; the supported-language mapping is one pure rule in `i18n/index.ts::localeFromName` shared with the webview fallback. `src/routes/+layout.ts` awaits `loadOsLocale()` next to `generalSettings.initialize()` and re-resolves a `system` language before the first paint, so a corrected locale never flashes. `null` (outside Tauri or a failed platform call) keeps the previous `navigator.language` behavior. The Windows path runs locally (unit-tested); the macOS and Linux halves are `#[cfg(target_os)]`-gated and unverifiable on a Windows host, so the matching CI job is their only gate — see `docs/PITFALLS.md`.

`get_startup_status`, `dismiss_startup_recovery_notice`, and `open_startup_directory` are registered in `lib.rs` and backed by managed `StartupStatusState` (`commands/startup.rs`). `StartupStatus` uses camelCase fields `{state, dismissed, recovery, failure, paths}`; states and reasons are kebab-case (`ok`, `recovered`, `schema-reset`, `failed`; recovery causes `database-corrupt`, `database-missing`, `schema-reset`; backup generation `latest`/`previous`; failure reasons `recovery-unavailable`, `recovery-failed`, `unsupported-schema`, `migration-failed`, `integrity-check-failed`, `database-open-failed`, `storage-preparation-failed`, `unknown`). `recovery` carries backend paths `restoredFrom`, `oldDatabasePath`, `quarantinedSearchIndex` and `backupGeneration`; `failure` carries only `reason`; `paths` carries `databasePath`, `dataDirectory`, `quarantineDirectory`, and `logsDirectory`; when storage-path preparation fails before `StoragePaths` exists, only `logsDirectory` is populated and the other fields are null. Raw SQLite/filesystem error text is never sent: details stay in the log. `dismiss_startup_recovery_notice` returns the updated snapshot, and `open_startup_directory` accepts only `{target: "data" | "quarantine" | "logs"}` and opens a backend-owned directory. `services/startup-status.ts` wraps these commands; the root `load()` awaits `initializeStartupStatus()` before rendering.

`hide_main_window_command` and `show_main_window_command` take no arguments and return `Result<(), String>`. They resolve the `main` window and route through `platform::hide_main_window` / `platform::restore_main_window`, which own the native show/hide path. Show is synchronous: the window appears on its last painted WebView2 surface, because WebView2 cannot render while its host window is hidden and a suspend/resume cycle would repaint the surface after the window is already visible. `services/window-control.ts` is the required frontend boundary for main-window visibility; a direct `getCurrentWindow().hide()` or `WebviewWindow.show()` bypasses the helper. Browser preview has no fallback for these commands because there is no main-window lifecycle outside Tauri.

For each command change:

1. preserve or intentionally update the registered name;
2. align Rust parameter names/types with the frontend invoke object;
3. keep serialized field casing consistent;
4. use `Result<T, String>` for fallible commands so frontend failures are explicit;
5. update wrapper/caller error and null semantics;
6. add or adjust focused tests;
7. update the focused reference rather than copying a full command list here.

`materialize_clipboard_item(id)` returns the refreshed camelCase `PersistedClipboardItem`. It is a local-cache mutation: it must not advance `(modified_at_ms, sync_writer_device_id)` or create a sync outbox row, and any stale/missing reference causes the whole path write-back to remain unchanged. The command is async and runs its S3 download on `tauri::async_runtime::spawn_blocking` with an injected `AppHandle` (the same pattern as `import_from_file`), so the frontend call arguments are unchanged.

`set_sync_config` keeps its existing invoke payload/result but runs on the blocking
pool. A connection replacement first caches old-scope media with task/privacy
cancellation; retained Off settings remain a source during incremental edits.
The config mutex is released during preparation and the previous `SyncConfig`
snapshot is compared at commit. Failure, cancellation or conflict does not replace
the saved target. Local cache writes preserve replicated versions/outbox and emit
desktop invalidation even when preparation fails after a partial cache fill.

`save_clipboard_item_file(id, dst)` is the constrained "Save As" primitive. The webview passes only the item id and a user-chosen absolute destination; the backend resolves the source from the stored record and requires it to live under an owned image/file root, so it cannot copy an arbitrary path. The former unrestricted `copy_file_to(src, dst)` was removed and must not be reintroduced. The command is async and runs the file copy on `tauri::async_runtime::spawn_blocking`, so arbitrarily large transfers never occupy the window event loop.

Existing destinations canonically equal to the source succeed without rewriting
it. Other saves copy to a sibling temporary file, flush, then atomically replace
the destination entry. This preserves a hard-linked source and an existing
destination on failure; replacing a destination symlink replaces its entry.
The source/id/absolute-destination IPC contract is unchanged.
The shared atomic-store helper exclusively reserves the sibling stage before its
writer callback; an occupied staging path fails without writing or removing that
entry. The callback opens the reserved empty file with its own write permissions; saves
stream bytes from read-only sources without changing the source permissions.

The CLI `paste` command and the local API `POST /paste` are manual text-ingestion paths that write to the database directly instead of going through the clipboard-worker pipeline, so they enforce the capture privacy rules themselves through `CaptureState::reject_manual_text`: a paused capture, a text above `max_text_capture_bytes`, or a sensitive-pattern match refuses the write (HTTP status 403, or 413 for the size ceiling). Every production entry point must pass the live `CaptureState` — the in-app command and the API server take it from managed state, and the standalone CLI process rebuilds it from the persisted configuration; `None` is only for in-memory test harnesses.

`duplicate_clipboard_item(id)` creates a metadata-only second row that still shares the source's `resource_path`/`preview_path`. Both `id` and `content_hash` are namespaced with a random UUID suffix so `UNIQUE (kind, content_hash)` admits the copy and two rapid duplicates never collapse into one upsert.

`update_clipboard_text` keeps its IPC arguments. The result is now
`{ saved: boolean, merged?: { survivorId, mergedId } }` (older boolean callers
are tolerated: `true !== false`, so the legacy "record not found" check still
rejects missing records for both shapes). The internal
`TextItemUpdate.custom_title: Option<bool>` owns only the `customTitle` metadata
key; a single UPDATE merges it into current stored metadata while replacing the
textual payload. `TextItemUpdate` also carries optional `html_content`/`rtf_content`
snapshots: `None` preserves the stored rich fragment via `COALESCE`, while `Some`
replaces it in the same UPDATE under the same byte-limit validation. Plain-text
edits keep format-paste content — an unchanged body preserves the original
snapshot, and a changed body rebuilds simple HTML/RTF only for formats already
present (`editor.rs::edited_rich_content`; see `backend-architecture.md`). Editing must retain later tag/code-language changes and removals,
keeping metadata and `item_tags` consistent. A hash collision with another
record no longer rejects the edit: the command folds the edited row into the
existing record — `Database::merge_text_item` soft-deletes the edited row and
stamps the survivor's `last_used_at_ms` in one immediate transaction. The
favorite flag transfers to the survivor (`MAX(old, new)`, mirroring the capture
upsert), so merging never strands favorite protection on the recycled row; the
survivor may sit in the recycle bin (the unique key covers soft-deleted rows)
and is then restored, matching the capture-dedup resurrection rule. The command
broadcasts `removedIds` for the edited row plus `restoredIds` when the survivor
was recycled, then a content-changed read-back for the survivor, and returns
`merged` so the frontend drops the edited card, promotes the survivor and shows
the localized merge toast. None preserves metadata; a supplied flag is a JSON
boolean and normalizes malformed/non-object metadata to an object.

`rename_item` keeps its IPC contract and returns the actual committed current row.
Rename persistence reads the active row in an immediate transaction, writes only
title/resource/preview/file-list/metadata fields, and preserves later independent
changes. Text/link renames merge `customTitle` into current metadata. A deleted row
returns an error; a copied media source whose kind/path/hash changed is rejected
without replacing that newer row. Copy I/O occurs before this short transaction;
a complete rejected copy remains unreferenced for normal orphan cleanup.

`save_clipboard_item_as_new(id, newTitle, newTextContent)` is the atomic text/link "Save as new" path (formerly frontend `duplicate_clipboard_item` + `update_clipboard_text`). It validates non-empty text and text/link kind in one command, clears stale `html_content`/`rtf_content`, and when the proposed content hash already exists (including unchanged text saved beside its source) stores `{hash}-{uuid}` instead of failing the unique constraint. Failure cannot leave a half-created duplicate.

Distinct persistence uses `Database::save_item_as_new`: collision checks, UUID
hash namespacing, insertion and derived tags share one `BEGIN IMMEDIATE`
transaction. A concurrent capture between command preparation and persistence
must retain its own row, metadata and recycle-bin state. The returned item/ID
is the row actually inserted; fresh content keeps its canonical hash. Ordinary
`save_item` still deduplicates. A failed row/tag write rolls back the new row and
outboxes; the supplied distinct ID is never replaced by a competing record's ID.

The command-level resource guard begins before reading the source. An inherited
icon must survive concurrent source deletion and orphan cleanup until the new
reference commits. Failed saves release protection without retaining orphan icons.

`copy_clipboard_item_files(id)` makes the primary copy action on an image/file record copy the source file itself — on Windows the backend writes a `CF_HDROP` payload (DROPFILES header + UTF-16LE path list in a moveable `bytes` allocation) so pasting in a file manager copies the referenced files, plus a best-effort `CF_UNICODETEXT` of the joined paths (a text-stage failure after the `CF_HDROP` is placed keeps the files on the clipboard and reports success instead of leaving a half-cleared clipboard paired with an error) and the private self-trigger marker. The webview passes only the item id; the backend resolves the paths from the stored record (image → stored png; file → per-file `originalPath` when its bytes match the captured snapshot so the paste keeps the original name, else the `storagePath`/legacy `path` managed copy, falling back to the record's resource path) and requires each to be an existing file (or a directory for file-kind captures). When a managed copy's own original is missing or changed, the backend consults the most recent non-deleted file record sharing that same `storagePath` (`latest_file_record_referencing_storage`, JSON1) and reuses its `originalPath` only after checking that its bytes match the captured snapshot, so the pasted copy keeps the name from the last time the user copied that content (e.g. after a rename/move). Pass-through files that exceed the copy-size limit keep their original absolute location outside the managed roots and are accepted because the paths originate from the record, never from the webview — this does not reintroduce the unrestricted `copy_file_to` primitive.

Both `copy_clipboard_item(id)` and `copy_clipboard_item_files(id)` run on the
blocking pool with backend-injected AppHandle; frontend arguments and result/error
tags remain unchanged. Original selection uses per-file `contentHash` only when
it is a valid SHA-256 matching the canonical content-addressed managed filename.
Only the original body is hashed, bounded to opened-file size plus one byte;
legacy/mismatched paths still compare both bodies. Inherited originals use the
requesting record's digest. This trusts published managed bytes between capture
or sync integrity checks; it is not a per-copy managed-body integrity scan.
Both commands reject with the tagged `CopyError` payload. A missing record whose
id is in the bounded `CleanedHistoryIds` registry (populated by automatic and
manual cleanup) reports `{kind: "cleaned", message}` instead of `{kind: "not-found"}`;
`was_clipboard_item_cleaned(id)` exposes the same check to frontend hydration and
materialization paths. `CopyError::NotFound` keeps the `item not found: {id}`
Display text so CLI/API 404 mapping is unchanged.

A pack apply folds the decoded iterator one batch at a time (`Database::fold_decoded_batches`) inside the write transaction, so peak residency is one 16 MiB chunk rather than the whole pack (whose ceiling is the 1 GiB global uncompressed limit). The deliberate trade is that decompression of the already-downloaded local pack file runs while the transaction is open: a longer write lock stalls concurrent capture writes, whereas materialising the pack risks the OOM killer on a low-memory machine. A decode failure propagates and drops the transaction, so nothing partial is committed. A regression test asserts the laziness directly with a drop-instrumented payload.

The declared chunk size is checked against the bytes actually on disk, not only against the protocol limit. `LargePackReader` records the file length once in `open` and the running `consumed_bytes`, and `next` rejects a chunk whose `stored_size` exceeds the remaining bytes before allocating anything. Without that check the size comparisons alone were allocable on their own: a lone record may declare up to the 1 GiB global uncompressed limit, so a ~100-byte unencrypted pack passed every one of them and then made `vec![0u8; stored_size]` zero-fill a gigabyte before `read_exact` reported the truncation (0.24 s per read versus 0.00 s with the check). Nothing authenticates an unencrypted pack header, so the declared sizes are attacker-controlled. The decompression buffer likewise reserves a packed chunk's worth rather than the declared `raw_size`, so a crafted header cannot demand address space before a byte has been verified. Note the residual: a valid high-ratio zstd frame can still expand to the declared 1 GiB, which is the designed protocol ceiling, not a validation gap.

The pack chunk budget is bounded on both sides. The reader accepts `stored_size <= raw_limit + NONCE_LEN + AUTH_TAG_LEN`, so the encoder enforces the same bound (`encode_pack_chunk`) instead of checking only the uncompressed size, and the engine routes a batch into a single chunk only when its uncompressed size fits `large_pack_chunk_raw_budget_bytes()` (`PACK_CHUNK_MAX_UNCOMPRESSED_BYTES` minus `PACK_CHUNK_FRAMING_HEADROOM_BYTES`). zstd framing costs ~393 bytes at the 16 MiB target, verified by a test that measures it, so the headroom is a measured constant rather than an estimate. A batch that still overruns is refused with an explicit incompressibility error so the caller splits it.

The in-memory S3 object ceiling is `clipboard_sync::s3::MAX_IN_MEMORY_PROTOCOL_OBJECT_BYTES` (256 MiB). Only device heads, the checkpoint pointer, and peer segments take the in-memory read path, and `put_s3_object` refuses locally to publish anything above the ceiling so a conforming publisher can never leave an object that this protocol version's readers would reject. `get_s3_object` applies the same constant as the body limit and derives its transfer timeout from it, so the documented budget and the enforced budget cannot drift apart. Snapshots, checkpoints, and resources stream to a file with a caller-supplied limit and are unaffected. ListObjectsV2 response bodies are separately capped (`MAX_S3_LIST_BODY_BYTES`, 8 MiB).

Every S3 request is issued through `s3::send_with_retry`, which allows four attempts with exponential backoff and retries only 429/500/502/503/504 and the transport errors `is_timeout`/`is_connect`/`is_request`; 412 (modelled as `PreconditionFailed`), 403, 404, and 501/505 are returned to the caller on the first response, and a `Retry-After` delta-seconds hint overrides the backoff up to a 4 s cap (an HTTP-date hint is ignored). The retry covers the request/response exchange only, never a partially applied body: each streaming attempt re-opens its source in the builder closure, the streaming download creates its destination only after a response, and the in-memory upload hashes before signing and re-sends through a `SharedBuffer` over one `Arc` rather than copying a payload that can reach 256 MiB.

A direct `invoke` in a component is still a public cross-layer contract and receives the same audit.

### Local API credential

The loopback API credential remains plaintext in `conf/api.token` for local
scripts. On Windows, load/write tightens its complete DACL to one current-process
user SID grant with parent inheritance disabled. Read-side tightening changes
permissions only, retaining token bytes and the existing owner; it remains
best-effort with logged failures. New credential files receive a protected DACL
in `CreateFileW`. Rewrites use `OPEN_ALWAYS`, tighten the opened handle via
`SetSecurityInfo`, and only then truncate/write. Permission/open failures stop
before truncation; later write errors retain the existing non-atomic behavior.
A new empty file may remain for retry. The canonical
parent preserves verbatim long paths. A filesystem unable to establish a DACL can
reject Windows token creation/rewriting. Unix mode handling is unchanged.

The token file is the durable credential; the running listener reads a shared
`RwLock<Arc<String>>` slot on every request. `reset_local_api_token` generates a
fresh token, writes it through the same `write_api_token` path, and updates the
slot only after the write succeeds — a failed rewrite leaves both the file and
the live credential unchanged. `set_local_api_enabled` persists
`general.localApiEnabled` before starting/stopping the listener and rolls the
persisted flag back when the transition fails. `get_local_api_settings`,
`set_local_api_enabled`, and `reset_local_api_token` are registered Tauri commands
returning `{enabled, running, port, token}` (camelCase). `localApiEnabled` is an
explicit typed `GeneralConfig` field defaulting to `true`; legacy configs without
it load as enabled.

### Bincode decode allocation bounds

Metadata bincode decoding uses verified raw input length to limit container
reservations before a truncated String/Vec can allocate from its untrusted count.
The configured limit is the next power of two above 32 times that length, with
a 64 KiB floor and the existing 1 GiB ceiling; expansion allows for Rust DTO
representation and varint read accounting. Envelope/chunk/header paths share
this helper, including fixed-integer pack headers. Decompression length must
first agree with the authenticated/validated envelope or chunk; compressed
length is not a decode allocation budget. This preserves wire layout, metadata
writer limits and the separate binary-resource limits. Large valid inputs can
still use substantial memory; dense-record and highly compressed plaintext/
encrypted round trips are covered by focused UTs.

### Memory diagnostics

`get_memory_diagnostics` returns camelCase `MemoryDiagnostics` with the current process,
the descendant process group, system memory, and OCR model readiness. Each `MemoryProcess`
carries resident working set, private commit, private resident working set when the platform
can safely expose it, and virtual bytes; unavailable probes are `null` rather than zero.
`processGroup.privateWorkingSetBytes` is the primary whole-app resident metric: it sums the
private resident values that were available, and is `null` only when no process in the group
provided one. `processGroup.workingSetBytes` remains a diagnostic total and includes shared
pages, so summing it across WebView2 child processes can count the same pages more than once.
`ocr.modelInstalled` is an install-state fact only — every file of the configured model variant
is present on disk. It is deliberately not an engine-readiness flag: a configured PP-OCR
variant without its files cannot run, so the statistics panel reports "no engine selected"
instead of the configured engine id, and an external engine is reported without a PP-OCR
variant. `ocr.installedVariants` lists the variants that pass the same install check.

## Sync target publication reset

After a successful rotation tombstone write, late cancellation must not bypass
the bounded local config commit/retry loop. Save the usable new prefix/password
before honoring cancellation again at the old-object cleanup boundary. Persistent
commit failure retains explicit recovery guidance; cancelled cleanup leaves old
objects intact.

The sync outbox is shared locally across targets. `set_sync_config` delegates
publication reset and persistence to `commands/sync::persist_sync_config`. Enabling
a valid S3 target after Off or switching between different stable target identities
resets the destination publication state so its next run republishes complete local
state, including edits already acknowledged at another target. A cached namespace
descriptor selects the actual publication scope (including legacy bindings);
without a cache, the stable settings identity is used. Re-saving the same active
target preserves its epoch and initialized state. No config, IPC or wire fields
change; config-save failure can leave a reset publication state for safe retry.

## Event contract

Namespace rotation uses the Sync background-operation slot. Its registered child
token governs transport, engine and explicit cancellation checks; the privacy
parent is not a substitute for task cancellation. `run_rotation_operation` finishes
the slot with the rotation result, preserving success/cancelled/failed status.
Its strong privacy registration stays alive through the run and finish because
the policy registry holds only a weak Arc; the task child is not its lifetime owner.

Long operations use polling rather than payload-bearing events:
`get_background_operation(kind)` returns null or
`{id, kind, status, phase, completed, total}`; `cancel_background_operation(kind, id)`
returns whether the matching active run accepted cancellation.
Kinds are `tags|backup|sync`; statuses are
`running|cancelling|succeeded|failed|cancelled`. Phases are
`preparing|scanning|applying|creating|validating|restoring|transferring|discovering|uploading|downloading|compacting`.
Counts are rows or current-transfer bytes; unknown totals are null. The registry retains
only the latest run per kind and no clipboard content. Cancellation is cooperative;
a successfully committed operation can win a late cancellation race.

`clipboard-open-detail` is a frontend-only event targeted at the `main` window by the float panel's `detail` action. Its payload is the typed `ClipboardItem` view record, allowing the main route to open an item outside its loaded pages or active filter without inserting it into history. The main route prefers its existing record when loaded and otherwise registers the payload only in the detail view; both paths reuse `openDetail` and its guarded media materialization. The sender shows/focuses the main window and never invokes copy or paste. The listener is unregistered on route teardown.

| Event                           | Producer                                                                                                                                                                                                                                                                                                    | Consumer/purpose                                                                                                                                                                     |
| ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `clipboard-item-added`          | capture/write backend (capture, duplicate, save-as-new); capture applies auto-tags before emitting and rereads the canonical row                                                                                                                                                                            | main route inserts or replaces the saved record; settings window refreshes storage stats                                                                                             |
| `clipboard-items-changed`       | item-level mutators (favorite, tags, inline text edit, file rename, soft delete, restore, permanent delete, and the batch forms)                                                                                                                                                                            | main route and float panel fold the change into their own item stores                                                                                                                |
| `clipboard-history-invalidated` | destructive storage-kind operation; file import (`import_from_file`); v1 remote apply (`sync_now`); scheduled/manual history cleanup (`CleanupWorker`, `enforce_history_cleanup` — payload `{deletedIds}` of hard-deleted ids)                                                                              | main route removes IDs and resets affected pagination/search state; settings window refreshes storage stats                                                                          |
| `general-settings-changed`      | authoritative config save                                                                                                                                                                                                                                                                                   | settings stores in other WebviewWindows; tray menu rebuilds for language changes                                                                                                     |
| `keyboard-config-changed`       | successful `configure_keyboard_shortcuts`, `delete_keyboard_action` or `reset_keyboard_config` (full `KeyboardConfig` payload)                                                                                                                                                                              | main route replaces its binding table (toolbar tab hints, keydown decision table) without waiting for window focus                                                                   |
| `hotkey-registration-failed`    | hotkey refresh/startup reconciliation or non-Windows `native_hotkeys.rs`; emitted once per deduped `HotkeyRegistrationFailure` (`{action, error, fallback?, restoredShortcuts?}`) and replaces/upserts into `HotkeyRegistrationStatus`                                                                      | main route and settings panel upsert the persistent hotkey notice; never cleared by `keyboard-config-changed`                                                                        |
| `hotkey-registration-cleared`   | `dismiss_hotkey_registration_failures` or a later rebuild with no failures (null payload)                                                                                                                                                                                                                   | main route and settings panel clear the persistent hotkey notice                                                                                                                     |
| `source-mapping-rules-changed`  | successful `set_source_mapping_rules` persistence (null payload)                                                                                                                                                                                                                                            | source-mapping caches in every window re-read the latest rules                                                                                                                       |
| `export-config-changed`         | successful `set_export_config` save, or `record_auto_backup_result` after a scheduled/manual auto-backup run finishes or fails (empty payload; emit failures logged)                                                                                                                                        | settings `AutoBackupPanel` re-reads `get_export_config` for last/next run status without discarding unsaved field drafts                                                             |
| `sync-run-finished`             | `run_sync_cancellable` after every manual or automatic run, including failures and cancellations; payload `SyncRunFinished`: `{status, source, timestampMs, error, ...camelCase SyncRunResult counters}` (`status` `success\|partial\|cancelled\|failed`, `source` `manual\|auto`, `error` diagnostic only) | settings `SyncPanel` updates last-run status/pending/skipped counters and reports automatic-run outcomes; manual-run feedback stays with `handleSyncNow`; malformed payloads ignored |
| `settings-font-changed`         | font panel                                                                                                                                                                                                                                                                                                  | main route live font/display synchronization                                                                                                                                         |
| `window-effect-result`          | main-thread `apply_window_effect_to_main` (settings save, startup, system-theme change)                                                                                                                                                                                                                     | settings window disables the failed effect and surfaces feedback, frontend removes the glass CSS attribute                                                                           |
| `tags-changed`                  | tag management panel, or main-window `TagEditDialog` (rename/delete/color)                                                                                                                                                                                                                                  | main route refreshes tag colors and rewrites item tags/filter; settings tag panel refreshes its list on every received event                                                         |
| `tray-open-settings`            | tray backend                                                                                                                                                                                                                                                                                                | main route opens settings                                                                                                                                                            |
| `onboarding-replay-requested`   | settings General panel "Replay" custom entry (frontend `emit`, empty payload)                                                                                                                                                                                                                               | main route opens the onboarding overlay and shows/focuses itself                                                                                                                     |
| `viewer:open`                   | detail panel                                                                                                                                                                                                                                                                                                | dedicated viewer window                                                                                                                                                              |
| `ppocr-download-progress`       | OCR installer                                                                                                                                                                                                                                                                                               | settings UI download progress                                                                                                                                                        |
| `ocr-config-changed`            | successful `set_ocr_config`, `restart_ocr_engine` or `install_ppocr` apply (empty payload)                                                                                                                                                                                                                  | `DetailOcrTab` refreshes engine availability and the current item's OCR result                                                                                                       |
| `privacy-pause-changed`         | tray pause/timed-pause/skip-next actions, `toggle_privacy_pause`, `pause_privacy_for`, `set_skip_next_capture`, worker one-shot skip consumption and timed-pause expiry; payload `{paused, pauseUntilMs, skipNextCapture}`                                                                                  | main route toolbar recording-status chip/countdown, `SensitiveContentSettingsPanel`, and the tray menu listener refresh from the same runtime snapshot                               |
| `capture-notice`                | capture worker (`commands/capture/worker.rs` + `notice.rs`); `{reason}` payload with optional `sensitiveKind` (`cardNumber`/`apiKey`/`jwt`/`privateKey`/`credential`/`ssn`/`customPattern`) on `sensitiveContent`, de-duplicated per payload and reset after a successful save or armed one-shot skip       | main route shows a dismissible inline reason strip and can open the matching settings section                                                                                        |

`capture-notice` payloads are `{ reason }` with reasons `paused`, `skippedOnce`, `ignoredApp`, `sensitiveContent`, `clipboardUnstable`, `unsupportedContent`, `storageUnavailable`, and `saveFailed`, plus an optional `sensitiveKind` on `sensitiveContent`; they never carry captured text, source app names or raw errors. `skippedOnce` is emitted once per armed "skip next copy" and only after privacy checks and self-trigger detection, so app-initiated writes and empty/unsupported clipboard reads do not spend the armed skip. Windows clipboard open/read failure is reported as `clipboardUnstable` through `ClipboardContents.read_failed` / `ClipboardSnapshot.read_failed` rather than treated as an empty clipboard. The worker de-duplicates consecutive identical payloads, and any successful save resets the emitter so a later skip with the same payload is surfaced again; each armed one-shot skip resets it before emitting so repeated armed skips each show a notice. The main route clears the strip on `clipboard-item-added` or the close button; its Settings action opens `capture_privacy` for privacy skips, `capture` for clipboard/content failures, and `storage_paths` for storage/save failures.

`sync-run-finished` is a frontend contract in `src/lib/services/sync-run.ts`: `parseSyncRunFinished` rejects payloads missing any of the 11 numeric counters or carrying an unknown status/source, and the event never contains clipboard content or credentials. `error`, when present, is the backend diagnostic string only.

`clipboard-items-changed` carries four lists, and the split is forced by the
data model rather than by taste: `deleted` is **not** a column a record carries.
It is which query produced the row (`list_recent` vs `list_deleted`), and the
flag lives in the receiving window's display state. So content changes travel as
read-back records (`items`) and the three membership transitions as ids
(`deletedIds`, `restoredIds`, `removedIds`) — broadcasting a soft delete as "an
updated row" would show a deleted row as still active in the other window.

Replacing an `items` record preserves its current receiver-owned `deleted` flag.
For example, `set_clipboard_item_tags` accepts recycled rows and broadcasts a full
record without membership; its content update must keep the row in the recycle
bin. Explicit `deletedIds`/`restoredIds` take precedence after content replacement.

`usedIds` identifies reused rows; `usageUpdates` carries `{id, lastUsedAtMs}` read back from SQLite without record bodies. Receivers patch timestamps in every loaded view and, when `general.pinCopiedToTop` is enabled, order history by timestamp/id. Search results are refreshed according to their configured rules instead of directly promoted. Disabling immediate promotion does not suppress timestamp persistence or reload-time ordering. Background index commits emit `search-index-changed` after clearing the result cache, so a displayed query refreshes after indexing catches up.

Manual `rebuild_search_index` also emits `search-index-changed` after its final
sorted-cache invalidation on success or error, including an empty rebuild. The
event retains its unit payload; command arguments and summary/error results are
unchanged. A failed rebuild may already have changed the derived index.

`utils/store/item-changes.ts::applyItemsChangedEvent` is the only consumer shape both
windows use: content first, then the flag flips, then removals, then the promotion
of used rows, so a removal always wins — a removed id cannot be pulled back to the
top by the same payload. Applying a window's own event back to itself is a no-op in
effect (the payload equals the optimistic state it already shows), which is why the
mutators do not filter by origin.

Every item-level mutator takes an `AppHandle` and broadcasts on success; without
it the two windows cannot see each other at all, since separate WebviewWindows
are separate JS realms and the frontend cannot reconcile this on its own.

`delete_clipboard_item` (direct deletion when the recycle bin is disabled) emits
`removedIds` only after SQLite commits an actual removal. Missing rows and rejected
favorite deletions do not emit a transition; the command's `id`/boolean IPC shape
is unchanged. The command helper's regression uses an in-memory database and the
shared frontend event-consumer tests cover removal from every loaded view.

## Rejection payloads

Most commands reject with a plain string. `copy_clipboard_item` and
`copy_clipboard_item_files` reject with a tagged object, `{ kind, message }`,
because their failure modes need different reactions from the user.

| kind               | Meaning                                                          | User action                         |
| ------------------ | ---------------------------------------------------------------- | ----------------------------------- |
| `resource-missing` | The record is intact but none of its files exist on disk         | Permanent for that record           |
| `cleaned`          | The missing record was hard-deleted by automatic history cleanup | Informative cleanup hint; refreshed |
| `not-found`        | The record is missing for another reason                         | Generic failure                     |
| `failed`           | Clipboard contention, platform write failure                     | Transient, retry                    |

`resolve_clipboard_file_paths` returns the same type, so the distinction is made
where it is known (the empty-resolution branch) instead of being recovered from
prose on the frontend. `services/clipboard.ts::isFilesCopySourceMissing` and
`isClipboardItemCleaned` are the only readers; both treat a plain string or any
untagged rejection as the generic failure, so a command that has not been
converted keeps working. The copy, path-copy, transform and paste paths map
`cleaned` onto `toast.itemCleaned`; `wasClipboardItemCleaned(id)` also turns a
missing hydration/materialization record into `ClipboardItemCleanedError` when
the backend remembers the id. The `resource-missing` tag maps onto
`toast.copySourceMissing`; every other rejection still shows the path's generic
failure toast (`toast.copyFailed` / `toast.filePasteFailed` / etc.).

`configure_keyboard_shortcuts`, `delete_keyboard_action` and `reset_keyboard_config`
reject with `KeyboardConfigCommandError`:
`{kind: "shortcut-conflict", shortcut, firstAction, secondAction}` for a duplicate
chord, `{kind: "registration-failed", config, failures}` when the OS refused a
global hotkey (the config is the effective rolled-back/fallback config and
`failures` are `HotkeyRegistrationFailure`s), or `{kind: "failed", message}` for
other failures. Conflict fields come from `StorageError::ShortcutConflict`, never
from parsing its English Display text. `services/keyboard.ts` validates those
payloads (`isKeyboardShortcutConflict`, `isKeyboardRegistrationFailure`,
`parseKeyboardRegistrationFailure`); the settings panel translates the sentence
and registry action labels in the current UI locale and applies the effective
config from a `registration-failed` rejection. Unknown custom action identifiers
remain literal. Other save failures show localized retry feedback and retain the
diagnostic in the console. `get_hotkey_registration_failures` returns the current
`HotkeyRegistrationFailure[]` snapshot (also used by the main route on mount to
pick up startup failures) and `dismiss_hotkey_registration_failures` clears it
and emits `hotkey-registration-cleared`.

Event payloads also use camelCase where Rust structs are serialized. Register listeners before fetching state when an update could occur during hydration, and always retain/unregister the returned unlisten function. Producers must not swallow `app.emit` failures silently: log them with `crate::log_event!` (or push a command warning) so a missed UI refresh is diagnosable; do not reintroduce bare `let _ = app.emit(...)` in library code.

## Resource metadata contract

Sync binary resource headers use a 2 GiB plaintext-size ceiling, independent of
the 1 GiB metadata decoding bound. Desktop limits remain 1 KiB–2 GiB; the caller's
configured bound and encrypted stored-size validation still apply before
decryption. Wire fields and encryption are unchanged, but receiving clients with
the earlier 1 GiB resource-header validator need upgrading before larger
encrypted resources are published. Header boundary UTs do not prove a complete
multi-gigabyte S3 transfer.

Resource publication for a file database coordinates Clipboard processes through
`<canonical database path>.resource-writers.lock` and `.resource-generation`.
`Database::begin_resource_write` returns a fallible guard held before resource
lookup/reuse until the row commits. Writers share the first file's OS lock and
increment an eight-byte little-endian counter under a separate exclusive lock.
Cleanup snapshots and rechecks the counter under a short exclusive writer lock
before unlinking; no lock spans a directory scan. An active writer, changed
counter or coordination error defers deletion. Failed guard acquisition must
propagate before resource effects; workers log/skip and capture uses its failure
backoff. These siblings are coordination state, not portable-backup resources;
temporary sync database snapshots remove them along with SQLite sidecars.
Memory databases use only the existing local generation protocol.

Custom roots also retain `.clipboard-resource-root.lock` to coordinate
ownership actions and deletion across projects. Each custom-root unlink takes a
nonblocking exclusive lock and checks the current project/role marker under it.
Revocation/transfer, unavailable locks or invalid markers defer cleanup; previews
use their image root's lock. Claims/revokes use the same lock, and stale revokes
retain foreign markers. Startup eligibility remains required for enabling cleanup.
The lock is never an orphan or rename source, and the marker's v1 bytes are unchanged.
Different databases are additionally covered by the root database registry below; the per-database publication counter alone does not prove cross-database exclusivity.

Marker writes stage to an exclusively created UUID file, flush and atomically
replace the directory entry while holding the root lock. An existing marker's
hard-link/symlink target is not written through; publication failure retains the
old entry and removes staging. Explicit and empty-root claims share this helper,
without changing v1 marker bytes or the ownership command payload.

Uninstall resource deletion uses those marker bytes for custom data-directory
defaults as well as explicit image/file paths. Only unconfigured defaults under
the project root bypass markers. An explicit path equal to the default still
requires ownership. `un.DeleteStorageAt` deletes only resolved image/file roots;
it cannot recursively delete them just because the parent storage path was found.
Data/model/settings options remain independent. The compiled production NSIS UT
retains unmarked/foreign custom defaults and tests owned, mixed, project-default
and explicit-default roots without accessing real data.

`.clipboard-resource-root.databases` is local version-1 coordination JSON
(`version`, sorted `databases`), written atomically under the root lock. Every
StoragePaths initializer registers its canonical database path for image/file
roots, including unmarked/default roots, before returning usable paths. Registration
does not grant marker ownership. Multiple registered database paths disable that
root's orphan deletion; each unlink checks single-database identity under lock
alongside custom ownership, so a new initializer invalidates older scan permission.
Previews use their image-root claim; aliases normalize to one path. Validation
bounds input to 64 KiB/64 identities. Invalid claims reject new initialization and
unavailable claims defer existing cleanup. Registrations are additive and never
pruned/reset by marker actions: migration attempts or retained databases may leave
shared-root reclamation disabled. Fresh independent roots retain normal cleanup.
Migration does not copy these claims or the root lock, and cleanup/rename never
remove/rename either metadata file. No IPC/config/SQLite schema changes are required.

Migration also acquires destination publication through
`Database::begin_resource_write_at` before body copy until rewritten DB references
commit. This uses the same destination-path writer lock/generation as later SQLite
opens, without creating a placeholder DB. Source writer reservations alone cannot
protect a destination cleaner. Both successful and failed copies release this guard;
cleanup snapshots from before the publication remain invalid after it finishes.

`content/resource_metadata.rs` and frontend `ResourceMetadata`/`ResourceFileMetadata` carry schema version, MIME/extension, size, storage/original paths, hashes, image dimensions, and per-file entries. Supported raster image file entries (PNG/JPEG/GIF/WebP/BMP) start with `preview_path` set to the primary stored file and the thumbnail worker replaces it with the generated JPEG preview under `previews/`; unsupported image formats and other files keep `preview_path` null. `preview_path` stays local (not synced). Frontend `imageFilePreviewSrc` displays `previewPath || resourcePath || resourceMetadata.storagePath` and `isImageFilePreview` mirrors Rust `supports_thumbnail_mime`.

- Treat metadata JSON as untrusted/optional at the frontend boundary.
- Managed-body reuse requires exact bytes, not only the expected size. FileStore compares existing content with immutable staging or supplied bytes using bounded buffers, repairs equal-length corruption atomically, and leaves verified identical cache hits untouched.
- Preserve external original paths separately from managed storage paths locally; sync strips them and copy verifies separate original bytes before reuse.
- `rename_item` receives managed `StoragePaths`; physical rename requires a regular, non-symlink file canonically inside an owned image/file root, with any required marker still valid. External originals, directories, unclaimed roots and shared files receive a display-title change only; metadata such as `copied` does not establish ownership.
- The rename helper holds one publication guard across row lookup, copying/flushing the new body and the final path/title save. Old bodies remain for in-flight duplicates/captures; only reference-scanned cleanup may reclaim them. New destinations use `create_new` so concurrent rename conflicts cannot overwrite another file. Copy failure leaves the row unchanged; save failure leaves a complete orphan copy for later cleanup.
- Rewrite only managed paths during data-directory migration.
- Migration rewrites only the known root metadata paths (`resourcePath`,
  `previewPath`, `storagePath`, `originalPath`, `iconPath`), per-file
  `storagePath`/legacy `path`/`originalPath`, direct row paths and file path lists.
  Tags, names, web titles and unknown extension fields remain unchanged even when
  their text begins with the old managed root; tag metadata and `item_tags` must
  stay aligned. External originals outside mapped roots retain their locations.
- Include every path in multi-file reference accounting so cleanup cannot delete active files.
- Resource files are content-hash-named and may be shared by several records (dedup, duplicates). `rename_item` copies the body to a new name only when the record has no other committed references (`resource_reference_count(path, id) == 0`); a shared file keeps its hash name and only the display title changes. The old body is retained for references not yet committed, so a concurrent duplicate stays readable. The count includes direct `resource_path`/`preview_path` references, the non-first files of multi-file records (the ordered `text_content` JSON list), and `resourcePath`/`storagePath`/`originalPath` plus `files[].storagePath`/`originalPath` in `metadata_json`, so cleanup and rename also see records whose only resource reference is metadata. A successful rename also rewrites every exact occurrence of the old path inside `metadata_json` (`resourcePath`/`previewPath`/`storagePath`, per-file `files[].storagePath`) and the multi-file `text_content` list, because the detail panel and multi-file paste read those fields before `resource_path`; skipping them would point the UI at a file that no longer exists.

## Tags

`save_item` commits the main-row upsert and derived tag mirror in one immediate
transaction. `save_items_transactional` uses a savepoint per accepted row so a
caught tag/index failure rolls back that entire row before reporting it skipped;
a rollback/commit failure aborts the batch. A connection mutex alone does not
provide this atomicity. Fault-injection tests cover inserts, existing-row upserts,
partial tags, and a rejected row followed by a successful import.

Tags are stored as an array of strings under `metadata_json.tags` (no dedicated column or schema migration; the `metadata_json` column already exists and defaults to `{}`). `ClipboardRepository::set_tags` reads and writes the row inside one transaction, trims each tag, deduplicates (preserving order), writes the array, or removes the `tags` key entirely when the resulting list is empty; a missing record is a no-op returning `false`. The dedup upsert (`insert_item_row`) merges `metadata_json` with `json_patch(existing, excluded)` rather than replacing it, so a re-captured image/file whose metadata omits `tags` keeps the existing tags instead of silently diverging from `item_tags`.

The command `set_clipboard_item_tags` (`id: String, tags: Vec<String>`) persists a full replacement of the item's tag list and is registered in `lib.rs`. Because tags are folded into the search document content (`search_repository.rs::SearchDocument::from_row` reads `metadata_json.get("tags")`), setting tags invalidates the derived search content for that item. The frontend view type exposes `ClipboardItem.tags?: string[]` (parsed in `toClipboardItem`), and the `persistTags` wrapper in `services/clipboard.ts` invokes the command. A tag click on a card chip or a detail-panel edit calls `persistTags`; the list routes apply an optional `tagFilter` to `filteredItems`.

`ClipboardRepository::add_tags_batch(ids, tags)` backs the batch tagging flow and runs in one `BEGIN IMMEDIATE` transaction. It deduplicates ids, trims/deduplicates input tags, and returns `false` without changes when either list is empty or any requested id is missing or deleted (`deleted = 0` check before updates). Each target row's `metadata_json` is merged through `helpers.rs::metadata_with_added_tags`, preserving existing tags, other metadata keys, and existing casing while appending only new tag strings; `sync_item_tags_from_metadata` keeps the derived `item_tags` index aligned. Rows that already carry every requested tag are left untouched; all rows still commit together and the method returns `true` for a fully valid batch. The `batch_add_tags(ids, tags) -> Result<bool, String>` Tauri command is registered in `lib.rs`; when it returns `true`, the command calls `broadcast_content_changed(&app, &database, &ids)` so `clipboard-items-changed` carries the canonical records to other windows. The frontend wrapper is `persistBatchAddTags`, and the route-level bulk tag action runs through `bulk.svelte.ts::bulkAddTags` with optimistic `item-mutations` patching and rollback. Repository fault-injection tests cover merge/idempotence, empty/missing/deleted inputs without changes, and rollback when a later row fails.

Tag management (settings) is backed by a `tags` registry table (`name TEXT PRIMARY KEY, color TEXT NOT NULL DEFAULT ''`) defined in `schema.rs`. Item membership remains strings under `metadata_json.tags`; the table only carries global presentation metadata. The derived `item_tags` index is the tag-filter/`list_all_tags` source of truth and is kept aligned with `metadata_json.tags`: `set_tags`, `rewrite_item_tags`, and sync's tag replacement write it explicitly, and the generic `insert_item_row` upsert mirrors the stored metadata's `tags` array into it, so a duplicate, import, or recapture cannot carry tags that the index does not know about. `ClipboardRepository::list_all_tags` counts distinct `item_tags` names over active rows and joins each with its registry color. The stored `icon_path` format differs per platform: Windows and Linux keep the bare icon file name, macOS the absolute path inside the managed icons directory. The icon-cache delete command compares the stored references by file name (an absolute reference must still resolve inside the icons directory), so a referenced icon is no longer treated as an orphan on macOS. `rename_tag(old, new)` rewrites every active record's tag array (de-duplicating, preserving order) and migrates the registry color, keeping an existing `new` row's color and only carrying `old`'s color when `new` has no registry row; `delete_tag(name)` removes it from records and deletes the registry row; `set_tag_color(name, color)` upserts the registry, accepting only empty or `#RRGGBB` hex. Each metadata rewrite is one transaction and is picked up by the `clipboard_items` search update trigger. Commands `list_all_tags`, `rename_tag`, `delete_tag`, and `set_tag_color` are registered in `lib.rs`; `TagInfo { name, count, color }` is serde-serialized for IPC. `rename_tag`/`delete_tag` return the number of records changed; `set_tag_color`/`set_clipboard_item_tags` return a boolean.

Tag management runs in the separate settings WebviewWindow, so the tag panel emits the `tags-changed` event (payload `TagsChangedPayload` in `types/clipboard.ts`: `{ renamed?: { old, new }; deleted?: string }`, empty for color-only changes) after every successful rename/delete/color operation. The main-window `TagEditDialog` (opened by right-clicking a tag chip on a card) uses the same commands and emits the same `tags-changed` payload, so both producers share the same reconciliation path. The main route listens and refreshes `tagColors`, rewrites the in-memory `tags` arrays of `items`/`indexedItems`/`detailItem` (deduplicating on rename), and re-points or clears an active `tagFilter` accordingly. The payload cannot distinguish "colors changed" from "nothing changed", so an empty payload is treated as a color change: the main route refreshes `tagColors` for it, which is what makes a color-only change repaint the chips instead of leaving the old accent until the next restart.

## Change checklist

- Trace create/read/update/delete/import/export/migrate/cleanup behavior, not just the happy-path UI.
- Search both snake_case storage/Rust names and camelCase payload/config names.
- Verify old configuration/data defaults and unknown-field preservation.
- Keep self-trigger hash registration and capture-side comparison on the same canonical hashing rules.
- Update `settings-reference.md`, `services.md`, `backend-architecture.md`, or `search-cache-strategy.md` when their contract changes.

### Combined search filters

`search_clipboard_items(query, limit?, offset?, sortRules?, filter?)` accepts the history
filter payload. The cursor is ignored: search retains its sorted-result offset pagination.
Filters constrain candidate selection before the limit and total count. Single-character
and date-only queries use this command even when their records are not loaded in the UI.

### Portable backups

Scratch directories are private before creating records or resource files:
Unix mode 0700; Windows protected single-current-user DACL inherited only by its
descendants. Creation refuses existing entries and propagates security errors.
The shared Windows ACL helper also serves API tokens with their unchanged
NO_INHERITANCE flag. This affects temporary permissions, not archive/schema/IPC
fields or user-selected final output permissions; Unix needs its native gate.

Creation tests the same per-file source that remapping uses: nonempty `storagePath`,
then legacy `path`, otherwise `originalPath`. Remapping normalizes the legacy alias
to `storagePath` and removes `path`, preserving its resource bytes without leaving
an old machine path in the archive/restored metadata. Missing/directory captured bodies are omitted even when
their old originals still exist, keeping the row and other files without replacing
the captured bytes with an edited original. Original-only entries remain supported.
Archive fields, version and restore validation are unchanged.

Portable-backup preview validates rows incrementally and keeps only identities and resource
metadata across rows. Restore still retains all decoded rows for atomic apply. Both enforce
the same record, checksum, count, path and duplicate constraints; changing retention must
not bypass validation of already-present records or the final cancellation boundary.

Portable backups use manifest.json {version:1|2,itemCount,entries:[{name,bytes,sha256}]} plus records.jsonl and resources/*. Version 1 carries no metadata; version 2 adds metadata.jsonl and is required exactly when that file is present. Metadata lines are single-line JSON prefixed `{"clipboardBackupRecord":"` with adjacent `data` (`settings` or `ocr`), implemented in `export/backup/metadata.rs`: one optional `settings` record (`tagColors` `{name,color}` with `#RRGGBB`, `autoTagRules`, `savedSearches`) and zero or more `ocr` records (`itemId`, `engine`, `modelVersion`, `language`, `fullText`, `blocks`, `imageHash`, `createdAtMs`, `completedAtMs`) that must reference a backup image record with matching content hash and unique item ID. `records.jsonl` and `metadata.jsonl` share the 512 MiB record budget but are excluded from preview `resourceCount`/`resourceBytes`; metadata lines are bounded by the 32 MiB row limit and at most `MAX_ITEMS + 1` lines. Preview returns fingerprint, itemCount, duplicateCount, resourceCount and resourceBytes; restore requires the same fingerprint and validates again from an immutable private copy. Bounds: 100,000 records, 32 MiB per JSONL row, 512 MiB total JSONL, 2 GiB per resource, 16 GiB total resources, 16 MiB manifest. Restore retains records in memory within the JSONL input bound; binaries are streamed and temporary disk space can approach twice the archive size. An archived record that names a resource missing from the manifest, an ID conflict, unsafe/duplicate entries, unknown versions and bad checksums reject the operation before local data is changed. A media row with no archivable resource (directory-valued file capture or imported placeholder) is preserved as a resource-less record instead of aborting the whole bundle. Restoring does not load credentials, privacy/sensitive rules, custom CSS, other settings or recycle-bin data. Preview/restore may observe different duplicate counts if local capture proceeds between them.

Portable metadata scope is limited to completed OCR for active image records (`OcrRepository::list_completed_ocr_for_active_images`), tag colors for tags currently used by active records (`ClipboardRepository::list_active_tag_colors`), normalized auto-tag rules (invalid rules skipped with a warning, cap 100) and normalized saved searches (cap 50). `create_backup_with_progress(database, preferences, target, password, progress)` receives a `BackupPreferences` snapshot captured from `ConfigStore` under the config lock before database work; `RestoreOutcome { summary, preferences, restored_ocr_count, restored_tag_color_count }` is returned by `restore_backup_with_progress`/`restore_with_progress`. `Database::restore_backup_transactional_with_progress(entries, ocr_results, tag_colors, progress)` applies items, completed OCR and tag colors in one transaction: OCR attaches to active local image rows by `content_hash` and inserts only when no local OCR row exists, and tag colors insert missing rows or fill only empty local colors (`ON CONFLICT(name) DO UPDATE SET color = excluded.color WHERE tags.color = ''`). The restore command then merges auto-tag rules and saved searches local-first via `ConfigStore::merge_restored_preferences` (updates `CaptureState` compiled rules and emits `general-settings-changed` only on change), calls `enqueue_missing_ocr` when `OcrWorkerManager::engine_available()` is true, and invalidates the search cache/history when imported items or restored OCR changed and `tags-changed` when imported items or tag colors changed.

Encrypted backups reuse the `.clipbackup` extension but are identified by the `CLIPENC2` magic; `inspect_resource_backup({ path })` returns `"zip"` or `"encrypted"` and rejects unknown magic instead of guessing. `create_resource_backup`, `preview_resource_backup` and `restore_resource_backup` accept an optional `password` string: omitted create keeps ZIP (v1 without metadata, v2 with metadata), a non-empty password selects CLIPENC2, and an empty password is rejected instead of silently writing plaintext. ZIP preview/restore ignore any supplied password; encrypted preview/restore require a non-empty password. `export/backup/encrypted.rs` streams resources and records directly to atomic ciphertext output (no plaintext ZIP or records.jsonl spool), appends the same metadata lines after all item records in the semantic record stream (counted in `Final.record_count`/`record_bytes`, items after metadata rejected), validates by copying ciphertext into private scratch, authenticates the whole stream and final counters before preview statistics or restore, and re-scans the same ciphertext for needed resources only. Restored resources are staged in the record role's managed root (`images` for image records, `files` otherwise) and published atomically; rollback or cancellation removes unpublished files. Authentication failures collapse to `wrong password or damaged backup` without password or content; command-side password copies use `Zeroizing` and are not logged. Scratch directories carry the `.clipboard-backup-scratch` marker, and startup cleanup removes only matching directories older than 24 hours. Local SQLite/WAL, Tantivy, managed resources and plaintext restore staging remain unencrypted; see `docs/ENCRYPTED_BACKUP_DESIGN.md`.

### Diagnostic bundles

`export_diagnostic_bundle({ path })` is a desktop-only, user-initiated local export; it rejects in browser preview. The async command runs on the blocking pool and returns camelCase `{ path, byteCount }`. It writes atomically to the user-chosen destination and removes its temporary file on failure. The ZIP manifest uses camelCase `{ bundleVersion: 1, format: "clipboard-diagnostic-bundle", generatedAt, appVersion, automaticUpload: false, redaction, files: [{ name, bytes, sha256, truncated }] }`; entries are `manifest.json`, `runtime.json`, `config-summary.json`, `storage.json`, and optional `logs/clipboard.log`/`logs/clipboard.log.old`. Logs keep only the tail 512 KiB with a truncation prefix and `truncated: true`; missing logs are omitted. Runtime omits executable/install paths. Storage reports counts, sizes, cleanup/ownership flags and index status without item data. Config is an explicit whitelist of enums/counts/booleans with unknown enum values normalized to `other`; clipboard content, credentials, passwords/hashes, tokens, sensitive patterns, custom CSS, tag rules, source mappings and local paths are excluded (the sync summary includes `allowPlaintextUpload` and `lastSyncSkippedResources` only, and the export summary includes `autoBackupEnabled`, `autoBackupIntervalHours`, `autoBackupKeepCount`, `autoBackupDirectoryConfigured`, `autoBackupPasswordConfigured` and `autoBackupLastStatus` (`success|failed|other`) without the folder path, last backup path or last error), and known application paths in logs are replaced with placeholders. Nothing is uploaded or sent automatically.

`clear_all_non_favorite_items` retains its numeric IPC result and emits `clipboard-items-changed` after commit. With the recycle bin enabled (`general.useRecycleBin`) the repository soft-deletes active non-favorites in the same `UPDATE ... RETURNING` transaction and emits `deletedIds`; with it disabled the rows are permanently removed and the payload uses `removedIds`. Favorites and rows already in the recycle bin are excluded; empty or failed clears emit nothing. `empty_recycle_bin` returns the deleted count and emits `removedIds` from one commit that removes every `deleted = 1` row, including recycled favorites. Both commands, plus `permanently_delete_storage_kind`, clear the system clipboard when it still matches one of the removed records through `platform::PlatformClipboard::clear_clipboard_if_sequence` (matching logic in `commands/clipboard/operations/clipboard_clear.rs`); single-item deletes, soft deletes and scheduled expiry cleanup do not touch the system clipboard. This keeps all windows consistent without a separate pre-delete snapshot.

### System clipboard clear contract

`platform::PlatformClipboard` exposes `clear_clipboard()` (default: unsupported error) and `clear_clipboard_if_sequence(expected_sequence)` (default: verifies `read_clipboard_sequence() == Some(expected_sequence)`, calls `clear_clipboard()` and returns whether it cleared). Windows overrides both in `platform/windows/clear.rs`: it opens the clipboard with `open_clipboard_with_retry`, checks the current sequence and calls `EmptyClipboard()` under the same clipboard guard so a newer copy cannot be wiped by a stale deadline, then closes the clipboard via the existing guard. Other platforms keep the unsupported default; the auto-clear worker stays inert there and the settings control is disabled.

`commands/clipboard/operations/clipboard_clear.rs::clipboard_snapshot_hashes` derives the candidate content hashes from a snapshot using the capture priority (image, then files, then text): images are normalized and hashed like media writes, files use the canonical file-capture hash, and text/link use `commands/capture/capture_text.rs::text_capture_identity` (`link` for standalone links, otherwise `text`) plus the content hash. `clear_clipboard_if_matches(platform, hashes, text_limit)` returns false for an empty hash set or a platform without a native sequence, reads a consistent snapshot with retries, refuses `read_failed` or a sequence that moved during the read, clears only when a candidate hash matches, and logs rather than propagates clear errors.

### Imported resource metadata validation and legacy references

`content/resource_metadata.rs::validate_metadata_json` validates an optional JSON object/null, string/null root paths and object-only `files` arrays with string/null path fields. JSON import validates before path sanitization and reports invalid rows; transactional import/restore and incoming sync mutation apply use the same validator. Sync failure rolls back rows and cursor together. Unknown non-path extension fields are retained; no schema/IPC change is needed.

Cleanup and resource reference counts decode metadata row by row in Rust, avoiding SQLite JSON extraction of raw string slots. Valid shapes include the legacy per-file `path` alias. Already-stored structurally invalid but parseable JSON retains all nonempty string leaves as possible resource references, including recycled records. This conservative recovery can retain extra files, never removes stored metadata, and does not infer unknown strings are safely discardable. Unparseable JSON returns an error and defers deletion/reference-based rename; repair requires an explicit reviewed correction of that record. The ancillary latest-file lookup guards JSON input and object-slot extraction. Native/real SQLite tests cover orphan reclamation beside a retained malformed shared reference.

### Batch paste target lease

`commands/config/paste_batch.rs` owns one process-local opaque UUID lease. `begin_paste_batch` consumes the remembered target once, rejects a concurrent live batch and returns null without a valid external target. `validate_paste_batch({token})` guards staging; `paste_to_previous_application({batchToken?})` reuses that lease, while omitted tokens retain single-item take-once behavior and reject overlap with an active batch. `end_paste_batch({token})` releases only the matching lease. No config/schema change is needed. Idle leases expire after 30 seconds and every lease has a five-minute absolute limit.

The first item accepts this process's foreground or the captured target; later items require the same target identity/focus. Windows targets must be live external windows: `is_external_paste_target` rejects zero handles, zero PIDs, and our own process before a single-item paste or batch lease is used. The Windows paste path hands activation to the target before hiding the main window, because Windows only lets the current foreground process transfer it; a hidden panel cannot focus the target for the next item. `focus_quick_paste_target` is the single verification authority: it validates HWND/PID, attaches the calling thread to the current foreground thread when needed to call `SetForegroundWindow`, checks its result, and polls until the target is actually foreground. If the target is already foreground it returns early, so re-activation from a background process cannot turn into a false failure. One item is in flight at a time; queued native work rechecks cancellation/focus, and Windows checks foreground/PID again after modifier release before SendInput. Failures invalidate the native lease and are logged through the leveled release logger. `paste_to_previous_application` rejects with a tagged `PasteDeliveryError` serialized as `{ kind, message }` using kebab-case kinds `elevated-target`, `focus-lost`, `modifier-held`, `accessibility-permission`, `unsupported`, or `failed` (see `commands/config/paste_error.rs`); Windows classifies UIPI/`ERROR_ACCESS_DENIED` and elevated-target failures as `elevated-target` using `TokenElevation` only on the failure path. The message stays diagnostic and is not shown in toasts; the frontend maps kinds to localized copy-fallback explanations without target application names. The bulk controller snapshots selection, stops after the first failure, keeps failed/unprocessed/newly selected rows, and releases its lease in finally. Existing paste cleaning/format writers remain shared through PasteItemHooks.batchToken. Real bridge tests cover a consumed target across three items, loss of focus before staging and no-target refusal. Native delivery timing and non-Windows focus behavior remain unverified until matching runtime/CI evidence; a returned SendInput success alone is not application-content confirmation.

get_clipboard_item_save_capability({id}) returns available / external / missing, resolving only the persisted record through managed_source_path on the blocking pool. This advisory result grants no lasting authorization: save_clipboard_item_file re-reads and revalidates after destination selection. Database failures reject rather than report available.
