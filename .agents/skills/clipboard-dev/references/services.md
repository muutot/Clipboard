# Frontend Services and State

Frontend services are the preferred Tauri boundary. Keep direct `invoke` calls in routes/components only for behavior that has not yet earned a reusable wrapper; when several call sites appear, move the contract into a service.

## `settings.ts`

`generalSettings` is a Svelte writable store with `updateSetting`, `merge`, `initialize`, `flush`, and `destroy` helpers. Field validation and normalization (`settings/validators.ts`, `settings/normalize.ts`), the localStorage fallback plus legacy migration (`settings/storage.ts`), and window config/position (`settings/window.ts`) live in `services/settings/`; `settings.ts` keeps the store, the general settings IPC calls, and the public re-exports. `windowConfig` is a separate module-level writable store (`launchAtStartup`/`closeToTray`/`singleInstance`) with `ensureLoaded` and an optimistic `update` that rolls back on failure. It loads once at import time so the lazy General panel reads the real value on first mount instead of flipping from the default; do not fetch window config per panel.

Desktop flow:

Window-config writes use their own ordered queue and project pending field edits
over the last confirmed backend value. A failed operation removes only its own
pending edit; it cannot restore an older snapshot over later writes. Hydration
also overlays pending edits, and writes await that initial baseline. The focused
`services/settings/window.test.ts` covers different-field rollback, same-value
reaffirmation, successive failures, and edits during hydration.

1. start from normalized defaults;
2. subscribe to `general-settings-changed` before hydration;
3. read `get_general_settings` from Rust;
4. migrate legacy browser/localStorage values once when the backend reports they are needed;
5. track actual edits as nested field patches, including edits before hydration;
6. debounce patches for 120 ms through `set_general_settings` (`{patch}`); nested objects merge, arrays replace, and `null` clears an optional field;
7. apply the command response with any newer pending edits overlaid, and refresh after broadcasts skipped during a write. `flush()` drains edits arriving during that refresh too. Failed writes retain their fields underneath newer edits for an explicit retry or later edit; they never restore an older snapshot or spin on errors.

`utils/settings/settings-patch.ts` owns diff, composition (preserving deletion markers), and application. Migration uses the same patch queue and removes legacy keys only after a successful save. Backend patch merging uses the current config under the same serialization lock as worker transitions, persistence, live side effects, and broadcasts, so independent windows cannot overwrite untouched fields. The full `{settings}` command form remains available for explicit replacement.

Browser-preview flow uses localStorage and the browser `storage` event. Do not describe localStorage as the desktop source of truth.

When changing settings, update normalization, valid unions, numeric ranges, cloning of nested values, legacy migration, backend `GeneralConfig`, UI, and `settings-reference.md` as applicable. Call `flush()` before a lifecycle boundary when pending persistence must be guaranteed.

## `local-api.ts`

`local-api.ts` is the desktop-only wrapper for the local loopback API settings: `getLocalApiSettings()` (`get_local_api_settings`), `setLocalApiEnabled(enabled)` (`set_local_api_enabled`), and `resetLocalApiToken()` (`reset_local_api_token`), each returning `LocalApiSettingsInfo {enabled, running, port, token}`. All three use `invokeTauriRequired` with a desktop-only error, so browser preview rejects instead of fabricating a token or endpoint. See `backend-architecture.md` for the listener and credential lifecycle.

## `settings-window.ts`

`settings-window.ts::openSettingsWindow(section?)` is the shared opener for the standalone settings window, used by the main toolbar and detail panels. Outside the desktop runtime or while a call is already in flight it returns immediately. It looks up the existing window by the `settings` label: when present, it emits `settings-navigate-section` with `{ section }` (when a section was requested), logs navigation failures without aborting, and focuses the window; otherwise it creates the same `760×640` frameless window at `/settings` or `/settings?section=<encoded section>`, with the existing 3 s reveal fallback and `app.settingsOpenFailed` error toast. Focused tests live in `settings-window.test.ts`.

## `clipboard.ts`

`clipboard.ts` is the IPC-facing service module. Pure display-text helpers
(`getDisplayTitle`, `getDisplayRemainingLines`, generated/custom title detection) live in
`src/lib/utils/content/display-text.ts`, and the persisted→view mapping (`toClipboardItem`,
`parseResourceMetadata`, size labels, source tone) lives in `services/clipboard/mapping.ts`.

`hydrateClipboardItem` loads a summary through `get_clipboard_item`, coalesces only
in-flight requests, and fails on missing records. When `was_clipboard_item_cleaned(id)`
confirms automatic cleanup removed the record, it rejects with
`ClipboardItemCleanedError` instead of the generic missing-record error. Native default
text/link copy passes only the id to the backend, which reads the full record; it never
hydrates a body into the WebView. Media materialization, formatted paste and browser
copy hydrate where needed; the main route hydrates detail, inline editing and bulk copy.
Format availability uses `hasHtml` on summaries. List summaries display persisted bytes
rather than a truncated character count. First drag of an unhydrated row prepares its
content and cancels that drag. Only the item store retains full bodies; matching content
hashes preserve them across summary refreshes, and a changed hash replaces them. Spare
search-cache string payloads are bounded to 16 MiB as well as the configured row limit
(visible views retain their own references).

