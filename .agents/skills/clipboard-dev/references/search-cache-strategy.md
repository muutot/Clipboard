# Search Pagination and Cache Strategy

Active list/search rows use SQLite body projections (2048 text characters, no rich-text
bodies) from `storage/repository/summaries.rs`. Sorted cache entries own these summaries,
with a 16 MiB string-payload ceiling; an oversized result is returned but not retained.
The frontend spare cache applies a 16 MiB UTF-16 string budget plus its row limit.
These budgets bound cached string payloads, not exact allocator or process memory.

Search currently has three distinct pieces of state. Do not collapse them conceptually:

1. backend Tantivy ID cache in `src-tauri/src/search/index.rs`;
2. active paginated search results, the `indexed` id view of the item store;
3. frontend spare-result cache, the `cache` id view of the same store.

## Frontend item store

`src/lib/utils/store/item-store.ts` is the single source of truth for every loaded
record. `ItemStore` holds `byId: ReadonlyMap<string, ClipboardItem>` plus four
id-only views — `historyIds`, `indexedIds` (`null` = no search displayed),
`cacheIds`, and the single `detailId` — so two views cannot disagree about a
record's content: there is only one record to read. `+page.svelte` drives
`createItemStoreView()` from `item-store-view.svelte.ts`, which owns the only
reactive declaration (`$state.raw` plus `$derived` projections exposed through
getters) and keeps the plain `Map` out of Svelte's deep proxy. See
`docs/PITFALLS.md` for why the runes live in that module and not inline.

The main route installs a field reconciliation hook from `item-mutations.ts`.
Favorite/title/tag and soft-delete/restore (single/batch) writes project pending fields into the same
record map over their last confirmed values. Accepted native history/search pages
call `acceptRecords` before store folding, including same-valued fields; request
generation checks remain ahead of that callback. Canonical updates supersede sent
edits; unsent queued intents remain visible. Partial OCR/usage patches do not
acknowledge unchanged metadata fields. Accepted native pages explicitly confirm
active (false) or bin (true) membership; deleted/restored ID events confirm it
before folding. Ordinary content DTOs never confirm the receiver-owned `deleted`
flag, which the queue normalizes from omitted to false.

Invariants every mutator preserves, asserted after each operation in
`item-store.test.ts`:

- `byId` holds exactly the union of the four views; a view never displays an id
  the map lost, and a record that leaves every view is released from the map.
- One id may appear in several views at once (that overlap is the point), but
  never twice inside one view.
- Every mutator is pure and returns the next store, so the route reassigns
  `itemStore.current` and no write can be applied to one view only.

The rune contract itself (projections recompute on a store replacement, records
stay plain objects) is covered by `item-store-view.test.ts`, which mounts
`item-store-view.probe.svelte` with `mount()`. A plain `.test.ts` has no
reaction context, so `$derived` values created there are unowned and go stale —
rune behaviour cannot be asserted without a component.

## Cross-window convergence

Each WebviewWindow holds its own item store; the float panel cannot share the
main route's instance (separate JS realms). Two mechanisms keep them in step:

- `clipboard-items-changed` (see `data-contracts.md`) carries what a mutator
  changed. Both routes fold it through `utils/store/item-changes.ts`, so a favorite
  toggled in the panel lands in the main window and vice versa.
- The float panel derives visible rows from deletion/favorite state and reloads
  on focus, `clipboard-item-added`, membership/content changes in
  `clipboard-items-changed`, and `clipboard-history-invalidated` (import/sync/
  cleanup). Each reload invalidates the previous request, so stale responses
  cannot resurrect rows removed by a newer event. Usage-only events patch persisted timestamps and optionally reorder
  loaded history without reloading. Component tests in `routes/float/float-page.test.ts`
  cover deletion, favorite filtering, restoration, and full invalidation.

Anything that adds a new item-level mutator must broadcast, or the other window
silently keeps the old row: a command that takes no `AppHandle` physically
cannot emit, which is how this drifted for so long.

## Backend Tantivy ID cache

`SearchIndex` stores `cached_ids: Mutex<Option<(String, usize, Option<(i64, i64)>, Vec<String>, usize)>>`.

