# Backend Architecture

## Contents

- [Runtime composition](#runtime-composition)
- [Managed runtime state](#managed-runtime-state)
- [Database and repositories](#database-and-repositories)
- [Synchronization](#synchronization)
- [Storage paths and ownership](#storage-paths-and-ownership)
- [Search](#search)
- [OCR](#ocr)
- [Capture, content, and self-trigger suppression](#capture-content-and-self-trigger-suppression)
- [Privacy and cleanup](#privacy-and-cleanup)
- [Platform adapters](#platform-adapters)
- [CLI and loopback API](#cli-and-loopback-api)
- [Unified shutdown](#unified-shutdown)
- [Backend change checklist](#backend-change-checklist)

## Runtime composition

`src-tauri/src/lib.rs::run` is the GUI composition root. The safety-sensitive startup order is:

1. load `ConfigStore` beside the executable/project (`resolve_project_directory`: executable directory while writable, platform data dir otherwise — AppImages and read-only install dirs fall back so startup never panics on the read-only mount);
2. acquire the optional single-instance guard and wake listener;
3. load keyboard configuration;
4. resolve `StoragePaths` without auto-claiming arbitrary custom roots;
5. resolve `StartupStatusState` with backend-owned data/quarantine/log directories, then run `commands/startup.rs::initialize_database`: recover/validate SQLite, quarantine a stale search index after recovery, refresh backups, requeue interrupted OCR, and record a safe recovery/schema-reset/failure status;
6. open/validate Tantivy;
7. record startup metrics and start the selected OCR worker; when that engine is ready (`OcrEngine::is_ready()`), first enqueue active images with no OCR row and requeue failures caused by an unavailable engine;
8. start thumbnail, privacy/capture, clipboard-monitor, ingestion, cleanup, clipboard auto-clear, auto-sync, auto-backup, tray, and hotkey services;
9. manage state, apply startup window configuration, register commands, and enter the Tauri event loop.

Do not reorder recovery, search initialization, worker startup, or managed-state installation without reviewing failure paths and shutdown.

Storage-path preparation failures and unrecoverable database startup failures do not abort Tauri setup: the setup path records the safe reason on `StartupStatusState` (when paths are unavailable, `configure_unavailable_storage` exposes only the log directory), manages the already-loaded config, builds the main window through `build_main_window`, and returns `Ok(())` so the frontend renders the recovery notice or actionable failure page. The single-instance `AlreadyRunning` path still exits without a window. This failure path intentionally skips search/OCR/worker/tray/hotkey startup; `stop_runtime_services()` uses `try_state` so the missing services are safe on exit.

`logging::init` runs first in the setup hook (before config load) with an initial `Info` level: on Windows it redirects the process stderr handle (`STD_ERROR_HANDLE`, the Win32 `(DWORD)-12` value, not positive 12) into `<project>/logs/clipboard.log` (renamed to `clipboard.log.old` past 512 KiB at startup), so every diagnostic survives GUI-subsystem builds. After the config loads, `logging::set_level(config.log_level())` applies the persisted threshold, and `set_general_settings` re-applies it live. During runtime, `log_line` drops lines below the threshold, samples the log size at most every 30 s, and truncates an oversized log in place — the append handle keeps writing at end-of-file, so renaming would detach it from the path. All backend modules emit via the leveled `crate::log_error!`, `crate::log_warn!`, `crate::log_info!`, and `crate::log_debug!` macros (the historical `crate::log_event!` is an `Info` alias); each line is tagged `[LEVEL]`. Do not reintroduce bare `eprintln!` in library code (main.rs CLI paths keep raw output on purpose). `logging::active_log_path()` and `previous_log_path()` expose the active and rotated files for the opt-in diagnostic bundle without re-reading configuration.

## Managed runtime state

Keyboard binding saves in `commands/config/misc.rs` return a tagged
`KeyboardConfigCommandError`. Duplicate chords retain the exact shortcut and
both action ids for frontend localization; other failures retain diagnostic
messages. The underlying manager still rejects conflicts before persistence.

`commands/update.rs::fetch_release` bounds release API response bodies to 2 MiB
before JSON parsing. Both latest and tagged lookups use this path: reject a larger
declared length, then check each chunk before retaining it, including responses
without Content-Length. The existing 10 s timeout, privacy entry gate and provider
URLs remain separate constraints. Loopback UTs cover held-EOF oversize refusal
and valid boundary-size JSON with Unicode notes and both provider timestamps.

The app manages `ConfigStore`, `StoragePaths`, `Database`, `SearchIndex`, `PerformanceTracker`, privacy/capture/self-trigger state, clipboard monitor, keyboard/hotkey managers, OCR and thumbnail workers, cleanup worker, clipboard auto-clear worker, auto-sync worker, scheduled auto-backup worker, local API server, and the optional single-instance guard. The local API server starts during setup on an ephemeral loopback port when the persisted `general.localApiEnabled` flag (explicit `GeneralConfig` member, default `true`) is enabled and writes the bound port to `conf/api.port` so external scripts can discover it; the legacy start/stop/status commands remain available for explicit control, while `get_local_api_settings`, `set_local_api_enabled`, and `reset_local_api_token` back the settings panel. `set_local_api_enabled` persists the flag before starting/stopping the listener and rolls the persisted flag back if the transition fails; `reset_local_api_token` rewrites `conf/api.token` first and only then swaps the live credential, so a failed rewrite keeps the previous credential valid. The live token slot is a shared `RwLock<Arc<String>>` read per request, so rotation applies to the next request without a restart (the old token receives 401 immediately). It requires every request to present the bearer token persisted at `conf/api.token` (created on first start by `commands/api.rs::load_or_create_api_token`), a loopback `Host` header, and rejects requests carrying an `Origin` header — see `cli/api/http.rs::authorize`; `/health` is the only endpoint exempt from the token. On Unix the token file is tightened to owner-only (`0600`) on every read/create, and on Windows it gets a best-effort protected DACL containing one full-access ACE for the current process token's user SID. Windows tightening replaces the complete old DACL, so explicit Everyone/Users grants restored from a backup cannot survive alongside the new grant. Typed `windows-sys` bindings own the process-token handle and LocalAlloc ACL through the call; no username environment lookup is used. Tightening a previously issued token on load remains best-effort: failures are logged and do not prove protection. Credential writes use `open_api_token_file`: CreateFileW receives a protected security descriptor at new-file creation, OPEN_ALWAYS retains existing bytes, and SetSecurityInfo tightens the opened handle before truncation/write. A failure stops the write; a newly created empty file can remain for retry. The canonical parent supplies a verbatim Windows path so long paths keep working. Unix mode handling is unchanged; a filesystem unable to establish the Windows DACL can reject token creation/rewriting. `conf/api.token` deliberately holds the credential **in the clear** and must keep doing so: it is a documented integration point (`cli/api/routes.rs` names this exact path in its 401 body, and the file exists so external scripts can read a stable credential), so routing it through `platform::secret_store` would break both the hint and the scripts the token exists for. Confidentiality therefore rests entirely on the file mode, which is why `commands/api.rs::write_api_token` creates the file with `OpenOptions::mode(0o600)` instead of writing and then chmod-ing — a plain `fs::write` leaves a window in which the credential is world-readable, and on a volume without POSIX modes (exFAT, some network shares) the later narrowing never takes effect. Both `restrict_api_token_permissions` branches log on failure rather than discarding it with `let _ =`, because a silently-skipped narrowing is the one case the user needs to hear about. An empty or whitespace-only token file is treated as absent and regenerated, so the API can never authorize against an empty string. Connections run one thread each with a 2 s per-read timeout, a 10 s total request-read budget (`MAX_READ_DURATION`, so a drip-feed client cannot pin a thread without ever presenting a token), and a 30 s write timeout; connection slots are reserved atomically and beyond 32 concurrent connection threads new connections get an immediate 503 instead of spawning more threads.

The single-instance guard treats a failed liveness probe as _inconclusive, and therefore as running_. On Windows, `classify_open_process_failure` maps only `ERROR_INVALID_PARAMETER` (87) to `OwnerLiveness::Dead`; `ERROR_ACCESS_DENIED` (5) and every other failure map to `Running`. `OpenProcess` returns access-denied when the owner is elevated or runs as a different user, and reading that as a dead owner made a second launch delete the live instance's `instance.lock` and start alongside it — two clipboard monitors, two capture loops, two OCR workers, and two hotkey registrations on one database. Only an error that positively identifies a nonexistent pid may authorize deleting the lock file. The lock file is also published before its PID is written, so an empty/unparsable lock younger than the two-second write grace is retried instead of being treated as stale.
`platform/local_wake.rs` supplies non-Windows wake IPC: the lock owner binds loopback TCP, publishes a random token in owner-only `instance-wake.json`, accepts only a bounded authenticated wake request, and joins its listener on drop. Late teardown removes metadata only when its token still matches. Wake callbacks post window work to the main thread to avoid a join/UI deadlock. Wayland activation can still be declined by the compositor.

Use `Mutex`/`Arc` according to existing ownership. Never hold a config or ingestion lock across slow filesystem, network, or UI work unless the operation explicitly requires atomicity.

## Database and repositories

Save-as in `commands/files/clipboard.rs` canonicalizes an existing destination
before comparing it with the managed source, so equivalent path spellings are
successful no-ops. Other destinations use sibling staging, flush and atomic
replacement; hard-linked source aliases cannot truncate the captured body, and
copy/publication errors preserve an existing destination and remove staging.
Windows UTs include a handle that denies deletion; Unix behavior needs its CI gate.
Staging is exclusively created and receives streamed bytes without inheriting
source permissions, so read-only resources remain exportable before the flush.

Shared `storage/atomic.rs::replace_file` rejects NUL in either Windows native
path before calling MoveFileExW. It canonicalizes each parent, preserving the
final directory entry while supplying a verbatim prefix for long paths.
Targets need not exist; a symlink target's referent is not resolved or rewritten.
On Windows, `MOVEFILE_WRITE_THROUGH` returns `ERROR_ACCESS_DENIED` while any
handle keeps the destination open — including ordinary `File::open` readers and
`fs::metadata` attribute queries, even with delete sharing — so `replace_file`
retries `ERROR_ACCESS_DENIED` / `ERROR_SHARING_VIOLATION` /
`ERROR_LOCK_VIOLATION` with a bounded backoff (`10/20/40/80/160` ms, about
310 ms total) and reports the last error if the collision persists; other
errors fail immediately. Focused native file UTs cover long paths, invalid
strings, ordinary replacement and a reader-held target during replacement;
Unix rename and directory-sync behavior is unchanged.

Ordinary text edits pass an optional typed `TextItemUpdate.custom_title`, rather
than a copied metadata JSON object. `update_text_item` merges only `customTitle`
into the current stored object in the same SQL update as title/body/hash/size and
optional `html_content`/`rtf_content` replacements. `None` for a rich field keeps
the stored fragment (`COALESCE`), while `Some` replaces it under the same
`MAX_IMPORT_TEXT_BYTES` validation; later tag/language commits (including cleared
keys) and other metadata remain current; JSON true/false stay booleans. An absent
flag leaves metadata untouched; setting a flag normalizes malformed/non-object
metadata to an object, matching the former command preparation fallback.

`commands/clipboard/operations/editor.rs::edited_rich_content` decides rich
snapshots on save: an unchanged plain-text body passes `None`/`None`, preserving
the original HTML/RTF exactly (title-only edits keep formatting); a changed body
rebuilds simple snapshots only for formats the record already carried. HTML
escapes `&<>` and maps newlines to `<br>`; RTF emits `{\rtf1\ansi\uc1 ...}` with
escaped `\{}`, `\par`/`\tab`, printable ASCII literals, and signed UTF-16 `\uN?`
escapes for other characters. This keeps format paste available after a
plain-text edit without writing a stale pre-edit rich snapshot.

`rename.rs::persist_item_rename` uses `Database::rename_item_transactional` after
any resource copy finishes. Its immediate transaction reads only an active row,
then changes title and intended paths in the latest metadata/file list. Favorites,
usage, generated thumbnails and concurrent tags/language are retained; the exact
updated row is returned. A changed kind or copied source path/hash aborts with a
retryable conflict, and a deleted source is never resurrected. Row/tag/search/sync
outbox changes roll back together. The callback must not reenter the database;
file copy stays outside the SQLite writer reservation under the publication guard.

Text/link save-as-new prepares the edited record in
`commands/clipboard/operations/duplicate.rs`, then persists it through
`repository/transactions.rs::Database::save_item_as_new`. Hash collision checks
and insertion use the same immediate transaction; a competing capture cannot
turn a distinct save into an upsert with a nonexistent announced ID. Fresh
content keeps its canonical hash; collisions use a UUID namespace. The returned
record retains the inserted ID, and row/tag/outbox failures roll back together.
The general capture/import upsert behavior is unchanged.

Save-as-new also holds a resource-publication guard before source lookup through
the final insert or error. Inherited source icons remain readable if another
connection deletes the source and runs orphan cleanup before insertion. Success
and failure release the guard so subsequent cleanup can reclaim unreferenced files.

`src-tauri/src/storage/` owns SQLite schema, forward-only migrations, repositories, recovery, and derived-data coordination. `Database::from_connection` enables foreign keys, WAL, normal synchronous mode, memory temp storage, cache/mmap settings, initializes or migrates the current schema, and persists one UUID device identity. Schema v1 is the one-time clean baseline; later versions use the adjacent transactional chain in `storage/migrations.rs`, while newer-than-supported databases are rejected untouched. `crates/clipboard-sync/src/v1/repository.rs` owns the provider-neutral replication DTOs and `SyncRepository` contract; `storage/sync_repository.rs` adapts `Database` to that contract and owns point-in-time SQLite snapshot creation. `storage/sync_state/` remains the compact SQLite implementation: it preserves clipboard rows as first-snapshot input, assigns deterministic `(modified_at_ms, sync_writer_device_id)` versions, maintains the outbox/tombstone/publication/cursor/checkpoint/resource-reference tables, restores remote keys only for scope-aware publication, and applies streamed snapshots, segments, or a full checkpoint atomically with echo suppression. Remote image/file/icon keys never masquerade as local paths in `clipboard_items`; their role/ordinal references commit with the row and cursor so ordinary pull has zero blob downloads. The v1 command orchestrator calls `Database::initialize_sync` through the provider-neutral engine; initialization does not read or convert obsolete sync data.

`storage/recovery.rs` validates SQLite integrity, rotates current/previous backups, quarantines damaged files, restores the first valid backup, and causes the derived search index to be quarantined/rebuilt after recovery. `DatabaseRecoveryReport` exposes whether the current database was missing or corrupt (`current_database_was_missing()`) and whether `.backup.prev` was used (`restored_previous_generation()`) without exposing raw SQLite diagnostics. A deliberate schema reset deletes obsolete backup generations before writing a fresh v1 backup, so discarded rows cannot return through recovery. Persistence changes must preserve atomic config writes, recovery, backup refresh, and rebuildability of derived data.

`commands/startup.rs` owns `StartupStatusState` and the `get_startup_status`, `dismiss_startup_recovery_notice`, and `open_startup_directory` commands. Recovery/schema-reset/failure status contains only stable reason codes and backend-owned paths; raw SQLite/filesystem error text stays in the log. A schema-reset notice is recorded only when an existing database or a restored backup was reset, never for a fresh install. `open_startup_directory` accepts only `data`/`quarantine`/`logs` and resolves them from state, never from a frontend-supplied path.

Schema reset/upgrade re-reads `PRAGMA user_version` after acquiring an immediate
SQLite writer transaction. That version decides the baseline reset or remaining
migration chain; a competing opener's completed reset is never replayed, and a
newer-than-supported version is rejected again before effects. `migrations.rs`
owns the RAII transaction helper; schema initialization calls the migration chain
inside it, including final schema/foreign-key validation. Failed actions/commits
drop the transaction before foreign keys are restored, releasing the writer for
retry. Current-version normal opens retain their existing path without a new
writer reservation. Real dual-connection UTs retain committed rows/tags/OCR,
reject late future versions, skip completed backfills, exercise a SQLite page-cap
failure/rollback, and permit a seeded current database to open during a writer.

`sync_state/device.rs::ensure_sync_device_id` returns a persisted valid UUID
without a writer reservation. Missing/invalid identities take an immediate
transaction and re-read before creating a UUID, so a concurrent opener's first
committed identity is reused rather than promoting a stale WAL read transaction
and failing with SQLITE_BUSY_SNAPSHOT. Reservation failures retain the previous
state and permit retry; migration identity forking remains a separate operation.

Sync persistence reserves the SQLite writer before decision reads in its
read-modify-write transactions: initialization, remote publication creation and
confirmation, incoming snapshot/segment/checkpoint apply, and resource reference
or materialized-path commits. The sync-run OS lease excludes another sync run,
not ordinary capture/usage writers; deferred snapshot promotion can otherwise
fail with SQLITE_BUSY_SNAPSHOT after those writers commit. Pure snapshot export
and outbox comparisons retain read transactions. SQLite authorizer UTs inject
real independent usage writes before the first mutation without production hooks.

Startup recovery distinguishes confirmed invalidity from unavailable inspection.
Only a missing database, SQLite CORRUPT/NOTADB, failed integrity messages or a
missing core table authorize backup selection. Busy, permission/open and other
SQLite errors stop recovery before staging or quarantine; existence-check errors
also propagate. An unavailable latest backup stops selection instead of silently
using an older generation. Lock release permits retry; genuinely invalid latest
backups still fall back to previous. Native Windows sharing regressions retain
newer rows and both backups, while a real exclusive SQLite lock exercises busy
refusal. Unix native sharing/permission behavior remains a platform gate.

Recovery streams the chosen backup into an exclusively created, independently
writable sibling and flushes it before integrity validation and quarantine.
Read-only backup permissions stay on the backup, so restored databases can accept
writes. Copy failures remove only a successfully created stage and leave the
current database/quarantine state untouched. Missing/corrupt-current regressions
verify retained rows, new writes and unchanged backup bytes/permissions.

Recovery, backup refresh and schema-reset backup deletion share a nonblocking
exclusive OS lock on the canonical database's `.backup.lock` sibling. Recovery
holds it before current/backup inspection through staging, quarantine, installation
and final validation; refresh holds it through validation, rotation and rollback;
discard holds it across all generation deletions. Overlapping operations or
coordination errors return an error before file effects, including healthy-current
recovery checks. Success/failure releases ownership by closing the handle. Never
unlink the lock file. Different database paths are independent; a missing database
base resolves its parent canonically. This coordinates these recovery APIs, not
ordinary SQL writers, schema initialization, storage migration or external tools.
Focused SQLite regressions reproduce late recovery replacing newly committed rows,
discard destroying a staged refresh, both exclusion directions, failed-lock retry
and cross-process refusal with a gracefully exiting child fixture.

Corrupt configuration is moved to a UUID-suffixed quarantine before defaults are
loaded. A failed move returns an error with the original untouched; it must not
delete the only recovery copy or claim that default settings were persisted.

`export::stream` writes JSON/CSV/plain text incrementally from `Database::visit_active_items`, a single read transaction with one materialized row. GUI and CLI file exports use a buffered temporary file, fsync and atomic replacement; write failure preserves the destination. IPC/stdout compatibility wrappers still return a complete String. The visitor holds the database mutex and must not reenter it. A real WAL regression mutates recency on a second connection while exporting and verifies complete unique IDs and original snapshot values.

`diagnostics::export_bundle` backs `commands/system.rs::export_diagnostic_bundle` on the blocking pool and writes only where the user chose. It never serializes `AppConfig`: configuration is an explicit whitelist of counts, booleans, and known enums (unknown strings become `"other"`), and the log files are path-redacted and capped to the last 512 KiB with an explicit truncation marker. The ZIP contains `manifest.json`, `runtime.json`, `config-summary.json`, `storage.json`, and optional active/rotated logs; it is written through a same-directory temporary sibling and `storage::replace_file`, removing the temporary file on failure. Do not add clipboard content, credentials/tokens/passwords, custom CSS, sensitive patterns, tag rules, source mappings, or automatic upload/network calls to this bundle.

Plain-text import recognizes a `---` delimiter line with LF or CRLF endings, while preserving line endings inside each record. Delimiters at the file boundary create empty chunks that are ignored; they never create clipboard records. The CRLF regression imports two records and verifies the first record's internal CRLF bytes. Export escapes a content line that is exactly `---` as `\---` and doubles a leading backslash on any content line; import reverses that escaping, so a record containing a delimiter-looking line round-trips as one record.

New nonempty plain-text exports start with `\clipboard-plain-text-v1` on its own
line. That explicit header enables exact record framing: import removes only one
separator newline before each delimiter, preserves leading/trailing CR/LF and
nonempty whitespace-only bodies, and handles bare-CR delimiter-looking content.
LF and CRLF headers select their corresponding separator framing. Headerless
legacy/handwritten files keep boundary-blank trimming. A literal header in content
is protected by the existing backslash escaping. Older importers do not understand
the new header; use a current importer, or JSON/portable backup for legacy transfer.

`commands/export.rs::read_import_file` opens the source once and reads metadata
from that handle. Metadata provides an early size rejection; the read itself
consumes at most the 256 MiB import limit plus one sentinel byte and rejects
overflow before UTF-8 decoding or parsing. Concurrent growth or path replacement
cannot inherit an earlier size check. Exact-limit UTF-8, BOM and CRLF bytes remain
unchanged. This bounds input retention, not parser allocations or filesystem wait
time.

File import dispatch and its post-commit capacity diagnostic are owned by
`commands/export.rs::import_from_path_with_summary`. A diagnostic failure is
appended to `ImportSummary.errors`; committed counts remain successful so the
command still broadcasts history invalidation. Parse/import failures before a
successful result remain command errors. Portable restore follows the same
post-commit rule.

Historical auto tags use `Database::with_task_connection`: an existing file is reopened
without schema initialization, with a small cache and file-backed temporary storage. The
in-memory test path retains its single connection. Matching reads one WAL snapshot and
stores only candidate identities/tags in a temporary table. The subsequent immediate
transaction verifies matching inputs and rereads manual tags before additive writes;
changed inputs or a progress callback error roll back every update. Cancellation is
checked at phase/row boundaries and immediately before commit. A single regex or SQLite
busy wait is not preempted. The temporary plan is removed on success/failure.

## Synchronization

File `originalPath` metadata is device-local, like derived previews. Outgoing
preparation and both incoming resource paths remove it recursively, including
older peers' metadata; the portable `files[].name` stays available. Remote
metadata edits with unchanged canonical references preserve the receiver's own
original path alongside its managed paths. Copy resolution checks originals against the captured snapshot. A valid per-file
SHA-256 tied to the canonical content-addressed filename inside a managed root
hashes only the original (64 KiB buffer, opened-handle length plus one EOF byte);
missing/invalid hashes or renamed/nonmatching storage names retain bounded byte
comparison. Name inheritance uses the requesting record's digest, not the donor's.
Same-path local pass-through captures (including directories) remain usable.
The fast path reads managed metadata but not managed bytes: it assumes the body
published by capture/materialization remains intact and is not an integrity scan.
FileStore exact-byte reuse/repair and sync download verification remain unchanged.
Errors or mismatches fall back to storage; paths are not frozen against later edits.
`copy_clipboard_item` and `copy_clipboard_item_files` are async commands with
record lookup, resolution, OS writes and usage/events on `spawn_blocking`; invoke
payloads and tagged results are unchanged. CLI/API retain their synchronous caller
threads. Native clipboard timing remains a separate verification gate.
Real SQLite sync/materialization/copy-resolution UTs cover receiver path
collisions and preservation of a source's own name after a remote favorite edit.
No wire field order, schema or IPC signature changes; native clipboard/S3 gates
remain separate.

Checkpoint pointer replacement always uses create-only or ETag CAS. If GET
omits its ETag, the compactor reads HEAD and then requires a subsequent GET to
match the original pointer bytes before pairing that HEAD identity with its
candidate. A changed pointer or absent ETag defers compaction and its GC without
failing ordinary metadata sync. Unconditional replacement is unsafe: a delayed
request can overwrite a newer generation and point at its already-pruned losing
pack. Independent-Database UTs interleave two real compactions with a delayed
candidate and verify the winning generation plus fresh-device bootstrap.

Synchronization is split between the Tauri-independent `src-tauri/crates/clipboard-sync/` crate
and the desktop integration in `src-tauri/src/sync/`:

- `crates/clipboard-sync/src/s3/` (`signing.rs`, `client.rs`, `objects.rs`, `listing.rs`, `mod.rs`, `tests.rs`) owns AWS SigV4 request signing, paginated object listing (including decoded listing ETags, buffered under a hard object-count cap so a runaway namespace fails loudly instead of exhausting memory), conditional writes, streaming file upload/download, ETag handling, and S3-compatible connection testing. `S3ObjectStore::with_metrics` may attach shared atomic diagnostics that count actual HTTP PUT/GET/HEAD/LIST/DELETE requests (including LIST continuation pages), payload bytes, and per-method elapsed time; normal production construction leaves metrics disabled. Its v1 modules own the isolated namespace, provider-neutral replication engine (`v1/engine/` split into `mod.rs` entry points plus `transfer.rs`, `checkpoint.rs`, `publish.rs`, and `pull.rs`), object-store and repository contracts, frozen protocol DTOs (`v1/wire/types.rs`), encryption/compression/pack codecs (`v1/wire/crypto.rs`, `v1/wire/packs.rs`), and content-addressed image/file/icon resource processing (`v1/resources/store.rs`, `v1/resources/mutations.rs`) without depending on Tauri or application storage. Checkpoint CAS publication must read the written pointer back before GC or local generation advancement; a missing, changed, or regressing pointer is a hard failure. The engine receives only `SyncRepository`, `ObjectStore`, and `SyncEnginePaths { temporary_directory, resource_roots }`; it cannot see the desktop project, database, search index, or cleanup layout. It owns metadata-only bootstrap/incremental pull, checkpoint recovery, CAS compaction, and vector-bounded garbage collection described in `docs/SYNC_V1.md`.
- `src/sync/v1/` owns only explicit desktop-domain DTO/path adapters and SQLite-backed integration tests for the crate engine; `storage/sync_repository.rs` supplies the production SQLite implementation. Snapshot/checkpoint publication first makes a point-in-time SQLite copy, releases the live database lock, exports deterministic bounded batches into one temporary chunked pack, then performs one streaming S3 PUT. That copy lives in the data directory; startup removes stale `.sync-database-snapshot-*` files older than an hour so a crash cannot leak a full plaintext database forever; pull performs one streaming GET and applies every decoded chunk plus cursor/checkpoint state in one rollback-safe SQLite transaction. Segments stay on the compact single-envelope path, so normal daily sync request counts are unchanged. Preview images remain device-local derived data and are stripped at the storage export boundary. With a sync password, resources use a keyed plaintext identity and fixed 1 MiB AES-256-GCM chunks, adding a 20-byte header plus 16 bytes per non-empty chunk; upload/download remain file-streamed and bounded to one chunk of encryption memory. Pulling a pack validates and transactionally records remote resource references but does not download blobs; scope-aware republishing reuses those references even before materialization. Each run performs one paginated heads listing. Once a head has been validated/applied, a disposable `sync_metadata` cache may skip its body GET only when listing ETag/size and local publication state or peer cursor all still match; missing ETags, malformed cache, recovery changes and mismatches conservatively GET/decode the head. Fresh devices authenticate existing canonical pointers before their first publication, then apply the global checkpoint before peer heads; wrong/missing/changed passwords and encryption-mode mismatches fail without writing a new head. In-place password rotation is unsupported; key rotation moves the scope to a fresh prefix via `rotate_sync_namespace` (below). Unavailable snapshots or non-contiguous segment chains force checkpoint recovery and one retry, with fallback to the retained previous checkpoint. A local checkpoint-vector baseline prevents checkpoint pointer/body reads on idle runs; compaction runs after 50,000 aggregate new-history units, a known-device removal, or an existing-device epoch change/regression. A peer that failed to pull does not disable the checkpoint for the namespace — the checkpoint is the only recovery artifact for pruned history, so one permanently broken peer would otherwise leave every peer without a way back; only the collection of the history the previous checkpoint covered waits for a healthy pull, so a lagging peer keeps its segment-chain recovery path. A newly observed device contributes the larger of its trusted bootstrap record count and published sequence, so an empty peer does not immediately rewrite the full checkpoint. The CAS winner deletes history covered by the previous checkpoint vector, retains current plus previous checkpoints, preserves same/newer-generation candidates against delayed cleanup, and records its local baseline after GC so interruption remains retryable. Before publishing, the engine reconciles the local device's remote head through the same cache-or-GET path; a remote head that outruns the local publication state within the same epoch and snapshot is adopted in place (the gap segments were encoded from the local outbox, so one publication commit closes the crash window without rotating the epoch), and the orphan-segment scan lists the device prefix only while the outbox still has pending rows, because an orphan exists only until its encoding rows are committed, and an orphan is adopted only when the still-pending range matches its complete mutations, versions and canonical resource identities (an old backup can reuse the same sequence numbers and item IDs for different edits; an ID-only acknowledgement would drop the new local work); a restored/divergent local publication state still re-applies remote history, rotates epoch, and republishes a complete snapshot instead of overwriting a newer head. Remote-head failures are isolated per device: healthy peers continue, the result reports `failedPeers`, and only head-namespace discovery failure aborts the whole pull pass.

Checkpoint publication can check resource references, gated by `SyncEngineOptions.resource_gc_mode` (`off`/`referenceScan`/`manifest`). It runs after checkpoint pruning and pointer read-back verification. `referenceScan` decodes every surviving checkpoint, snapshot, and segment and validates their resource keys. `manifest` reads `v1/resource-refs/<generation>-<sha>.json` sidecars written when that mode publishes new checkpoints and falls back to a pack decode when a sidecar is missing or invalid. **v1 never deletes resource bodies:** a peer can HEAD-reuse an old content-addressed object and publish a new reference after the scan, and neither a timestamp grace nor a second scan fences its publication against DELETE. Safe body reclamation requires a publication/deletion protocol. Only sidecars for absent checkpoints strictly below the verified head generation are removed; current/newer-generation sidecars survive delayed collectors. Both modes and the settings note explicitly retain unused bodies. The real-engine regression publishes a peer snapshot after the last scan listing and verifies that the reused old resource is still downloadable in both modes.

- `commands/sync/mod.rs` exposes `get_sync_config`, `set_sync_config`, typed S3 connection testing, `sync_now`, `rotate_sync_namespace`, and the UI-facing `materialize_clipboard_item`. Sync runs snapshot config before I/O, derive one optional remote-scoped `SessionKey`, construct one scoped `S3ObjectStore`, and scope the current operation token around `sync_database_with_progress` for manual and automatic runs. Without a password, `run_sync_cancellable` refuses uploads unless `allow_plaintext_upload` is explicitly enabled (`PLAINTEXT_UPLOAD_CONFIRMATION_REQUIRED`); after every finished run it persists `last_sync_status`/`last_sync_skipped_resources` and emits `sync-run-finished` (`status`/`source`/`timestampMs`/`error` plus camelCase `SyncRunResult` counters including `skippedResources` and `pendingEntries`). On-demand materialization reuses verified local files, deduplicates concurrent downloads with weak process-local locks, writes all item paths atomically without replication/version changes, and queues a local thumbnail rebuild for images.
- `commands/sync/auto.rs` owns the stoppable background loop. Manual and automatic runs share a process-wide try-lock; a successful remote apply emits `clipboard-history-invalidated`, and last-run status persistence is best-effort but logs a failure via `log_event!` instead of discarding the error silently. When the config requires plaintext confirmation (`ConfigStore::sync_run_needs_plaintext_confirmation`), the due tick is skipped with at most one log line per interval, `last_sync_ms` is not advanced so the first tick after confirmation runs immediately, and no failure event is emitted. `SyncCancellation` owns a root token; manual/automatic runs receive child tokens and
  the current operation scopes another child around `sync_database_with_progress`.
  Cancelling it leaves the root and automatic worker usable for the next run. Engine phases, resource
  hash/encryption chunks and rollback-safe batch iterators check cancellation. The S3 facade
  uses async reqwest on a shared two-thread Tokio runtime; selecting cancellation drops the
  request or body future, and retry waits are cancellable. Upload reads stay at 64 KiB per poll.
  No per-request blocking thread is detached. Shutdown signals the root before any database
  observer/worker join; auto-stop also cancels its child. The 30 s join bound remains only as a
  last-resort guard for non-preemptible local filesystem/SQLite/OS work. A completed atomic
  commit or remote PUT can win a cancellation race; the next run reconciles/adopts it using
  unchanged v1 publication rules. Both success and error invalidate desktop history because
  an earlier peer may have committed before a later cancellation. Cancelled runs persist a
  localized `cancelled` status. Custom ObjectStore implementations must supply their own
  interruptible transport if they block internally.

`commands/sync/policy.rs` registers active manual, automatic, connection-test and
materialization tokens while the configuration mutex is held. Local-only mode
rejects sync/test entry and returns the local record for materialization without
network access. Saving local-only=true cancels all registered runs before releasing
that same mutex, closing the snapshot/register race. The background sync operation
is a child of that registered token; its scope covers namespace resolution and the
engine so either privacy changes or task cancellation also interrupts S3 requests.
It does not cancel the auto worker or root, so later opt-in enables fresh runs.
A completed request/commit can
win the cancellation race; cancellation cannot retract already delivered bytes.
Connection testing uses the blocking pool because the synchronous S3 facade must
not block Tauri's async executor. Tests include a stalled loopback HTTP response
interrupted by the privacy policy.

There is no WebDAV transport, baseline/oplog archive implementation, legacy resource pool, fallback encryption path, or historical wire reader in the source tree.

S3 request construction encodes bucket/key path components separately and preserves
key `/` separators. Legal remote prefixes containing `#`, `?`, `%`, spaces or Unicode
must remain literal object names for every HTTP method. SigV4 signs the same encoded
path sent by reqwest; an existing percent escape in a key is escaped as literal data.
Request-builder regressions and a temporary loopback HTTP fixture verify reserved
prefixes through the production S3ObjectStore without touching a real remote bucket.
The signed Host includes every non-default port returned by URL parsing. Default
ports are scheme-specific: HTTP on 443 and HTTPS on 80 retain their ports, while
HTTP on 80 and HTTPS on 443 omit them. IPv6 literals retain their brackets.

S3 listings require a complete UTF-8 `ListBucketResult` XML document before
decoding any page. `s3/listing.rs` uses the locked quick-xml parser, validates
the entire document (one root, closed/matched tags, bounded nesting, no DTD),
and requires an explicit boolean `IsTruncated` plus a nonempty key per Contents.
Malformed success responses, invalid UTF-8 and later-page failures return an
error instead of empty or partial discovery. Existing body/object-count caps
still apply. Namespace prefixes, CDATA, standard/numeric entities and literal
key whitespace are preserved. Loopback S3ObjectStore UTs cover valid/invalid
pages and pagination without using a real bucket. Discovery errors propagate
through the engine's heads-list boundary before it can report sync success.

Snapshot/checkpoint pack readers distinguish clean EOF at a chunk boundary from
a partial 24-byte chunk header. Truncated framing is an iterator error so SQLite
batch application rolls back both records and cursors, even when the object's
transport SHA-256 is valid. Any read/decode failure stays terminal and prevents
`is_complete()` or a later `finish()` from reporting success. Plain/encrypted
wire UTs cover every partial header length; a real SQLite checkpoint UT covers
rollback and retry after the remote reference is repaired.

Metadata bincode readers also limit reservations against actual verified raw
input bytes. `wire/mod.rs::decode_bounded_bincode` selects a power-of-two budget
above 32 times the raw length, with a 64 KiB floor and the existing 1 GiB ceiling.
The expansion accounts for Rust DTO footprints and varint decoder accounting;
the budget uses decoded bytes, never compressed size or a claimed string/Vec
length. Standard metadata envelopes, pack chunks and fixed-integer pack headers
all use it. Bincode otherwise reserves a container before detecting a missing
body, allowing a tiny remote object to request almost the global ceiling.
Dense minimum-field records and highly compressed large plaintext/encrypted
records retain round-trip coverage. Wire layout and writer limits are unchanged;
valid large inputs can still consume substantial memory within protocol limits.
Tests use modest 2 MiB string/4096-entry vector claims, not a real OOM experiment.

Sync resource materialization publishes a verified sibling staging file with
atomic rename replacement, retaining regular-file/symlink checks. It never
unlinks the destination before rename: another process may already have
downloaded and committed that same body while the current request was in flight.
A failed late publication must preserve the successful cache entry. A Windows
UT interleaves two production materializers and holds a real staging read handle
without delete sharing to verify failure preservation; existing resource UTs
cover normal cache reuse, corruption repair and encrypted downloads.

Encrypted binary resource headers accept up to 2 GiB of plaintext, matching the
desktop's configurable resource cap. This limit is separate from the 1 GiB
metadata/bincode/decompression bound: resource encryption/decryption uses fixed
1 MiB chunks and validates stored size before allocating a chunk. Above-limit
claims still fail. Header bytes, key derivation and chunk encryption stay the same;
all receiving clients must be upgraded before using encrypted resources above
1 GiB, because older readers reject that size. Boundary UTs avoid allocating a
multi-gigabyte body; actual large-file transfer remains a separate runtime check.

Desktop sync resolves `clipboard_sync::v1::namespace` before engine work. New
identities exclude S3 credentials; existing v1 scopes are authenticated and bound
without rewriting data. A conditional, read-back-verified `v1/namespace.json`
stores the public scope plus a domain-separated HMAC password check. SQLite caches
that descriptor via `storage/sync_namespace.rs` for offline materialization and
rejects replacement of a known binding. All resolution I/O stays inside the same
cancellation scope. See `docs/SYNC_V1.md` for upgrading before credential rotation.

`commands/sync::persist_sync_config` owns the target-switch publication reset before
saving settings. Any newly enabled valid S3 target whose stable identity differs
from the previous active target (including an Off-to-S3 transition) must bootstrap
the complete local state: the shared outbox may already have been acknowledged
elsewhere. For a known target, reset its cached namespace's actual scope, which
can be a legacy scope; otherwise reset the stable identity. Saving the same active
target preserves its epoch/publication. Configured target identities and bound
publication scopes are distinct and must not be interchanged.

`set_sync_config` prepares target changes on the blocking pool through
`update_sync_config`. Before replacing an old endpoint/bucket/prefix, login or
password, materialize and verify its canonical resource bodies under the cached
binding's actual scope (or stable/legacy scopes for an uncached source). Retained
Off settings still identify the old source, so incremental connection edits must
cache its bodies before invalidating those settings. Provider-only or same-source
resaves need no download. Verified local bodies permit saves in local-only mode;
missing bodies require a registered Sync operation with both task and privacy
cancellation. Keep its strong registration through finish. Release the config
mutex during downloads, then reject a changed sync snapshot or cancelled task
while holding the commit lock. Failure retains the old saved config; completed
cache writes are safe to retain and desktop invalidation refreshes their paths.
The process sync lock and database sync lease exclude concurrent publication;
the resource-publication guard excludes cleanup for the whole preparation/save.

`sync/v1/s3_smoke.rs` holds opt-in real-server regressions that `MemoryStore` cannot prove:
a thin ObjectStore decorator cancels after a successful immutable snapshot/segment PUT (the
real head must stay unchanged; retry preserves pending rows and converges), an encrypted
image resource must upload as multi-chunk ciphertext, defer its body during an ordinary pull,
and materialize byte-identical on the peer, a rotation tombstone at the prefix root must
make a stale peer refuse, the full rotation flow (materialize-all → publish at the new
prefix → tombstone → delete the old namespace → byte-identical body) must hold over the wire
(`real_s3_namespace_rotation_moves_state_and_tombstones`), and five failure-injection smokes
cover cancellation mid-materialize (`CancelAfterDownload`), mid-publish (`CancelAfterPut`),
after the pointer, mid-delete (`CancelAfterDelete`), and mid-repoint (transient local commit
failure then cancellation). The opt-in GC modes must publish
and prune checkpoint sidecars, fall back to pack decoding, and retain fresh orphans through
the server-`LastModified` grace window (`real_s3_resource_gc_reads_sidecars_and_retains_fresh_resources`),
the typed connection probe must answer success / 403 wrong-secret / 404 missing-bucket
(`real_s3_connection_probe_reports_success_and_failure_modes`), the streamed resource
download must refuse a body above the caller limit from its declared `Content-Length`
without leaving a partial file (`real_s3_streamed_download_enforces_the_limit_and_leaves_no_partial_file`),
and PUT/GET/LIST/HEAD must agree on the raw quoted ETag text
(`real_s3_conditional_writes_and_etags_match_the_transport_contract`). CI runs the smokes through
`.github/workflows/sync-s3.yml` (ubuntu + checksum-verified pinned rustfs); locally use
`scripts/sync-s3-test.ps1 -Test smoke`, which exports the password. None of it proves native
exit timing.

`scripts/sync-wan-proxy.mjs` is the dependency-free loopback plain-HTTP TCP proxy used for the
WAN-interruption and native-exit evidence: it supports `--delay-ms`, `--throttle-kbps`,
`--drop-first-put` / `--drop-put-count` / `--drop-min-bytes` / `--drop-after-bytes`, and a
`--status-file` for live request/PUT counters. It is a measurement harness for
`docs/SYNC_V1.md` "WAN interruption and native exit evidence", not part of the sync runtime.

Every sync run first reads `{configured_prefix}/rotated-to`
(`commands/sync::refuse_if_prefix_rotated`) and refuses before namespace resolution when the
tombstone exists: repairing the old binding from cache would bootstrap a second namespace
under the old password and fork the scope (design: `docs/SYNC_V2.md` D2). The check runs for
manual and automatic runs alike and must stay ahead of binding resolution.

`rotate_sync_namespace` replaces the scope's key (password change or plaintext toggle) by
rotating to a fresh derived prefix and persists `allow_plaintext_upload` from whether the new
password is empty (an empty password is the explicit plaintext opt-in; a new password clears
the flag): materialize every referenced resource of the old scope,
claim `{old}-rotated-{unix_ms}` with the new key, republish the complete local state, write
the create-only tombstone (new prefix + key check + device id) at the old prefix root,
rewrite the local configuration **before** deleting the old `v1/` objects (the tombstone
makes every run at the old prefix refuse, so an interrupted deletion must not strand the
device), and leave any leftover old objects as bounded garbage. Any failure earlier leaves
the old prefix and password configured; a tombstone that already exists refuses the run.
The engine stays unaware of rotation — the command owns the two stores and the deletion
boundary.

Once the rotation tombstone PUT succeeds, the bounded local config commit/retries
finish despite late cancellation. That durable marker makes the old prefix refuse
all future sync runs, so returning cancellation before saving the new prefix would
strand the device. Cancellation resumes before old-object deletion; persistent
local save failure still reports the new prefix and manual recovery guidance.
Materialization checks the token between scope items and resource references
(`materialize_scope_resources_cancellable` / `materialize_item_resources_cancellable`), and
the old-object cleanup loop checks it before each delete, so cancellation stops bounded work
without publishing a partial namespace or deleting an unbounded number of objects.

The registered rotation runs through `run_rotation_operation`: scope all work to
the background operation's child token and pass that same token to the engine and
rotation checks. Cancelling one task must not cancel its privacy parent or be lost
by running on that parent. Finish the operation with its result so success is
reported as `Succeeded`; dropping an unfinished guard records failure/cancellation.

Keep the privacy registration's strong `Arc<CancellationToken>` beside the
operation through completion. `SyncCancellation` retains only a weak reference;
the operation child token does not own that Arc, so dropping it before work makes
later local-only toggles unable to cancel the registered rotation.

Sync interruption recovery uses
`SyncRepository::sync_outbox_range_matches_mutations(remote_scope, after, through, mutations)`.
The SQLite adapter reads pending IDs and their current mutations in one WAL snapshot,
with the ID query capped to the expected count plus one. It compares full payloads,
versions and tombstones after deferred-resource normalization, and separately compares
canonical resource references. Preview/cache paths do not create false differences;
resource identity does. An old backup can reuse the same sequence and item IDs for
different edits. Unmatched orphan segments are discarded and live work republished;
unmatched published heads use pull/reset/bootstrap recovery. A later edit of the same
item may conservatively decline adoption and increase traffic. No IPC, schema or v1
wire change is required. Real backup/restore UTs cover both interruption windows,
with plaintext/encryption and genuine media-orphan retry preserving canonical refs.

`storage/sync_run.rs` owns each database's complete sync lease. The engine acquires
`SyncRepository::acquire_sync_run` before initialization or remote I/O and holds it
through publication, pull and compaction. File DBs use the canonical DB sibling
`.sync-run.lock` with an exclusive nonblocking OS lock; in-memory DBs use their
own mutex. Different connections/processes of the same DB fail fast on overlap;
different databases remain independent. Failure/drop/crash releases ownership and
the persistent lock file is never removed by a run. Coordination errors refuse
the run before remote effects. `begin_storage_migration` acquires the same file
lock before its SQLite writer reservation, retaining both until restart on success
or releasing both on failure. The process-wide command mutex still supplies UI
serialization; it is insufficient alone for independent app processes. Real-engine
UTs reproduce an old head overwriting a successful newer head; native child UTs
cover cross-process exclusion and abrupt exit. This is per-database coordination;
independent copies with the same remote device identity are outside this guarantee.

A successful data-directory migration creates an independent SQLite database and
retains the source for older instances/recovery. After path rewriting, the target
calls `fork_sync_identity_for_migration`: one transaction assigns a fresh device
UUID and clears snapshot/sequence/epoch publication state for every scope, keeping
remote preparation, sync_enabled, row versions, outbox, cursors and resource refs.
The next target run bootstraps a complete snapshot under its own device namespace;
the source retains its UUID. This prevents a still-running source and the migrated
copy from treating one another's in-flight segment as an unrelated orphan and
publishing an unreachable head. The target UUID persists across normal restarts.
Identity/reset failure rolls back and the existing migration quarantine handles
the failed bundle. Migration increases first-run metadata upload and leaves the old
remote device namespace available for recovery; it never remotely deletes that peer.
This fixes migration-created copies; arbitrary externally copied active DBs remain
outside the per-path sync lease guarantee. UTs cover real migration/restart with
interleaved old/new sync, record/version/outbox/resource preservation and reset failure.

## Storage paths and ownership

`src-tauri/src/storage/paths/` owns resource-root resolution/validation and metadata; `databases.rs` owns bounded additive database claims.

Resource-root safety is mandatory:

- default roots are application-owned;
- uninstall only deletes image/file roots resolved as owned: unconfigured defaults
  under the project root are application-owned, while defaults under a custom data
  directory and explicit resource paths require a matching project/role marker;
  an explicit path equal to a project default still requires that marker. Database,
  icons and models retain their separate options. Unmarked/foreign resource folders
  are preserved even when the user selects data deletion;
- custom roots require an explicit `.clipboard-resource-root` marker before orphan cleanup is enabled;
- startup may use an unmarked custom root but must not auto-claim it; registering database coordination metadata does not grant ownership;
- the Windows uninstaller resolves the storage root plus custom image/file roots, and deletes a custom root only when its marker matches the project key and role; an invalid/missing marker is retained even when "delete clipboard data" is checked;
- explicit settings may claim only a safe empty root or validate a matching marker;
- the `set_resource_ownership(owned)` command is the explicit recovery action for an already-used unmarked root: it writes or removes the marker under the persistent root coordination lock (never deleting or touching resource contents), skips roots that do not require a marker (default project data directories), and reports `restartRequired` only when the resulting ownership differs from the cleanup flags captured at startup (an off-and-on round trip in one session needs no restart);
- image and file roots must not overlap each other or reserved project/data/database/index/icon paths;
- cleanup skips the ownership marker, `.clipboard-resource-root.lock` and `.clipboard-resource-root.databases`; each image/file/preview unlink requires a single registered database under the root lock, and custom roots also require current marker validation;
- every orphan-cleanup entry point (scheduled `CleanupWorker`, `enforceHistoryCleanup`, `cleanupStorageFiles`), the `renameItem` command, and `permanentlyDeleteStorageKind` (whose in-run orphan cleanup uses zero grace) hold `CaptureState.storage_maintenance_lock` for the run: a rename copies a new body before saving its paths, so cleanup must not reclaim that temporarily unreferenced copy before commit. Commands that pair it with `ingestion_guard` must acquire maintenance first (the storage-root migration order). This lock is deliberately separate from `ingestion_guard` so a long scan never stalls the capture loop.

Changing data directories is a migration workflow, not a path-string edit. Keep managed/external path rewriting, database backup, search-index derivation, and concurrent ingestion/worker coordination in scope. The webview asset protocol's static scope is empty; at startup the app grants the managed storage root plus any configured image/file roots with `asset_protocol_scope().allow_directory`, so previews and thumbnails render even when a custom resource directory lives outside `storage`, and the install directory — where `$EXE`/`$RESOURCE` both resolve on Windows and where `conf/api.token`, `conf/conf.json`, and the database live — is never exposed. Migration must be retryable: `VACUUM INTO` refuses an existing destination, so `migrate_storage_data` first moves the existing database and its `-wal`/`-shm` sidecars into an exclusively created `clipboard.sqlite3.pre-migrate-<uuid>` directory. A partial quarantine failure restores earlier moves; a snapshot, open, or path-rewrite failure preserves the failed database bundle in a separate quarantine before restoring the originals. Rollback refuses conflicting destinations and reports the remaining backup paths on failure. Successful migration retains the old bundle for recovery, and rapid retries cannot overwrite earlier backups. Directory copies and size walks track canonical ancestor paths (`copy_dir_contents`/`dir_size` in `commands/config/storage/migration.rs`) so a junction/reparse cycle cannot recurse until the stack overflows.

`configure_storage_directory` first takes the same process-wide try-lock as manual/automatic S3 sync, refusing an active run before stopping services. After shutdown it drains `storage_maintenance_lock` and `ingestion_guard`. `migrate_and_save_storage` then reserves the source SQLite writer with a separate `BEGIN IMMEDIATE` connection before copying resources; this waits for an existing transaction and blocks later writes from independent connections, including CLI/API requests that escaped worker shutdown. The snapshot uses `snapshot_into` without a checkpoint (which would conflict with the reservation). Only a successful snapshot plus config save retains the empty transaction inside the managed `Database` until restart; copy/snapshot/save errors release it. Reads remain possible, while post-migration writes fail instead of being silently left in the old database. Real multi-connection tests cover drain-before-snapshot, writes during config save and after success, and copy/save failure release. The shutdown timeout alone must never be treated as proof that migration writers have stopped.

Migration resource copies never overwrite an existing destination. `copy_migration_file` reserves each new file with `create_new`, streams and flushes it, and cleans up only that newly created file on failure. An existing byte-identical file is a valid retry; differing content fails with the destination path so a pre-existing database's resources are preserved. Comparisons use bounded buffers. `copy_dir_contents` compares canonical roots before traversal: aliases of the same root are no-ops, while ancestor/descendant roots are rejected to prevent copying the newly created destination into itself.

Migration path rewriting in `commands/config/storage/paths.rs` treats file
`text_content` as an ordered array of path strings. Metadata rewriting touches
only root `resourcePath`, `previewPath`, `storagePath`, `originalPath`, `iconPath`
and per-file `storagePath`, legacy `path`, `originalPath`. Only mapped managed
prefixes change; external originals stay intact. Tags, file names, descriptions,
web titles and unknown nested values are user data, never recursively rewritten.
This retains `metadata_json.tags` alignment with the copied `item_tags` index.
Real migration UTs verify copied bytes, root/legacy/multi-file references, retained
text metadata, tag filtering and the unchanged source database.

Storage migration additionally holds `Database::begin_resource_write_at` for the
destination before copying any image/file/preview/icon body and until the snapshot's
rewritten references commit. The source SQLite writer reservation does not fence
another instance's destination cleaner. Destination publication initializes its
existing-parent path coordination without creating a placeholder SQLite database;
later opens reuse the same coordinator and invalidate pre-copy cleanup snapshots.
Failure releases the destination guard; success releases it after reference commit.
UTs interleave an independent destination cleaner between copying and DB replacement,
verify both file/icon references, and confirm ordinary orphan removal resumes.

## Search

Manifest writes exclusively create a short UUID sibling, serialize and flush it,
then atomically replace `manifest.json`. The fixed `manifest.json.tmp` path is
never reused, so a preexisting hard-link alias retains its unrelated bytes.
Only successfully created staging is cleaned up on serialization, flush or
publication failure. Failed publication preserves the destination and permits
retry; the v2 manifest schema and rebuild decisions are unchanged.

Relative-date search (`search/date_parser.rs`) accepts Chinese aliases and English phrases (`today`, `yesterday`, `this week`, `last week`, `this month`, `last month`, case-insensitive on ASCII word boundaries), strips every matched phrase from the query, and resolves full local calendar windows as half-open `[start, end)` ranges (Monday-Sunday weeks, natural months). Relative-week search subtracts calendar dates before resolving local midnight; it must not subtract 24-hour durations from the current instant. `week_start_date` is tested against New York, Berlin and Lord Howe DST boundaries with the test-only `chrono-tz` dependency, without changing the host timezone. The frontend `utils/search/date-query.ts::extractDateQuery` mirrors the same phrase list and calendar ranges for local filtering and browser-preview search; change both sides and their tests together.

`search_clipboard_items` and `rebuild_search_index` are async commands whose SQLite/Tantivy work runs inside `tauri::async_runtime::spawn_blocking`; neither may block the main event loop.

Manual rebuild clears the sorted `SearchResultCache` on entry and after the
rebuild returns, for success or error. The final invalidation rejects intermediate
pages and delayed cache writes, then the command emits `search-index-changed` to
refresh displayed queries. Empty rebuilds notify too; the frontend already owns
the search epoch/retry behavior. Tantivy's ID-cache invalidation is separate.

Tantivy uses the schema/query modules and a CJK-friendly n-gram tokenizer. SQLite search triggers append `search_outbox` operations; `SearchSynchronizer` drains them. Outbox draining runs lazily inside `search_clipboard_items` by default or in a live-switchable `SearchSyncWorker` when `GeneralConfig.search_index_sync_mode` is `background`; the worker also retries a required full rebuild (`SearchIndex::requires_full_rebuild`) each tick. The outbox is mutated only by the synchronizer: history cleanup must never prune it, because deleting the `delete` events for hard-deleted rows would leave their Tantivy documents indexed forever. Full rebuild clears/recreates derived index state and repopulates from SQLite. ``SearchIndex::open`retries a failed open once after a short delay before falling back to delete-and-recreate, so transient interference (antivirus locks, permission hiccups) does not trigger a minutes-long full re-index.`SearchIndexLayout::prepare`applies the same distinction to the manifest:`read_manifest`returns`Err`for "present but unreadable" and`Ok(None)`for "absent", and only a manifest that could actually be read (or an index directory that is already gone) may authorize`remove_dir_all`. An unreadable manifest with a healthy index is logged and deferred instead of deleting the index. Read `search-cache-strategy.md` before changing pagination or query caching.

## OCR

`ocr/models.rs::record_model_digest` uses the shared atomic store to publish
`.sha256` sidecars through exclusively created, flushed sibling staging. An
existing sidecar link cannot overwrite unrelated files. Failed publication
preserves the destination, removes only owned staging and allows a later retry;
the digest cache is invalidated only after successful publication. Upstream
download verification and legacy missing-digest readiness are unchanged.

`get_ocr_status`, `check_ppocr_status`, `set_ocr_config` and `restart_ocr_engine` run their process probes, digest checks and worker joins on `spawn_blocking`, not the main thread.

Worker stop revokes a per-worker publication mutex before the bounded join.
Claims, reused results, successful inference and terminal failure writes share
that mutex; inference itself runs outside it. A timed-out old engine may finish
computing, but cannot write after revocation or overwrite a replacement worker.
The running flag records actual thread lifetime, while `is_running` also checks
publication permission. Concurrent stop callers wait for actual completion up
to the same bound instead of treating the stop request as thread completion.

`OcrEngine` supports PP-OCR, Tesseract, Windows OS OCR (Windows-only zero-download fallback), and no-op implementations. `OcrWorkerManager` owns a replaceable worker so engine/model/threshold changes can restart OCR without restarting the app. `OcrWorker::start` and `OcrWorkerManager::start`/`restart` return `Result`, so a thread-spawn failure degrades to unavailable OCR instead of panicking the app. OCR rows are recoverable jobs, share image-hash results, and feed search through the outbox. Model downloads verify size and the pinned upstream SHA-256 (each `PpOcrModelFile.sha256`, taken from the GitHub release asset digest) before activating the file, and only then record the digest to `<model>.sha256` (`ocr/models.rs::record_model_digest`) so a later install redownloads when the on-disk file stops matching. Digest checks are memoized by file length/mtime (`ocr/models.rs::digest_cache`), so the periodic OCR status and memory-diagnostics polling does not re-hash unchanged ONNX weights. A replaced asset, intercepted TLS stream, or corruption is rejected instead of reaching the ONNX runtime; updating a model means updating the pinned size/digest in `ocr/models.rs` together with the release tag. The Tesseract engine runs the CLI with a fixed 120 s per-image timeout; its stdout/stderr must be drained on dedicated threads while waiting (`run_tesseract_with_timeout` → `wait_for_child_with_drain`), because polling `try_wait` without reading the pipes deadlocks the child as soon as the recognized output exceeds the OS pipe buffer. Keep config, model installation/status, fallback selection, worker lifecycle, database transitions, search synchronization, settings progress, and shutdown aligned.

`OcrWorkerManager` also owns a separate settings-operation mutex shared by clones. `commands/ocr.rs` holds it across resolution, engine preparation, persistence and restart, while releasing the global config lock before probes and joins. Settings, explicit restart and post-install activation use the same apply path. A controlled post-save delay tests competing applies and the resulting worker's model version; save failures release the gate without replacing the worker. Existing stop signals, publication revocation and join handling remain in `OcrWorker`.

Manual regeneration (`Database::regenerate_ocr`) also accepts supported raster image file entries (validated in SQL from `files[0].mimeType`/extension or `resource_path` extension); automatic enqueue paths remain image-kind only so file entries never run OCR without an explicit detail-panel request.

Out-of-box behavior when no engine is installed: `OcrEngine::is_ready()` defaults to `true` for real engines and `NoopOcrEngine` returns `false`. While the worker's engine is not ready, `OcrWorker` leaves pending rows untouched instead of claiming and failing them. `OcrWorkerManager::engine_available()` mirrors the running engine's readiness; the capture worker skips enqueueing image OCR and `regenerate_clipboard_item_ocr` returns `Ok(false)` when it is false, so an unconfigured app does not create failed OCR rows. `OcrWorkerManager` is managed before the capture worker starts so that check sees it. Startup with a ready engine and every successful runtime apply (`set_ocr_config`, `restart_ocr_engine`, `install_ppocr`) call `Database::enqueue_missing_ocr()` (insert pending rows for active image items with `resource_path` and no OCR row) and `Database::requeue_unavailable_engine_ocr()` (reset failed rows whose error matches a missing/unavailable engine, missing model files, or unavailable Tesseract) before restarting the worker. Successful runtime applies emit `ocr-config-changed` (empty payload) after releasing state guards; `get_ocr_status.usable_engine` mirrors startup fallback: the configured PP-OCR variant is installed, Tesseract is available, or Windows OS OCR is available on Windows; `has_engine` also counts Windows OS OCR, while `engine_available` still describes only the configured engine.

Windows OS OCR (`ocr/windows_ocr.rs`, `WindowsOcrEngine`) is a zero-download fallback through `Windows.Media.Ocr`, not a settings-selectable engine. Startup tries the configured PP-OCR variant, configured Tesseract, any available Tesseract, then `WindowsOcrEngine::new()`, then Noop; runtime applies never silently switch to it. The result engine is `windows-ocr` and `model_version` stays empty because the OS exposes no model version. It uses the user-profile recognizer or falls back to `AvailableRecognizerLanguages()`, decodes through `decode_image_file`, scales the long side to `min(MaxImageDimension(), 4000)`, converts to premultiplied BGRA8, and blocks on `RecognizeAsync().join()`. Each non-empty line becomes one block whose unioned word bounds are mapped back to original image pixels; `confidence` is `0.0` because the API reports none. Never wrap these calls in manual `CoInitializeEx`/`CoUninitialize`: with `windows` 0.62 cached WinRT factories, manual MTA init/uninit crashes (`0xc0000005`) across worker threads or restarts; rely on the crate's lazy `CoIncrementMTAUsage` fallback. The real smoke test is opt-in via `CLIPBOARD_WINDOWS_OCR_TEST_IMAGE` and an installed Windows recognizer language pack.

Model installation additionally owns an OS lease on the canonical model
directory's `.ppocr-install.lock`. `commands/ocr.rs::download_ppocr_models`
returns the locked file so `install_ppocr` retains it through engine activation;
same-directory competitors fail before touching shared `.part` paths or making
requests. Keep this lock file persistent and release ownership by closing the
handle. Different model directories can progress independently, and failed
downloads release the lease for retries. `commands/ocr/download_tests.rs` tests
the production HTTP/file pipeline with synthetic loopback bodies, held response
chunks, overlapping installs and failed-digest/cache controls. Accepted fixture
sockets explicitly use blocking mode before timeouts: Windows may inherit the
listener's nonblocking flag, causing premature reads/writes to fail or truncate.

Pinned model size is the download's disk budget. Reject a larger declared
Content-Length before creating staging, and check each received chunk against
the remaining bytes before writing (including chunked/close-delimited bodies).
An overflow closes/removes `.part` and fails without waiting for EOF. Progress
uses the pinned size; EOF still requires exact size plus the upstream SHA-256.
The loopback regressions hold EOF while asserting early refusal and disk bounds.

Recognition failures are retried, but the retry queue lives in the worker
(`ocr/worker.rs::PendingRetry`), not in the database, and both the first
attempt and every retry go through `handle_recognition_failure` so the
budget is consulted once per failure. Two constraints make that shape
mandatory rather than stylistic:

- Requeueing through `retry_ocr` would set the row back to `pending`, and
  `claim_next_ocr` orders by `created_at_ms` — the same row would be
  claimed again on the next 500 ms poll while every other pending image
  waited out the full backoff.
- Leaving the row in `processing` for the whole retry window keeps the
  detail panel honest, and startup `requeue_interrupted_ocr` already
  turns `processing` rows back into `pending`, so a crash mid-retry is
  covered without any new state.

`MAX_RECOGNITION_ATTEMPTS` bounds the automatic passes; the manual
`regenerate_clipboard_item_ocr` path stays unlimited. Only the last
failure is persisted, so a stored `error_message` is always the real
reason the final attempt failed. The attempt-count test exists to catch
the budget being checked on one path only, which silently made the
constant mean one more pass than it says.

`list_failed_ocr` and `retry_failed_ocr` back the settings-panel failed-task
list and run on `spawn_blocking`. The list joins `clipboard_items` for titles,
orders failed rows by task `created_at_ms` descending (then item id), and clamps
the requested limit to 1–200 (default 50). `retry_failed_ocr(None)` resets every
`failed` row to `pending` in one immediate transaction; `Some(ids)` updates only
matching `failed` rows, so pending/processing/completed rows and
duplicate/missing ids are untouched and the returned count is the number
actually queued. Manual retry is unlimited like regenerate and can reuse a
completed result by image hash.

The worker also drives engine memory releases between polls: its idle
clock resets whenever a poll did work, and on work-free polls it calls
`OcrEngine::release_idle_memory(elapsed_idle)` after the stop wait —
never while an inference holds the engine, so implementations may drop
their sessions there without racing `recognize`. `PpOcrEngine` releases
its ONNX session once the idle duration reaches its configured
`idle_release_secs` (`ocr.idleReleaseSecs`: `0` releases as soon as the
queue drains, `OCR_IDLE_RELEASE_NEVER` = `u32::MAX` follows the app
lifetime; the store getter normalizes unknown values to 600 and the
threshold reaches the engine through the `set_ocr_config` restart
path, so a settings change takes effect without a separate worker
API). `should_release_session` is the pure, weight-free testable
decision, mirroring `ocr_input_geometry`. Other engines keep the
trait's no-op default. The release never persists anything and is
invisible to the OCR row state; its only observable cost is the rebuild
warm-up on the next recognition.

`PpOcrEngine::recognize` decodes through
`content::hash::decode_image_file`, not oar-ocr's `load_image`, so the
OCR path inherits the same `MAX_DECODE_DIMENSION` and allocation budget
as thumbnails instead of allocating whatever the file declares. It then
clamps the long side to `MAX_OCR_SIDE` (4000, oar-ocr's own
`DEFAULT_MAX_SIDE_LIMIT`, which the detector discards beyond anyway)
before `predict`. Two rules follow from that clamp and must not be
dropped: `ocr_input_geometry` is a pure function so the mapping is
testable without ONNX weights, and the stored block geometry must be
multiplied by the returned `coordinate_scale`, because the detector
reports boxes in the coordinate space of the image it was handed. The
`OcrImageOverlay` used by `DetailImagePreview` and `DetailOcrTab` consumes
these original-image coordinates for search highlighting and block selection;
a missing rescale misaligns those overlays on downscaled OCR inputs.

## Capture, content, and self-trigger suppression

`commands/config/misc.rs::set_source_mapping_rules` broadcasts a null
`source-mapping-rules-changed` invalidation only after a successful config save,
with the mutex released. Receivers read the current rules rather than trusting
a delayed config snapshot. The shared save helper tests disk/memory ordering
and the no-notification rollback path; native multi-WebView delivery remains a
separate runtime check.

The content-dedup upsert in `storage/repository/helpers.rs::insert_item_row` treats text/link `web` metadata as one value owned by the latest capture: it removes the old blob before merging incoming metadata, or clears it when none arrives. This prevents non-browser recaptures and pages without SourceURL from inheriting an old URL/domain while retaining user tags, custom titles and unrelated root metadata. The saved record and derived tag mirror commit together; image/file metadata retains its existing merge policy.

Currency quick actions retain the complete digit/separator sequence from the
source, including ungrouped amounts beyond three digits and decimal precision.
Detection extracts text without interpreting locale-dependent numeric values;
tests assert the actual copy payload rather than only a `has_currency` flag.

`content/actions.rs::QuickAction` keeps the English `label` for compatibility
and also returns `labelKind` plus `displayValue` so the frontend can render
trilingual labels without parsing display text. `displayValue` preserves the
original phone formatting and the untruncated URL; `utils/content/quick-action-label.ts`
maps `labelKind` to the `actions.quickAction*` i18n keys and truncates URL
labels to 40 characters. Frontend fallback `detectQuickActions` supplies the
same fields, and `quickActionLabelKind` retains payload heuristics for
older/fallback actions.

Verification-code quick actions (`labelKind: "otp"`) come from
`detector.rs::extract_verification_codes` and `actions.rs::detect_actions`.
Detection is phrase-level only (verification/login/sign-in/security/confirmation/
authentication/one-time code, OTP/2FA/TOTP, 验证码/校验码/动态码/安全码/确认码,
etc.) in forward ("code is 123456") or reverse ("123456 is your Google
verification code") context; a bare "code" is never matched, so zip/promo/error
codes cannot trigger it. Accepted tokens are 4–8 digits, letter-prefixed codes
such as `G-123456`, or 4–8 character mixed alphanumeric codes; dates, phone
numbers, negated ("is not your code") and old/previous/expired phrasing are
rejected. The action is `copy` only: detection surfaces a button and never
writes the clipboard; clicking reuses the existing copy quick-action path. The
frontend fallback `patterns.ts::extractVerificationCodes` mirrors the same
keyword/context/validation rules.

URL tracking cleanup splits off `#fragment` before looking for a query string.
Fragments, including SPA routes with their own `?` parameters, remain byte-for-byte
unchanged in both the standalone transform and clean-paste pipeline.

Thumbnail shutdown uses an independent atomic stop flag checked before each queued job. Stop wakes an idle receiver and joins the current job, then discards the backlog; enqueue handles reject new work after stop. A currently running decoder is not interrupted. Skipped jobs retain their original-image preview fallback. The controlled-job test covers a blocked current job plus 100 queued jobs without decoding large fixtures.

`content/thumbnail.rs::supports_thumbnail_mime` gates the locally decodable raster set (`image/jpeg`, `image/png`, `image/gif`, `image/webp`, `image/bmp`). File capture calls `commands/capture/files.rs::image_file_preview_source` for the primary (first) stored file: a supported raster entry gets `preview_path = Some(storage_path)` as its immediate fallback and a `ThumbnailQueue` job after save, which the worker replaces with the generated JPEG preview; unsupported image formats and non-image files keep `preview_path = NULL`. Multi-file batches preview only their primary file. Sync materialization enqueues the same thumbnail job for materialized file records whose `resource_path` MIME is supported. OCR is never auto-enqueued for `ClipboardKind::File`; file entries run OCR only through the manual `regenerate_clipboard_item_ocr` path (supported raster image files only), while `enqueue_ocr`, `enqueue_missing_ocr` and `requeue_unavailable_engine_ocr` stay image-kind only.

`PlatformClipboard::read_clipboard_image` carries `ClipboardImageData::Png` (Windows) or `Rgba` (Linux/macOS), plus dimensions. Capture normalizes only explicitly raw pixels and rejects malformed raw dimensions/lengths. Never infer the representation from byte count: a valid encoded PNG can have exactly width × height × 4 bytes. Snapshot comparison and polling retain this representation tag. Native adapters still require their matching platform gate.

The clipboard monitor produces change notifications; a capture thread reads platform content, applies privacy and self-trigger checks, stores resources/metadata, saves through the repository, queues OCR/thumbnails, and emits the saved record. The repository returns the canonical upsert row so a re-capture preserves its frozen creation time. Capture-time auto-tags run after that save transaction, so `commands/capture/worker.rs::finish_saved_capture` rereads the row before emitting `clipboard-item-added` and falls back to the saved snapshot only if that best-effort read fails; emitting the pre-tag snapshot would hide tags the main route maps directly from the event payload. Platform access goes through `PlatformClipboard` adapters. Text capture may include HTML/RTF fragments; rich fragments above `maxTextCaptureBytes` are dropped, while plain text above the limit is truncated on a UTF-8 boundary and retained with the original length (`ClipboardSnapshot.text_truncated_bytes`). `commands/capture/capture_text.rs::prepare_capture_text` then prepares the stored payload: a truncated capture omits HTML/RTF so every paste form matches the saved prefix; a rich-only capture (HTML/RTF without plain text) derives a readable plain-text fallback from HTML tags/entities or RTF control words while keeping the rich payload, and that fallback passes the same privacy/sensitive checks as plain text. `text_capture_metadata` merges `{"truncated":true,"originalSizeBytes":N}` into web-source metadata before save. `platform/clipboard_snapshot.rs` retries multi-format reads up to three times: Windows uses the system sequence and macOS uses `NSPasteboard.changeCount`; without a native revision (Linux), two complete equal samples provide best-effort stability. An event-thread counter is not a server revision and must not be substituted. Repeated samples cannot detect ABA replacements. Exhaustion drops the unstable capture; immediate retries avoid depending on another monitor notification. The monitor's `start` detects a dead monitor thread (the capture worker's receiver was dropped after a worker panic or spawn failure) via `JoinHandle::is_finished` and resets its flag so a restart is not permanently blocked by "already running".

On Windows the monitor is event-driven: a message-only window registers `AddClipboardFormatListener` and handles `WM_CLIPBOARDUPDATE`, with a 1 s `WM_TIMER` safety poll, a 300 ms timer when listener registration is unavailable, and a polling-thread fallback when window or timer creation fails. Its self-trigger check reads the marker and plain text in one clipboard open. `PlatformClipboard::read_clipboard_contents` (overridden in `platform/windows/snapshot.rs`) reads text, CF_HTML/source URL, RTF, image DIB bytes and CF_HDROP paths while holding one `OpenClipboard` lock, then decodes HTML/RTF and encodes PNG after `CloseClipboard`; an open failure returns `ClipboardContents { read_failed: true, .. }` so capture can surface the skip instead of treating it as an empty clipboard. Other platforms keep the default per-format reads. `ClipboardSnapshot::read` consumes this single contents read, preserving the existing truncation, rich-format drop and sequence-retry behavior. Skip and failure paths emit a reason-only `capture-notice` through `commands/capture/notice.rs::CaptureNoticeEmitter`: pause/ignored-app/sensitive-content come from `CaptureState::skip_reason`, unstable or unreadable snapshots (`ClipboardSnapshot.read_failed` included), unsupported content, unavailable storage and failed saves map to a fixed eight-value reason set that also includes `skippedOnce` for an armed one-shot skip. Consecutive identical reasons are de-duplicated and any successful save resets the emitter; an armed one-shot skip resets it before emitting so repeated armed skips each surface, self-trigger skips stay silent and do not spend the armed skip, and the payload never includes captured text, source app names or raw error strings.

`content/` owns detection/actions, canonical hashes and `SelfTriggerGuard`, managed file copies, resource metadata, thumbnails, and text transforms. Write-back registration and capture-side checks must use identical canonical hashing rules for text, links, images, and files. Untrusted clipboard/thumbnail images are decoded through `content/hash.rs::decode_image_bytes`/`decode_image_file`, which enforce a strict `MAX_DECODE_DIMENSION` plus the `image` crate's allocation budget, so a crafted decompression bomb cannot exhaust memory.

`content/transform.rs::TransformOperation::apply` is fallible (`Result<String, TransformError>`); `commands/system.rs::transform_text` maps wire names and propagates the error string instead of returning input unchanged. Fallible operations are JSON format/compact (`InvalidJson`), Base64 decode (`InvalidBase64`/`InvalidBase64Utf8`), URL decode (`InvalidUrlEncoding`), and timestamp conversion (`InvalidTimestamp`); the frontend catches these, shows `toast.transformFailed`, and never writes the clipboard or pastes. JSON format/compact validates with `serde_json` and then re-typesets the original bytes, preserving object key order, duplicate keys, and number literals while compact removing whitespace outside strings. Base64 decode ignores whitespace, accepts the URL-safe alphabet and missing padding, and requires valid UTF-8 output. Timestamp conversion treats 12+ digit integers as Unix milliseconds and shorter integers as seconds, accepts RFC3339 plus local `YYYY-MM-DD`/`YYYY/MM/DD` date and datetime forms (date input yields Unix seconds), and formats numeric input as local time (`%Y-%m-%d %H:%M:%S[.mmm]`). Strip HTML turns `<br>` and block-end tags into newlines, removes tags, and decodes named/numeric entities in one forward pass (`&amp;lt;` decodes once to `&lt;`). Strip Markdown uses `regex-lite` plus a linear underscore-emphasis scanner that preserves identifiers such as `snake_case`. Line operations normalize CRLF, preserve a trailing newline, sort case-insensitively with numeric-aware runs, and dedupe by first occurrence. `CleanPaste` remains infallible for the existing paste-cleaning path.

Tray recent-item copying uses `platform/ui/tray.rs::tray_copy_text` to select the
complete stored text/link body. Trimming only checks whether the body is blank;
indentation, Unicode whitespace and CR/LF endings remain in the native write and
self-trigger payload. Menu titles still collapse whitespace independently.
Empty/whitespace-only and media records remain ineligible for tray copying.

Self-trigger registrations own hashes per write attempt, identified by an opaque
UUID. Concurrent attempts for identical content retain separate entries with
their own five-second lifetimes. Native CopyContext/tray and frontend text/HTML/
image writes cancel only the receipts returned for a failed attempt; failure to
register never authorizes clearing another marker. Image receipts include byte
and fallback-hash registrations, so cancellation does not re-read changed files.
Unknown/repeated cancellations are harmless; expiry still removes stale entries.

macOS RTF capture reads `public.rtf` as NSData (16 MiB allocation ceiling), preserves non-ASCII code-page bytes as RTF hex escapes, and rejects raw `\\bin` runs because the stored RTF contract is a UTF-8 string. HTML/plain-text capture remains available when RTF is rejected. Native pasteboard behavior requires macOS verification.

Windows native reads validate HGLOBAL sizes before copying: 64 MiB for text/HTML/RTF, 4 KiB for the private self-trigger marker and 512 MiB for DIB input. Every Windows clipboard reader, including the private self-trigger marker that decides whether a change is the application's own write, opens the clipboard with the same bounded retry (`platform/windows/access.rs::open_clipboard_with_retry`): a single failed `OpenClipboard` would turn a clipboard that another application holds for a moment into a false negative, so the application's own copy would be captured as a new history entry. The per-format readers expose `*_locked` helpers that read from an already-open clipboard; `platform/windows/snapshot.rs` composes them under one lock and keeps HTML/RTF decoding and PNG encoding outside it. DIB and HBITMAP dimensions share the 16,384-axis and 512 MiB decoded RGBA ceiling; only declared pixel rows are converted. HBITMAP reads require all requested rows and use one DIB allocation. These are native safety ceilings; configured capture/persistence limits still apply afterwards. Synthetic DIB/header tests exercise the limits without touching the system clipboard; Windows tests that write the real clipboard (`read_clipboard_file_paths_reads_a_cf_hdrop` and `real_clipboard_round_trips_cover_native_write_and_read_paths`, which also asserts the single-lock contents read and marker+text read) run only when `CLIPBOARD_ALLOW_REAL_CLIPBOARD_TEST` is set, which CI's Windows runner does and local `npm run verify` / `ci:local` runs do not, so a developer's clipboard is never overwritten.

Linux `wl-paste`, `xclip` and foreground helpers use `platform/bounded_command.rs`:
600 ms per subprocess and a 64 MiB stdout ceiling. Capture supplies a shared 3 s
budget and stop flag across foreground sampling, formats and consistency retries;
timeout/overflow discards the capture instead of saving a partial format set.
Wayland quick-paste helpers use the same runner with a 1 MiB ceiling. Unix pipes
are nonblocking and each helper gets its own process group, killed/reaped on exit;
no reader thread waits indefinitely for inherited stdout. Windows fixture tests
use `PeekNamedPipe`; actual Linux adapters and descendant cleanup need Linux CI.
These bounds do not make unrelated native display/filesystem calls preemptible.

## Privacy and cleanup

Built-in structured sensitive-content detection in `privacy/mod.rs` scans for common API key prefixes (OpenAI/Anthropic `sk-`, Stripe, GitHub, GitLab, AWS, Google, Slack), JWTs and Luhn-valid card numbers (13–19 digits, first digit 3–6, single space/hyphen separators) with word/dash boundary checks and reports a `SensitiveContentKind`; no high-entropy heuristic is used. The editable default regex list (six entries) keeps case-insensitive credential/JSON assignment rules, the SSN shape and a generalized PEM private key header (including PGP BLOCK). Empty/whitespace quoted values are not credential matches; user-defined regexes retain their own semantics. Built-in checks always run even when the regex list is empty; regex entries equal to current default rules report their category and other regexes report `customPattern`. `ConfigStore::parse_saved_config` upgrades only a list equal to the entire ordered legacy or previous default list. Healthy loads remain read-only; upgraded defaults persist at the next successful revision-checked save. Custom, empty, partial and reordered lists remain untouched. CLI/API rejection precedes repository/outbox writes and includes the matched category; capture uses the same compiled policy and the lightweight notice carries the optional `sensitiveKind` without text.

`commands/config/misc.rs::apply_privacy_settings` validates patterns first, then
holds the privacy mutex across persistence and both runtime-policy mirrors.
Its lock order is privacy -> config, matching pause and getters. A poisoned
privacy manager rejects the update before writing; concurrent saves wait for
the previous capture-policy application. Disk failures preserve the old patterns.
The same command also accepts `autoClearClipboardMinutes`: unsupported values are
rejected before any field is written, and the persisted interval is returned in the
updated `PrivacySettings` snapshot (no broadcast event; the panel renders from the
response). Tests exercise the real ConfigStore, PrivacyManager and CaptureState with a
blocked policy write, poisoned runtime and failed config save.

`apply_auto_tag_rules` retains the config mutex from its normalized save through
the capture-policy update. Concurrent callers cannot publish a newer config ahead
of an older runtime application. Validation and save failures retain the old
running rules. Its regression blocks the real policy write and polls the
config-file size with `fs::metadata` during concurrent saves; on Windows that
attribute query can make `MOVEFILE_WRITE_THROUGH` report `ERROR_ACCESS_DENIED`,
which `replace_file`'s bounded retry absorbs instead of failing the save.

Pause state lives in one shared `privacy::PauseControl` (`Arc` inside `PrivacyManager`, cloned into `CaptureState`) holding `{paused, pause_until_ms, skip_next_capture}` so settings, tray, worker, CLI/API and status reads cannot drift. `toggle_privacy_pause`, `pause_privacy_for` (strictly 15/30/60 minutes) and `set_skip_next_capture` emit `privacy-pause-changed` with the full camelCase snapshot; the main route and settings panel validate the payload and the tray rebuilds its menu from the same event. Tray pause toggles hold the privacy-manager lock through the capture update and config save; timed pause persists `privacy.paused` + `privacy.pauseUntilMs` through `ConfigStore::set_privacy_pause` and starts a background expiry wakeup that checks the exact deadline before resuming, so an older timer cannot clear a newer pause. A failed save keeps the requested session state, emits the event, and opens a non-blocking native warning that explains the restart risk even with the main window hidden; the tray label shows indefinite pause or the local end time, and its timed-pause submenu and skip-next check item reflect the live snapshot. Startup calls `ConfigStore::normalize_privacy_pause` before `sync_with_config` so expired timed pauses and stale deadlines clear across restarts; a failed expiry save still resumes the session and is cleared on the next startup. Settings-command toggles use the same privacy -> config lock ordering but retain the previous state on save failure. Native tray menu labels and the pause-save warning live in Rust rather than the WebView catalog because the tray must work while the main window is hidden; `TrayLocale` mirrors the frontend `localeFromName` rule for `general.language` (`en`, `zh-CN`, `zh-TW`, with `system` resolving the OS locale: Traditional variants → `zh-TW`, other `zh` → `zh-CN`, otherwise `en`). The tray listens to `general-settings-changed` and rebuilds its menu so a language change applies without a restart. Native dialog appearance still needs runtime verification. The worker consumes an armed one-shot skip only for a real external capture after privacy and self-trigger checks (text, image, single-file and multi-file branches), emits `skippedOnce`, emits the updated pause snapshot and refreshes the tray; empty/unsupported reads and app-initiated writes leave the skip armed.

`commands/config/privacy_auto_clear.rs::ClipboardAutoClearWorker` implements the optional system-clipboard auto-clear timer (`privacy.autoClearClipboardMinutes`, default 0, offered 1/5/15/30 minutes). It mirrors `CleanupWorker`'s lifecycle (stop flag, wakeup channel, bounded join, `Drop` stop) and starts beside the cleanup worker in `lib.rs`; `shutdown.rs` stops it after the cleanup worker. It polls every 500 ms and reads the interval from the managed `ConfigStore` each tick (a poisoned lock skips the tick without disturbing the timer). `AutoClearState` tracks the clipboard sequence observed at copy: a new sequence arms a fresh deadline from the observation time, an unchanged sequence whose deadline passed triggers `PlatformClipboard::clear_clipboard_if_sequence(sequence)`, and a successful clear idles until the next sequence change (`mark_cleared` records the post-clear sequence). Changing the interval while content sits on the clipboard measures the new deadline from the original observation time. A moving sequence (`Ok(false)`) is left to the next poll; a clear error keeps the timer armed for retry; disabled, unsupported or sequence-less platforms reset the timer. It never deletes history records or favorites. Only Windows implements `PlatformClipboard::clear_clipboard`/`clear_clipboard_if_sequence` (`platform/windows/clear.rs`, atomic sequence check plus `EmptyClipboard` under the clipboard lock); other platforms inherit the unsupported defaults.

Bulk removal commands call `commands/clipboard/operations/clipboard_clear.rs::clear_clipboard_if_matches(platform, hashes, text_limit)` after a successful commit: `clear_all_non_favorite_items` (soft-deletes to `deletedIds` when the recycle bin is enabled, hard-deletes to `removedIds` otherwise), `empty_recycle_bin` (permanently removes all recycled rows including recycled favorites) and `permanently_delete_storage_kind`. The helper gathers the removed rows' content hashes before deletion, reads a consistent snapshot through `platform::clipboard_snapshot::read_consistent_snapshot`, rejects `read_failed` or a sequence that moved during the read, matches candidate hashes derived with the same priority and hashing rules as capture (`clipboard_snapshot_hashes`), and clears only through the sequence guard. Single-item deletes, soft deletes, expiry cleanup and storage-kind UI stats do not touch the system clipboard. Clear errors are logged and never fail the database operation.

`storage/resource_publication.rs` coordinates this application's connections and processes keyed by the canonical database path. Capture (including icons), JSON/PPaste/portable-backup import, record duplication, sync/materialization and thumbnail jobs hold a publication guard from before resource lookup/reuse through the DB commit; repository save/preview methods also register publication. File databases use two siblings: `.resource-writers.lock` carries a shared OS lock for each active writer, and `.resource-generation` holds an eight-byte little-endian counter incremented under its own exclusive lock. Cleanup briefly tries an exclusive writer lock to snapshot/check that counter, including before each unlink; directory scans and reference resolution hold no file lock or publication mutex. Active writers or any intervening publication defer the remaining cleanup, including a writer that finished in another process during the scan. Nested/parallel writes use independently opened handles; close or abrupt process exit releases locks. Coordination I/O failures reject publication and defer cleanup; malformed counters are never replaced with a default. In-memory databases retain the local count/generation only. Counters need process visibility, not per-record fsync, because no cleanup snapshot survives reboot. The ten-minute mtime grace retains fresh/interrupted files but is not the concurrency guarantee. Temporary sync snapshots remove their coordination siblings on drop; data migration creates independent coordination at the destination instead of copying the source locks. The standard-library file-lock APIs require Rust 1.89 or newer. Windows UTs cover actual child-process publication and abrupt exit; matching macOS/Linux CI remains required. Independent tools that bypass the protocol are outside this guarantee. The separate resource-root database registry (below) disables deletion when different databases share a root.

File renames hold the database's publication guard from before reading the row
until a completed new-body copy and its path/title commit. Known shared files
receive a display-title change only. A currently unshared body is copied with
`create_new` and flushed before saving any new path; the old file stays intact
for duplicates/captures that already read it but have not committed a reference.
Only reference-scanned orphan cleanup may reclaim that old file. Copy failures
remove only the newly created partial destination and keep the row unchanged;
save failure leaves a complete unreferenced copy for cleanup. This temporarily
uses another body-sized amount of storage and adds copy I/O. The maintenance
mutex orders same-instance operations; publication fences independent cleaners.
Real independent-Database UTs interleave duplicate's read/save with rename,
exercise cleanup during copy and after commit, reject target conflicts, and
inject copy/save failures without changing the source paths.

Resource-root ownership actions and per-file orphan deletion share an exclusive
`.clipboard-resource-root.lock` inside that root. Cleanup tries the lock without
waiting and revalidates required project/role ownership and database exclusivity through one
unlink; revoked, transferred, busy or unreadable ownership defers that root.
The preview directory uses its image root's lock. Claim/revoke wait for a current
unlink; a stale revoke does not remove a foreign marker. Enabling a previously
ineligible root still requires startup, while revocation now prevents subsequent
custom-root deletion immediately. Configuration checks empty roots again under
the lock; the coordination file is excluded from that check and orphan/rename
operations. Marker bytes remain v1, so uninstall validation is unchanged. Database claims below additionally protect roots shared by different databases, including the same project/role marker after a data migration. UTs use independent projects/databases, a held unlink
guard, stale revoke and busy/invalid coordination; Unix CI remains a separate gate.

Every image/file resource root retains `.clipboard-resource-root.databases`
(version 1 JSON: `version`, sorted `databases`). `paths/databases.rs` registers the
canonical database path under the same root lock before any initializer returns,
including default and unmarked roots; this is coordination metadata, not ownership.
A root used by multiple database paths cannot be scanned as one database's orphan
space. Its startup cleanup flag is false, and every unlink rechecks the sole-path
claim under lock so a second initializer invalidates an earlier snapshot's permission.
Previews use their image root. Aliases normalize to one database identity.
Registration is additive and is never reset by claim/revoke or pruned by database
age/existence. Inactive databases and migration attempts may therefore keep a shared
root's orphan deletion disabled; use distinct roots when reclamation is required.
Read validation is bounded to 64 KiB and 64 identities; malformed/unknown/oversized
metadata rejects initialization, and missing/unreadable/invalid metadata defers an
already-running cleanup. Metadata writes use exclusive UUID staging and atomic
replacement. Migration copies skip database claims and root locks, because target
roots own their coordination; reference bodies and v1 marker bytes are unchanged.
Real UTs cover migration/restart plus an older instance's late write, a late join
of a default root, invalid/missing claims, aliases and independent-root migration.
These guarantees require participating Clipboard versions and intact coordination;
external tools that replace/remove the registry bypass the protocol.

Ownership marker publication uses an exclusively created UUID staging file,
flushes it, then atomically replaces the marker's directory entry under the root
lock. It never writes through an existing marker link: a hard-link alias of an
unrelated external file keeps its original bytes. Failed writes/replacements
retain the old entry and remove only owned staging. Both explicit claim and
configuration-time empty-root claims use this helper. Marker v1 bytes and IPC
remain unchanged. Real hard-link and conflicting-directory UTs cover alias
preservation, failed publication and staging cleanup.

`commands/files/replace.rs::replace_icon_file_at` validates the picked image and target name/symlink, then uses `content/file_store.rs::copy_file_atomically` to stream bytes into a writable temporary sibling, flush and replace it. Source permissions are retained on the source without propagating read-only attributes to staging. Selecting the cached target itself or a hard-link alias succeeds without copying onto the source inode; a failed replacement preserves the existing destination and removes staging. Save-as and Linux icon caching use the same byte-copy helper. The Tauri command and frontend arguments are unchanged. Windows UTs exercise read-only sources, self/alias replacement and a conflicting destination directory; matching Unix CI remains necessary.

`FileStore::save_file` verifies an existing body against the immutable staged source before reusing it; `save_screenshot` and `save_bytes_atomically` compare with the supplied bytes. Equal length is only a fast rejection check, never proof of identity. Reads use bounded buffers and stop at the expected stream's end, so growing existing files cannot force unbounded comparison. Missing/changed bodies are atomically replaced, identical cache hits retain their mtime, and comparison failures propagate while removing staging. UTs cover same-length corruption and byte differences across buffer boundaries. Reclamation/publication guards are still the caller's responsibility.

`ConfigStore` saves use optimistic file revisions and an exclusive `conf.json.lock` OS lock shared by Clipboard instances. Startup creation/quarantine uses the same lock; the scheduled `load_existing` reader creates nothing. A stale complete-config save is rejected before atomic replacement, so a later display/geometry change cannot overwrite another instance's privacy, retention or storage policy. Setter rollback keeps local/runtime state unchanged and the error requests a restart before retrying; cross-instance runtime policy synchronization is not implied. The revision advances only after a successful replacement. Concurrent-store UTs verify one winner per shared revision and preservation of another store's sensitive-application rules across repeated rejected saves and explicit reload.

Config writes exclusively create a short UUID sibling before writing JSON,
flushing and replacing the destination. They never reuse `.conf.json.tmp`, whose
preexisting link could overwrite unrelated files. Only a successfully created
stage may be removed on failure; replacement failures retain saved bytes and
setter state. Real-file UTs cover initial creation, later saves, external hard-link
aliases and Windows sharing failures with retry.

History policy requests use `ConfigStore::set_history_config` for one
`mutate_and_save`/revision check/replacement across all supplied fields. A failed
request rolls back the complete policy; omitted fields and all-omitted no-ops
retain their contracts. Independent cleanup readers cannot observe intermediate
capacity/retention/recycle settings. Concurrent actual-file UTs verify complete
old/new snapshots, with optional-field/clamp and write-failure/retry controls.

Privacy pause, ignored applications, and sensitive-source checks happen before persistence, file writes, OCR, or index work. Cleanup reads current config periodically, protects favorites, respects recycle-bin policy, removes database rows through repository rules, and removes only positively owned orphan resources. The retention inputs are snapshotted into a `CleanupPolicy` value (`retention_days`, `max_items`, `recycle_bin_days`) before any work starts: the cleanup walks every resource root and canonicalizes every referenced path, so holding `Mutex<ConfigStore>` across it would stall every other config-reading command and the auto-sync worker's per-tick read. `enforce_history_cleanup_with_policy` therefore takes no `ConfigStore` at all. The scheduled worker uses `ConfigStore::load_existing` per tick: missing, invalid or unreadable config logs a failure and skips the run without creating, quarantining or replacing anything. Only startup uses the recovering loader. This prevents a failed policy read from changing a user's retention/capacity to defaults and deleting records. A later valid policy is applied on the next tick; real-worker UTs cover both invalid/missing policies and resumption.

The scheduled worker defers while the user may be browsing: `CleanupDeferral` (`retry` 15 s, `max_defer` 5 min) consults `any_window_visible`, which dispatches the main/float `is_visible()` check to the main thread with a bounded wait (a busy main loop conservatively counts as visible). Hiding the windows releases the sweep immediately; max deferral forces it even while a window stays visible, so retention always has an upper bound. Repository retention, capacity-eviction and expired-recycle deletes return the removed ids (`DELETE ... RETURNING id`), and a sweep returns `HistoryCleanupOutcome { deleted_ids }`. Both the scheduled worker and manual `enforce_history_cleanup` (which still returns the deleted count) record those ids in a bounded 4096-entry `CleanedHistoryIds` registry and emit `clipboard-history-invalidated` with `deletedIds` so loaded lists refresh. `was_clipboard_item_cleaned(id)` exposes the registry; `copy_clipboard_item` and `copy_clipboard_item_files` rewrite a missing record whose id is remembered to `CopyError::Cleaned`, while `CopyError::NotFound` keeps the `item not found: {id}` Display text that CLI/API 404 mapping depends on.

## Platform adapters

Manual text-copy adapters (`pbcopy`, `xclip`, `wl-copy`) call `bounded_command::wait_for_success` after writing stdin. Spawn/write/wait failures and non-zero or signal exits propagate to the copy caller; a completed failing helper cannot report successful copying. The shared fixture consumes stdin and exits 0/7 without touching a native clipboard. This status check adds no timeout, and macOS/Linux native compilation/runtime remain platform gates.

macOS capture tools (`pngpaste`, `imgpaste`, `osascript`, `sips`, and `plutil`)
use `bounded_command`: 600 ms per subprocess, a shared 3 s capture budget, output
caps and cancellation. Snapshot publication rejects an aborted budget.
`platform::macos_image` owns image fallback and icon conversion. Image bytes are
capped at 64 MiB before decoding; TIFF/PNG scratch files live in a unique owner-only
directory and are removed on success/failure. Converted icons are validated before
atomic publication. File size limits bound reads, not the helper's temporary disk
writes before its deadline. Portable fixture tests cover orchestration/cleanup;
native macOS tools and process-group behavior still require macOS CI/runtime.

Linux icon caching also stages source bytes with `copy_file_atomically`; failed
copies cannot leave a partial final cache file for later lookups to reuse. Cache
inventory resolves an app's recorded icon reference before the legacy keyed or
hashed names, and the same supported extension set drives orphan listing and user
deletion for PNG, ICO, SVG, JPEG/WebP and XPM files. Existing icon-lookup fixtures
and shared partial-write regressions cover these portable contracts. Native theme
lookup and WebView rendering remain Linux runtime checks.

The Linux ONNX compatibility shim's `_M_replace_cold` exports must accept the
implicit C++ `this` pointer before their five explicit arguments, for both char
and wchar_t. `scripts/test-glibc-compat.sh` exercises actual C++ member-call ABI
and overlapping replacements against copied-string expectations. A dedicated
Ubuntu 22.04 CI job runs it; Windows Rust checks cannot verify this shim.

macOS builds add Clang's `libclang_rt.osx.a` to binary link arguments from `src-tauri/build.rs`, using the path reported by `cc --print-file-name=libclang_rt.osx.a` only when it is absolute and exists. This resolves `___isPlatformVersionAtLeast`, referenced by ONNX Runtime CoreML objects on `aarch64-apple-darwin` but not supplied by Rust's weak std definition during the release link. If the archive cannot be found, the build emits a warning and keeps the original link behavior so the failure remains diagnosable.

The X11 quick-paste backend is also compiled by non-Linux unit-test builds for
type checking. Its unused-function allowance applies only to those test builds,
including macOS; Linux production code keeps normal dead-code diagnostics.

Linux monitor stop pipes use `pipe2(O_NONBLOCK | O_CLOEXEC)` so both flags are
set atomically and no partial initialization or child exec can leak a pipe end.
Wayland monitor setup bounds each protocol handshake to two seconds. Its event
loop uses prepare/read/dispatch with stop-pipe polling instead of blocking
roundtrips, and exits on compositor disconnect. A synthetic Wayland socket test
covers callback delivery, a stalled peer, stop wakeup, and disconnect.

CI rust-cache must point to `src-tauri -> target`; `cache-targets` is a boolean,
not a profile-directory list. Otherwise cache discovery looks for the absent
root Cargo.toml and dependency artifacts are rebuilt on each CI run.

Wayland source attribution shares the Sway `get_tree` / Hyprland `activewindow -j`
PID parser with quick paste. Capture includes the application's own PID; paste
filters it out. A compositor window ID must never be used as a `/proc` PID.

`platform/` contains shared traits/managers plus Windows, macOS, X11, and Wayland sources. `ForegroundApp` carries `name`, `exe_path` and `window_title`; only the Windows adapter fills `window_title` (raw foreground window title for web-source attribution) — other platforms keep it empty and source attribution degrades to app name only. The `PlatformClipboard::read_clipboard_source_url` trait method (default `None`) extracts the Chromium `SourceURL:` CF_HTML header line on Windows via `windows/html.rs::parse_cf_html_source_url`, whose scan is bounded to the header region so copied markup mentioning "SourceURL:" cannot shadow the real header; `ClipboardSnapshot` carries it as `source_url`. The capture worker writes web-source attribution into text/link `metadata_json` via `commands/capture/web_source.rs::web_source_metadata` (pure, cross-platform): only when the foreground exe stem is a known browser does it emit `{"schemaVersion":2,"web":{"title","url","domain"}}`, where `title` is the raw window title minus the browser display-name suffix and `url`/`domain` come from `SourceURL`; other apps keep `metadata_json: None` unless capture truncation flags (`truncated`, `originalSizeBytes`) are present. `platform/os_locale.rs` (`get_os_locale`) reads the OS UI locale for the `system` language setting — Windows `GetUserDefaultLocaleName`, macOS CoreFoundation (`platform/macos/locale.rs`), Linux `LC_ALL`/`LC_MESSAGES`/`LANG` — because the webview language follows the Chromium accepted-language list rather than the display language. macOS native declarations live in `platform/macos/ffi.rs`: one `ApplicationServices` block (CoreGraphics/Carbon/Accessibility/NSStatusBar) and one `CoreFoundation` block (`CFRelease`, `CFLocaleCopyCurrent`, `CFLocaleGetIdentifier`, `CFStringGetCString`) — CoreFoundation is not re-exported by ApplicationServices, and `locale.rs`/`quick_paste.rs` call through `platform::macos::ffi` instead of declaring their own. A wrong FFI symbol name only surfaces as `ld: symbol(s) not found` on the matching platform's CI (`docs/PITFALLS.md`). Windows is the primary wired runtime. File presence is not proof of native clipboard, hotkey, source-app, tray, or quick-paste completion; verify runtime wiring, target-specific tests, and real-platform evidence. Keep degradation capabilities accurate in `RuntimeInfo` and in `PlatformInfo.platform_notes`. The Wayland profiles are classified from session environment variables (`WaylandCapabilities::detect` / `classify`) rather than a live protocol handshake, so keep them aligned with the `linux/wayland/mod.rs` compatibility matrix and treat them as reporting, not as proof that the clipboard or shortcut paths work. On macOS the accessibility note is driven by a real `AXIsProcessTrusted` probe, while asking the system to grant the permission is still unwired. Non-Windows hotkey dispatch is implemented by the historical `windows/hotkey_stub.rs` facade, `native_hotkeys.rs` (macOS/X11 main-thread registrations), `modifier_input.rs` (10 ms modifier samples), and `linux/wayland/hotkeys.rs` (authorized GlobalShortcuts portal sessions). Each loop has a stop signal and join; queued UI operations never block the loop during shutdown. On Windows the dispatch loop is joined after the message loop, float-panel toggles run on a blocking worker, and a dispatcher whose message loop had to be leaked is not joined. `quick_paste.rs` restores macOS/X11 targets by native id plus pid, checks focus and held modifiers/keys before injecting paste, and rejects stale owners. The Windows quick-paste path polls `GetAsyncKeyState` and waits up to 400 ms for Ctrl/Shift/Alt/Win to be released before sending `Ctrl+V`. `linux/wayland/paste.rs` supports Sway/Hyprland with wtype through bounded subprocess calls. A retained 150 ms foreground tracker runs independently of configured hotkeys. Modifier sampling uses x11rb so disconnects return errors instead of entering Xlib process-wide fatal handlers; stale native hotkey events are drained before replacement registrations. Portal `Session.Closed` carries a details map and clears availability. Unix instance liveness treats EPERM/inconclusive failures as live and only ESRCH as dead.

Windows global hotkeys register with `MOD_NOREPEAT` so holding a chord cannot toggle the window repeatedly. Windows image capture copies the DIB bytes while the clipboard is locked and decodes/encodes PNG only after `CloseClipboard`. Copying an image record on Windows goes through `write_clipboard_image_and_files_with_self_trigger`: it keeps the existing `CF_HDROP` file reference, path text and self-trigger marker and additionally writes a bottom-up 32-bpp `CF_DIB` plus a `CF_BITMAP` created from the stored PNG before opening the clipboard; a decode or allocation failure is logged and degrades to the existing file-only write. `CopyContext` registers both the path text hashes and the image media hashes and cancels both if the write fails. X11 native text reads stop at a 64 MiB ceiling, and the X11/poll monitors exit when their capture receiver disappears instead of blocking a restart. Tray/main-window show paths do not record one of the application's own windows as the quick-paste target. The 500 ms poll fallback reads `read_clipboard_sequence()` first when the platform provides it and skips all text/file/image reads on an unchanged sequence, avoiding macOS helper-subprocess churn.

On Windows, every main-window hide/show path goes through `platform::hide_main_window` and `platform::restore_main_window` (or the Tauri commands wrapping them). Hiding calls only `Window::hide()`: WebView2 does not render for a hidden HWND — `requestAnimationFrame` and frame production stall, so no "wait until the page presents a frame, then show" protocol can work — and the hidden window keeps its last painted surface, so restoring `show`s that frame immediately. Do not reintroduce `ICoreWebView2Controller::IsVisible(false)` / `ICoreWebView2_3::TrySuspend` here: the suspension saved hidden memory, but the `Resume` that a show needs re-creates the composition surface, and the window blinked to the backdrop a few frames after it appeared (visible as a content flash in the light theme). `platform::enable_child_clipping` sets `WS_CLIPCHILDREN` on the main window at creation so tao's `WM_ERASEBKGND` brush (which fills the whole client rectangle) cannot cover the WebView2 child for a frame. `restore_main_window` only calls `unminimize` when the window is actually minimized, because `ShowWindow(SW_RESTORE)` on a restored window repaints it right after it became visible. Every main-window hide/show path (close-to-tray, tray restore, toggle hotkey, Escape, paste-to-previous-app, float-panel detail, onboarding and single-instance wake) must use these helpers.

The float panel is a second, on-demand WebView. `commands::float::start_float_idle_reaper` destroys it after ten minutes continuously hidden (60 s poll; any visible observation resets the clock), releasing its renderer process; every show path already rebuilds on demand. Outer bounds persist across close/restart in `conf.json` as `window.floatPanelBounds` (`WindowConfig::float_panel_bounds`, written through `ConfigStore::set_float_panel_bounds`): the float page saves after header-drag end, debounced resize (250 ms), hide, and close via `save_float_panel_bounds`, while `toggle_float_panel` and the idle reaper persist the native outer bounds before hiding/destroying. `position_float_panel` restores the process-local idle capture first, then persisted bounds, or the configured corner on first use; `geometry::clamp_window_bounds_to_work_areas` picks the work area with the largest overlap (then nearest center) and clamps the inset-corrected outer bounds onto it with the 260×320 float minimum, so a disconnected monitor cannot strand the panel off-screen. All toggle/hotkey/tray hide paths stay untouched, and this does not license suspending the main window (see above). `toggle_float_panel` treats any visible panel as open: it hides a visible panel even when focus is on another window (so `Alt+V` from the main window closes it) and otherwise shows and focuses it. The float page hides itself through its own `WebviewWindow` handle after a successful `copyPaste` click and on `Escape`; a failed paste keeps the panel open so the user can retry.

Window opacity/effects are posted to the UI thread. `apply_webview_transparency` uses Win32 alpha, macOS NSWindow alpha, or Linux GTK opacity. Tauri >=2.12.1 exposes transparency without the obsolete `macos-private-api` opt-in; do not reintroduce that target-only dependency feature or `macOSPrivateApi` config overlay, which older manifest validation compares against only the main dependency declaration. macOS maps acrylic/mica to native Vibrancy materials. `linux/x11/effect.rs` sends/clears the KWin-compatible blur hint; Wayland blur requests return an explicit unsupported error while opacity remains available. Disabling whole-window opacity restores native alpha to 100% before CSS supplies background-only translucency. `GeneralConfig::theme_is_dark` resolves the native dark-state from the same `theme`/custom-background precedence and luminance threshold as the frontend; Windows acrylic/mica pass that state (`DWMWA_USE_IMMERSIVE_DARK_MODE`, with a light/dark acrylic tint before build 22523), an off effect resets the attribute after clearing, and the main window re-applies the effect on `ThemeChanged` while `theme == "system"`. `get_window_effect_capabilities` reports the platform's acrylic/mica support (Windows build thresholds, macOS, Linux X11 vs Wayland) so gating never relies on platform guesses; every main-thread apply emits `window-effect-result` (`{ effect, applied, error? }`).

## CLI and loopback API

`commands/api.rs::start_api_and_publish_port` owns listener startup followed by
`conf/api.port` publication. A publication failure stops/joins only the listener
that this call started, then returns the write error (plus any stop failure).
An already-running/bind failure returns before publication and must not stop an
existing listener. Temporary-file and real-loopback UTs verify successful discovery,
publication-failure closure/retry, and preservation of an already-running server.

macOS/Linux CLI paste reads (`pbpaste`, `wl-paste`, `xclip`, `xsel`) share
`cli/mod.rs::read_clipboard_output` and `BoundedCommandExt`: 600 ms per helper,
a 64 MiB stdout ceiling, strict UTF-8 and successful-exit validation. Errors
propagate before a paste can save any row; Linux retains its existing ordered
helper fallback. stderr is discarded by the shared runner, so failure diagnostics
retain the helper name and exit status. Portable subprocess UTs exercise the
same reader body on Windows; native adapters/process-group cleanup still need
macOS/Linux CI or runtime evidence. Manual writer waits remain a separate path.

The HTTP reader accepts an optional single decimal `Content-Length`, bounded by
the existing body limit. Duplicate lengths (even identical), malformed/overflowing
values, invalid header names/lines and any `Transfer-Encoding` are rejected before
authorization or endpoint dispatch. Chunked bodies are unsupported; never interpret
encoded framing or a conflicting length as clipboard text. Read/framing failures
use the existing connection-close/error-log path and cannot emit mutation events.
Loopback UTs check HTTP status, exact stored bytes and callbacks for valid requests,
plus no database writes for rejected framing and truncated bodies.

`POST /paste` validates body UTF-8 before interpreting raw text or JSON. Invalid
bytes receive HTTP 400 without a saved row or mutation callback; never replace
them with U+FFFD and report a successful import. A legitimate U+FFFD character,
Unicode and whitespace remain unchanged in both supported body forms.

API query parameters use form decoding: raw `+` becomes a space before percent
decoding, while `%2B` remains a literal plus. This supports conventional HTTP
client encoders for multi-word searches. Path segments use percent decoding
without changing raw plus signs, so item IDs retain their identity. Malformed
UTF-8 percent escapes are still rejected.

`POST /paste` saves through `Database::save_item_returning`, which reads the
canonical upsert row inside the same immediate transaction before commit. Its
reply retains existing favorites, custom titles, rich formats, tags, icons and
original creation time instead of substituting the newly constructed input.
`save_item_with_result` shares validation/publication/upsert with the ID-only
`save_item`; result preparation errors roll back the row, tags and outboxes.
The callback reads its transaction and must not reenter Database.

The listener owns every accepted connection's socket clone and join handle.
Stop closes all retained sockets before joining handlers, interrupting delayed
request reads and response writes; an already executing database operation may
complete, but no handler outlives a successful stop. Finished handlers are reaped
during normal serving, and connection slots are released on unwinding as well.

Accepted API sockets explicitly switch to blocking mode before applying read/write timeouts.
Windows may inherit the listener's nonblocking flag; a timeout alone does not clear it, so
delayed request bytes would otherwise cause an immediate `WouldBlock` disconnect. The
delayed-request regression forces this socket mode on every platform.

The loopback mutation-notification UT reads replies through their Content-Length
and checks the HTTP status and complete JSON body before inspecting callbacks.
Waiting for EOF can report a Windows connection reset after a complete reply;
framed reading still rejects missing or truncated response bytes.

`main.rs` separates GUI and process CLI execution. `cli/mod.rs` implements list/search/copy/paste/delete/export/stats over the same configured database path as the GUI. `cli/api/` splits the loopback server into `mod.rs` (lifecycle), `http.rs` (transport, auth, and responses), and `routes.rs` (endpoints); it starts during setup on an ephemeral `127.0.0.1` port only while `localApiEnabled` is true (default; the settings panel can disable it and stop the running listener, and explicit start/stop/status commands remain available), writes the bound port to `conf/api.port`, enforces configured limits, and retains a stoppable listener/thread lifecycle. A shared token slot lets `reset_local_api_token` rotate the credential of a running listener live. `item_operations.rs` owns `CopyContext`, complete-record copy/usage ordering and single-item
membership operations for native default GUI copy, CLI and API. Text/link copy writes plain
text; media resolves existing originals/managed resources through the same resolver. Image records on Windows also expose native `CF_DIB`/`CF_BITMAP` clipboard pixels while preserving the file reference. Missing
resources produce tagged errors, never title-text fallback. GUI remote media is materialized
before invoking copy; CLI/API require local resources. Formatted paste remains separate.
Successful OS writes stay successful if usage persistence fails (logged, no promotion).
In-process CLI/API use the shared self-trigger guard and invalidate desktop caches/events;
standalone Windows writes also set the private clipboard marker. Standalone macOS/Linux
cannot share the GUI memory guard, so cross-process self-trigger suppression remains limited.
`ExternalChangeWorker` compares `PRAGMA data_version` on the GUI's same connection every
500 ms, clears search cache and emits history invalidation after external connection commits,
including usage changes without search outbox entries. Detection is eventual and can wait
behind the database mutex. It is independent of lazy/background indexing and stopped/joined
through unified shutdown. Native WebView/OS behavior and macOS/Linux CI remain separate gates.

## Unified shutdown

`BackgroundOperations` owns at most one active tags, backup and sync slot. The
non-clone operation guard releases its slot even on unwinding; matching IDs protect
against stale cancellation. Before worker joins, shutdown rejects new operations,
cancels all slots and waits up to 30 seconds on a condition variable, logging timeout.
This registry wait is separate from the auto-sync worker's existing join fallback and
is not a bound on total application shutdown time.

Portable backup commands report progress through the registry. Binary transfers check
cancellation every 64 KiB and at EOF; validation checks entries/rows; restore checks rows
and the final pre-commit boundary. Encrypted creation checks cancellation before and after
the KDF and every 64 KiB; encrypted validation checks each frame and the final counter
boundary; encrypted restore checks staging and apply boundaries. Cancellation preserves an
existing output archive, rolls back the current restore transaction and removes newly
published resources. Local filesystem calls and a single SQLite busy wait remain
non-preemptible.

`stop_runtime_services()` signals sync cancellation first, waits for background-operation cancellation, then stops the external-change observer, auto-sync worker (it is a background SQLite/S3 writer that must not outlive a storage snapshot) and scheduled auto-backup worker, then cleanup, clipboard auto-clear, clipboard monitor, capture, OCR, thumbnail, hotkey, local API, and search-sync services. A poisoned managed lock never skips a stop: the guard is recovered with `into_inner()` (matching `state.rs`) so background writers still stop through teardown. The Tauri `ExitRequested` path invokes it; ordinary window close may hide to tray. Every new worker/listener/server needs a stop signal, retained join/unlisten handle, idempotent stop behavior, integration with normal exit/tray exit/interrupt/restart as applicable, and drop/stop tests or a documented verification gap. Background threads must never call a Tauri API that blocks on the main thread while the main thread may be joining them: `refresh_tray_recent_menu` posts its `tray.set_menu` work through `run_on_main_thread` instead of calling it directly, because `set_menu` blocks on the main thread and the capture worker is joined there during shutdown. If `ctrlc::set_handler` fails (a foreign handler installed first), the failure is logged so the missing unified interrupt path is diagnosable.

## Backend change checklist

- keep business logic in focused modules and `lib.rs` as the boundary;
- return explicit errors through Tauri and avoid partial cross-resource updates;
- add focused Rust tests for repository, schema, hash, cache, worker, and path invariants;
- follow the maintenance workflow: focused UTs per fix, then the full verification gate after all fixes;
- update this reference and `data-contracts.md` when runtime ownership or cross-layer contracts change.

### Portable backups and file staging

PPaste extraction also uses `platform/private_directory.rs` before writing its
embedded SQLite database. `export/ppaste.rs::ExtractedDatabase` owns one exclusive
UUID directory and its `PPaste2.db3` PathBuf; write/read errors and normal drop
remove that directory including SQLite sidecars. Drop the guard after reading,
before materializing imported rows, to minimize temporary-data lifetime.
Image rows that omit width or height read only the encoded image header with
`ImageReader::into_dimensions()`; they must not decode the full pixel buffer
during import. No conversion through a lossy path string is needed. Native Windows DACL UTs
cover the DB/WAL/SHM under a public parent; Unix permission tests need Unix CI.
Abrupt process exit and OS refusal to delete are outside drop cleanup guarantees.

Portable-backup scratch creation uses `platform/private_directory.rs` before any
record/resource write. Unix uses an exclusive directory with mode 0700; Windows
CreateDirectoryW receives a protected DACL with one current-process user SID grant
that child files/directories inherit. It cannot inherit public temp-parent grants.
Existing entries or failed creation return errors without changing/reusing them.
`platform/windows/security.rs::with_current_user_acl` owns the extracted process
token/LocalAlloc ACL helper; API tokens retain NO_INHERITANCE and their existing
create/rewrite/read behavior. Real Windows ACL and file tests cover shared parents,
children, Unicode/long paths and cleanup; Unix mode/runtime remains a platform gate.

`content::file_store::store_atomically` exclusively creates its empty sibling
temporary file before invoking a writer. Callbacks open/write/copy to that reserved
file; they must not use `create_new`. Its short process/sequence name does not
include the target basename, keeping legal long target components usable.
NUL-containing target paths are rejected before staging or callback invocation.
A collision fails before population or cleanup,
preserving the preexisting entry and target. Population failures (including partial
writes) and flush/publication failures remove only the owned stage and retain the
target. This reserves ownership against preexisting entries; it does not fence
external tools that replace the staging path during population.

Restored originals are published into the record role's managed root: image records
use `paths.images`, file records use `paths.files`. A shared archive entry used by
both roles gets one copy per root; remapping is cached by role and entry name.
This preserves the sync uploader's root-containment contract. Publication is lazy
over referenced entries, and cancellation/transaction rollback removes new files
from both roots. Derived previews/icons are still discarded.

Portable-backup validation distinguishes preview from restore. Both validate every row,
including duplicates, and retain identity sets for cross-row uniqueness. Preview drops each
body after validation/counting; restore retains it for the atomic apply. Progress uses a
separate processed-row counter, so EOF cancellation and manifest counts do not depend on
the retained vector length. The opt-in `export/backup/scale_bench.rs` measures actual
preview RSS/time with synthetic archives; see `docs/archive/PERFORMANCE_V1_8.md` for limits.

`export::backup` implements `.clipbackup` ZIP bundles of active records and original resource bytes: manifest v1 when no portable metadata exists, or v2 with `metadata.jsonl` for completed OCR text, active tag colors, auto-tag rules and saved searches (`export/backup/metadata.rs`, bounded/validated, no credentials/privacy rules/CSS/other settings). Before archiving, creation drops path references that are not regular files (directory-valued file captures, missing/imported placeholders) while preserving tags/other metadata; a valid history row must not abort the whole bundle. Export uses the snapshot visitor, streams binaries and spools JSONL to disk; the Tauri command snapshots `BackupPreferences` under the config lock and releases it before database work. Derived previews/icons and other configuration are excluded. Restore first copies the archive to private scratch space, validates entry names/counts, SHA-256, expanded sizes, record constraints and metadata references, then remaps every known resource reference to newly published flat files under the matching managed image/file root. A strict SQLite transaction applies items, completed OCR (matched by image content hash, inserted only when the local row lacks OCR) and tag colors (fill only empty local colors), skips duplicate content and rolls back on any other failure; rollback removes the newly published files. After commit the Tauri restore command holds storage_maintenance_lock, merges auto-tag rules/saved searches local-first through `ConfigStore::merge_restored_preferences` (updating `CaptureState` compiled rules and emitting `general-settings-changed` on change), calls `enqueue_missing_ocr` when an OCR engine is available, and clears the search result cache/invalidates history and tags based on imported-item, OCR and tag-color counts. It reports retention limits without truncating during restore. The snapshot visitor holds the DB mutex during export; very large exports may delay capture.

Per-file backup filtering and remapping share source priority: a nonempty
`storagePath` selects the captured body, then the legacy `path` alias;
`originalPath` is a fallback only when both are absent/empty. If the selected body is missing or a directory,
creation drops the file slot and preserves the row. A surviving, possibly edited
original cannot substitute for an unavailable captured copy. Other available
multi-file bodies still archive with their own bytes; original-only entries retain
their existing fallback. Remapping normalizes per-file legacy `path` to
`storagePath` and removes the alias, so archive/restore cannot retain old machine
paths. This matches JSON import/copy support for legacy file lists. Later open/read
errors still fail atomically.

`FileStore::save_file` now hashes while streaming source bytes into an exclusively created staging file (64 KiB buffer), avoiding a second full read. Hash and size describe exactly the bytes written when the file is published. If a live source grows past the copy cap, staging stops at/below that cap and the remaining source is hashed for the existing pass-through fallback; the partial stage is removed. Flush/fsync and atomic publication remain unchanged. Read/write failures remove only the owned stage. This bounds staging writes, not the lifetime or total reads of an unbounded growing source.

### Scheduled local encrypted backups

`commands/export/auto_backup.rs::AutoBackupWorker` implements the default-off scheduled local backup worker (`export.autoBackup`). It mirrors the `ClipboardAutoClearWorker` lifecycle (stop flag, wakeup channel, bounded join, `Drop` stop) and is started in `lib.rs` after the auto-sync worker as `Mutex<Option<AutoBackupWorker>>` (a spawn failure is logged and stores `None`); `shutdown.rs` stops it after the auto-sync worker. Every 30 seconds it reads `ConfigStore::auto_backup_settings()` (normalized settings with the password left as its stored envelope/marker, so the poll does not touch the OS credential store). `AutoBackupConfig::next_run_ms` anchors on `lastRunMs`, else `enabledAtMs`, plus the normalized interval; an enabled schedule without an anchor is due immediately so the first tick establishes one. A settings-fingerprint change (including a changed password hash) clears the worker's in-memory retry throttle; disabled/not-due ticks clear it too. When due, the worker claims the `BackgroundOperations` Backup slot; if another backup owns the slot it returns without consuming the schedule. It marks the fallback throttle before running so a failed persistence of `lastRunMs` cannot cause a backup on every poll. The shared `run_auto_backup_operation` snapshots `(auto_backup_config(), BackupPreferences::capture())` under the config lock, releases it, validates the config, creates the destination folder if needed, writes an encrypted `CLIPENC2` `.clipbackup` through `create_backup_with_progress`'s atomic output using `auto_backup_file_name` (`clipboard-auto-YYYYMMDD-HHMMSS[-N].clipbackup` in local time, `-2`/`-3`… on collision), then rotates only matching scheduled files beyond `keepCount` via `prune_auto_backups` (other files in the folder are untouched). Success records `lastRunMs`/`lastStatus = "success"`/`lastPath` and emits `export-config-changed`; failure records `"failed"` with `lastError` and logs the reason (without the password). A cancellation caused by unified shutdown is not recorded as a failed run, so the next launch retries when due; a user-cancelled run still records the failure. The manual `run_auto_backup_now` command uses the same operation slot and run path on the blocking pool and returns `AutoBackupRunResult { path, byteCount, rotatedCount, ranAtMs }`. Validation failures use the stable messages mapped by the frontend (`scheduled backup folder is required/missing/must be an absolute path/is not a directory`, `scheduled backup password is required/missing`, `backup password is too long`); the configured folder path, password, last path and last error are never included in diagnostics. The scheduled password is protected through the shared `protect_stored_secret` helper (`SecretAccount::AutoBackupPassword`, `export.autoBackup.password`), which `set_sync_config` also uses; plaintext fallback when the OS store is unavailable is logged prominently, and failed saves discard prepared secret generations and restore the previous in-memory config.

## System appearance

GeneralConfig defaults the app theme to system, preserving explicit legacy choices.
`theme_background(system_dark)` ignores saved palette hints in system mode and
falls back to light when the preference is unavailable. The main window stays
hidden until the frontend hydrates the resolved theme; it is always transparent
with no native backdrop, so theme changes need no native surface alignment.
Frontend media listeners own live app/code-theme changes and are released
on teardown. Native GTK/OS delivery and visual first frames require the matching
platform; focused config UTs verify temporary-file persistence and resolution.

### Imported resource metadata validation and legacy references

`content/resource_metadata.rs::validate_metadata_json` validates an optional JSON object/null, string/null root paths and object-only `files` arrays with string/null path fields. JSON import validates before path sanitization and reports invalid rows; transactional import/restore and incoming sync mutation apply use the same validator. Sync failure rolls back rows and cursor together. Unknown non-path extension fields are retained; no schema/IPC change is needed.

Cleanup and resource reference counts decode metadata row by row in Rust, avoiding SQLite JSON extraction of raw string slots. Valid shapes include the legacy per-file `path` alias. Already-stored structurally invalid but parseable JSON retains all nonempty string leaves as possible resource references, including recycled records. This conservative recovery can retain extra files, never removes stored metadata, and does not infer unknown strings are safely discardable. Unparseable JSON returns an error and defers deletion/reference-based rename; repair requires an explicit reviewed correction of that record. The ancillary latest-file lookup guards JSON input and object-slot extraction. Native/real SQLite tests cover orphan reclamation beside a retained malformed shared reference.

### Batch paste target lease

`commands/config/paste_batch.rs` owns one process-local opaque UUID lease. `begin_paste_batch` consumes the remembered target once, rejects a concurrent live batch and returns null without a valid external target. `validate_paste_batch({token})` guards staging; `paste_to_previous_application({batchToken?})` reuses that lease, while omitted tokens retain single-item take-once behavior and reject overlap with an active batch. `end_paste_batch({token})` releases only the matching lease. No config/schema change is needed. Idle leases expire after 30 seconds and every lease has a five-minute absolute limit.

The first item accepts this process's foreground or the captured target; later items require the same target identity/focus. One item is in flight at a time; queued native work rechecks cancellation/focus, and Windows checks foreground/PID again after modifier release before SendInput. Failures invalidate the native lease. The bulk controller snapshots selection, stops after the first failure, keeps failed/unprocessed/newly selected rows, and releases its lease in finally. Existing paste cleaning/format writers remain shared through PasteItemHooks.batchToken. Real bridge tests cover a consumed target across three items, loss of focus before staging and no-target refusal. Native delivery timing and non-Windows focus behavior remain unverified until matching runtime/CI evidence; a returned SendInput success alone is not application-content confirmation.

Update comparison uses semver::Version::cmp_precedence, retaining prerelease ordering and ignoring build metadata. A single v prefix, whitespace and abbreviated numeric cores (1 / 1.2) remain accepted; malformed or extra components fail closed. Provider latest-release selection and tagged release-note lookup stay separate from precedence; this does not add a prerelease channel.

The save capability command uses the same managed_source_path authorization as Save As and runs filesystem/database work in spawn_blocking. It accepts only a record ID; external references remain unavailable for Save As, and the actual copy revalidates paths after preflight.

`export/backup/codec.rs` implements the frozen CLIPENC2 authenticated stream documented in `docs/ENCRYPTED_BACKUP_DESIGN.md`: 49-byte header, PBKDF2-HMAC-SHA256 with 600,000 fixed iterations and backup-domain salt, AES-256-GCM frames bound to index and plaintext length through nonce and AAD, and typed record/resource/final frames with ordering, size, resource SHA-256, final counter and EOF checks. `aes-gcm`, `hmac` and `pbkdf2` are regular dependencies; keys and plaintext buffers use `Zeroizing`, and a failed encoder write poisons the stream. `export/backup/encrypted.rs` adds direct encrypted creation (resources before records, no plaintext ZIP/records spool, optional trailing metadata lines after all item records counted in the final record count), ciphertext-scratch validation/preview, and two-pass restore that re-scans ciphertext and stages only referenced resources in their role's managed root before the existing bundle transaction. `export::backup` dispatches ZIP versus CLIPENC2 by file magic; `inspect_resource_backup` exposes format detection and the existing backup commands accept optional `password` arguments wrapped in `Zeroizing` (empty password is rejected, omitted create keeps ZIP). Scratch directories write a `.clipboard-backup-scratch` marker and startup cleanup removes only matching stale directories older than 24 hours. `BackupPanel` defaults to encrypted `.clipbackup` while keeping an explicit legacy ZIP option; Windows native isolated-profile create/preview/restore evidence is recorded in `docs/NATIVE_VERIFICATION.md` Item 7, and macOS/Linux remain unverified.

The sync crate requires zstd >=0.13.4 (within 0.13) and Cargo.lock selects zstd-safe 7.4.0, removing the older-context/streaming safety advisories. The wire format, encryption and limits remain unchanged; focused wire UTs cover plaintext/encrypted and chunked round trips, invalid envelopes and decode budgets. docs/DEPENDENCY_REACHABILITY.md records remaining advisory scope.