Owns the record boundary and list operations:

- writing text/image/html with self-trigger registration;
- loading active and deleted pages (`loadClipboardHistory(limit, offset, filter?)` passes an optional `HistoryFilterArgs` `{kind, favorite, tag, sourceApp, dateFromMs, dateToMs}` to `list_clipboard_items` so filtered pages are fetched from the backend);
- searching with offset, limit, optional sort rules and combined history filters (`searchClipboardHistory` returns a `SearchPage`: mapped `items` plus the backend `totalCount`/`truncated`, so pagination ends on the true total and truncation is announced);
- favorite/delete/restore/permanent/batch operations;
- tag persistence (`persistTags(id, tags)` invokes `set_clipboard_item_tags`; `persistBatchAddTags(ids, tags)` invokes `batch_add_tags` to append tags atomically to every active id);
- tag management wrappers for the settings tag manager: `listAllTags()` (`list_all_tags` → `TagInfo[] {name,count,color}`), `renameTag(old,new)` (`rename_tag` → affected-count), `deleteTag(name)` (`delete_tag`), and `setTagColor(name,color)` (`set_tag_color`);
- source-app listing and content-action detection;
- `PersistedClipboardItem` → `ClipboardItem` mapping (including `tags` parsed from `metadata_json.tags`, `truncated`/`originalSizeBytes` parsed from the capture truncation metadata, and optional search-hit `searchMatch` preserved from search responses);
- resource metadata parsing and display title/size helpers.
- `materializeClipboardItem(item)` invokes `materialize_clipboard_item` immediately before a remote image/file action needs local paths and coalesces concurrent frontend callers by item id. It preserves explicit command failures; a failure whose id `wasClipboardItemCleaned` remembers becomes `ClipboardItemCleanedError`, and ordinary list/search/hover paths never call it.
- `copyClipboardItem(item, hooks?)` is the shared copy path used by the main route and the float panel. Native default copy invokes `copy_clipboard_item(id)` and uses its usage-updated boolean for optional promotion; the backend owns the OS write and usage stamp. Browser copy and formatted paste still use `recordSuccessfulUsage` after the write. Failed writes never stamp/promote; failed metadata persistence is logged without turning a successful OS copy into a copy failure. Text copy also awaits completion so per-row operation guards remain active.
- `deriveTextEditPatch(item, content)` is the pure title/preview/size rule for in-place edits (media rename in place, text regenerates its title unless `customTitle`); the route keeps persistence and the four-copy fan-out.
- Text "Save as new" (`saveAsNew` on the main route) invokes `save_clipboard_item_as_new` once — do not reintroduce a frontend `duplicate_clipboard_item` + `update_clipboard_text` pair for that flow (it was non-atomic and collided with `UNIQUE (kind, content_hash)`).
- `isClipboardItemCleaned(error)` and `wasClipboardItemCleaned(id)` identify records removed by automatic cleanup (`ClipboardItemCleanedError`, the `{kind: "cleaned"}` copy rejection, or the `was_clipboard_item_cleaned` command). `copyClipboardItem`, `copyClipboardPath`, `transformClipboardItemText`, `transformClipboardItemTextAndPaste`, `pasteClipboardItem` and `pasteToPreviousApp` show `toast.itemCleaned` instead of a generic failure toast; the bulk controller and main route detail loader use the same check on hydration failures.
- `pasteClipboardItem(item, mode, hooks?)` is the shared paste-to-previous-app path. `mode` is `plain` | `format` | `clean` | `auto`; `auto` picks the richest representation by kind (text/link prefer HTML, image/file materialize first). It reads `pasteCleaningEnabled`/`pinCopiedToTop` from `generalSettings`, calls `persistLastUsed`, and shows the mode/kind-specific success or failure toast. Route wrappers (`plainPaste`, `formatPaste`, `cleanPaste`, `doubleClickPasteItem`) only resolve the item and pass `moveToTop`.
- `transformClipboardItemText(item, operation)` hydrates a summary, transforms `textContent || title` through the backend `transform_text` command, writes the result through `writeClipboardText`, and shows the shared transform success/failure toast. It returns a boolean outcome; empty transform results are written, malformed responses, missing records, and invalid transform input fail without touching the clipboard, and browser preview fails explicitly instead of copying unchanged text. `transformClipboardItemTextAndPaste(item, operation, hooks?)` shares the hydration/transform step and only on success calls `pasteToPreviousApp` with a staging `writeClipboardText(result)` callback and `toast.transformPasteSuccess`/`toast.transformSuccess`/`toast.transformFailed`, so a transform failure never writes the clipboard or invokes native paste; it returns `PasteOutcome`. The shared metadata in `utils/content/text-transforms.ts` defines `TextTransformOperation` and `buildTextTransformMenu(resolve, prefix)`: primary entries (trim whitespace, strip URL tracking parameters, strip HTML, strip Markdown, remove blank lines, sort lines, remove duplicate lines, JSON format/compact, timestamp/date conversion, Base64/URL encode/decode, uppercase/lowercase) plus a nested "More" submenu for strip whitespace, strip newlines, collapse whitespace, MD5, SHA-256, and SHA-512. `transformItem`/`transformPasteItem` on the main route resolve the loaded item and forward the callbacks.