- Key: normalized query plus requested `max_results` plus the resolved date range.
- Hit: query matches, cached maximum is at least the new maximum, and the resolved date range matches; return only the requested prefix plus the stored total match count. The `Count` collector records every match (not just the capped `TopDocs`), so the total stays truthful even when the id list was truncated at `max_results`; a first capped call already reports the full total. The date range is part of the key because relative phrases ("今天", "本周", "本月") resolve against `Local::now()`; without it a cache entry created before midnight would serve yesterday's range after midnight.
- Miss: query differs or requested maximum grows; run Tantivy again and replace the cache.
- Empty query stores/returns an empty ID set.
- `apply_changes()` clears cached IDs after index mutations and reloads the reader, so a subsequent search reflects the commit without callers having to reload explicitly.
- `begin_full_rebuild()` clears cached IDs before rebuild.
- `clear_cached_ids()` bumps an internal generation counter. A concurrent `search_all_ids` captures the generation before it reads and only repopulates the cache when the generation is still unchanged, so a write cannot be followed by a stale id list; both `apply_changes()` and `begin_full_rebuild()` clear again after the reader reload to drop a snapshot stored during the commit window.

## Backend SearchResultCache

`SearchResultCache` in `src-tauri/src/commands/clipboard/types.rs` stores fully-sorted, fetched `ClipboardItem` results plus the true match total and the truncation flag, keyed by `(query + combined filter, sort_rules, max_results, local_date_bucket)`. The local calendar-day bucket invalidates the cache at the next local midnight so relative-date queries cannot serve a stale range.

- Hit: slice `[offset..offset+limit]` directly from the cached vector and return it with the stored total/truncation; no DB or index access needed.
- Miss: re-run the full search pipeline (Tantivy → SQL fetch → sort) and cache the result.
- Usage stamps clear this cache explicitly: `record_item_usage` (called by the `set_clipboard_item_last_used` command and the tray copy path) drops the cached result after `set_last_used` succeeds, because usage is device-local, writes no `search_outbox` event, and would otherwise leave a cached `lastUsedAt` page serving the pre-usage order.
- `rebuild_search_index` clears this cache before and after rebuilding, including
  a returned error after a partial index change. The final clear fences pages
  and write tokens obtained during the rebuild; then `search-index-changed`
  refreshes displayed queries, even for an empty rebuild. Tantivy independently
  invalidates its `cached_ids` around each reader update.
- `search_clipboard_items` also clears this cache when it applies pending outbox events, so stale pages are not served after a mutation; see lazy sync below.
- Each cache miss captures a generation/day token before querying candidates. Cache publication checks that token under the same mutex used by `clear`; an in-flight request cannot repopulate a cache invalidated by usage, synchronization, or a local midnight boundary.
- A sorted-result cache hit requires an exact `max_results` match. Both increasing and decreasing the candidate cap invalidate it: slicing a sorted vector cannot reproduce a smaller relevance-selected candidate set.

`search_clipboard_items` obtains a configured maximum, asks Tantivy for candidate IDs plus the true match total, fetches the complete bounded candidate set from SQLite, applies frontend sort rules globally, caches the full sorted result with its total/truncation, and only then slices the requested offset/limit. It returns a `SearchPage` envelope (`items`, `totalCount`, `truncated`); `truncated` is set when index matches beyond `max_results` were dropped, and the frontend (`searchClipboardHistory` → `SearchPage`) drives `searchHasMore` from the total and shows a truncation notice instead of ending pagination silently. `ClipboardRepository::get_items_by_ids` must read every requested active ID in safe query chunks and reconstruct caller order. Sorting after slicing breaks ordering across page boundaries and is forbidden. `apply_sort_rules` sorts stably on purpose: when sort fields tie, the incoming Tantivy relevance order deterministically remains the fallback order (an unstable sort permutes tied elements for larger inputs).

The frontend default and omitted command sort rules both use `lastUsedAt DESC`.
That comparator reads only stored `last_used_at_ms`; persistence initializes missing
usage at creation/import and schema v2 backfills legacy NULLs. It never compares
usage with creation at query time. Custom creation-time rules remain available.

### Lazy sync on search

The capture thread and other mutation commands write to SQLite (triggering `search_outbox`) but do not themselves touch Tantivy. Index freshness is guaranteed by outbox draining, which runs either lazily on the search command or in a background worker, depending on `GeneralConfig.search_index_sync_mode`:

All `SearchSynchronizer` instances share the target index's synchronization mutex. Hold it from reading outbox events through resolving documents, committing the index, and acknowledging events. Full rebuilds hold the same lock across clearing, enqueueing, draining, and marking completion. The Tantivy writer lock alone cannot prevent an older document snapshot from overwriting a newer drain after its outbox events have already been acknowledged.

