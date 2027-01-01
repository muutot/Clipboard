<script lang="ts">
  import { createMainWindowController } from "#lib/controllers/window-lifecycle.ts";
  import { hideMainWindow, showMainWindow } from "#lib/services/window-control.ts";
  import { createBulkController } from "#lib/controllers/bulk.svelte.ts";
  import { createSearchController } from "#lib/controllers/search.svelte.ts";
  import { createHistoryController } from "#lib/controllers/history.svelte.ts";
  import { flushSync, onDestroy, onMount, tick, untrack } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import BulkBar from "#lib/components/layout/BulkBar.svelte";
  import StatusBar from "#lib/components/layout/StatusBar.svelte";
  import Toolbar from "#lib/components/layout/Toolbar.svelte";
  import HistoryList from "#lib/components/layout/HistoryList.svelte";
  import SearchHeader from "#lib/components/layout/SearchHeader.svelte";
  import DetailPanel from "#lib/components/detail/DetailPanel.svelte";
  import ImageFullscreenOverlay from "#lib/components/detail/ImageFullscreenOverlay.svelte";
  import TagEditDialog from "#lib/components/card/TagEditDialog.svelte";
  import SavedSearchDialog from "#lib/components/common/SavedSearchDialog.svelte";
  import BulkTagDialog from "#lib/components/common/BulkTagDialog.svelte";
  import ConfirmDialog from "#lib/components/common/ConfirmDialog.svelte";
  import OnboardingOverlay from "#lib/components/onboarding/OnboardingOverlay.svelte";
  import { hydrateClipboardItem } from "#lib/services/clipboard.ts";
  import type { SavedSearch } from "#lib/utils/settings/saved-searches.ts";
  import type { HistoryDateFilter } from "#lib/utils/search/history-filter.ts";
  import { createSearchAutoClear } from "#lib/utils/search/search-auto-clear.ts";
  import Toast from "#lib/components/common/Toast.svelte";
  import CaptureNotice from "#lib/components/common/CaptureNotice.svelte";
  import HotkeyNotice from "#lib/components/common/HotkeyNotice.svelte";
  import { demoClipboardItems } from "#lib/data/demo-items.ts";
  import {
    persistDelete,
    persistHardDelete,
    persistRestore,
    persistPermanentDelete,
    persistFavorite,
    persistTags,
    listAllTags,
    listSourceApplications,
    materializeClipboardItem,
    isClipboardItemCleaned,
    copyClipboardItem,
    copyClipboardPath,
    pasteClipboardItem,
    deriveTextEditPatch,
    writeClipboardText,
    transformClipboardItemText,
    transformClipboardItemTextAndPaste,
    type TextTransformOperation,
  } from "#lib/services/clipboard.ts";
  import { toClipboardItem } from "#lib/services/clipboard/mapping.ts";
  import {
    getRuntimeInfo,
    isTauriRuntime,
    isDevtoolsHotkey,
    openDevtools,
  } from "#lib/services/runtime.ts";
  import { showToast } from "#lib/services/toast.ts";
  import { confirmDialog } from "#lib/services/ui/confirm.svelte.ts";
  import { onContextMenuOpenChanged } from "#lib/services/context-menu.ts";
  import {
    dismissHotkeyRegistrationFailures,
    getHotkeyRegistrationFailures,
    getKeyboardConfig,
    type KeyboardConfig,
  } from "#lib/services/keyboard.ts";
  import {
    HOTKEY_REGISTRATION_CLEARED_EVENT,
    HOTKEY_REGISTRATION_FAILED_EVENT,
    hotkeyNoticeSettingsSection,
    parseHotkeyRegistrationFailure,
    upsertHotkeyRegistrationFailure,
    type HotkeyRegistrationFailure,
  } from "#lib/services/hotkey-notice.ts";
  import { defaultShortcutsFor } from "#lib/keyboard-defaults.ts";
  import type { ClipboardFilter, ClipboardItem } from "#lib/types/clipboard.ts";
  import type { IconName, TextEditResult } from "#lib/types/clipboard.ts";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import {
    createVirtualList,
    editHeight,
    buildPositions,
    type VirtualScrollConfig,
  } from "#lib/utils/layout/virtual-scroll.ts";
  import type { CardEstimateInputs } from "#lib/utils/layout/card-height.ts";
  import {
    createCardMeasurementCache,
    createHeightSequence,
  } from "#lib/utils/layout/card-measurements.ts";
  import { parseDateQuery } from "#lib/utils/search/date-query.ts";
  import { buildHistoryFilterArgs, filterHistoryItems } from "#lib/utils/search/history-filter.ts";
  import {
    resolveActionBindings,
    resolveFilterShortcutBindings,
    resolveNavigationBindings,
  } from "#lib/utils/keyboard/shortcut-bindings.ts";
  import { resolveKeyAction, type KeyAction } from "#lib/utils/keyboard/keyboard-actions.ts";
  import { resolveSearchInputAction } from "#lib/utils/search/search-input-actions.ts";
  import {
    applyItemPatches,
    captureAffectedItems,
    closeSearchResults,
    createItemStore,
    clearView,
    findLoadedItem as findRecord,
    promoteItem,
    removeItemTag,
    removeItems,
    replaceItem,
    restoreAffectedItems,
    rewriteItemTags,
    setDetailItem,
    type AffectedItemOptions,
    type AffectedItemSnapshot,
    createRemovalRollbackGuard,
  } from "#lib/utils/store/item-store.ts";
  import { createItemStoreView } from "#lib/utils/store/item-store-view.svelte.ts";
  import { createItemMutations } from "#lib/utils/store/item-mutations.ts";
  import { applyItemsChangedEvent, sortRecentHistory } from "#lib/utils/store/item-changes.ts";
  import { shiftSelectionIds } from "#lib/utils/store/selection-range.ts";
  import { isEditableKeyboardTarget, findItemElement } from "#lib/utils/keyboard/keyboard.ts";
  import {
    SEARCH_SUGGESTION_LIMIT,
    loadSearchHistory as loadStoredSearchHistory,
    nextSearchHistory,
    normalizeSearchTerm,
    persistSearchHistory as persistStoredSearchHistory,
    suggestionCandidate,
  } from "#lib/utils/search/search-history.ts";
  import {
    applyFontSizesToDocument,
    applyUiFontToDocument,
  } from "#lib/services/settings-bootstrap.ts";
  import { listen } from "@tauri-apps/api/event";
  import type {
    ClipboardItemsChangedPayload,
    PersistedClipboardItem,
    TagsChangedPayload,
    UiFontFamily,
  } from "#lib/types/clipboard.ts";
  import { generalSettings } from "#lib/services/settings.ts";
  import { iconsDir } from "#lib/services/paths.ts";
  import { getStorageStatus } from "#lib/services/storage.ts";
  import { openSettingsWindow } from "#lib/services/settings-window.ts";
  import {
    CAPTURE_NOTICE_EVENT,
    captureNoticeSettingsSection,
    parseCaptureNoticePayload,
    type CaptureNoticePayload,
  } from "#lib/services/capture-notice.ts";
  import {
    PRIVACY_PAUSE_CHANGED_EVENT,
    formatPauseRemaining,
    formatPauseUntil,
    getPrivacyStatus,
    parsePrivacyPauseState,
    type PrivacyPauseState,
  } from "#lib/services/privacy-pause.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  const dateFilterOptions = $derived([
    { id: "all" as const, label: _t("dateFilter.all") },
    { id: "today" as const, label: _t("dateFilter.today") },
    { id: "yesterday" as const, label: _t("dateFilter.yesterday") },
    { id: "week" as const, label: _t("dateFilter.week") },
    { id: "month" as const, label: _t("dateFilter.month") },
  ]);

  const VIRTUAL_SCROLL_CONFIG: VirtualScrollConfig = { itemHeight: 150, overscan: 5 };
  const VIRTUAL_SCROLL_THRESHOLD = 50;

  type SearchOption = {
    value: string;
    kind: "history" | "suggestion";
  };

  type ClipboardHistoryInvalidation = {
    deletedIds: string[];
  };

  // Browser preview shows demo data; the Tauri runtime starts empty so real
  // history load failures can never be masked by fake entries.
  //
  // `itemStore` owns the single source of truth: `byId` holds each loaded
  // record once and the four views keep only ids. `$state.raw` inside the view
  // keeps the plain Map out of Svelte's deep proxy, and every mutation replaces
  // the whole store, so the projections recompute from a fresh map in one pass.
  // See `utils/store/item-store-view.svelte.ts` and `docs/PITFALLS.md`.
  let metadataMutations: ReturnType<typeof createItemMutations> | undefined;
  const itemStore = createItemStoreView(
    createItemStore(isTauriRuntime() ? [] : demoClipboardItems.map((item) => ({ ...item }))),
    (previous, next) => metadataMutations?.observe(previous, next) ?? next,
  );
  metadataMutations = createItemMutations(() => itemStore);
  onDestroy(() => metadataMutations?.destroy());
  const removalRollbacks = createRemovalRollbackGuard();
  onDestroy(() => removalRollbacks.destroy());
  const items = $derived(itemStore.history);

  function updateItem(
    id: string,
    mutator: (item: ClipboardItem) => Partial<ClipboardItem>,
    expected?: ClipboardItem,
  ) {
    // Resolve through the store, not `items`: a search result can be displayed
    // only by the indexed view or the spare cache, and looking in `items` alone
    // silently no-ops every action on such a row.
    const original = findLoadedItem(id);
    if (!original || (expected && original !== expected)) return false;
    itemStore.current = applyItemPatches(itemStore.current, new Map([[id, mutator(original)]]));
    return true;
  }

  /// Records just the ids a bulk mutation is about to change, so its rollback
  /// cannot discard a capture, search, or favorite toggle that landed while the
  /// persist call was in flight.
  function captureAffected(
    ids: ReadonlySet<string>,
    options: AffectedItemOptions = {},
  ): AffectedItemSnapshot {
    return removalRollbacks.track(
      captureAffectedItems(itemStore.current, ids, bulk.selectedIds, options),
    );
  }

  /// Undoes a failed bulk mutation: restores only the captured ids and
  /// re-selects the rows the user had selected, leaving every other change made
  /// during the window alone.
  function rollbackAffected(snapshot: AffectedItemSnapshot) {
    itemStore.current = restoreAffectedItems(itemStore.current, snapshot);
    const selected = [...snapshot.selected].filter(
      (id) => !snapshot.invalidatedIds?.has(id) && itemStore.current.byId.has(id),
    );
    if (selected.length > 0) {
      bulk.selectedIds = new Set([...bulk.selectedIds, ...selected]);
    }
  }

  function replaceMaterializedItem(updated: ClipboardItem): ClipboardItem {
    itemStore.current = replaceItem(itemStore.current, updated);
    return updated;
  }

  function findLoadedItem(id: string): ClipboardItem | undefined {
    return findRecord(itemStore.current, id);
  }

  async function ensureItemMaterialized(item: ClipboardItem): Promise<ClipboardItem> {
    item = await ensureItemHydrated(item);
    if (item.kind !== "image" && item.kind !== "file") return item;
    const expected = findLoadedItem(item.id);
    const materialized = await materializeClipboardItem(item);
    // Materialization returns a whole record. A later edit/deletion must win
    // instead of being replaced by that older database read.
    if (!expected || findLoadedItem(item.id) !== expected)
      throw new Error("Clipboard record changed while loading");
    // The persisted DTO carries body/path updates, not recycle-bin membership.
    return replaceMaterializedItem({ ...materialized, deleted: expected.deleted });
  }

  function mergeHydratedItem(current: ClipboardItem, full: ClipboardItem): ClipboardItem {
    if (current.contentLoaded !== false) return current;
    if (current.contentHash !== full.contentHash)
      throw new Error("Clipboard record changed while loading");
    return {
      ...current,
      textContent: full.textContent,
      htmlContent: full.htmlContent,
      rtfContent: full.rtfContent,
      hasHtml: full.hasHtml,
      contentLoaded: true,
      sizeLabel: full.sizeLabel,
    };
  }

  async function ensureItemHydrated(item: ClipboardItem): Promise<ClipboardItem> {
    if (item.contentLoaded !== false) return item;
    const full = await hydrateClipboardItem(item);
    const current = findLoadedItem(item.id);
    if (!current || current.contentHash !== item.contentHash)
      throw new Error("Clipboard record changed while loading");
    return replaceMaterializedItem(mergeHydratedItem(current, full));
  }

  function prepareItemMaterialization(id: string) {
    const item = findLoadedItem(id);
    if (!item) return;
    void ensureItemMaterialized(item).catch((error) => {
      console.error("Unable to prefetch remote clipboard resource", error);
    });
  }

  const history = createHistoryController({
    acceptRecords: (records, deleted) => metadataMutations!.acceptRecords(records, deleted),
    itemStore,
    get settings() {
      return $generalSettings;
    },
    filter: () => buildHistoryFilterArgs({ activeFilter, tagFilter, sourceAppFilter, dateFilter }),
    onError: (key) => {
      statusMessage = _t(key);
    },
  });
  const {
    addSuppressedId,
    invalidateDeletedHistoryPagination,
    invalidateActiveHistoryPagination,
    promoteFromCache,
    trimLoadedItems,
    loadActiveHistoryPage,
    loadDeletedHistoryPage,
  } = history;

  let query = $state("");
  let activeFilter = $state<ClipboardFilter>("all");
  let selectedId = $state(isTauriRuntime() ? "" : (demoClipboardItems[0]?.id ?? ""));
  let currentTime = $state(Date.now());
  let runtimeLabel = $state(_t("app.browserPreview"));
  let statusMessage = $state(_t("app.activateHint"));
  let captureNotice = $state<CaptureNoticePayload | null>(null);
  let hotkeyFailures = $state<HotkeyRegistrationFailure[]>([]);
  let hotkeyFailuresRevision = 0;
  let privacyPause = $state<PrivacyPauseState>({
    paused: false,
    pauseUntilMs: null,
    skipNextCapture: false,
  });
  let pauseNowMs = $state(Date.now());
  let privacyPauseRevision = 0;
  let lastBackspaceAt = $state(0);
  let indexedItems = $derived(itemStore.indexed);

  const recordingStatus = $derived.by(() => {
    if (privacyPause.paused) {
      if (privacyPause.pauseUntilMs != null) {
        const remaining = privacyPause.pauseUntilMs - pauseNowMs;
        if (remaining > 0) {
          return {
            tone: "paused" as const,
            label: _t("capture.pausedCountdown", { time: formatPauseRemaining(remaining) }),
            title: _t("capture.pausedUntil", {
              time: formatPauseUntil(privacyPause.pauseUntilMs),
            }),
          };
        }
      }
      return {
        tone: "paused" as const,
        label: _t("capture.paused"),
        title: _t("capture.pauseTitle"),
      };
    }
    if (privacyPause.skipNextCapture) {
      return {
        tone: "skipNext" as const,
        label: _t("capture.skipNextCapture"),
        title: _t("capture.skipNextCaptureArmed"),
      };
    }
    return null;
  });

  const search = createSearchController({
    acceptRecords: (records, deleted) => metadataMutations!.acceptRecords(records, deleted),
    itemStore,
    get settings() {
      return $generalSettings;
    },
    get query() {
      return query;
    },
    get isDeleted() {
      return activeFilter === "deleted";
    },
    filter: () => buildHistoryFilterArgs({ activeFilter, tagFilter, sourceAppFilter, dateFilter }),
    get status() {
      return statusMessage;
    },
    set status(value) {
      statusMessage = value;
    },
    translate: _t,
    flushSettings: () => generalSettings.flush(),
    rememberSearchTerm,
  });
  const { invalidateSearchResults, loadSearchPage, updateSearchCache } = search;

  let searchHistory = $state<string[]>([]);
  let searchSuggestionsOpen = $state(false);
  let searchSuggestionIndex = $state(-1);
  let searchBlurTimer: number | undefined;
  // Hiding the window fires the same focus-lost event as an ordinary blur,
  // so one listener covers "hidden" and "unfocused".
  const searchAutoClear = createSearchAutoClear({
    enabled: () => $generalSettings.clearSearchOnBlur,
    delaySeconds: () => $generalSettings.clearSearchOnBlurSeconds,
    hasQuery: () => query.length > 0,
    onClear: handleSearchAutoClear,
  });
  // The spare-result cache is never rendered directly: its records and its
  // insertion/access order live in the store (`cacheIds`), and only
  // `updateSearchCache`/`promoteFromCache` touch it.

  let dateFilter = $state<HistoryDateFilter>("all");
  let sourceAppFilter = $state("");
  let tagFilter = $state<string | null>(null);
  let tagColors = $state<Record<string, string>>({});
  let availableTags = $state<string[]>([]);
  let tagEditDialog = $state<string | null>(null);
  let savedSearchDialog = $state(false);
  let bulkTagDialogOpen = $state(false);
  let bulkTagCount = $state(0);
  let emptyRecycleBinBusy = $state(false);
  let onboardingOpen = $state(false);

  function completeOnboarding() {
    onboardingOpen = false;
    // The browser preview has no persisted profile, so only the desktop
    // runtime records the flag; the replay entry keeps working there too.
    if (isTauriRuntime()) generalSettings.updateSetting("onboardingCompleted", true);
  }

  function applySavedSearch(search: SavedSearch) {
    resetHistoryScroll();
    query = search.query;
    activeFilter = search.activeFilter;
    tagFilter = search.tagFilter;
    sourceAppFilter = search.sourceAppFilter;
    dateFilter = search.dateFilter;
    generalSettings.updateSetting(
      "searchSortRules",
      search.sortRules.map((rule) => ({ ...rule })),
    );
    // Like every other filter-change path (setFilter, toggleTagFilter, ...),
    // the paginated history must rebuild from page zero: the keyset cursor
    // still anchors the previous filter's query, and scrolling would only
    // append rows *below* it, permanently hiding rows that match the applied
    // search but sit above the stale cursor.
    if (search.activeFilter === "deleted") {
      if (!history.deletedHistoryLoaded) {
        void loadDeletedHistoryPage();
      }
    } else {
      void invalidateActiveHistoryPagination();
    }
  }
  // Mirrors the global card-context-menu visibility (reported by ClipboardCard
  // through the context-menu service) so Escape yields to the open menu: one
  // press closes the menu without clearing the bulk selection or hiding the
  // window. Follows the `hasTagDialog` pattern in the key-action context.
  let contextMenuOpen = $state(false);
  $effect(() => onContextMenuOpenChanged((open) => (contextMenuOpen = open)));
  let sourceApps = $state<string[]>([]);

  const detailItem = $derived(itemStore.detail);
  // Guards the async materialization in `openDetail`: a late result must not
  // reopen a panel the user already closed or replaced with another item.
  let detailRequestId = 0;
  let pendingDetail: { id: string; item: ClipboardItem } | null = null;

  function invalidatePendingDetail(ids: readonly string[]) {
    if (pendingDetail && ids.includes(pendingDetail.id)) {
      detailRequestId += 1;
      pendingDetail = null;
    }
  }
  // Same guard for `handleImageFullscreen`: a slow download must not replace a
  // newer fullscreen image or reopen a closed viewer.
  let fullscreenRequestId = 0;

  let fullscreenFilePath = $state<string | null>(null);
  let fullscreenOpacity = $state(0.92);
  let fullscreenMode = $state<"overlay" | "desktop">("overlay");

  const bulk = createBulkController({
    itemStore,
    metadataMutations,
    get settings() {
      return $generalSettings;
    },
    get selectedLoadedItems() {
      return selectedLoadedItems;
    },
    get allSelectedFavorites() {
      return allSelectedFavorites;
    },
    history,
    captureAffected,
    rollbackAffected,
    finishAffected: (snapshot) => removalRollbacks.finish(snapshot),
    get statusMessage() {
      return statusMessage;
    },
    set statusMessage(value) {
      statusMessage = value;
    },
    translate: _t,
  });
  const {
    bulkCopy,
    bulkPasteAll,
    bulkFavorite,
    bulkAddTags,
    bulkDelete,
    bulkRestore,
    bulkPermanentDelete,
  } = bulk;

  let lastClickedIndex = $state(-1);

  let searchInputEl = $state<HTMLInputElement | null>(null);
  let historyListEl = $state<HTMLElement | null>(null);
  let appShellEl = $state<HTMLElement | null>(null);
  let scrollTop = $state(0);
  let containerHeight = $state(0);
  let containerWidth = $state(
    typeof window !== "undefined" ? Math.max(700, window.innerWidth - 20) : 700,
  );

  type MeasuredCardHeight = { height: number; signature: string };
  let measuredCardHeights = $state<Record<string, MeasuredCardHeight>>({});
  let heightRafId = 0;
  let pendingHeights = new Map<string, MeasuredCardHeight>();

  $effect(() => {
    // Prune measured heights against the displayed list, not `items` alone:
    // during a search the rendered cards come from `indexedItems`, and keying
    // off `items` deleted their measurements on any history change.
    const activeIds = new Set(filteredItems.map((i) => i.id));
    const current = untrack(() => measuredCardHeights);
    let changed = false;
    for (const key of Object.keys(current)) {
      if (!activeIds.has(key)) {
        delete current[key];
        changed = true;
      }
    }
    if (changed) measuredCardHeights = { ...current };
  });

  const hasDeletedItems = $derived(
    items.some((item) => !!item.deleted) ||
      (activeFilter === "deleted" && history.deletedHistoryLoaded && history.deletedHistoryHasMore),
  );

  const filters = $derived([
    { id: "all" as ClipboardFilter, label: _t("filter.all"), icon: "grid" as IconName },
    { id: "text" as ClipboardFilter, label: _t("filter.text"), icon: "text" as IconName },
    { id: "link" as ClipboardFilter, label: _t("filter.link"), icon: "link" as IconName },
    { id: "image" as ClipboardFilter, label: _t("filter.image"), icon: "image" as IconName },
    { id: "file" as ClipboardFilter, label: _t("filter.file"), icon: "file" as IconName },
    { id: "favorite" as ClipboardFilter, label: _t("filter.favorite"), icon: "star" as IconName },
    ...($generalSettings.useRecycleBin && hasDeletedItems
      ? [
          {
            id: "deleted" as ClipboardFilter,
            label: _t("filter.deleted"),
            icon: "trash" as IconName,
          },
        ]
      : []),
  ]);

  // Configured group-switch shortcuts (conf/keyboard.json), keyed by filter id.
  // Resolution lives in $lib/utils/keyboard/shortcut-bindings: an absent action falls
  // back to its default (Alt+<N>); an action explicitly configured to empty
  // disables the shortcut.
  let keyboardShortcuts = $state<Record<string, string[]>>({});

  const filterShortcutBindings = $derived(
    resolveFilterShortcutBindings(
      keyboardShortcuts,
      filters.map((filter) => filter.id),
    ),
  );

  // Configured navigation shortcuts (conf/keyboard.json); same fallback and
  // disable rules as the group-switch bindings above.
  const navigationBindings = $derived(resolveNavigationBindings(keyboardShortcuts));

  // Float-panel shortcut; absent actions fall back to the canonical default,
  // empty disables it.
  const floatPanelBindings = $derived(
    resolveActionBindings(
      keyboardShortcuts,
      "toggleFloatPanel",
      defaultShortcutsFor("toggleFloatPanel"),
    ),
  );

  // Quick-paste shortcut; unbound by default, so it only fires when the
  // user explicitly binds it in the keyboard settings.
  const quickPasteBindings = $derived(
    resolveActionBindings(keyboardShortcuts, "quickPaste", defaultShortcutsFor("quickPaste")),
  );

  const plainPasteBindings = $derived(
    resolveActionBindings(keyboardShortcuts, "plainPaste", defaultShortcutsFor("plainPaste")),
  );

  // Detail-find shortcut (canonical default Ctrl+F). Claimed unconditionally
  // by the decision table (prevent) so the WebView2 native find bar can never
  // appear; the action is a no-op here unless a text-like detail is open.
  const findInDetailBindings = $derived(
    resolveActionBindings(keyboardShortcuts, "findInDetail", defaultShortcutsFor("findInDetail")),
  );

  // Clear-selection shortcut (canonical default Backspace, empty disables);
  // must stay wired here so settings edits take effect in the main window.
  const clearSelectionBindings = $derived(
    resolveActionBindings(
      keyboardShortcuts,
      "clearSelection",
      defaultShortcutsFor("clearSelection"),
    ),
  );

  // Hide-window shortcut; absent actions fall back to the canonical default
  // (Escape), empty disables hiding from the main window.
  const hideWindowBindings = $derived(
    resolveActionBindings(keyboardShortcuts, "hideWindow", defaultShortcutsFor("hideWindow")),
  );

  // Item-action chords (copy/delete/favorite/tag/detail/save/select-all);
  // absent actions fall back to the canonical defaults, empty disables.
  // These must stay wired here: the keydown decision table matches against
  // them, and a binding edited in settings would otherwise silently do
  // nothing in the main window.
  const itemShortcutBindings = $derived({
    copyItem: resolveActionBindings(keyboardShortcuts, "copyItem", defaultShortcutsFor("copyItem")),
    deleteItem: resolveActionBindings(
      keyboardShortcuts,
      "deleteItem",
      defaultShortcutsFor("deleteItem"),
    ),
    favoriteItem: resolveActionBindings(
      keyboardShortcuts,
      "favoriteItem",
      defaultShortcutsFor("favoriteItem"),
    ),
    addTag: resolveActionBindings(keyboardShortcuts, "addTag", defaultShortcutsFor("addTag")),
    openDetail: resolveActionBindings(
      keyboardShortcuts,
      "openDetail",
      defaultShortcutsFor("openDetail"),
    ),
    downloadItem: resolveActionBindings(
      keyboardShortcuts,
      "downloadItem",
      defaultShortcutsFor("downloadItem"),
    ),
    selectAll: resolveActionBindings(
      keyboardShortcuts,
      "selectAll",
      defaultShortcutsFor("selectAll"),
    ),
  });

  // `quickCopy1..9` chords in position order for the decision table.
  const quickCopyShortcutBindings = $derived(
    Array.from({ length: 9 }, (_, index) =>
      resolveActionBindings(
        keyboardShortcuts,
        `quickCopy${index + 1}`,
        defaultShortcutsFor(`quickCopy${index + 1}`),
      ),
    ),
  );

  const focusSearchShortcutBindings = $derived(
    resolveActionBindings(keyboardShortcuts, "focusSearch", defaultShortcutsFor("focusSearch")),
  );

  // The settings window persists bindings through the backend, which then
  // broadcasts `keyboard-config-changed`; the payload is applied directly so
  // the toolbar tooltips and the keydown table update while this window is
  // unfocused (hovering a tab never focuses it). The request id retires any
  // focus-time read still in flight so its older snapshot cannot overwrite
  // the broadcast config.
  let keyboardShortcutsRequestId = 0;

  function applyKeyboardConfig(config: KeyboardConfig | null) {
    keyboardShortcutsRequestId += 1;
    keyboardShortcuts = config?.shortcuts ?? {};
  }

  async function loadKeyboardShortcuts() {
    const requestId = ++keyboardShortcutsRequestId;
    let config: KeyboardConfig | null = null;
    try {
      config = await getKeyboardConfig();
    } catch {
      config = null;
    }
    if (requestId !== keyboardShortcutsRequestId) return;
    keyboardShortcuts = config?.shortcuts ?? {};
  }

  // --- Date range resolution ---
  // resolveDateRange lives in $lib/utils/search/history-filter; the route only maps
  // the dropdown id onto backend filter args below.

  function loadSearchHistory(): string[] {
    return loadStoredSearchHistory(typeof window !== "undefined" ? window.localStorage : null);
  }

  function persistSearchHistory(history: string[]) {
    persistStoredSearchHistory(typeof window !== "undefined" ? window.localStorage : null, history);
  }

  function rememberSearchTerm(value: string) {
    if (!$generalSettings.searchHistoryEnabled) return;
    const next = nextSearchHistory(searchHistory, value);
    if (next.length === searchHistory.length && next.every((v, i) => v === searchHistory[i]))
      return;
    searchHistory = next;
    persistSearchHistory(next);
  }

  // --- Filtering ---

  const filteredItems = $derived(
    filterHistoryItems(
      { items, indexedItems, indexedQuery: search.indexedQuery },
      {
        query,
        activeFilter,
        tagFilter,
        sourceAppFilter,
        dateFilter,
      },
    ),
  );

  const filteredItemIndexById = $derived.by(() => {
    const map = new Map<string, number>();
    for (let i = 0; i < filteredItems.length; i++) {
      map.set(filteredItems[i].id, i);
    }
    return map;
  });
  const selectedIndex = $derived(filteredItemIndexById.get(selectedId) ?? -1);
  // Resolve every selected id against the whole store: a search result can be
  // displayed only by the indexed or cache view, so counting against the
  // history view alone undercounts and makes bulk operations skip search-only
  // rows.
  const selectedLoadedItems = $derived(
    [...bulk.selectedIds]
      .map((id) => findLoadedItem(id))
      .filter((item): item is ClipboardItem => item !== undefined),
  );
  const allSelectedFavorites = $derived(
    selectedLoadedItems.length > 0 && selectedLoadedItems.every((item) => item.favorite),
  );
  const allSelectedDeleted = $derived(
    selectedLoadedItems.length > 0 && selectedLoadedItems.every((item) => !!item.deleted),
  );
  const canBulkTag = $derived(
    bulk.selectedIds.size > 0 &&
      selectedLoadedItems.length === bulk.selectedIds.size &&
      selectedLoadedItems.every((item) => !item.deleted),
  );
  const selectedFilteredCount = $derived(
    filteredItems.reduce((count, item) => count + (bulk.selectedIds.has(item.id) ? 1 : 0), 0),
  );
  const allFilteredSelected = $derived(
    filteredItems.length > 0 && selectedFilteredCount === filteredItems.length,
  );
  const someFilteredSelected = $derived(selectedFilteredCount > 0);

  function setAllFilteredSelected(checked: boolean) {
    bulk.selectedIds = checked ? new Set(filteredItems.map((item) => item.id)) : new Set();
  }
  function openBulkTagDialog() {
    if (!canBulkTag) return;
    bulkTagCount = bulk.selectedIds.size;
    bulkTagDialogOpen = true;
  }
  const resultSummary = $derived(
    search.searchPending
      ? _t("status.searching")
      : _t("status.recordCount", { count: filteredItems.length }),
  );

  // --- Virtual scrolling ---

  // Use the measured list width once ResizeObserver has a value; 680 is only
  // the pre-measurement estimate. Split mode can be narrower than 680px, and
  // flooring there would under-estimate wrapped text height and clip cards.
  const effectiveContainerWidth = $derived(containerWidth > 0 ? containerWidth : 680);
  const cardTextHeight = $derived($generalSettings.cardTextHeight);
  const cardTallTextHeight = $derived($generalSettings.cardTallTextHeight);
  const cardImageHeight = $derived($generalSettings.cardImageHeight);
  const cardGap = $derived($generalSettings.cardGap);
  const cardPaddingTop = $derived($generalSettings.cardPaddingTop);
  const cardPaddingBottom = $derived($generalSettings.cardPaddingBottom);
  const searchHeight = $derived($generalSettings.searchHeight);
  const searchFontSize = $derived($generalSettings.searchFontSize);
  const cardBorderRadius = $derived($generalSettings.cardBorderRadius);
  const showSecondaryText = $derived($generalSettings.display.showSecondaryText);
  const maxTextLines = $derived($generalSettings.display.maxTextLines);
  const alwaysShowActions = $derived($generalSettings.cardActionsDisplay === "always");
  const quickCopyBadgeAlwaysVisible = $derived($generalSettings.quickCopyBadgeAlwaysVisible);
  const detailDisplayMode = $derived($generalSettings.detailDisplayMode);
  const doubleClickPaste = $derived($generalSettings.doubleClickPaste);

  const cardMeasurements = createCardMeasurementCache();
  const stableHeights = createHeightSequence();
  let fontEpoch = $state(0);
  const cardEstimateInputs = $derived<CardEstimateInputs>({
    imageHeight: cardImageHeight,
    textHeight: cardTextHeight,
    tallTextHeight: cardTallTextHeight,
    cardGap,
    cardPaddingTop,
    cardPaddingBottom,
    showSecondaryText,
    maxTextLines,
    previewFontSize: $generalSettings.fontSizes.cardPreview,
    contentWidth: effectiveContainerWidth,
  });
  function estimatedCardHeight(item: ClipboardItem): number {
    void fontEpoch;
    return cardMeasurements.estimate(
      item,
      cardEstimateInputs,
      detailDisplayMode === "split" && detailItem?.id === item.id,
    );
  }
  function cardHeightFor(item: ClipboardItem): number {
    return Math.max(0, estimatedCardHeight(item) - cardGap);
  }

  function cardLayoutSignaturePrefix(): string {
    return [
      containerWidth,
      cardTextHeight,
      cardTallTextHeight,
      cardImageHeight,
      cardGap,
      cardPaddingTop,
      cardPaddingBottom,
      showSecondaryText,
      maxTextLines,
      detailDisplayMode,
      $generalSettings.fontSizes.cardTitle,
      $generalSettings.fontSizes.cardPreview,
      $generalSettings.fontSizes.secondary,
    ].join(":");
  }

  const cardLayoutSignaturePrefixValue = $derived(cardLayoutSignaturePrefix());

  function cardLayoutSignature(item: ClipboardItem): string {
    const selected = detailDisplayMode === "split" && detailItem?.id === item.id;
    return `${cardLayoutSignaturePrefixValue}:${fontEpoch}:${cardMeasurements.token(item)}:${editingId === item.id}:${selected}`;
  }
  function recordCardHeight(id: string, height: number) {
    const item = filteredItems[filteredItemIndexById.get(id) ?? -1];
    if (!item || !Number.isFinite(height) || height <= 0) return;
    const signature = cardLayoutSignature(item);
    const previous = measuredCardHeights[id];
    if (previous?.signature === signature && previous.height === height) return;
    pendingHeights.set(id, { height, signature });
    if (heightRafId === 0) {
      heightRafId = requestAnimationFrame(() => {
        heightRafId = 0;
        const updates = pendingHeights;
        pendingHeights = new Map();
        let changed = false;
        for (const [updateId, { height: h, signature: s }] of updates) {
          const prev = measuredCardHeights[updateId];
          if (prev?.signature === s && prev.height === h) continue;
          measuredCardHeights[updateId] = { height: h, signature: s };
          changed = true;
        }
        if (changed) {
          measuredCardHeights = { ...measuredCardHeights };
        }
      });
    }
  }

  function virtualHeightFor(item: ClipboardItem): number {
    // Only reuse a measured height recorded under the same layout
    // signature; otherwise an edit-mode measurement keeps polluting the
    // normal layout after editing ends (and vice versa).
    const measured = measuredCardHeights[item.id];
    if (measured && measured.signature === cardLayoutSignature(item)) return measured.height;
    if (editingId === item.id) {
      return editHeight(
        cardMeasurements.editLines(item),
        !!item.customTitle,
        cardGap,
        cardPaddingTop,
        cardPaddingBottom,
      );
    }
    return estimatedCardHeight(item);
  }

  const virtualHeights = $derived(stableHeights(filteredItems.map(virtualHeightFor)));

  const virtualPositions = $derived(
    buildPositions(virtualHeights, VIRTUAL_SCROLL_CONFIG.itemHeight),
  );

  const virtualList = $derived(
    createVirtualList(
      filteredItems.length,
      containerHeight,
      scrollTop,
      VIRTUAL_SCROLL_CONFIG,
      virtualHeights,
      virtualPositions,
    ),
  );

  const useVirtualScroll = $derived(filteredItems.length > VIRTUAL_SCROLL_THRESHOLD);

  const visiblePageItems = $derived.by(() => {
    if (!useVirtualScroll) return filteredItems;
    return virtualList.visibleItems
      .map((v) => filteredItems[v.index])
      .filter((item): item is ClipboardItem => item !== undefined);
  });

  $effect(() => {
    if (filteredItems.length > 0 && selectedIndex === -1) {
      selectedId = filteredItems[0].id;
    }
  });

  // After filteredItems changes, prune invalid bulk.selectedIds. Rebuild the set
  // in one pass: removing ids one at a time would re-trigger this effect
  // once per invalid id and can exceed Svelte's effect update depth on
  // large bulk selections.
  $effect(() => {
    const idSet = new Set(filteredItems.map((i) => i.id));
    const pruned = new Set([...bulk.selectedIds].filter((id) => idSet.has(id)));
    if (pruned.size !== bulk.selectedIds.size) {
      bulk.selectedIds = pruned;
    }
  });

  $effect(() => {
    if (activeFilter === "deleted" && (!$generalSettings.useRecycleBin || !hasDeletedItems)) {
      activeFilter = "all";
      bulk.selectedIds = new Set();
    }
  });

  onMount(() => {
    let disposed = false;
    const invalidateFonts = () => {
      cardMeasurements.clear();
      fontEpoch += 1;
    };
    document.fonts?.addEventListener("loadingdone", invalidateFonts);
    searchHistory = loadSearchHistory();

    const clock = window.setInterval(() => {
      currentTime = Date.now();
    }, 30_000);

    void getStorageStatus()
      .then((status) => {
        if (status) {
          iconsDir.set(status.iconsDir);
        }
      })
      .catch((error) => {
        console.error("Unable to load storage status", error);
      });

    void getRuntimeInfo().then((runtime) => {
      if (runtime) {
        runtimeLabel = `${runtime.operatingSystem} / ${runtime.architecture} \u00b7 ${_t("app.coreConnected")}`;
      }
    });

    void loadKeyboardShortcuts();

    void listSourceApplications()
      .then((apps) => {
        if (apps) sourceApps = apps;
      })
      .catch((error) => console.error("Unable to list source applications", error));

    refreshTagColors();

    const unlisten = listen<PersistedClipboardItem>("clipboard-item-added", (event) => {
      // A successful capture supersedes any skip/failure notice still shown.
      captureNotice = null;
      const newItem = toClipboardItem(event.payload);
      metadataMutations!.acceptRecords([newItem], false);
      if (pendingDetail?.id === newItem.id) pendingDetail.item = newItem;
      // Re-copying an existing entry is de-duplicated on (kind, content_hash)
      // and keeps the same row id with a refreshed last_used_at_ms (the
      // original created_at_ms stays frozen), but list order follows view
      // position rather than the timestamp — so pin the just-copied entry. One
      // record write refreshes the spare cache and the open detail pane too,
      // which each held their own copy of it before.
      itemStore.current = promoteItem(itemStore.current, newItem, "history");
      itemStore.current = sortRecentHistory(itemStore.current);
      invalidateSearchResults();
      // Pin the selection only when the promoted entry is actually displayed:
      // in a search or the recycle bin it is not, and pinning anyway would
      // deselection-steal into the "first row" reset of the selection effect
      // below while the user keeps working with an unrelated capture in flight.
      if (filteredItems.some((displayed) => displayed.id === newItem.id)) {
        selectedId = newItem.id;
      }
      // The timestamp bump shifts every row behind the OFFSET cursor just like
      // a fresh insertion does. Rebuild the cursor so a later scroll-load
      // cannot replay an already-loaded row as a duplicate.
      invalidateActiveHistoryPagination();
    });

    const unlistenHistoryInvalidated = listen<ClipboardHistoryInvalidation>(
      "clipboard-history-invalidated",
      (event) => {
        invalidatePendingDetail(event.payload.deletedIds);
        const removedIds = new Set(event.payload.deletedIds);
        removalRollbacks.invalidate(removedIds);
        // An external mutation can invalidate records whose IDs we do not know.
        itemStore.current = clearView(itemStore.current, "cache");

        for (const item of items) {
          if (item.deleted && removedIds.has(item.id)) addSuppressedId(item.id);
        }
        // One removal covers every view that displayed the id — including the
        // spare search cache, so a later promoteFromCache cannot resurrect a
        // deleted entry — and closes the detail pane if it showed one.
        itemStore.current = removeItems(itemStore.current, removedIds);
        // Re-run the search effect instead of only cancelling the in-flight
        // request; otherwise a search that lands during this event is dropped
        // and never retried.
        invalidateSearchResults();
        search.searchPending = false;
        bulk.selectedIds = new Set([...bulk.selectedIds].filter((id) => !removedIds.has(id)));
        if (removedIds.has(selectedId)) selectedId = items[0]?.id ?? "";
        invalidateActiveHistoryPagination();
        invalidateDeletedHistoryPagination();
      },
    );

    const unlistenSearchIndex = listen("search-index-changed", () => invalidateSearchResults());

    const unlistenCaptureNotice = listen<unknown>(CAPTURE_NOTICE_EVENT, (event) => {
      const payload = parseCaptureNoticePayload(event.payload);
      if (payload) captureNotice = payload;
    });

    const unlistenHotkeyFailure = listen<unknown>(HOTKEY_REGISTRATION_FAILED_EVENT, (event) => {
      const failure = parseHotkeyRegistrationFailure(event.payload);
      if (!failure) return;
      hotkeyFailuresRevision += 1;
      hotkeyFailures = upsertHotkeyRegistrationFailure(hotkeyFailures, failure);
    });

    const unlistenHotkeyCleared = listen(HOTKEY_REGISTRATION_CLEARED_EVENT, () => {
      hotkeyFailuresRevision += 1;
      hotkeyFailures = [];
    });

    // Startup registration failures are emitted before this WebView attaches;
    // the backend keeps the unresolved set so this read still shows the
    // notice. Subscribe first so an event received during the read wins.
    void unlistenHotkeyFailure
      .then(() => {
        if (disposed) return;
        const revision = hotkeyFailuresRevision;
        return getHotkeyRegistrationFailures().then((failures) => {
          if (disposed || revision !== hotkeyFailuresRevision || failures.length === 0) return;
          hotkeyFailures = failures;
        });
      })
      .catch((error) => console.error("Unable to load hotkey registration failures", error));

    const unlistenPrivacyPause = listen<unknown>(PRIVACY_PAUSE_CHANGED_EVENT, (event) => {
      const state = parsePrivacyPauseState(event.payload);
      if (!state) return;
      privacyPauseRevision += 1;
      privacyPause = state;
      pauseNowMs = Date.now();
    });

    // Subscribe before reading; an event received during the read is newer
    // than its snapshot and must not be overwritten by that response.
    void unlistenPrivacyPause
      .then(() => {
        if (disposed) return;
        const revision = privacyPauseRevision;
        return getPrivacyStatus().then((status) => {
          if (disposed || !status || revision !== privacyPauseRevision) return;
          privacyPause = {
            paused: status.paused,
            pauseUntilMs: status.pauseUntilMs,
            skipNextCapture: status.skipNextCapture,
          };
          pauseNowMs = Date.now();
        });
      })
      .catch((error) => console.error("Unable to load privacy pause status", error));

    const unlistenItemsChanged = listen<ClipboardItemsChangedPayload>(
      "clipboard-items-changed",
      (event) => {
        // A mutation made in another window (the float panel, or a second main
        // window) arrives here with what changed. Applying our own event back is
        // harmless: the payload is the stored row, so it equals the optimistic
        // state this window already shows.
        const payload = event.payload;
        removalRollbacks.invalidate(new Set(payload.removedIds ?? []));
        metadataMutations!.acceptRecords((payload.items ?? []).map(toClipboardItem));
        metadataMutations!.acceptMembership(payload.deletedIds ?? [], payload.restoredIds ?? []);
        invalidatePendingDetail([...(payload.deletedIds ?? []), ...(payload.removedIds ?? [])]);
        const pendingUpdate = payload.items?.find((record) => record.id === pendingDetail?.id);
        if (pendingDetail && pendingUpdate) pendingDetail.item = toClipboardItem(pendingUpdate);
        if (
          payload.items?.length ||
          payload.deletedIds?.length ||
          payload.restoredIds?.length ||
          payload.removedIds?.length ||
          (payload.usedIds?.length &&
            $generalSettings.searchSortRules.some((rule) => rule.field === "lastUsedAt"))
        ) {
          invalidateSearchResults();
        }
        if (payload.items?.length) invalidateActiveHistoryPagination();
        itemStore.current = applyItemsChangedEvent(itemStore.current, payload, {
          promoteUsed: $generalSettings.pinCopiedToTop,
        });

        if (payload.removedIds?.length) {
          const removedIds = new Set(payload.removedIds);
          bulk.selectedIds = new Set([...bulk.selectedIds].filter((id) => !removedIds.has(id)));
          if (removedIds.has(selectedId)) selectedId = items[0]?.id ?? "";
          // A permanent delete shifts the rows behind it in both offset windows.
          invalidateActiveHistoryPagination();
          invalidateDeletedHistoryPagination();
        }
        if (payload.deletedIds?.length) invalidateDeletedHistoryPagination();
        if (payload.restoredIds?.length) invalidateActiveHistoryPagination();
      },
    );

    const unlistenTrayOpenSettings = listen("tray-open-settings", () => {
      openSettings();
    });

    const unlistenOpenDetail = listen<ClipboardItem>("clipboard-open-detail", (event) => {
      void openDetail(event.payload.id, event.payload);
    });

    const unlistenTrayRestartBlocked = listen("tray-restart-blocked-in-dev", () => {
      showToast(_t("app.restartBlockedInDev"), "info");
    });

    const unlistenOnboardingReplay = listen("onboarding-replay-requested", () => {
      onboardingOpen = true;
      // The replay entry lives in the settings window, and the main window may
      // currently be hidden behind it, so surface the window the guide opens in.
      if (isTauriRuntime()) {
        void showMainWindow().catch((error) => {
          console.error("Unable to show the main window for onboarding", error);
        });
      }
    });

    // First run only: the layout load gate has already hydrated the settings
    // store, so this reads the persisted flag rather than the default.
    if (isTauriRuntime() && !$generalSettings.onboardingCompleted) {
      onboardingOpen = true;
    }

    const windowLifecycle = createMainWindowController((focused) => {
      searchAutoClear.handleWindowFocus(focused);
      return loadKeyboardShortcuts();
    });

    const unlistenKeyboardConfig = listen<KeyboardConfig>("keyboard-config-changed", (event) => {
      applyKeyboardConfig(event.payload);
    });

    const unsubFontEvent = listen<{
      fontSizes?: {
        base: number;
        secondary: number;
        tiny: number;
        cardTitle: number;
        cardPreview: number;
      };
      uiFontFamily?: UiFontFamily;
    }>("settings-font-changed", (event) => {
      const { fontSizes, uiFontFamily } = event.payload;
      if (fontSizes) {
        applyFontSizesToDocument(fontSizes);
      }
      if (uiFontFamily) {
        applyUiFontToDocument(uiFontFamily);
      }
    });

    const unsubTagsChanged = listen<TagsChangedPayload>("tags-changed", (event) => {
      const { renamed, deleted } = event.payload;
      // A color-only change carries an empty payload: the tag registry color
      // changed, so the chips must repaint even though no record was renamed
      // or deleted. The payload shape cannot express that difference, so the
      // empty payload is treated as "colors changed".
      if (!renamed && !deleted) {
        void refreshTagColors();
        return;
      }
      // Compute one patch per loaded record — the store is the only place a
      // record lives, so enumerating it cannot miss the spare search cache or
      // the detail pane the way a hand-rolled per-copy loop once did.
      const transform = (entry: ClipboardItem) =>
        renamed ? rewriteItemTags(entry, renamed.old, renamed.new) : removeItemTag(entry, deleted!);
      if (pendingDetail) pendingDetail.item = transform(pendingDetail.item);
      const patches = new Map<string, Partial<ClipboardItem>>();
      for (const entry of itemStore.current.byId.values()) {
        const confirmed = metadataMutations!.confirmedItem(entry);
        const rewritten = transform(confirmed);
        if (rewritten !== confirmed) patches.set(entry.id, { tags: rewritten.tags });
      }
      itemStore.current = applyItemPatches(itemStore.current, patches);
      if (renamed) {
        if (tagFilter === renamed.old) tagFilter = renamed.new;
      } else if (tagFilter === deleted) {
        tagFilter = null;
      }
      void refreshTagColors();
      if (renamed || deleted) invalidateSearchResults();
    });

    // Registering the listeners above must precede the initial loads: a copy
    // landing between the page-1 query and listener registration would
    // otherwise be dropped until the next invalidation. Promise.allSettled
    // ensures that a listener registration that rejects (e.g. a temporary
    // Tauri bridge hiccup) still lets the initial loads run instead of
    // leaving the main window empty forever.
    void Promise.allSettled([
      unlisten,
      unlistenHistoryInvalidated,
      unlistenSearchIndex,
      unlistenItemsChanged,
    ]).then(() => {
      if (disposed) return;
      // Load history independently of the storage-status probe: a transient
      // status failure must not leave the whole list empty.
      void loadActiveHistoryPage()
        .then(() => {
          if (disposed || items.length === 0) return;
          selectedId = items[0]?.id ?? "";
        })
        .catch((error) => {
          console.error("Unable to load clipboard history", error);
          statusMessage = _t("app.databaseLoadFailed");
        });

      // Load one recycle-bin page during startup so the filter reflects the
      // persisted desktop state even before the user opens the deleted view.
      void loadDeletedHistoryPage();
    });

    return () => {
      disposed = true;
      detailRequestId += 1;
      pendingDetail = null;
      fullscreenRequestId += 1;
      editRequestId += 1;
      document.fonts?.removeEventListener("loadingdone", invalidateFonts);
      windowLifecycle.dispose();
      window.clearInterval(clock);
      void unlisten.then((fn) => fn()).catch(() => {});
      void unlistenHistoryInvalidated.then((fn) => fn()).catch(() => {});
      void unlistenItemsChanged.then((fn) => fn()).catch(() => {});
      void unlistenSearchIndex.then((fn) => fn()).catch(() => {});
      void unlistenCaptureNotice.then((fn) => fn()).catch(() => {});
      void unlistenHotkeyFailure.then((fn) => fn()).catch(() => {});
      void unlistenHotkeyCleared.then((fn) => fn()).catch(() => {});
      void unlistenPrivacyPause.then((fn) => fn()).catch(() => {});
      void unlistenTrayOpenSettings.then((fn) => fn()).catch(() => {});
      void unlistenOpenDetail.then((fn) => fn()).catch(() => {});
      void unlistenTrayRestartBlocked.then((fn) => fn()).catch(() => {});
      void unlistenOnboardingReplay.then((fn) => fn()).catch(() => {});
      void unlistenKeyboardConfig.then((fn) => fn()).catch(() => {});
      void unsubFontEvent.then((fn) => fn()).catch(() => {});
      void unsubTagsChanged.then((fn) => fn()).catch(() => {});
      if (heightRafId) cancelAnimationFrame(heightRafId);
      if (scrollRaf) cancelAnimationFrame(scrollRaf);
      if (searchBlurTimer !== undefined) window.clearTimeout(searchBlurTimer);
      searchAutoClear.dispose();
      pendingHeights.clear();
    };
  });

  const searchCacheLimit = $derived($generalSettings.searchCacheSize);
  $effect(() => {
    if (!privacyPause.paused || privacyPause.pauseUntilMs == null) return;
    pauseNowMs = Date.now();
    const timer = window.setInterval(() => {
      pauseNowMs = Date.now();
    }, 1000);
    return () => window.clearInterval(timer);
  });
  $effect(() => {
    void searchCacheLimit;
    untrack(() => updateSearchCache([]));
  });

  const historyLimitKey = $derived(
    `${$generalSettings.pageSizeLimit}/${$generalSettings.loadTolerance}`,
  );
  let previousHistoryLimitKey = "";
  $effect(() => {
    const key = historyLimitKey;
    untrack(() => {
      if (previousHistoryLimitKey && key !== previousHistoryLimitKey) {
        const before = itemStore.current;
        trimLoadedItems();
        // Trimming changes the retained range, so rebuild the cursor instead
        // of skipping the discarded rows when capacity later grows.
        if (before !== itemStore.current) invalidateActiveHistoryPagination();
        handleHistoryScroll();
      }
      previousHistoryLimitKey = key;
    });
  });

  // --- Handlers ---

  function commitSearchQuery(value = query) {
    const term = normalizeSearchTerm(value);
    searchSuggestionsOpen = false;
    searchSuggestionIndex = -1;

    if (!term) {
      search.pendingSearchHistoryQuery = "";
      return;
    }

    search.pendingSearchHistoryQuery = $generalSettings.searchHistoryEnabled ? term : "";

    if (
      !isTauriRuntime() ||
      activeFilter === "deleted" ||
      parseDateQuery(term) ||
      (indexedItems !== null && search.indexedQuery === term)
    ) {
      if ($generalSettings.searchHistoryEnabled) rememberSearchTerm(term);
      search.pendingSearchHistoryQuery = "";
    }

    // Manual mode (search debounce 0): typing does not query; Enter does.
    // The controller no-ops in automatic mode.
    search.commitSearch();
  }

  function chooseSearchOption(value: string) {
    const term = normalizeSearchTerm(value);
    if (!term) return;
    query = term;
    searchSuggestionIndex = -1;
    searchSuggestionsOpen = false;
    commitSearchQuery(term);
    searchInputEl?.focus();
  }

  function clearSearchQuery() {
    query = "";
    search.pendingSearchHistoryQuery = "";
    searchSuggestionIndex = -1;
    searchSuggestionsOpen = true;
    searchInputEl?.focus();
  }

  function handleSearchInputKeydown(event: KeyboardEvent) {
    const input = searchInputEl;
    const resolved = resolveSearchInputAction(event, {
      now: Date.now(),
      lastBackspaceAt,
      query,
      suggestionsOpen: searchSuggestionsOpen,
      optionCount: searchOptions.length,
      activeOption: activeSearchOption?.value ?? null,
      inlineSuggestion: inlineSearchSuggestion?.value ?? null,
      caretAtEnd:
        input !== null &&
        input.selectionStart === input.selectionEnd &&
        input.selectionEnd === query.length,
    });
    lastBackspaceAt = resolved.backspaceAt;
    if (resolved.prevent) event.preventDefault();
    if (resolved.stop) event.stopPropagation();
    switch (resolved.action.type) {
      case "none":
        break;
      case "clear-query":
        query = "";
        search.pendingSearchHistoryQuery = "";
        searchSuggestionIndex = -1;
        break;
      case "accept-inline":
        query = resolved.action.value;
        search.pendingSearchHistoryQuery = "";
        searchSuggestionsOpen = false;
        searchSuggestionIndex = -1;
        void tick().then(() => {
          const el = searchInputEl;
          if (!el) return;
          el.focus();
          el.setSelectionRange(query.length, query.length);
        });
        break;
      case "move-index": {
        const count = searchOptions.length;
        if (count === 0) {
          searchSuggestionIndex = -1;
          break;
        }
        // From "nothing selected" (-1), ArrowUp must land on the last option
        // and ArrowDown on the first; the plain modulo skipped the last one.
        searchSuggestionIndex =
          searchSuggestionIndex < 0
            ? resolved.action.delta < 0
              ? count - 1
              : 0
            : (searchSuggestionIndex + resolved.action.delta + count) % count;
        break;
      }
      case "move-list-selection":
        moveSelection(resolved.action.delta);
        break;
      case "commit-query":
        commitSearchQuery();
        break;
      case "choose-option":
        chooseSearchOption(resolved.action.value);
        break;
      case "close-suggestions":
        searchSuggestionsOpen = false;
        searchSuggestionIndex = -1;
        query = "";
        search.pendingSearchHistoryQuery = "";
        break;
    }
  }

  function handleSearchInputBlur() {
    if (searchBlurTimer !== undefined) window.clearTimeout(searchBlurTimer);
    searchBlurTimer = window.setTimeout(() => {
      searchBlurTimer = undefined;
      if (document.activeElement !== searchInputEl) {
        searchSuggestionsOpen = false;
        searchSuggestionIndex = -1;
      }
    }, 0);
  }

  // Auto-clear path: unlike the blur timer above it must not refocus the
  // search input — the window is hidden or unfocused when it fires.
  function handleSearchAutoClear() {
    query = "";
    search.pendingSearchHistoryQuery = "";
    searchSuggestionIndex = -1;
    searchSuggestionsOpen = false;
  }
  let floatWindowOpening = $state(false);

  async function toggleFloatPanel() {
    if (!("__TAURI_INTERNALS__" in window)) return;
    if (floatWindowOpening) return;
    floatWindowOpening = true;
    try {
      await invoke("toggle_float_panel");
    } catch (error) {
      console.error("Unable to toggle float panel", error);
      showToast(_t("float.toggleFailed"), "error");
    } finally {
      floatWindowOpening = false;
    }
  }
  async function openSettings() {
    await openSettingsWindow();
  }

  function openCaptureNoticeSettings() {
    if (!captureNotice) return;
    void openSettingsWindow(captureNoticeSettingsSection(captureNotice.reason));
  }

  function openHotkeyNoticeSettings() {
    const failure = hotkeyFailures[0];
    if (!failure) return;
    void openSettingsWindow(hotkeyNoticeSettingsSection(failure.action));
  }

  function dismissHotkeyNotice() {
    hotkeyFailuresRevision += 1;
    hotkeyFailures = [];
    void dismissHotkeyRegistrationFailures().catch((error) =>
      console.warn("Unable to dismiss hotkey registration notice", error),
    );
  }

  function openRecordingSettings() {
    void openSettingsWindow("capture_privacy");
  }

  function setFilter(filter: ClipboardFilter) {
    if (filter === "deleted" && (!$generalSettings.useRecycleBin || !hasDeletedItems)) return;
    const enteringDeleted = filter === "deleted";
    if (activeFilter !== filter) resetHistoryScroll();
    activeFilter = filter;
    bulk.selectedIds = new Set();
    itemStore.current = closeSearchResults(itemStore.current);
    search.indexedQuery = "";
    if (enteringDeleted) {
      if (!history.deletedHistoryLoaded) {
        void loadDeletedHistoryPage();
      }
    } else {
      void invalidateActiveHistoryPagination();
    }
  }

  function requestEmptyRecycleBin() {
    if (emptyRecycleBinBusy || activeFilter !== "deleted") return;
    void confirmDialog({
      title: _t("confirm.title"),
      message: _t("storage.emptyRecycleBinConfirm"),
      confirmLabel: _t("confirm.permanentDelete"),
      cancelLabel: _t("confirm.cancel"),
      danger: true,
    }).then((confirmed) => {
      if (confirmed) void performEmptyRecycleBin();
    });
  }

  async function performEmptyRecycleBin() {
    if (emptyRecycleBinBusy) return;
    if (!isTauriRuntime()) {
      showToast(_t("storage.emptyRecycleBinNothing"), "info");
      return;
    }
    emptyRecycleBinBusy = true;
    try {
      const count = await invoke<number>("empty_recycle_bin");
      // Reconcile every loaded deleted row even when the backend reports an
      // empty bin: a stale page must not keep showing rows that no longer exist.
      const removed = new Set(
        [...itemStore.current.byId.values()].filter((item) => item.deleted).map((item) => item.id),
      );
      if (removed.size > 0) {
        for (const id of removed) addSuppressedId(id);
        itemStore.current = removeItems(itemStore.current, removed);
        bulk.selectedIds = new Set([...bulk.selectedIds].filter((id) => !removed.has(id)));
        if (removed.has(selectedId)) selectedId = items[0]?.id ?? "";
      }
      invalidateActiveHistoryPagination();
      invalidateDeletedHistoryPagination();
      if (count <= 0) {
        showToast(_t("storage.emptyRecycleBinNothing"), "info");
        return;
      }
      showToast(_t("storage.emptyRecycleBinSuccess", { count }), "success");
    } catch (error) {
      console.error("Unable to empty recycle bin", error);
      showToast(_t("app.deleteFailed"), "error");
    } finally {
      emptyRecycleBinBusy = false;
    }
  }

  function selectItem(id: string, event?: MouseEvent) {
    if (event && (event.ctrlKey || event.metaKey)) {
      toggleSelectItem(id);
      return;
    }

    if (event && event.shiftKey && lastClickedIndex >= 0) {
      const currentIdx = filteredItems.findIndex((i) => i.id === id);
      if (currentIdx < 0) {
        // The card left the filtered set between paint and click; indexing -1
        // would throw, so fall back to a plain selection.
        selectedId = id;
        lastClickedIndex = -1;
        return;
      }
      // The Set's insertion order is the paste queue (order badges + bulk
      // copy/paste). Walk from the anchor toward the shift-clicked row so a
      // bottom-to-top selection is numbered 6..1 down the list instead of
      // always 1..6; the helper also clamps a stale anchor to the live list.
      bulk.selectedIds = new Set(shiftSelectionIds(filteredItems, lastClickedIndex, currentIdx));
      return;
    }

    selectedId = id;
    lastClickedIndex = filteredItems.findIndex((i) => i.id === id);
  }

  function toggleSelectItem(id: string) {
    const next = new Set(bulk.selectedIds);
    if (next.has(id)) {
      next.delete(id);
      if (selectedId === id) selectedId = "";
    } else {
      next.add(id);
    }
    bulk.selectedIds = next;
    lastClickedIndex = filteredItems.findIndex((i) => i.id === id);
  }

  function toggleFavorite(id: string) {
    const original = filteredItems.find((item) => item.id === id);
    if (!original) return;

    const nextFavorite = !original.favorite;
    void metadataMutations!
      .run(new Map([[id, { favorite: nextFavorite }]]), () => persistFavorite(id, nextFavorite))
      .then(() => {
        showToast(
          nextFavorite ? _t("toast.favoriteSuccess") : _t("toast.unfavoriteSuccess"),
          "success",
        );
      })
      .catch((error) => {
        console.error("Unable to update favorite", error);
        statusMessage = _t("app.favoriteFailed");
        showToast(_t("app.favoriteFailed"), "error");
      });
  }

  function deleteItem(id: string) {
    const item = findLoadedItem(id);
    if (!item) return;
    if (item?.deleted) {
      permanentlyDeleteItem(id);
      return;
    }
    if (!$generalSettings.useRecycleBin) {
      hardDeleteItem(id);
      return;
    }

    const wasSelected = bulk.selectedIds.has(id);
    history.deletedHistorySuppressedIds.delete(id);
    bulk.selectedIds = new Set([...bulk.selectedIds].filter((x) => x !== id));

    void metadataMutations!
      .run(new Map([[id, { deleted: true }]]), () => persistDelete(id))
      .then(() => {
        invalidateActiveHistoryPagination();
        invalidateDeletedHistoryPagination();
        showToast(_t("toast.deleteSuccess"), "success");
      })
      .catch((error) => {
        console.error("Unable to delete clipboard item", error);
        const current = findLoadedItem(id);
        if (wasSelected && current && !current.deleted)
          bulk.selectedIds = new Set([...bulk.selectedIds, id]);
        showToast(_t("app.deleteFailed"), "error");
      });
  }

  function permanentlyDeleteItem(id: string) {
    if (!findLoadedItem(id)?.deleted) return;

    // Deleting a recycled record cannot be undone, so ask first; cancelling
    // leaves the row and the selection untouched.
    void confirmDialog({
      title: _t("confirm.title"),
      message: _t("confirm.permanentDeleteMessage"),
      confirmLabel: _t("confirm.permanentDelete"),
      cancelLabel: _t("confirm.cancel"),
      danger: true,
    }).then((confirmed) => {
      if (confirmed) performPermanentDelete(id);
    });
  }

  function performPermanentDelete(id: string) {
    const target = findLoadedItem(id);
    if (!target?.deleted) return;

    // Capture before removing: a failed delete has to put the row back exactly
    // where it was, in every view that held it, without disturbing rows the
    // user captured while the request was in flight.
    const snapshot = captureAffected(new Set([id]));
    addSuppressedId(id);
    itemStore.current = removeItems(itemStore.current, new Set([id]));
    bulk.selectedIds = new Set([...bulk.selectedIds].filter((x) => x !== id));

    void persistPermanentDelete(id)
      .then((removed) => {
        if (removed === false) throw new Error("record not found");
        invalidateDeletedHistoryPagination();
        showToast(_t("toast.deleteSuccess"), "success");
      })
      .catch((error) => {
        console.error("Unable to permanently delete clipboard item", error);
        if (!snapshot.invalidatedIds?.has(id)) history.deletedHistorySuppressedIds.delete(id);
        rollbackAffected(snapshot);
        showToast(_t("app.deleteFailed"), "error");
      })
      .finally(() => removalRollbacks.finish(snapshot));
  }

  // Direct deletion remains a separate backend path: the recycle-bin
  // permanent-delete command intentionally accepts only already deleted
  // rows, while this path handles active rows when the feature is disabled.
  function hardDeleteItem(id: string) {
    const target = findLoadedItem(id);
    if (!target) return;

    const snapshot = captureAffected(new Set([id]));
    itemStore.current = removeItems(itemStore.current, new Set([id]));
    bulk.selectedIds = new Set([...bulk.selectedIds].filter((x) => x !== id));

    void persistHardDelete(id)
      .then((removed) => {
        if (removed === false) throw new Error("record not found");
        invalidateActiveHistoryPagination();
        showToast(_t("toast.deleteSuccess"), "success");
      })
      .catch((error) => {
        console.error("Unable to delete clipboard item", error);
        rollbackAffected(snapshot);
        showToast(_t("app.deleteFailed"), "error");
      })
      .finally(() => removalRollbacks.finish(snapshot));
  }

  function restoreItem(id: string) {
    const target = findLoadedItem(id);
    if (!target?.deleted) return;

    addSuppressedId(id);
    void metadataMutations!
      .run(new Map([[id, { deleted: false }]]), () => persistRestore(id))
      .then(() => {
        invalidateActiveHistoryPagination();
        invalidateDeletedHistoryPagination();
        showToast(_t("toast.resumed"), "success");
      })
      .catch((error) => {
        console.error("Unable to restore clipboard item", error);
        if (findLoadedItem(id)?.deleted) history.deletedHistorySuppressedIds.delete(id);
        showToast(_t("app.restoreFailed"), "error");
      });
  }

  function moveToTop(id: string) {
    // Desktop usage events carry persisted timestamps and own history movement.
    // Browser preview has no backend events. Search order is never promoted.
    if (isTauriRuntime()) return;
    const item = findLoadedItem(id);
    if (item) itemStore.current = promoteItem(itemStore.current, item, "history");
  }

  async function copyItem(id: string) {
    const item = findLoadedItem(id);
    if (!item) return;
    await copyClipboardItem(item, {
      moveToTop: $generalSettings.pinCopiedToTop ? (mid) => moveToTop(mid) : undefined,
      onstatus: (message) => (statusMessage = message),
    });
  }

  async function copyPath(id: string) {
    const item = findLoadedItem(id);
    if (!item) return;
    await copyClipboardPath(item, {
      onstatus: (message) => (statusMessage = message),
    });
  }

  async function openDetail(id: string, requestedItem?: ClipboardItem) {
    // Another window may show an item outside this window's current filter
    // or loaded pages. It belongs to the detail view, not the history list.
    const loaded = findLoadedItem(id);
    let item = loaded ?? requestedItem;
    if (!item) return;
    const requestId = ++detailRequestId;
    const pending = { id, item };
    pendingDetail = pending;
    try {
      if (item.contentLoaded === false) {
        const full = await hydrateClipboardItem(item);
        if (requestId !== detailRequestId) return;
        const current = findLoadedItem(id);
        // A known row that left every view must not be resurrected by an old
        // read. Float-only requests keep their latest event snapshot separately.
        if (loaded && !current) return;
        const latest = current ?? pending.item;
        if (!item.deleted && latest.deleted) return;
        item = mergeHydratedItem(latest, full);
      }
      if (requestId !== detailRequestId) return;
      itemStore.current = setDetailItem(itemStore.current, item);
      if (item.kind === "image" || item.kind === "file") {
        try {
          const materialized = await ensureItemMaterialized(item);
          if (requestId === detailRequestId && detailItem?.id === id) {
            itemStore.current = setDetailItem(itemStore.current, materialized);
          }
        } catch (error) {
          console.error("Unable to materialize clipboard item for detail", error);
        }
      }
    } catch (error) {
      if (requestId !== detailRequestId) return;
      console.error("Unable to load clipboard detail", error);
      showToast(
        _t(isClipboardItemCleaned(error) ? "toast.itemCleaned" : "toast.copyFailed"),
        "error",
      );
    } finally {
      if (pendingDetail === pending) pendingDetail = null;
    }
  }

  async function handleImageFullscreen(id: string) {
    let item = findLoadedItem(id);
    if (!item) return;
    const requestId = ++fullscreenRequestId;
    const needsMaterialization = !item.resourcePath && !item.previewPath;
    if (needsMaterialization) {
      try {
        item = await ensureItemMaterialized(item);
      } catch (error) {
        console.error("Unable to materialize image for fullscreen", error);
        showToast(_t("toast.copyFailed"), "error");
        return;
      }
    }
    // Drop a stale materialization: the user may have opened another image (or
    // closed the viewer) while this download was in flight.
    if (requestId !== fullscreenRequestId) return;
    const filePath = item?.resourcePath || item?.previewPath;
    if (!filePath) return;

    if ($generalSettings.imageFullscreenMode === "desktop") {
      fullscreenMode = "desktop";
      fullscreenFilePath = filePath;
      flushSync();
      return;
    }

    fullscreenMode = "overlay";
    fullscreenFilePath = filePath;
    fullscreenOpacity = $generalSettings.viewerBackdropOpacity / 100;
  }

  function closeFullscreen() {
    fullscreenRequestId += 1;
    fullscreenFilePath = null;
  }

  function closeDetail() {
    detailRequestId += 1;
    pendingDetail = null;
    itemStore.current = setDetailItem(itemStore.current, null);
    void tick().then(() => {
      const el = findItemElement(selectedId);
      if (el instanceof HTMLElement) {
        el.focus();
      }
    });
  }

  let editingId = $state<string | null>(null);
  let editDraft = $state<{ content: string; title: string } | null>(null);
  let editRequestId = 0;

  function endEdit(expectedRequest = editRequestId) {
    if (expectedRequest !== editRequestId) return;
    editRequestId += 1;
    editingId = null;
    editDraft = null;
  }

  function updateEditDraft(id: string, content: string, title: string) {
    if (editingId !== id) return;
    editDraft = { content, title };
  }

  async function startEdit(id: string) {
    const item = findLoadedItem(id);
    if (!item) return;
    const requestId = ++editRequestId;
    try {
      const hydrated = await ensureItemHydrated(item);
      if (requestId !== editRequestId || hydrated.contentLoaded === false) return;
      editingId = id;
      editDraft = {
        content: hydrated.textContent || hydrated.title,
        title: hydrated.title,
      };
    } catch (error) {
      if (requestId !== editRequestId) return;
      console.error("Unable to load clipboard editor", error);
      showToast(_t("toast.saveFailed"), "error");
    }
  }

  async function saveEdit(id: string, content: string): Promise<boolean> {
    const item = findLoadedItem(id);
    if (!item) return false;
    const editorRequest = editRequestId;

    const { isMedia, isText, newTitle, newTextContent, newPreview, newSizeBytes, newSizeLabel } =
      deriveTextEditPatch(item, content);

    if (isMedia && content) {
      try {
        const updated = await invoke<PersistedClipboardItem>("rename_item", {
          id,
          newName: content,
        });
        // Re-derive every path-dependent view field: fileName/fileMeta and
        // the detail panel all read the mapped metadata, so patching only
        // title/resourcePath would leave stale names until the next reload.
        const mapped = toClipboardItem(updated);
        // A newer content event already carries authoritative paths/metadata.
        updateItem(
          id,
          () => ({
            title: mapped.title,
            preview: mapped.preview,
            resourcePath: mapped.resourcePath,
            previewPath: mapped.previewPath,
            metadataJson: mapped.metadataJson,
            fileName: mapped.fileName,
            fileMeta: mapped.fileMeta,
            resourceMetadata: mapped.resourceMetadata,
            mimeType: mapped.mimeType,
            imageMeta: mapped.imageMeta,
          }),
          item,
        );
        endEdit(editorRequest);
        showToast(_t("toast.editSaved"), "success");
        return true;
      } catch (e) {
        statusMessage = _t("toast.saveFailed");
        showToast(String(e), "error");
        return false;
      }
    }

    if (!isText) return false;

    if (isTauriRuntime()) {
      try {
        const saved = await invoke<boolean | TextEditResult>("update_clipboard_text", {
          id,
          newTitle,
          newTextContent,
        });
        // Older backends answer a bare boolean; newer ones answer
        // `{ saved, merged? }`. `true !== false`, so the legacy false branch
        // keeps rejecting a missing record for both shapes.
        if (
          saved === false ||
          (typeof saved === "object" && saved && saved.saved === false && !saved.merged)
        )
          throw new Error("record not found");
        const merge = typeof saved === "object" && saved ? saved.merged : undefined;
        if (merge && merge.survivorId && merge.mergedId) {
          // The backend already committed the merge: the edited row is in the
          // recycle bin and the survivor carries the identical content. Drop
          // the edited row locally and promote the survivor, instead of
          // waiting for the broadcast round-trip.
          itemStore.current = removeItems(itemStore.current, new Set([merge.mergedId]));
          const survivor = findLoadedItem(merge.survivorId);
          if (survivor)
            itemStore.current = applyItemPatches(
              itemStore.current,
              new Map([
                [
                  merge.survivorId,
                  {
                    textContent: newTextContent,
                    preview: newPreview,
                    sizeBytes: newSizeBytes,
                    sizeLabel: newSizeLabel,
                    lastUsedAtMs: Date.now(),
                  },
                ],
              ]),
            );
          endEdit(editorRequest);
          showToast(_t("toast.editMerged"), "success");
          return true;
        }
      } catch (error) {
        statusMessage = _t("toast.saveFailed");
        showToast(_t("toast.saveFailed"), "error");
        console.error("Unable to save clipboard text", error);
        return false;
      }
    }

    // Keep a later saved record's body and hash together. Desktop commands
    // broadcast their canonical record; the reply is only a fallback while
    // the original immutable row is still current.
    updateItem(
      id,
      (item) => ({
        textContent: newTextContent,
        preview: newPreview,
        sizeBytes: newSizeBytes,
        sizeLabel: newSizeLabel,
        ...(item.customTitle ? {} : { title: newTitle }),
      }),
      item,
    );
    endEdit(editorRequest);
    showToast(_t("toast.editSaved"), "success");
    return true;
  }

  function cancelEdit(_id: string) {
    endEdit();
  }

  function renameTitle(id: string, title: string) {
    const item = findLoadedItem(id);
    // A no-op rename must not flip the item into custom-title rendering
    // (title line + full content preview), which duplicates single-line items.
    if (!item || item.title === title) return;
    metadataMutations!
      .run(new Map([[id, { title, customTitle: true }]]), () =>
        invoke("rename_item", { id, newName: title }),
      )
      .catch((err) => {
        console.error("Rename item failed:", err);
        showToast(_t("toast.saveFailed"), "error");
      });
  }

  function changeCodeLanguage(id: string, language: string | null) {
    const item = findLoadedItem(id);
    if (!item) return;
    invoke<PersistedClipboardItem>("set_item_code_language", { id, language })
      .then((updated) => {
        // Patch the metadata-derived view fields; a content-changed event
        // carries the same authoritative record for the other windows.
        const mapped = toClipboardItem(updated);
        updateItem(
          id,
          () => ({
            metadataJson: mapped.metadataJson,
            tags: mapped.tags,
            webSource: mapped.webSource,
          }),
          item,
        );
      })
      .catch((err) => {
        console.error("Save code language failed:", err);
        showToast(_t("toast.saveFailed"), "error");
      });
  }

  function setTagFilter(tag: string | null) {
    if (tagFilter === tag) return;
    tagFilter = tag;
    resetHistoryScroll();
    void invalidateActiveHistoryPagination();
  }

  function toggleTagFilter(tag: string) {
    setTagFilter(tagFilter === tag ? null : tag);
  }

  function openTagEdit(tag: string) {
    tagEditDialog = tag;
  }

  function resetHistoryScroll() {
    scrollTop = 0;
    if (historyListEl) historyListEl.scrollTop = 0;
  }

  let tagColorsRequest = 0;
  async function refreshTagColors() {
    // Concurrent refreshes (startup, saveTags, tags-changed bursts) race the
    // same async query; only the latest one may write the result.
    const request = ++tagColorsRequest;
    try {
      const tags = await listAllTags();
      if (!tags || request !== tagColorsRequest) return;
      const map: Record<string, string> = {};
      for (const tag of tags) {
        if (tag.color) map[tag.name] = tag.color;
      }
      tagColors = map;
      availableTags = tags.map((tag) => tag.name);
    } catch (error) {
      // Fire-and-forget callers rely on this never rejecting.
      console.error("Unable to refresh tag colors", error);
    }
  }

  async function saveTags(id: string, tags: string[]) {
    const item = findLoadedItem(id);
    if (!item) return;
    const deduped = [...new Set(tags.map((t) => t.trim()).filter(Boolean))];
    // The store holds one record, so every view that displays the row shows the
    // new tags in the same pass.
    try {
      await metadataMutations!.run(new Map([[id, { tags: deduped }]]), () =>
        persistTags(id, deduped),
      );
    } catch (error) {
      console.error("Unable to save tags", error);
      showToast(_t("toast.saveFailed"), "error");
      return;
    }
    refreshTagColors();
  }

  async function plainPaste(_id: string) {
    const item = findLoadedItem(_id);
    if (!item) return;
    await pasteClipboardItem(item, "plain", {
      moveToTop: (mid) => moveToTop(mid),
    });
  }

  async function formatPaste(_id: string) {
    const item = findLoadedItem(_id);
    if (!item) return;
    await pasteClipboardItem(item, "format", {
      moveToTop: (mid) => moveToTop(mid),
    });
  }

  async function cleanPaste(_id: string) {
    const item = findLoadedItem(_id);
    if (!item) return;
    await pasteClipboardItem(item, "clean", {
      moveToTop: (mid) => moveToTop(mid),
    });
  }

  async function transformItem(_id: string, operation: TextTransformOperation) {
    const item = findLoadedItem(_id);
    if (!item) return;
    await transformClipboardItemText(item, operation);
  }

  async function transformPasteItem(_id: string, operation: TextTransformOperation) {
    const item = findLoadedItem(_id);
    if (!item) return;
    await transformClipboardItemTextAndPaste(item, operation, {
      moveToTop: (mid) => moveToTop(mid),
    });
  }

  async function doubleClickPasteItem(id: string) {
    const item = findLoadedItem(id);
    if (!item) return;
    await pasteClipboardItem(item, "auto", {
      moveToTop: (mid) => moveToTop(mid),
    });
  }

  function duplicateItem(id: string) {
    invoke("duplicate_clipboard_item", { id })
      .then(() => {
        showToast(_t("toast.duplicateSuccess"), "success");
      })
      .catch(() => {
        showToast(_t("toast.saveFailed"), "error");
      });
  }

  async function saveAsNew(id: string, title: string, content: string) {
    endEdit();
    try {
      await invoke("save_clipboard_item_as_new", {
        id,
        newTitle: title,
        newTextContent: content,
      });
      showToast(_t("toast.duplicateSuccess"), "success");
    } catch {
      showToast(_t("toast.saveFailed"), "error");
    }
  }

  function copyFilename(_id: string) {
    const item = findLoadedItem(_id);
    if (!item) return;
    const name = item.fileName ?? item.title;
    void writeClipboardText(name)
      .then(() => {
        showToast(_t("toast.copySuccess"), "success");
      })
      .catch(() => {
        showToast(_t("toast.copyFailed"), "error");
      });
  }

  async function saveItem(id: string) {
    let item = findLoadedItem(id);
    if (!item) return;
    try {
      item = await ensureItemMaterialized(item);
    } catch (error) {
      console.error("Unable to materialize file for save", error);
      showToast(_t("toast.saveFailed"), "error");
      return;
    }
    if (!isTauriRuntime()) return;
    try {
      const capability = await invoke<"available" | "external" | "missing">(
        "get_clipboard_item_save_capability",
        { id },
      );
      if (capability !== "available") {
        showToast(
          _t(
            capability === "external" ? "toast.saveExternalUnsupported" : "toast.saveSourceMissing",
          ),
          "error",
        );
        return;
      }
      const { save } = await import("@tauri-apps/plugin-dialog");
      const defaultName = item.fileName || item.title.split(/[\\/]/).pop() || "file";
      const ext = defaultName.includes(".") ? defaultName.split(".").pop() : "";
      const filters = ext ? [{ name: ext.toUpperCase(), extensions: [ext] }] : [];
      const filePath = await save({ defaultPath: defaultName, filters });
      if (filePath) {
        await invoke("save_clipboard_item_file", { id, dst: filePath });
        showToast(_t("card.saveAs"), "success");
      }
    } catch (error) {
      console.error("Unable to save file", error);
      statusMessage = _t("toast.saveFailed");
      showToast(_t("toast.saveFailed"), "error");
    }
  }

  function activateSelected() {
    if (!selectedId) return;
    copyItem(selectedId);
  }

  function moveSelection(offset: number) {
    if (filteredItems.length === 0) return;

    // With no current selection, step onto the first (Down) or last (Up)
    // row instead of skipping one via the clamped index.
    const next =
      selectedIndex === -1
        ? offset > 0
          ? 0
          : filteredItems.length - 1
        : Math.min(filteredItems.length - 1, Math.max(0, selectedIndex + offset));
    selectedId = filteredItems[next].id;
    const el = findItemElement(selectedId);
    if (el instanceof HTMLElement) {
      el.scrollIntoView({ block: "nearest" });
      el.focus();
      return;
    }

    // Virtual scroll: the target row may live outside the rendered window,
    // so there is no card element to scrollIntoView. Scroll the window so
    // the row becomes visible, then focus it after Svelte renders it.
    if (!useVirtualScroll || !historyListEl) return;
    const start = virtualPositions[next] ?? 0;
    const height = virtualHeights[next] ?? VIRTUAL_SCROLL_CONFIG.itemHeight;
    const viewport = historyListEl.clientHeight;
    const bottom = start + height;
    const target =
      start < historyListEl.scrollTop
        ? start
        : bottom > historyListEl.scrollTop + viewport
          ? bottom - viewport
          : historyListEl.scrollTop;
    scrollTop = Math.max(0, Math.min(target, Math.max(0, virtualList.totalHeight - viewport)));
    historyListEl.scrollTop = scrollTop;
    void tick().then(() => {
      const rendered = findItemElement(selectedId);
      if (rendered instanceof HTMLElement) rendered.focus();
    });
  }

  // Carries the pressed card id so the signal is consumed as an edge by the
  // targeted card only; a bare counter would re-fire on every other card the
  // moment it becomes selected.
  let tagAddSignal = $state<{ seq: number; itemId: string } | null>(null);

  // Edge-triggered Ctrl+F signal for the detail panel's find bar. A monotonic
  // sequence lets DetailPanel treat repeated presses as "open (or refocus)"
  // without re-rendering the whole panel per keystroke.
  let findSignal = $state<{ seq: number } | null>(null);

  function focusActiveFilterTab() {
    void tick().then(() => {
      const btn = document.querySelector<HTMLElement>(
        `.filters [role="tab"][aria-selected="true"]`,
      );
      btn?.focus();
    });
  }

  function executeKeyAction(event: KeyboardEvent, action: KeyAction) {
    if (action.prevent) event.preventDefault();
    switch (action.type) {
      case "none":
        break;
      case "focus-search":
        searchInputEl?.focus();
        break;
      case "focus-search-type": {
        // Type-to-search: a printable key pressed outside any editable
        // surface continues the query and moves focus into the search box.
        query = `${query}${action.value}`;
        searchSuggestionsOpen = true;
        searchSuggestionIndex = -1;
        if (search.pendingSearchHistoryQuery && query.trim() !== search.pendingSearchHistoryQuery) {
          search.pendingSearchHistoryQuery = "";
        }
        void tick().then(() => {
          const el = searchInputEl;
          if (!el) return;
          el.focus();
          el.setSelectionRange(query.length, query.length);
        });
        break;
      }
      case "quick-copy": {
        const item = filteredItems[action.index];
        if (item) {
          selectedId = item.id;
          activateSelected();
        }
        break;
      }
      case "set-filter":
        setFilter(action.filterId as ClipboardFilter);
        if (action.focusTab) focusActiveFilterTab();
        break;
      case "move-selection":
        moveSelection(action.delta);
        break;
      case "cycle-filter": {
        const idx = filters.findIndex((f) => f.id === activeFilter);
        const next = (idx + action.delta + filters.length) % filters.length;
        setFilter(filters[next].id);
        focusActiveFilterTab();
        break;
      }
      case "open-detail":
        openDetail(action.id);
        break;
      case "clear-selection":
        if (bulk.selectedIds.size > 0) bulk.selectedIds = new Set();
        break;
      case "select-all":
        setAllFilteredSelected(true);
        break;
      case "escape-hide-window":
        void hideMainWindow().catch(() => {});
        break;
      case "escape-toggle-tag":
        toggleTagFilter(action.tag);
        break;
      case "bulk-copy":
        bulkCopy();
        break;
      case "copy-item":
        copyItem(action.id);
        break;
      case "bulk-delete":
        bulkDelete();
        break;
      case "delete-item":
        deleteItem(action.id);
        break;
      case "bulk-favorite":
        bulkFavorite();
        break;
      case "bulk-tag":
        openBulkTagDialog();
        break;
      case "toggle-favorite":
        toggleFavorite(action.id);
        break;
      case "tag-add":
        tagAddSignal = { seq: (tagAddSignal?.seq ?? 0) + 1, itemId: selectedId ?? "" };
        break;
      case "find-in-detail":
        findSignal = { seq: (findSignal?.seq ?? 0) + 1 };
        break;
      case "save-item":
        saveItem(action.id);
        break;
      case "toggle-float":
        void toggleFloatPanel();
        break;
      case "bulk-paste":
        void bulkPasteAll();
        break;
      case "quick-paste": {
        const item = findLoadedItem(action.id);
        if (item) {
          void pasteClipboardItem(item, "auto", {
            moveToTop: (mid) => moveToTop(mid),
          });
        }
        break;
      }
      case "plain-paste":
        void plainPaste(action.id);
        break;
    }
  }

  // F12 opens the developer console in any window, outside the keyboard
  // routing table so user rebinding can never shadow it. Gated by the
  // About-panel toggle (default off).
  function handleDevtoolsKeydown(event: KeyboardEvent) {
    if (isDevtoolsHotkey(event) && $generalSettings.devtoolsShortcutEnabled) {
      event.preventDefault();
      openDevtools();
    }
  }

  function handleGlobalKeydown(event: KeyboardEvent) {
    executeKeyAction(
      event,
      resolveKeyAction(event, {
        hasEditing: !!editingId,
        hasFullscreen: !!fullscreenFilePath,
        hasTagDialog: !!tagEditDialog || savedSearchDialog || bulkTagDialogOpen,
        hasContextMenu: contextMenuOpen,
        hasOnboarding: onboardingOpen,
        hasDetail: !!detailItem,
        detailOverlayOpen: detailItem != null && detailDisplayMode !== "split",
        tagFilter,
        isTauri: "__TAURI_INTERNALS__" in window,
        detailEditor:
          isEditableKeyboardTarget(event.target) &&
          event.target instanceof Element &&
          event.target.closest(".detail-panel") !== null,
        isSearchInput: event.target === searchInputEl,
        selectedId,
        selectedCount: bulk.selectedIds.size,
        filteredItems,
        filters,
        activeFilter,
        filterShortcutBindings,
        moveSelectionDown: navigationBindings.moveSelectionDown,
        moveSelectionUp: navigationBindings.moveSelectionUp,
        switchFilterNext: navigationBindings.switchFilterNext,
        switchFilterPrev: navigationBindings.switchFilterPrev,
        toggleFloatBindings: floatPanelBindings,
        findInDetailBindings,
        hideWindowBindings,
        quickPasteBindings,
        plainPasteBindings,
        clearSelectionBindings,
        itemBindings: itemShortcutBindings,
        quickCopyBindings: quickCopyShortcutBindings,
        focusSearchBindings: focusSearchShortcutBindings,
      }),
    );
  }

  let scrollRaf = 0;

  function handleHistoryScroll() {
    if (!historyListEl) return;
    if (scrollRaf) return;
    scrollRaf = requestAnimationFrame(() => {
      scrollRaf = 0;
      if (!historyListEl) return;
      scrollTop = historyListEl.scrollTop;
      const nearBottom =
        historyListEl.scrollTop + historyListEl.clientHeight >= historyListEl.scrollHeight - 180;
      if (
        activeFilter === "deleted" &&
        history.deletedHistoryHasMore &&
        !history.deletedHistoryLoading &&
        nearBottom
      ) {
        void loadDeletedHistoryPage();
      }
      if (indexedItems !== null) {
        if (search.searchHasMore && !search.searchLoading && nearBottom) {
          void loadSearchPage();
        }
      } else if (
        activeFilter !== "deleted" &&
        history.activeHistoryHasMore &&
        !history.activeHistoryLoading &&
        nearBottom
      ) {
        void loadActiveHistoryPage();
      }
    });
  }

  async function measureContainer() {
    if (historyListEl) {
      containerHeight = historyListEl.clientHeight;
      containerWidth = historyListEl.clientWidth;
    }
  }

  $effect(() => {
    const el = historyListEl;
    if (!el) return;

    measureContainer();

    const ro = new ResizeObserver(() => {
      measureContainer();
    });
    ro.observe(el);

    return () => ro.disconnect();
  });

  const matchingSearchHistory = $derived.by<SearchOption[]>(() => {
    if (!$generalSettings.searchHistoryEnabled) return [];
    const normalizedQuery = query.trim().toLocaleLowerCase();
    if ($generalSettings.searchSuggestionMode !== "panel" && normalizedQuery) return [];
    return searchHistory
      .filter((term) => !normalizedQuery || term.toLocaleLowerCase().includes(normalizedQuery))
      .map((value) => ({ value, kind: "history" as const }));
  });

  const matchingSearchSuggestions = $derived.by<SearchOption[]>(() => {
    const normalizedQuery = query.trim().toLocaleLowerCase();
    if (
      !normalizedQuery ||
      parseDateQuery(query) ||
      $generalSettings.searchSuggestionMode === "off"
    ) {
      return [];
    }

    const seen = new Set<string>();
    const candidates: SearchOption[] = [];
    const alignToQuery = $generalSettings.searchSuggestionMode === "inline";
    const values: Array<string | null | undefined> = [...sourceApps];
    const scanLimit = Math.min(items.length, 200);
    for (let i = 0; i < scanLimit; i++) {
      const item = items[i];
      if (item.deleted) continue;
      values.push(item.title, item.textContent, item.preview, item.sourceApp);
    }

    for (const rawValue of values) {
      const value = suggestionCandidate(rawValue, normalizedQuery, alignToQuery);
      if (!value) continue;
      const key = value.toLocaleLowerCase();
      if (seen.has(key) || key === normalizedQuery || !key.includes(normalizedQuery)) continue;
      seen.add(key);
      candidates.push({ value, kind: "suggestion" });
      if (candidates.length >= SEARCH_SUGGESTION_LIMIT) break;
    }
    return candidates;
  });

  const visibleSearchHistory = $derived(matchingSearchHistory.slice(0, SEARCH_SUGGESTION_LIMIT));
  const visibleSearchSuggestions = $derived(
    $generalSettings.searchSuggestionMode === "panel"
      ? matchingSearchSuggestions.slice(
          0,
          Math.max(SEARCH_SUGGESTION_LIMIT - visibleSearchHistory.length, 0),
        )
      : [],
  );
  const searchOptions = $derived([...visibleSearchHistory, ...visibleSearchSuggestions]);
  const inlineSearchSuggestion = $derived.by<SearchOption | null>(() => {
    if ($generalSettings.searchSuggestionMode !== "inline") return null;
    const normalizedQuery = normalizeSearchTerm(query);
    if (!normalizedQuery || query !== normalizedQuery) return null;
    const normalizedLower = normalizedQuery.toLocaleLowerCase();
    return (
      matchingSearchSuggestions.find((option) => {
        const valueLower = option.value.toLocaleLowerCase();
        return (
          valueLower.startsWith(normalizedLower) && option.value.length > normalizedQuery.length
        );
      }) ?? null
    );
  });
  const inlineSearchSuggestionSuffix = $derived.by(() => {
    if (!inlineSearchSuggestion) return "";
    const queryLength = normalizeSearchTerm(query).length;
    return inlineSearchSuggestion.value.slice(queryLength);
  });
  const showSearchSuggestions = $derived(searchSuggestionsOpen && searchOptions.length > 0);
  const searchAutocomplete = $derived(
    $generalSettings.searchSuggestionMode === "inline"
      ? showSearchSuggestions
        ? "both"
        : "inline"
      : showSearchSuggestions
        ? "list"
        : "none",
  );
  const activeSearchOption = $derived(searchOptions[searchSuggestionIndex] ?? null);

  $effect(() => {
    if (searchSuggestionIndex >= searchOptions.length) searchSuggestionIndex = -1;
  });

  $effect(() => {
    if (!$generalSettings.searchHistoryEnabled) search.pendingSearchHistoryQuery = "";
  });