Paste returns `PasteOutcome` (`pasted`, `copied`, `failed`) through every mode and
fallback. A successful OS write with unavailable target/browser preview is `copied`;
a refused restore (no target) also reports the copy-success toast and `copied`;
hydration or write errors are `failed`. When the OS write succeeded but restoring
the previous application itself fails (focus/hide/injection error), the single-item
path falls back to `copied` with an info toast. `paste_to_previous_application`
rejects with a tagged `PasteDeliveryError` (`{ kind, message }`, kebab-case kinds
`elevated-target`, `focus-lost`, `modifier-held`, `accessibility-permission`,
`unsupported`, or `failed`). `pasteFailureToastKey` maps those kinds to
`pasteElevatedTargetCopied` (Windows UIPI/administrator target),
`pasteFocusLostCopied` (focus verification failed; the previous window closed,
was switched, or never regained focus), `pasteModifierHeldCopied`,
`pasteAccessibilityPermissionCopied`, and `pasteUnsupportedCopied`; `failed`,
unknown kinds, and legacy platform strings fall back to
`pasteRestoreFailedCopied` (legacy strings still recognize accessibility,
unsupported desktop, UIPI, modifier-held, and focus phrases). Toasts show only
localized explanation text — never the raw backend message or the target
application name. If `paste_to_previous_application` returns `false`,
`isQuickPasteUnsupported()` reads `RuntimeInfo.capabilities.quickPaste` so an
unsupported desktop reports `pasteUnsupportedCopied` instead of pretending a target
was merely missing; supported platforms keep the mode-specific copy toast. The
content is already on the clipboard, so a failure toast would be false. The bulk
merged path keeps `failed` for delivery errors because nothing was delivered; when
`beginPasteBatch` returns no target and quick paste is unsupported, the controller
shows `pasteUnsupportedFailed` instead of the generic `pasteFailed`. Existing
single-row callers retain their toast behavior. Bulk paste is merged, not looped: `planBulkPaste`
(`utils/store/bulk-actions.ts`) joins the hydrated selection into ONE payload —
plain text when no row carries HTML (rows separated by a single newline, the same
separator and media-as-path-text rules as `planBulkCopy`), or one HTML payload
concatenating each rich row's stored CF_HTML fragment with escaped block
fragments for the rest, plus the plain-text fallback — and `pasteBulkPayload`
stages it through `write_clipboard_text`/`write_clipboard_html` and delivers it
with a single `paste_to_previous_application` under the batch lease. The merged
design replaced the per-item loop because the next staging landed 23–30 ms after
the previous Ctrl+V injection, before the target finished reading the clipboard
(item N pasted item N+1's content); one write cannot race itself, and no
per-item delay is used. A refused or failed delivery keeps every selected row
for retry; success clears only the contributed IDs, stamps each with
`persistLastUsed`, and reports the row count. Mounted controller tests use the
real paste service with synthetic clipboard/target failures.

Async bulk paste/favorite/tag completion clears only its own processed IDs from the
current selection. A different row selected while IPC is pending remains selected;
undelivered paste rows remain only if the user still has them selected. The mounted
controller tests cover successful/copied/failed paste and delayed favorite saves.
`bulk.svelte.ts::bulkAddTags(tags)` normalizes and dedupes the input, refuses empty,
deleted, or incompletely loaded selections, optimistically merges each row's tags
through `item-mutations.run`, and returns a boolean for the dialog. Persistence uses
the atomic `batch_add_tags` command; success shows a toast and clears only the applied
IDs, while a false result or rejection rolls the optimistic tags back, keeps the
selection and reports the failure. The batch dialog and route integration tests use
this service/controller contract.

`utils/store/item-mutations.ts` coordinates main-route favorite/title/tag and
soft-delete/restore writes, plus batch favorite/soft-delete/restore. It retains only touched confirmed fields and pending
edits, projecting them into the same `ItemStore`; there is no second record map.
Per-row promise dependencies serialize overlapping writes, including batches;
disjoint rows remain concurrent. A rejection or false result removes only its edit.
Full canonical metadata records acknowledge same-valued fields and supersede already sent
edits, while unsent local intents remain visible. Partial updates confirm only
changed tracked fields, so OCR/usage patches cannot confirm a failed favorite.
History/search call `acceptRecords(records, deleted)` only for accepted pages,
passing false for active/search and true for the bin query. Content events call
it without membership, since persisted DTOs do not carry the receiver's `deleted`
flag; capture/upsert confirms active membership. Explicit deleted/restored IDs
use `acceptMembership` before event folding, including same-valued flags. The
queue treats omitted `deleted` as active (false), not as a separate third state.
Tag rename/delete transforms use confirmed tags, rather than a
pending draft. Unloaded records are not reinserted; teardown invalidates reply
projection and prevents queued IPC from starting. Failed restores clear bin
suppression and reselect only still-deleted rows; failed deletes reselect only
still-loaded active rows. Bulk-delete snapshots cover only removed hard/permanent
IDs, so completion cannot repeat a soft rollback already owned by the queue.

Pending removal snapshots use `item-store.ts`'s `createRemovalRollbackGuard`.
Canonical `removedIds` and history-invalidation deletions invalidate only the
tracked affected IDs, including rows already absent after an optimistic removal.
Rollback skips their fields, reinsertion, detail slot and old selection; failure
also leaves their recycle-bin suppression intact. Single removal, clear and bulk
paths release snapshots on completion, and teardown invalidates pending snapshots.
Soft-delete/restore field ordering and continuous failures use the field queue;
permanent/hard removals retain these separate snapshot semantics.

Bulk-delete completion restores only the failed transactions' captured records
and detail slot. Successful rows retain their optimistic/canonical state and any
later restore or reload; completion must not repeat deletion/removal or reset the
recycle-bin paging suppression already established when the action began.
Before mutating, `bulkDelete` asks for confirmation when the selection contains
recycled rows (they are permanently deleted); `bulkPermanentDelete` always asks.
The confirmation runs through `services/ui/confirm.svelte.ts::confirmDialog` and a
cancelled dialog leaves the store and selection untouched. A failed bulk restore
reports `app.restoreFailed` (not the delete-failure copy). When every selected
loaded row is recycled (`allSelectedDeleted`), the main route wires BulkBar to
`bulkRestore` and `bulkPermanentDelete` instead of paste-all/favorite/tag:
`bulkRestore` flips `deleted` through the shared field queue with deleted-history
suppression and reselects still-deleted rows on failure, while
`bulkPermanentDelete` confirms, snapshots the affected rows, calls
`batch_permanently_delete_clipboard_items`, and rolls back removed rows on failure.
Mixed or active selections keep the existing bulk-delete confirmation path.

Keep frontend mapping aligned with Rust serde names and `metadata_json`. `loadDeletedClipboardHistory` is the current deleted-list API name. Plain-text writes go through the `write_clipboard_text` command, whose platform adapter attaches the native self-trigger marker; the WebView's `navigator.clipboard.writeText` refuses to run while the window is hidden, which bulk paste hits after the first item. Rich-format writes go through `write_clipboard_html` (`{html, plainText, rtf}`) on Windows for the same reason — the adapter writes CF_HTML plus the plain-text/RTF forms and attaches the marker from the plain text. When a desktop adapter reports the native writer as unsupported (macOS/Linux), `writeClipboardHtml` falls back to `navigator.clipboard.write`; other backend errors still propagate. Image writes still register a compatible self-trigger hash before touching the system clipboard. `readClipboardText()` is the read counterpart (`read_clipboard_text` command, fallback `navigator.clipboard.readText()` outside Tauri) used by the shared editor context menu; it never writes, so it registers no self-trigger.

Image writers retain the `string[]` receipts returned by the matching
`mark_self_triggered` commands. If the OS write fails, the matching unmark command
receives `{registrations}` for that attempt only. Failed registration leaves an
empty receipt list and authorizes no cleanup; success retains markers until expiry.
This protects overlapping same-content writes across windows/native/API/tray paths.
`clipboard-self-trigger.test.ts` covers delayed failure, registration/cleanup failure
and browser fallback; native clipboard delivery remains a platform runtime gate.

## Invoke-wrapper services

| Service             | Responsibility                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | Runtime fallback                                         |
| ------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- |
| `storage.ts`        | storage status/config, per-kind stats/deletion, path changes, search rebuild/validation, DB repair, performance, icon cache (list/delete/replace), export/import (`get_export_formats`, `get_import_formats` with `{id,label,extension}` entries, `export_to_file` with favorites/date-range/content-type filter options, `import_from_file`), portable backup and scheduled local backup wrappers, and the S3-only sync boundary (`getSyncConfig`, object-based `setSyncConfig` including `allowPlaintextUpload`, typed `testSyncConnection`, `runSync`, `rotateSyncNamespace` — destructive namespace rotation, empty password disables encryption, `isPlaintextUploadConfirmationError` for the backend plaintext-confirmation block) | nullable/empty values where declared                     |
| `sync-run.ts`       | Pure helpers (no IPC) for the backend `sync-run-finished` event: event-name and status/source constants, `SyncRunFinishedPayload` (timestamp, error and camelCase `SyncRunResult` counters including `skippedResources`/`pendingEntries`) and `parseSyncRunFinished` validator that rejects malformed payloads                                                                                                                                                                                                                                                                                                                                                                                                                           | pure functions; no Tauri dependency                      |
| `keyboard.ts`       | get/configure/delete/reset arrays of shortcuts by action; validates the structured `shortcut-conflict` and `registration-failed` rejections (`isKeyboardShortcutConflict`, `isKeyboardRegistrationFailure`, `parseKeyboardRegistrationFailure`); `getHotkeyRegistrationFailures()` / `dismissHotkeyRegistrationFailures()` bridge the backend's persistent registration-failure status                                                                                                                                                                                                                                                                                                                                                   | nullable or command result                               |
| `hotkey-notice.ts`  | Pure helpers (no IPC) shared by the main route and settings panel: `HOTKEY_REGISTRATION_FAILED_EVENT` / `HOTKEY_REGISTRATION_CLEARED_EVENT`, `HotkeyRegistrationFailure` parsing/validation, `upsertHotkeyRegistrationFailure` (dedupe by action), `hotkeyActionLabel` (registry label key or numbered quick-copy label) and localized `hotkeyRegistrationMessage` keyed by `fallback`/`restoredShortcuts` (rolled back, default restored, disabled, plain conflict)                                                                                                                                                                                                                                                                     | pure functions; no Tauri dependency                      |
| `capture.ts`        | discovered apps, current ignore config, update ignored applications; privacy settings (`getPrivacySettings`/`setPrivacySettings`, including `autoClearClipboardMinutes`) and `isLocalOnlyBlockedError(error)` for recognizing the backend's local-only block markers so panels can show localized copy                                                                                                                                                                                                                                                                                                                                                                                                                                   | nullable or command result                               |
| `privacy-pause.ts`  | recording pause/timed-pause/one-shot-skip boundary: `PrivacyPauseState {paused, pauseUntilMs, skipNextCapture}`, `PrivacyStatus` plus `masterPasswordHashSet`, `PRIVACY_PAUSE_CHANGED_EVENT` payload validation, `getPrivacyStatus` (nullable outside Tauri), desktop-only `togglePrivacyPause`, `pausePrivacyFor(15\|30\|60)` and `setSkipNextCapture`, and `formatPauseRemaining`/`formatPauseUntil` display helpers                                                                                                                                                                                                                                                                                                                   | nullable status; desktop-only writes throw outside Tauri |
| `memory.ts`         | process-group/system/OCR memory diagnostics                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | `null` outside Tauri                                     |
| `diagnostics.ts`    | `exportDiagnosticBundle(path)` wraps the local-only `export_diagnostic_bundle` command and returns `{path, byteCount}`; the caller supplies the user-chosen destination (About panel owns the save dialog). Nothing is uploaded.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | throws outside Tauri                                     |
| `runtime.ts`        | safe `isTauriRuntime` detection, runtime capability query, `openDevtools()` (`open_devtools`, About panel + F12) and `isDevtoolsHotkey` (F12 with no modifiers)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | static browser fallback/`null`                           |
| `window-control.ts` | `showMainWindow()` and `hideMainWindow()` require desktop and invoke the backend-owned main-window lifecycle; they have no browser fallback                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | throws outside Tauri                                     |
| `startup-status.ts` | Startup recovery/failure boundary: `startupStatus` store, `initializeStartupStatus()` (awaited by root `load()`), `dismissStartupRecoveryNotice()`, `openStartupDirectory(target)` (boolean result; never exposes raw backend errors), `restartApplication()` (`restarted`/`blocked`/`failed`), `closeStartupWindow()`, and pure locale-key mappers for causes/generations/failure reasons                                                                                                                                                                                                                                                                                                                                               | `null`/no-op outside Tauri; desktop actions fail closed  |
| `locale.ts`         | `getOsLocaleName()` wraps `get_os_locale` (OS UI locale for the `system` language)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | `null` outside Tauri                                     |
| `update.ts`         | `check_for_update` (selected GitHub or GitCode release source; GitCode reads the release list and picks the highest stable tag)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | throws outside Tauri                                     |

Do not silently return `null` from a new wrapper unless the caller can distinguish “not in Tauri” from a command failure. Preserve the existing wrapper's error semantics when extending it.

## Background operation monitors

`startup-status.ts` gates the root layout: `load()` awaits `initializeStartupStatus()`; a `failed` status replaces the main UI with `StartupFailurePage`, while `recovered`/`schema-reset` shows `StartupRecoveryNotice` only in the main window until dismissed. `openStartupDirectory` forwards only the three backend targets and returns false for localized feedback.

`keyboard.ts::isKeyboardShortcutConflict` validates the tagged binding-save
rejection before the settings panel translates its chord and registry action
labels. `parseKeyboardRegistrationFailure` validates `registration-failed`
(`{kind, config, failures}`) so the panel can adopt the effective rolled-back
config and show the same localized failure text as the main-window notice.
Other failures use localized retry feedback, with diagnostics logged.
`hotkey-notice.ts` never parses the backend's English `error` prose: notice text
comes from `keyboard.registration*` messages selected by `fallback` and
`restoredShortcuts`.

`source-mapping.svelte.ts` is the module store behind web-source display names.
The root `+layout.ts` awaits `ensureSourceMappingRules` before first render;
`+layout.svelte` calls `destroySourceMappingRules` on teardown. Each window
registers `source-mapping-rules-changed` before reading `sourceMapping.rules`
through `get_source_mapping_rules`. The event carries only an invalidation;
`refreshSourceMappingRules()` also re-reads the backend after a panel save,
so a late save response cannot roll the shared cache back;
`readSourceMappingRules()` returns a clone of that refreshed cache so the
settings editor can display the same authoritative snapshot. Reads coalesce,
and a notification during a read discards that snapshot and requests a fresh
one before awaiting callers settle. Failed loads/listener registrations can
be retried; a new registration rehydrates changes missed while disconnected.
Destroy invalidates in-flight reads and releases even a late registration.
`createSourceMappingStore` supplies independent caches for lifecycle tests;
the mounted `source-mapping.probe.svelte` verifies derived-name reactivity.
The service exposes
`resolveWebSourceName(item)`: first matching user rule (domain suffix match or
title-keyword substring), then a built-in well-known-domain name, then the
page title truncated to 24 characters, then the raw source app. Browser
captures carry the `web` metadata blob (`{title,url,domain}`, schema version 2)
parsed into `ClipboardItem.webSource` by `clipboard/mapping.ts`.
Built-in names are typed domain/name pairs in `source-mapping-domains.ts`,
preserving multi-word brands such as `Stack Overflow`. That data-only module
is intentionally non-localized and excluded from the dotted i18n-key scan;
the resolver itself remains scanned. Rules keep precedence over built-ins,
and domain suffix matching applies to both user rules and built-in names.

`background-operations.svelte.ts` creates a mounted monitor for one backend slot
(`tags`, `backup`, `sync`). It polls `get_background_operation` every 500 ms after the
previous poll settles, discards stale responses, and clears timers on teardown.
`cancel_background_operation` requires the snapshot ID so an old window cannot cancel
a newer run. Remounts recover the current process-wide task. Cancellation errors are
localized by the caller; the monitor retains no clipboard payload.

## UI-only services

`ui/confirm.svelte.ts::confirmDialog(options, signal?)` owns one window-local
confirmation at a time. A newer request cancels the previous caller. An optional
AbortSignal lets a panel cancel only its own request on teardown; an already
aborted signal cannot replace another caller's dialog. Completion/replacement
releases that request's abort listener. The signal governs confirmation only,
not a backend mutation already submitted after acceptance.

`utils/settings/custom-css.ts` parses with CSSOM in a constructed stylesheet or an inert document,
promotes style declarations, caches the last compiled source and owns one style element.
`applyGeneralSettingsToDocument` applies it after the theme/font values. The root layout
also subscribes specifically to CSS settings so every WebView responds to saved changes;
its capture-phase recovery key listener and subscription are removed on teardown.

| Service                 | Responsibility                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| ----------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `toast.ts`              | listener-based toast pub/sub; public producer is `showToast(message, type?, duration?)`                                                                                                                                                                                                                                                                                                                                                                                                       |
| `capture-notice.ts`     | reason-only `capture-notice` event contract: reason union/validation (`paused`, `skippedOnce`, `ignoredApp`, `sensitiveContent`, `clipboardUnstable`, `unsupportedContent`, `storageUnavailable`, `saveFailed`), optional `sensitiveKind` category union/validation on `sensitiveContent`, localized message keys (including per-category sensitive messages), settings-section routing (`capture_privacy` / `capture` / `storage_paths`) and warning/error tone; never carries captured text |
| `paths.ts`              | writable `iconsDir` used to resolve source icon keys                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `settings-bootstrap.ts` | applies font/theme variables to `document.documentElement`                                                                                                                                                                                                                                                                                                                                                                                                                                    |

`settings-bootstrap.ts` is used at startup; per-panel live preview code must remain consistent with it. Do not create a second divergent theme/font mapping. Long-lived windows that outlive the settings window (settings page, float panel) subscribe to `generalSettings` and re-apply it to the document on remote changes; the root layout bootstraps once at load and owns the live custom CSS subscription.

System theme resolution ignores saved palette hints and follows
`prefers-color-scheme`, defaulting to light when unavailable. The root layout
re-applies document colors and automatic code highlighting on OS changes only
in system mode, and releases its listener on teardown. Bootstrap updates both
native surfaces for opaque main/settings/float windows; transparent main
windows retain their transparent native surfaces. The settings window uses
`settingsBg`. Focused UTs are `settings-bootstrap.test.ts`,
`utils/settings/theme.test.ts` and `routes/theme-layout.test.ts`; native OS
appearance delivery and visual composition still require platform verification.

## Main route state boundaries

`src/routes/+page.svelte` intentionally owns high-level collection/UI state: active/deleted pagination, search request IDs, loaded items, the frontend search-result cache, selection, detail mode, filters (including available tag names from `listAllTags`), and runtime event reconciliation. Services own IPC and record mapping; cards own rendering and controlled callbacks. It subscribes to `privacy-pause-changed` before reading `getPrivacyStatus`, applies a status snapshot only when no newer event arrived, runs a 1-second countdown timer only while a timed pause is active, and passes a compact recording-status chip (`paused` with countdown, or `skipNext`) to `Toolbar`; clicking the chip opens settings at `capture_privacy`.

Paste logic lives in `clipboard.ts` (`pasteClipboardItem`), not the route. When `pasteCleaningEnabled` is set, plain/format paste run `transform_text` with `cleanPaste` first; format paste falls back to writing the cleaned plain text (instead of HTML) whenever cleaning changed the content, since URL/whitespace cleanup cannot be applied reliably inside markup, and reports that cleaned-plain-text outcome (`formatPasteCleanedSuccess`/`formatCopyCleanedSuccess`) instead of the format-success toast. `format` passes the stored `rtfContent` to `writeClipboardHtml(html, plainText, rtf)`, which writes `text/rtf` alongside `text/html`/`text/plain` so RTF-preferring apps keep formatted paste.

Double-click paste (`doubleClickPasteItem`, enabled by the `doubleClickPaste` setting which defaults on) resolves the loaded item and delegates to `pasteClipboardItem(item, "auto")`: text/link items prefer the HTML representation when the item has `htmlContent`, otherwise plain; image/file items first materialize (the same wrapper used by copy, detail, fullscreen and save), then image items re-fetch the verified local image via `convertFileSrc` and file items use the multi-file `textContent` JSON list or primary `resourcePath`. When `doubleClickPaste` is off, the card's double click falls back to `ondetail`.

Content rows in `clipboard-items-changed` omit `deleted`; the shared event folder
retains each loaded record's current recycle-bin flag while replacing content.
Only `deletedIds` and `restoredIds` change that membership, and `removedIds` drop
the record. Editing tags on a recycled record must not move it into active history.

Events currently crossing windows/runtime include:

- `clipboard-item-added`
- `clipboard-history-invalidated`
- `general-settings-changed`
- `keyboard-config-changed`
- `hotkey-registration-failed`
- `hotkey-registration-cleared`
- `source-mapping-rules-changed`
- `settings-font-changed`
- `tray-open-settings`
- `onboarding-replay-requested`
- `viewer:open`
- `privacy-pause-changed`
- `capture-notice`
- `sync-run-finished` (validated through `services/sync-run.ts`)
- OCR download progress events emitted by the backend.

Search exact event names and payload types before modifying producers or consumers; update `data-contracts.md` when a durable event contract changes.

## Service change checklist

- Match frontend invoke argument names with Rust command parameter names and camelCase serialization.
- Update return types, null/error handling, and every caller together.
- Preserve browser-preview behavior when it is intentional; do not let demo behavior masquerade as desktop completion.
- Clean up event listeners and store subscriptions.
- Update tests and the matching service/data reference in the same commit.

Auto-tag services expose optional sourceApp/kind conditions and previewAutoTagRules, previewAutoTagHistory, applyAutoTagHistory. History results contain matchedCount, changedCount and up to 20 samples. Applying uses the current draft; saving is separate.

Portable backup wrappers in storage.ts: `inspectResourceBackup(path)` maps to `inspect_resource_backup` and returns `"zip" | "encrypted"`; `createResourceBackup(path, password?)`, `previewResourceBackup(path, password?)` and `restoreResourceBackup(path, fingerprint, password?)` map to the matching backup commands. `password` is optional and omitted from the invoke payload when undefined (legacy ZIP callers keep the old shape); a defined value is sent as the `password` argument so an empty string is still explicit. File operations run on the blocking pool. Preview is read-only; restore returns ImportSummary. The backend selects format by magic and requires the password for encrypted files.

Scheduled local backup wrappers in storage.ts: `getExportConfig()` maps to `get_export_config` and returns `ExportConfigInfo { autoBackup: AutoBackupConfigInfo }` (`enabled`, `intervalHours`, `directory`, `keepCount`, `hasPassword`, `lastRunMs`, `lastStatus`, `lastPath`, `lastError`, `nextRunMs`; never the password); `setExportConfig(update)` sends `{ update }` to `set_export_config` (`ExportConfigUpdate`: `enabled`, `intervalHours`, `directory`, `keepCount`, optional `password`) and returns the refreshed info; `runAutoBackupNow()` maps to `run_auto_backup_now` and returns `AutoBackupRunResult { path, byteCount, rotatedCount, ranAtMs }`. All three use `invokeTauriRequired` with a desktop-only error. `AutoBackupPanel` owns their UI, FIFO saves, and the `export-config-changed` listener.

Main-route controllers receive live settings/query/filter getters and a shared ItemStoreView. Search flushes settings before the first request and owns debounce/request generations. History owns keyset/recycle-bin pagination and suppressed IDs. Bulk operations use the existing affected-item rollback helpers. window-lifecycle owns native listeners and the settings subscription, while window-bounds retains geometry debounce/restore logic.

The main route reconciles delayed detail hydration with the current store record,
merging only body fields with a matching returned content hash and preserving later
metadata or an already loaded body. Float-only pending requests track item/tag/capture
updates and delete invalidations separately until entering the detail view. Late
materialization may replace the whole row only if the original immutable store
object is still current; stale completion is discarded and can be retried.
Accepted media materialization retains the current record's `deleted` flag:
the returned persisted DTO contains body/path data but omits recycle-bin membership.
Opening image/file details in the recycle bin must not promote the row into active history.

## Search interaction diagnostics

`controllers/search.svelte.ts` starts `utils/search/search-paint-latency.ts` when the search
effect sees a changed query, not from the header input callback: the query state update and the
effect run are delivered before the search box's `input` event, so a handler-started interaction
would never belong to the search it measures. Every query change is therefore measured, including
type-to-search, suggestion/history picks, inline suggestions and saved searches. Only accepted
first-page text searches report after Svelte tick plus two animation frames; stale, hidden,
disposed and over-60-second observations are discarded. This is an
approximate rendered-frame boundary, not an OS compositor measurement. `storage.ts` invokes
`record_search_interaction_latency(durationMs)`; `PerformanceSnapshot.searchInputLatency`
keeps the latest 1,000 durations in memory, separate from backend `searchLatency`. No query
text or clipboard content is retained. Statistics uses existing metric-card primitives.

Broad history invalidation clears the spare search cache before reloading so an external
CLI deletion cannot be promoted from an obsolete cached page.

Window-bounds persistence retains a failed write for retry only if no newer captured bounds are queued. An older IPC failure must not overwrite a later move/resize awaiting persistence; `window-bounds.test.ts` exercises that interleaving.

### Batch paste target lease

`commands/config/paste_batch.rs` owns one process-local opaque UUID lease. `begin_paste_batch` consumes the remembered target once, rejects a concurrent live batch and returns null without a valid external target. `validate_paste_batch({token})` guards staging; `paste_to_previous_application({batchToken?})` reuses that lease, while omitted tokens retain single-item take-once behavior and reject overlap with an active batch. `end_paste_batch({token})` releases only the matching lease. No config/schema change is needed. Idle leases expire after 30 seconds and every lease has a five-minute absolute limit.

The first item accepts this process's foreground or the captured target; later items require the same target identity/focus. Windows targets must be live external windows: `is_external_paste_target` rejects zero handles, zero PIDs, and our own process before a single-item paste or batch lease is used. The Windows paste path hands activation to the target before hiding the main window, because Windows only lets the current foreground process transfer it; a hidden panel cannot focus the target for the next item. `focus_quick_paste_target` is the single verification authority: it validates HWND/PID, attaches to the current foreground thread when needed to call `SetForegroundWindow`, checks its result, and polls until the target is actually foreground. If the target is already foreground it returns early, so re-activation from a background process cannot turn into a false failure. One item is in flight at a time; queued native work rechecks cancellation/focus, and Windows checks foreground/PID again after modifier release before SendInput. Failures invalidate the native lease and are logged through the leveled release logger. The bulk controller snapshots selection, stops after the first failure, keeps failed/unprocessed/newly selected rows, and releases its lease in finally. Existing paste cleaning/format writers remain shared through PasteItemHooks.batchToken. Real bridge tests cover a consumed target across three items, loss of focus before staging and no-target refusal. Native delivery timing and non-Windows focus behavior remain unverified until matching runtime/CI evidence; a returned SendInput success alone is not application-content confirmation.