- `"lazy"` (default): `search_clipboard_items` drains the outbox via `SearchSynchronizer::sync_until_idle` before consulting the cache or Tantivy:
  - Empty outbox: one cheap `SELECT ... LIMIT` and no reader reload; the result cache is preserved so pagination stays a hit.
  - Pending events: Tantivy is updated, `cached_ids` is cleared by `apply_changes`, and the result cache is cleared so the re-query reflects newly captured or mutated items.
  - Sync failure is logged and swallowed so a broken index does not block search; results may be stale until the next successful sync or rebuild.
- `"background"`: a `SearchSyncWorker` started at app startup owns a dedicated database connection and polls the outbox every 500 ms, applying changes via the same `SearchSynchronizer`. The search command skips the blocking drain entirely (no outbox probe), so capture-heavy workloads do not add latency to the search hot path. The worker clears the `SearchResultCache` through an `on_changes_applied` callback. It also retries a required full rebuild (`SearchIndex::requires_full_rebuild`) on each tick, so a failed startup `initialize` does not leave the index incomplete for the whole session. Settings start/stop the worker immediately. The managed worker mutex serializes transitions, failed spawn/save preserves the previous mode, and search falls back to lazy draining unless a worker is actually running.

This is the only Tantivy search entry point; the CLI/local API uses SQLite scanning and is unaffected. Startup, `rebuild_search_index`, and storage-kind deletion still sync explicitly. Storage-kind deletion drains its own outbox, so it must clear `SearchResultCache` directly before returning; relying on the "pending events cleared the cache" search path would serve deleted rows from a cached page.

Any new index mutation path must invalidate `cached_ids`. Add a regression test showing an old query result cannot survive an upsert, delete, or rebuild.

First-page searches flush pending settings before invoking the backend; stale requests are checked again after that await. Normalization clamps stored `display.searchPageSize` to `searchPageSizeLimit`, so the slider, persisted value and requests agree.

Live search-worker transitions derive their mode from the merged target of a full setting or patch (`apply_general_settings_with_worker`), including `searchIndexSyncMode` in a frontend patch. The patch resolves again at persistence after worker preparation, preserving unrelated updates made during preparation. Real config fixtures cover both mode directions, unrelated patches, preparation without the config lock, and spawn/save rollback including disposal of a prepared worker.

## Frontend search request lifecycle

The main route debounces a first-page indexed search by `searchDebounceMs`
(default 300 ms, normalized 0–1000). When it is 0 the controller enters manual
mode: typing neither queries nor bumps the request generation, and the search
box's Enter (`commit-query` → `commitSearchQuery` → `controller.commitSearch`)
performs the first-page search instead. Any nonzero value keeps the automatic
debounced path. Changing the value re-runs the search effect via
`searchSettingsKey`, so the new mode applies without a restart.

- Outside Tauri (browser preview) there is no backend: the effect defers one
  `filterDemoSearchResults` pass over the loaded demo history
  (`src/lib/utils/search/demo-search.ts`) into the `indexed` view via a `setTimeout(0)`.
  The write must stay asynchronous — the effect also reads `itemStore.current`,
  so writing it inside the effect body self-invalidates the effect and freezes
  the query after the first keystroke.
- Empty queries and recycle-bin filtering do not use Tantivy. Single characters and recognized date queries search the full backend history.
- `searchRequestId` discards stale first-page responses when the query/effect changes.
- `searchEpoch` (bumped by history/item/capture/tag invalidations and background `search-index-changed` events) re-runs the search effect; cancelling the in-flight request alone would drop a search that landed during the event and never retry it.
- The same effect reacts only to a narrow `searchSettingsKey` derived from `display.searchPageSize`, `searchPageSizeLimit`, and `searchSortRules` (the values themselves are read with `untrack`); any of these settings changing invalidates first-page and pagination request IDs before re-querying, while an unrelated settings change no longer restarts the search or resets pagination.
- Successful first pages replace the `indexed` view (`replaceViewItems`) and set `indexedQuery`, `searchOffset`, `searchTotalCount`/`searchTruncated`, and `searchHasMore`. An empty first page still switches the view on, so the panel shows "no match" instead of falling back to the history list; `closeSearchResults` is what returns to "no search displayed".
- `loadSearchPage()` uses `searchLoadRequestId`, the current offset, and `display.searchPageSize` for scroll pagination, and drops ids already in `indexedIds` before appending so OFFSET drift cannot produce a duplicate keyed-each key.
- `searchHasMore` is bounded by both the true total and configured candidate cap (`searchOffset < min(totalCount, maxResults)`); an empty page still ends pagination as a backstop.