</script>

<svelte:window
  onkeydown={(event) => {
    handleDevtoolsKeydown(event);
    handleGlobalKeydown(event);
  }}
/>

<main
  class="app-shell"
  class:split-detail={detailDisplayMode === "split" && detailItem != null}
  class:has-capture-notice={captureNotice != null}
  class:has-hotkey-notice={hotkeyFailures.length > 0}
  bind:this={appShellEl}
>
  <SearchHeader
    bind:query
    bind:inputEl={searchInputEl}
    placeholder={$generalSettings.searchPlaceholder?.trim() || _t("app.searchPlaceholder")}
    autocomplete={searchAutocomplete}
    height={searchHeight}
    fontSize={searchFontSize}
    showSuggestions={showSearchSuggestions}
    activeOptionIndex={activeSearchOption ? searchOptions.indexOf(activeSearchOption) : -1}
    historyOptions={visibleSearchHistory}
    suggestionOptions={visibleSearchSuggestions}
    inlineSuggestionSuffix={inlineSearchSuggestion ? inlineSearchSuggestionSuffix : null}
    onfocus={() => (searchSuggestionsOpen = true)}
    oninput={() => {
      searchSuggestionsOpen = true;
      searchSuggestionIndex = -1;
      if (search.pendingSearchHistoryQuery && query.trim() !== search.pendingSearchHistoryQuery) {
        search.pendingSearchHistoryQuery = "";
      }
    }}
    onblur={handleSearchInputBlur}
    onkeydown={handleSearchInputKeydown}
    onchoose={chooseSearchOption}
    onclear={clearSearchQuery}
  />

  <Toolbar
    {filters}
    {activeFilter}
    {filterShortcutBindings}
    onselectfilter={(id) => setFilter(id)}
    {sourceApps}
    {sourceAppFilter}
    onsourceapp={(app) => {
      sourceAppFilter = app;
      resetHistoryScroll();
      void invalidateActiveHistoryPagination();
    }}
    {dateFilter}
    {dateFilterOptions}
    ondatefilter={(id) => {
      dateFilter = id as HistoryDateFilter;
      resetHistoryScroll();
      void invalidateActiveHistoryPagination();
    }}
    tags={availableTags}
    {tagFilter}
    ontagfilter={setTagFilter}
    onsettings={openSettings}
    onsavedsearches={() => (savedSearchDialog = true)}
    {recordingStatus}
    onrecordingstatus={openRecordingSettings}
  />

  {#if captureNotice || hotkeyFailures.length > 0}
    <div class="notice-stack">
      {#if captureNotice}
        <CaptureNotice
          reason={captureNotice.reason}
          sensitiveKind={captureNotice.sensitiveKind}
          onsettings={openCaptureNoticeSettings}
          onclose={() => (captureNotice = null)}
        />
      {/if}
      {#if hotkeyFailures.length > 0}
        <HotkeyNotice
          failures={hotkeyFailures}
          onsettings={openHotkeyNoticeSettings}
          onclose={dismissHotkeyNotice}
        />
      {/if}
    </div>
  {/if}

  <div
    class="main-content"
    class:split-detail={detailDisplayMode === "split" && detailItem != null}
  >
    <HistoryList
      items={visiblePageItems}
      hasItems={filteredItems.length > 0}
      {useVirtualScroll}
      {virtualList}
      indexById={filteredItemIndexById}
      {currentTime}
      selectedIds={bulk.selectedIds}
      allSelected={allFilteredSelected}
      someSelected={someFilteredSelected}
      onselectall={setAllFilteredSelected}
      recycleBinMode={activeFilter === "deleted"}
      {emptyRecycleBinBusy}
      onemptyrecycle={requestEmptyRecycleBin}
      {selectedId}
      splitDetail={detailDisplayMode === "split" && detailItem != null}
      {cardPaddingTop}
      {cardPaddingBottom}
      {cardGap}
      {cardBorderRadius}
      {maxTextLines}
      {showSecondaryText}
      {alwaysShowActions}
      {quickCopyBadgeAlwaysVisible}
      {doubleClickPaste}
      {tagColors}
      {tagAddSignal}
      panelLabel={_t("app.recentRecords")}
      emptyTitle={items.length === 0 ? _t("app.noRecords") : _t("app.noMatchRecords")}
      emptyHint={items.length === 0 ? _t("app.noRecordsHint") : _t("app.noMatchRecordsHint")}
      {cardHeightFor}
      {cardLayoutSignature}
      bind:listEl={historyListEl}
      onscroll={handleHistoryScroll}
      onheightchange={recordCardHeight}
      onselect={selectItem}
      ontoggleSelect={toggleSelectItem}
      ontoggleFavorite={toggleFavorite}
      ondelete={deleteItem}
      oncopy={copyItem}
      oncopyPath={copyPath}
      onsave={saveItem}
      ondetail={openDetail}
      onimagefullscreen={handleImageFullscreen}
      onmaterialize={prepareItemMaterialization}
      onedit={startEdit}
      {editingId}
      {editDraft}
      oneditingdraftchange={updateEditDraft}
      onsaveedit={saveEdit}
      onsaveasnew={saveAsNew}
      oncanceledit={cancelEdit}
      onplainpaste={plainPaste}
      onformatpaste={formatPaste}
      oncleanpaste={cleanPaste}
      ontransform={transformItem}
      ontransformpaste={transformPasteItem}
      ondblclickpaste={doubleClickPasteItem}
      onrestore={restoreItem}
      onsavetags={saveTags}
      ontoggleTagFilter={toggleTagFilter}
      oneditTag={openTagEdit}
    />

    <BulkBar
      selectedCount={bulk.selectedIds.size}
      {allSelectedFavorites}
      {allSelectedDeleted}
      ondeselect={() => (bulk.selectedIds = new Set())}
      oncopy={bulkCopy}
      onpasteall={bulkPasteAll}
      ondelete={bulkDelete}
      onrestore={bulkRestore}
      onpermanentdelete={bulkPermanentDelete}
      onfavorite={bulkFavorite}
      ontags={openBulkTagDialog}
      canTag={canBulkTag}
    />

    {#if detailDisplayMode === "split" && detailItem}
      <DetailPanel
        searchQuery={query}
        mode="split"
        item={detailItem}
        onclose={closeDetail}
        oncopy={copyItem}
        oncopyPath={copyPath}
        onedit={startEdit}
        onsaveedit={saveEdit}
        onrenametitle={renameTitle}
        onplainpaste={plainPaste}
        onformatpaste={formatPaste}
        oncleanpaste={cleanPaste}
        ontransform={transformItem}
        ontransformpaste={transformPasteItem}
        onduplicate={duplicateItem}
        onsaveasnew={saveAsNew}
        onocrupdate={(id, patch) => updateItem(id, () => patch)}
        oncodelanguagechange={changeCodeLanguage}
        oncopyfilename={copyFilename}
        onimagefullscreen={handleImageFullscreen}
        onsavetags={saveTags}
        {tagColors}
        findRequest={findSignal}
      />
    {/if}
  </div>

  <StatusBar {resultSummary} {runtimeLabel} {statusMessage} />
</main>

<Toast />
<ConfirmDialog />
{#if onboardingOpen}
  <OnboardingOverlay onclose={completeOnboarding} />
{/if}
{#if tagEditDialog}
  <TagEditDialog
    tag={tagEditDialog}
    color={tagColors[tagEditDialog] ?? ""}
    onclose={() => (tagEditDialog = null)}
  />
{/if}

{#if savedSearchDialog}
  <SavedSearchDialog
    current={{
      query,
      activeFilter,
      tagFilter,
      sourceAppFilter,
      dateFilter,
      sortRules: $generalSettings.searchSortRules,
    }}
    onapply={applySavedSearch}
    onclose={() => (savedSearchDialog = false)}
  />
{/if}
{#if bulkTagDialogOpen}
  <BulkTagDialog
    selectedCount={bulkTagCount}
    {tagColors}
    onapply={bulkAddTags}
    onclose={() => (bulkTagDialogOpen = false)}
  />
{/if}
{#if detailDisplayMode !== "split" || !detailItem}
  <DetailPanel
    searchQuery={query}
    item={detailItem}
    onclose={closeDetail}
    oncopy={copyItem}
    oncopyPath={copyPath}
    onedit={startEdit}
    onsaveedit={saveEdit}
    onrenametitle={renameTitle}
    onplainpaste={plainPaste}
    onformatpaste={formatPaste}
    oncleanpaste={cleanPaste}
    ontransform={transformItem}
    ontransformpaste={transformPasteItem}
    onduplicate={duplicateItem}
    onsaveasnew={saveAsNew}
    onocrupdate={(id, patch) => updateItem(id, () => patch)}
    oncodelanguagechange={changeCodeLanguage}
    oncopyfilename={copyFilename}
    onimagefullscreen={handleImageFullscreen}
    onsavetags={saveTags}
    {tagColors}
    findRequest={findSignal}
  />
{/if}

{#if fullscreenFilePath}
  <ImageFullscreenOverlay
    filePath={fullscreenFilePath}
    opacity={fullscreenOpacity}
    mode={fullscreenMode}
    onclose={closeFullscreen}
  />
{/if}

<style>
  .app-shell {
    display: grid;
    grid-template-rows: auto auto minmax(0, 1fr) auto;
    grid-template-columns: 1fr;
    width: 100%;
    min-width: 710px;
    height: 100vh;
    min-height: 480px;
    overflow: hidden;
    border: 1px solid var(--border-color);
    color: var(--text-primary);
    background: color-mix(in srgb, var(--bg-app) var(--window-opacity-shell, 98.5%), transparent);
  }

  .app-shell.has-capture-notice,
  .app-shell.has-hotkey-notice {
    grid-template-rows: auto auto auto minmax(0, 1fr) auto;
  }

  .notice-stack {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .main-content {
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }

  /* Split detail: the list keeps a usable minimum width at the 730px window
     minimum, the detail column scales up to 520px, and the list row and the
     bulk bar row are explicit so the bar stays in column 1 below the list. */
  .main-content.split-detail {
    display: grid;
    grid-template-columns: minmax(0, 1fr) clamp(360px, 42%, 520px);
    grid-template-rows: minmax(0, 1fr) auto;
  }

  .main-content.split-detail > :global(*:last-child) {
    grid-column: 2;
    grid-row: 1 / -1;
  }
</style>