### Rune preview

The independent `rune/` spike does not share the release cache described above. As of 2026-12-06
(agent-171), its main window debounces the search query by `SEARCH_DEBOUNCE` = 300 ms, mirroring the
release `searchDebounceMs` default: `State::query_settled` restarts the quiet period on each new
trimmed text and queries only once the text has held still (`SEARCH_DEBOUNCE` in
`rune/crates/clipboard-app/src/main.rs`; `State::query_settled()` in `app/history.rs`, with UTs there;
`Tx::wake_after` in `app/input.rs` keeps the event loop alive until the deadline). It has
**no result cache** — no Tantivy ID cache, result cache, or frontend spare cache; each settled query
opens a read-only SQLite connection and scans (`dsh/rune-search-cache-design.md:11-17,51-80`). The
released build, by contrast, keeps the layered result/ID caches above with request-generation stale
guards and stale-while-revalidate list loading (`src/AGENTS.md:26`). Do not assume release cache
invariants apply to Rune, or copy Rune's cache-free behavior into release documentation.

When changing query, filter, sort, or mutation behavior, audit both first-page and pagination request IDs. A stale pagination response must never append to a newer query. Keep offset reset and result invalidation together.

## Frontend spare-result cache

The pure maintenance logic lives in `src/lib/utils/store/item-store.ts` (`mergeSearchCachePage`, `promoteFromCache`, `trimLoadedHistory`) with Vitest coverage in `item-store.test.ts`; the route's `updateSearchCache(results)` stores first and subsequent-page search results whose ids the loaded active-history view does not already hold.

- Capacity is `searchCacheSize` (normalized 200–2000; default 500). Reducing it trims immediately, including without another search page, while preserving records referenced by other views.
- `cacheIds` records insertion order — the access order lives in the store now, so there is no second id list to keep in step.
- `promoteFromCache(loadedIds)` removes ids once normal history pagination loads them; the record itself stays in `byId` because the history view owns it.
- The cache is separate from the `indexed` view; it is not the source of search ordering.

### FIFO/LRU evidence

`searchCacheEviction` exposes `fifo` and `lru`. FIFO preserves an existing entry's insertion position when it appears in another result page; LRU moves that id to the end of `cacheIds`. Both policies evict from the front at capacity, and eviction only drops the `byId` record once no view references it. Loaded-history promotion removes the promoted ids from the spare cache.

## Loaded-history tolerance trimming

`trimLoadedHistory()` limits ordinary loaded history separately:

- threshold: `pageSizeLimit + loadTolerance`, counting active history only;
- when exceeded, remove the larger of the excess or `loadTolerance` least-recently-used ordinary history references; creation time does not choose eviction;
- favorites and recycle-bin items are protected. Search/cache/detail references remain intact, so trimming history cannot remove an active search result or close details;
- default `pageSizeLimit` is 500 and default tolerance is 100;
- database exhaustion is separate from the capacity stop: increasing capacity resumes at the existing cursor unless prior trimming requires a fresh page. Each request captures its page size and is bounded by remaining capacity. Lower limits trim immediately; trimming resets the cursor so a later increase cannot skip discarded rows.

Changing this logic requires checking selected/detail items, virtual-scroll height state, active/deleted offsets, and the spare-result cache. In-memory trimming must not be confused with database history cleanup.

Active history uses `last_used_at_ms DESC, id DESC` and a two-key
`{ lastUsedAtMs, id }` cursor. Creation time is not part of ordering or the cursor.
The `(last_used_at_ms, id) < (?, ?)` predicate and schema v2 indexes let SQLite
seek directly to the next page without sorting or scanning the earlier prefix;
the favorite view has its own matching index. OFFSET remains supported for other
callers but the main route always sends a cursor after page zero. Insertions,
deletions, restores, bulk mutations, and destructive invalidations reset the
request generation and reload page zero; promotion above an existing cursor cannot
displace or replay older rows. `loadActiveHistoryPage` still drops already-loaded
ids while appending as a second line of defense.

Search results never receive direct copy/recapture promotions. Usage invalidates search only when a `lastUsedAt` rule is active; content/membership/index changes always invalidate. Both request generations are cancelled immediately before the debounced refresh. Desktop history movement comes from usage events carrying persisted timestamps (including id ties and clock rollback), while `pinCopiedToTop` only controls immediate history movement.

## Mutation invalidation

Record patches MUST go through the item store — `applyItemPatches` writes each patched record once and every view projects it, so a view cannot miss the update (the fan-out funnel this replaced existed because a hand-rolled mapping loop once left the spare cache with stale tags). `updateItem` resolves the original through `findLoadedItem` (the whole store), not the history view alone: a search result can be displayed only by the `indexed` or `cache` view, and resolving against the history view silently no-ops the action. Favorite/title/tags and single/batch soft-delete/restore share the ordered field queue; removing a failed edit recomputes from confirmed fields and remaining intents. Permanent/hard deletion captures affected IDs with `captureAffectedItems` and restores failed removed rows with `restoreAffectedItems`; bulk-delete soft fields are entirely queue-owned, so completion cannot replay their rollback. Removal rollback restores positions between surviving original IDs and preserves unrelated rows and views. The remaining clearHistory helper also uses snapshots, but has no current route caller. Bulk-delete completion restores only failed removed transactions and their detail slot, never replaying successful deletion over later restore events. A whole-view snapshot cannot be rolled back safely because a capture, search, or favorite toggle during async persistence would be discarded. Destructive storage-kind operations emit `clipboard-history-invalidated`, which removes IDs from the store, bumps `searchEpoch`, and resets affected deleted-history pagination.

Search index freshness still depends on SQLite outbox synchronization. When adding a mutation:

1. ensure the database trigger/outbox operation is correct;
2. ensure `SearchSynchronizer` applies it;
3. invalidate backend cached IDs;
4. update/remove the record in frontend collections;
5. reset pagination/request IDs when the result set behind an offset changed;
6. add tests for stale results and skipped/duplicated pages.

Rollback snapshots can record actual `patches` plus `restoreRemoved`. Existing records restore only written fields that still match the optimistic value; unrelated edits and recaptures are preserved. Field actions (favorite/title/tags/soft-delete/restore) use the queue and never reinsert missing rows. Removal operations retain complete record/position snapshots for missing rows; bulk delete captures only hard/permanent IDs. The main route forwards the snapshot options and only reselects still-loaded, non-invalidated records. Failed restore reselects only still-recycled rows, and suppression remains intact while a newer active/restore intent owns the row.

Each removal snapshot also keeps the original ID order per view as an anchor hint. Rollback inserts a missing run before its next surviving original ID, or after the previous one for a removed tail; with no surviving original IDs it appends after new arrivals. Original indices must not receive an additional insertion drift. Current rows keep their relative order, and each view uses its own anchors. A closed indexed view stays closed, and records with no remaining view/detail reference are pruned after restoration.

The route tracks pending snapshots with `createRemovalRollbackGuard` and shares
their `invalidatedIds` set with partial rollback snapshots. Canonical permanent
removal events (`removedIds` and history-invalidation deleted IDs) supersede those
IDs even when they already left every view. Late failure cannot reinsert, patch,
reselect or reopen their detail slot, or clear their existing paging suppression.
Other failed IDs still restore normally. Completion releases the tracking state;
route teardown invalidates all still-pending rows.

## Verification checklist

- Backend cache hit for a smaller/equal maximum.
- Backend miss for a larger maximum or different normalized query.
- Repository batch lookup above 500 IDs preserves the complete caller order.
- Cache invalidation after upsert, delete, and full rebuild.
- First-page stale response discarded after query change.
- Pagination does not append a stale prior-query page.
- No duplicates or skipped IDs across pages.
- FIFO behavior at capacity; LRU only when real access refresh exists.
- Promotion removes cached entries that enter normal loaded history.
- Loaded-history trimming protects favorites/deleted items and preserves selection/detail correctness.
- Sort-rule changes invalidate/reload results rather than reusing incompatible ordering.

## Combined filters

`search_clipboard_items` accepts the same optional `HistoryFilterArgs` as history listing,
ignoring its cursor. On a cache miss, nonempty filters resolve ID-only SQL candidates via
`Database::search_filter_ids`, sharing `history_predicates` with history listing. Tantivy
intersects these IDs through a zero-score `TermSetQuery` before Count and TopDocs: no
matching row is discarded by an unfiltered candidate cap, and relevance remains unchanged.
Filtered queries bypass the unfiltered ID cache; the sorted-result cache key includes all
filter values. Both first-page and later frontend requests carry the same filters, and
filter changes invalidate request generations. Tests cover a match outside the unfiltered
cap, cache isolation, all SQL axes, and single-character/date route requests.
