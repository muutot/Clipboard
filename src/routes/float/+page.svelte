<script lang="ts">
  import { onMount } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrentWindow, type Window } from "@tauri-apps/api/window";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
  import { PhysicalPosition } from "@tauri-apps/api/dpi";
  import { showToast } from "#lib/services/toast.ts";
  import { emitTo, listen } from "@tauri-apps/api/event";
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import Toast from "#lib/components/common/Toast.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { isTauriRuntime, isDevtoolsHotkey, openDevtools } from "#lib/services/runtime.ts";
  import {
    copyClipboardItem,
    loadClipboardHistory,
    pasteClipboardItem,
    persistDelete,
    persistFavorite,
    persistHardDelete,
    searchClipboardHistory,
  } from "#lib/services/clipboard.ts";
  import { getDisplayTitle } from "#lib/utils/content/display-text.ts";
  import { assetUrl } from "#lib/utils/content/format.ts";
  import { imageFilePreviewSrc, isImageFilePreview } from "#lib/utils/content/file-preview.ts";
  import { splitHighlightSegments } from "#lib/utils/search/highlight-terms.ts";
  import { generalSettings } from "#lib/services/settings.ts";
  import { applyGeneralSettingsToDocument } from "#lib/services/settings-bootstrap.ts";
  import { resolveThemeColors } from "#lib/utils/settings/theme.ts";
  import { showMainWindow } from "#lib/services/window-control.ts";
  import type {
    ClipboardItem,
    ClipboardItemsChangedPayload,
    FloatPanelClickAction,
    HistoryFilterArgs,
    SearchMatchField,
  } from "#lib/types/clipboard.ts";
  import {
    appendItems,
    applyItemPatches,
    closeSearchResults,
    createItemStore,
    removeItems,
    replaceViewItems,
  } from "#lib/utils/store/item-store.ts";
  import { createItemStoreView } from "#lib/utils/store/item-store-view.svelte.ts";
  import { applyItemsChangedEvent } from "#lib/utils/store/item-changes.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  // The layout bootstraps theme/font styles once at load, but this webview
  // outlives the settings window: remote changes arrive through the store
  // (Tauri event or localStorage sync) and must be re-applied to the
  // document live, exactly like the settings page does.
  $effect(() => generalSettings.subscribe((v) => applyGeneralSettingsToDocument(v)));

  type FloatFilter = "all" | "favorite";
  const PAGE_SIZE = 100;
  const MAX_SEARCH_RESULTS_FALLBACK = 500;

  let filter = $state<FloatFilter>("all");
  let query = $state("");
  let searchFocused = $state(false);
  let composing = $state(false);
  let activeIndex = $state(0);
  let previewOpen = $state(false);
  let searchInput = $state<HTMLInputElement>();
  const brokenImages = new SvelteSet<string>();
  // The panel is a second window, so it cannot share the main route's store
  // instance — but it uses the same one so its mutations go through the same
  // funnel, and `clipboard-items-changed` keeps the two copies from drifting.
  const itemStore = createItemStoreView(createItemStore());
  const historyItems = $derived(
    itemStore.history.filter((item) => !item.deleted && (filter !== "favorite" || item.favorite)),
  );
  const searching = $derived(query.trim().length > 0);
  const items = $derived(searching ? (itemStore.indexed ?? []) : historyItems);
  const selectedIndex = $derived(Math.min(activeIndex, Math.max(0, items.length - 1)));
  const previewItem = $derived(previewOpen ? (items[selectedIndex] ?? null) : null);
  const previewImageUrl = $derived(
    previewItem && (previewItem.kind === "image" || isImageFilePreview(previewItem))
      ? imageUrl(previewItem)
      : undefined,
  );
  let loading = $state(true);
  let historyHasMore = $state(false);
  let historyLoadingMore = $state(false);
  let historyOffset = 0;
  let searchPending = $state(false);
  let searchLoadingMore = $state(false);
  let searchHasMore = $state(false);
  let searchOffset = 0;
  const hasMore = $derived(searching ? searchHasMore : historyHasMore);
  const loadingMore = $derived(searching ? searchLoadingMore : historyLoadingMore);
  const copyingIds = new SvelteSet<string>();
  /** Guards against a stale response overwriting a newer filter's list. */
  let loadRequestId = 0;
  let searchRequestId = 0;
  let searchTimer: number | undefined;
  let resizeSaveTimer: number | undefined;

  function historyFilterArgs(): HistoryFilterArgs {
    return filter === "favorite" ? { favorite: true } : {};
  }

  function setItems(next: ClipboardItem[]) {
    itemStore.current = replaceViewItems(itemStore.current, next, "history");
  }

  function clearSearchTimer() {
    if (searchTimer === undefined) return;
    window.clearTimeout(searchTimer);
    searchTimer = undefined;
  }

  function clearResizeSaveTimer() {
    if (resizeSaveTimer === undefined) return;
    window.clearTimeout(resizeSaveTimer);
    resizeSaveTimer = undefined;
  }

  type FloatBounds = { x: number; y: number; width: number; height: number };

  async function saveFloatBounds(bounds: FloatBounds) {
    if (!isTauriRuntime()) return;
    try {
      await invoke("save_float_panel_bounds", bounds);
    } catch (error) {
      console.error("Unable to save float panel bounds", error);
    }
  }

  async function saveCurrentFloatBounds(win: Window | null) {
    if (!win || !isTauriRuntime()) return;
    if (typeof win.outerPosition !== "function" || typeof win.outerSize !== "function") return;
    try {
      const [position, size] = await Promise.all([win.outerPosition(), win.outerSize()]);
      await saveFloatBounds({
        x: Math.round(position.x),
        y: Math.round(position.y),
        width: Math.max(1, Math.round(size.width)),
        height: Math.max(1, Math.round(size.height)),
      });
    } catch (error) {
      console.error("Unable to read float panel bounds", error);
    }
  }

  async function loadHistoryPage(append: boolean) {
    if (!isTauriRuntime()) {
      loading = false;
      return;
    }
    const request = append ? loadRequestId : ++loadRequestId;
    const offset = append ? historyOffset : 0;
    // Stale-while-revalidate: keep the current list visible while it
    // refreshes (every focus triggers a reload) and only show the
    // placeholder on the very first load of an empty panel.
    if (!append && historyItems.length === 0) loading = true;
    if (!append) {
      historyLoadingMore = false;
    }
    try {
      const result = (await loadClipboardHistory(PAGE_SIZE, offset, historyFilterArgs())) ?? [];
      if (request !== loadRequestId) return;
      if (append) {
        itemStore.current = appendItems(itemStore.current, result, "history");
      } else {
        setItems(result);
      }
      historyOffset = offset + result.length;
      historyHasMore = result.length === PAGE_SIZE;
    } catch (error) {
      console.error("Unable to load float history", error);
      if (request === loadRequestId && !append) {
        setItems([]);
        historyOffset = 0;
        historyHasMore = false;
      }
    } finally {
      if (append) {
        historyLoadingMore = false;
      } else if (request === loadRequestId) {
        loading = false;
      }
    }
  }

  async function load() {
    await loadHistoryPage(false);
  }

  async function loadSearchPage(term: string, offset: number, append: boolean, request: number) {
    try {
      const page = await searchClipboardHistory(
        term,
        PAGE_SIZE,
        offset,
        $generalSettings.searchSortRules,
        historyFilterArgs(),
      );
      if (request !== searchRequestId || query.trim() !== term) return;
      const next = page?.items ?? [];
      if (append) {
        itemStore.current = appendItems(itemStore.current, next, "indexed");
      } else {
        itemStore.current = replaceViewItems(itemStore.current, next, "indexed");
      }
      searchOffset = offset + next.length;
      const max = $generalSettings.searchPageSizeLimit ?? MAX_SEARCH_RESULTS_FALLBACK;
      const total = page?.totalCount ?? 0;
      searchHasMore = next.length > 0 && searchOffset < Math.min(total, max);
    } catch (error) {
      console.error("Unable to search float history", error);
      if (request === searchRequestId && !append) {
        itemStore.current = replaceViewItems(itemStore.current, [], "indexed");
        searchOffset = 0;
        searchHasMore = false;
      }
    } finally {
      if (request === searchRequestId) {
        searchPending = false;
        searchLoadingMore = false;
      }
    }
  }

  function applyQuery() {
    clearSearchTimer();
    previewOpen = false;
    activeIndex = 0;
    const term = query.trim();
    if (!term) {
      searchRequestId += 1;
      searchPending = false;
      searchLoadingMore = false;
      searchHasMore = false;
      searchOffset = 0;
      itemStore.current = closeSearchResults(itemStore.current);
      void load();
      return;
    }
    loadRequestId += 1;
    loading = false;
    const request = ++searchRequestId;
    searchPending = true;
    searchLoadingMore = false;
    searchHasMore = false;
    searchOffset = 0;
    itemStore.current = replaceViewItems(itemStore.current, [], "indexed");
    const debounceMs = Math.max(0, $generalSettings.searchDebounceMs ?? 300);
    searchTimer = window.setTimeout(() => {
      searchTimer = undefined;
      if (request !== searchRequestId) return;
      void loadSearchPage(term, 0, false, request);
    }, debounceMs);
  }

  function reloadCurrent() {
    const term = query.trim();
    if (!term) {
      void load();
      return;
    }
    clearSearchTimer();
    const request = ++searchRequestId;
    searchPending = true;
    searchLoadingMore = false;
    searchHasMore = false;
    searchOffset = 0;
    void loadSearchPage(term, 0, false, request);
  }

  function switchFilter(next: FloatFilter) {
    if (filter === next) return;
    previewOpen = false;
    filter = next;
    activeIndex = 0;
    if (query.trim()) {
      clearSearchTimer();
      const term = query.trim();
      const request = ++searchRequestId;
      searchPending = true;
      searchLoadingMore = false;
      searchHasMore = false;
      searchOffset = 0;
      itemStore.current = replaceViewItems(itemStore.current, [], "indexed");
      void loadSearchPage(term, 0, false, request);
      return;
    }
    // Drop the old filter's rows instead of showing them stale-while-
    // revalidate: a click during the reload would otherwise copy an entry
    // from the previous filter. (Focus-triggered reloads keep SWR in
    // `load()`; only explicit filter switches clear.)
    historyHasMore = false;
    historyOffset = 0;
    historyLoadingMore = false;
    setItems([]);
    void load();
  }

  async function loadMore() {
    if (searching) {
      if (searchPending || searchLoadingMore || !searchHasMore) return;
      const term = query.trim();
      const request = searchRequestId;
      searchLoadingMore = true;
      await loadSearchPage(term, searchOffset, true, request);
      return;
    }
    if (loading || historyLoadingMore || !historyHasMore) return;
    historyLoadingMore = true;
    await loadHistoryPage(true);
  }

  async function copy(id: string) {
    const item = items.find((i) => i.id === id);
    // Guard per row, not globally: the template already disables only the
    // in-flight row, so a global guard silently swallowed clicks on other
    // rows with no feedback.
    if (!item || copyingIds.has(id)) return;
    copyingIds.add(id);
    try {
      await copyClipboardItem(item);
    } finally {
      copyingIds.delete(id);
    }
  }

  async function pasteItem(id: string) {
    const item = items.find((i) => i.id === id);
    if (!item || copyingIds.has(id)) return;
    copyingIds.add(id);
    try {
      // pasteClipboardItem already stages the clipboard content and
      // restores the previous app with a single toast; copying first
      // would write the clipboard twice and pop a second toast.
      const outcome = await pasteClipboardItem(item, "auto");
      // Copy-and-paste is the panel's quick action: once the content was
      // delivered (or staged for pasting in browser preview), get the panel
      // out of the way so the target window is unobstructed. A failed
      // attempt keeps it open so the user can retry without reopening.
      if (outcome !== "failed") await hideFloatPanel();
    } finally {
      copyingIds.delete(id);
    }
  }

  async function runClickAction(id: string, action: FloatPanelClickAction) {
    const item = items.find((i) => i.id === id);
    if (!item || action === "none") return;
    if (action === "copy") {
      await copy(id);
      return;
    }
    if (action === "copyPaste") {
      await pasteItem(id);
      return;
    }
    if (action === "favorite") {
      try {
        const ok = await persistFavorite(id, !item.favorite);
        if (!ok) throw new Error("record was not updated");
        // Commands broadcast before replying. A later event, reload or action
        // owns the newer immutable row; this reply is only a fallback while
        // the record captured at request entry is still current.
        if (itemStore.current.byId.get(id) === item) {
          itemStore.current = applyItemPatches(
            itemStore.current,
            new Map([[id, { favorite: !item.favorite }]]),
          );
        }
        showToast(
          _t(item.favorite ? "toast.unfavoriteSuccess" : "toast.favoriteSuccess"),
          "success",
        );
      } catch {
        showToast(_t("app.favoriteFailed"), "error");
      }
      return;
    }
    if (action === "detail") {
      try {
        await showMainWindow();
        await emitTo("main", "clipboard-open-detail", item);
      } catch (error) {
        console.error("Unable to open clipboard details", error);
        showToast(_t("float.detailFailed"), "error");
      }
      return;
    }
    if (action === "delete") {
      try {
        const ok = await ($generalSettings.useRecycleBin
          ? persistDelete(id)
          : persistHardDelete(id));
        if (!ok) throw new Error("record was not deleted");
        if (itemStore.current.byId.get(id) === item) {
          itemStore.current = removeItems(itemStore.current, new Set([id]));
        }
        showToast(_t("toast.deleteSuccess"), "success");
      } catch {
        showToast(_t("app.deleteFailed"), "error");
      }
    }
  }

  function handleRowClick(id: string, event: MouseEvent) {
    if (event.button === 2) {
      event.preventDefault();
      void runClickAction(id, $generalSettings.floatPanelRightClick ?? "none");
      return;
    }
    if (event.button === 1) {
      event.preventDefault();
      void runClickAction(id, $generalSettings.floatPanelMiddleClick ?? "none");
      return;
    }
    void runClickAction(id, $generalSettings.floatPanelLeftClick ?? "copyPaste");
  }

  function rowTitle(item: ClipboardItem): string {
    return getDisplayTitle(item.title) || item.preview || item.id;
  }

  function imageUrl(item: ClipboardItem): string | undefined {
    if (item.kind === "file") {
      const src = imageFilePreviewSrc(item);
      return src ? assetUrl(src) : undefined;
    }
    return assetUrl(item.previewPath || item.resourcePath);
  }

  function previewText(item: ClipboardItem): string {
    if (item.kind === "text" || item.kind === "link") {
      return item.textContent?.trim() || item.preview?.trim() || "";
    }
    if (item.kind === "file") return item.preview?.trim() || "";
    return "";
  }

  const SEARCH_MATCH_FIELD_KEYS: Record<SearchMatchField, string> = {
    title: "card.searchMatchTitle",
    text: "card.searchMatchText",
    ocr: "card.searchMatchOcr",
    source: "card.searchMatchSource",
    tag: "card.searchMatchTag",
  };

  function searchMatchFieldLabel(field: SearchMatchField): string {
    return _t(SEARCH_MATCH_FIELD_KEYS[field] ?? "card.searchMatchText");
  }

  onMount(() => {
    let disposed = false;
    void load();
    const reload = () => {
      if (!disposed) reloadCurrent();
    };
    const isEditableTarget = (target: EventTarget | null) =>
      target instanceof HTMLElement &&
      (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable);
    const isNonRowButton = (target: EventTarget | null) =>
      target instanceof HTMLElement &&
      target.closest("button") !== null &&
      !target.closest(".float-row");
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      // Let the IME consume keys while composing; Enter confirms the
      // candidate and Escape cancels the composition instead of hiding.
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === "Escape") {
        if (previewItem) {
          previewOpen = false;
          event.preventDefault();
          return;
        }
        void hideFloatPanel();
        return;
      }
      if (
        event.key === "ArrowDown" ||
        event.key === "ArrowUp" ||
        event.key === "Home" ||
        event.key === "End"
      ) {
        if (items.length === 0) return;
        event.preventDefault();
        if (event.key === "ArrowDown") {
          if (selectedIndex < items.length - 1) activeIndex = selectedIndex + 1;
          else if (hasMore && !loadingMore) void loadMore();
        } else if (event.key === "ArrowUp") {
          activeIndex = Math.max(0, selectedIndex - 1);
        } else if (event.key === "Home") {
          activeIndex = 0;
        } else {
          activeIndex = items.length - 1;
        }
        return;
      }
      if (event.key === " ") {
        if (isEditableTarget(event.target) || isNonRowButton(event.target)) return;
        if (previewItem) {
          event.preventDefault();
          previewOpen = false;
          return;
        }
        if (items.length === 0) return;
        event.preventDefault();
        previewOpen = true;
        return;
      }
      if (event.key === "Enter") {
        if (isNonRowButton(event.target)) return;
        if (items.length === 0) return;
        event.preventDefault();
        const selected = items[selectedIndex];
        if (selected) void pasteItem(selected.id);
        return;
      }
      if (
        !searching &&
        !isEditableTarget(event.target) &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.altKey &&
        event.key >= "1" &&
        event.key <= "9"
      ) {
        const selected = items[Number(event.key) - 1];
        if (!selected) return;
        event.preventDefault();
        void pasteItem(selected.id);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    let unlistenAdded: (() => void) | undefined;
    let unlistenItemsChanged: (() => void) | undefined;
    let unlistenHistoryInvalidated: (() => void) | undefined;
    let unlistenFocus: (() => void) | undefined;
    let unlistenResized: (() => void) | undefined;
    if (isTauriRuntime()) {
      // The backend builds this window hidden so creation never races the
      // webview init or steals focus mid-gesture (that race wedged the
      // first paint as a stuck white window whenever the main window was
      // in front). Reveal from here instead: onMount only runs once the JS
      // runtime, DOM, and Tauri bridge are all live.
      void revealFloatPanel(() => !disposed);
      const addedRegistration = listen("clipboard-item-added", reload).then((unlisten) => {
        if (disposed) unlisten();
        else unlistenAdded = unlisten;
      });
      // A favorite or delete made in the main window has to land here too,
      // otherwise this panel keeps showing the row as it was. Same handler the
      // main route uses, so the two windows cannot drift apart.
      const changedRegistration = listen<ClipboardItemsChangedPayload>(
        "clipboard-items-changed",
        (event) => {
          if (disposed) return;
          itemStore.current = applyItemsChangedEvent(itemStore.current, event.payload, {
            // This panel has no copy-side promotion of its own — it used to leave the
            // row where it was and let the next reload sort it out — so the usage
            // broadcast is what moves a copied entry up here.
            promoteUsed: $generalSettings.pinCopiedToTop,
          });
          // Patching loaded rows cannot add a newly favorited/restored row or
          // refill a page after deletion. Reload the filtered page and invalidate
          // any older request so it cannot overwrite the event we just applied.
          const payload = event.payload;
          if (
            payload.items?.length ||
            payload.deletedIds?.length ||
            payload.restoredIds?.length ||
            payload.removedIds?.length
          ) {
            reload();
          }
        },
      ).then((unlisten) => {
        if (disposed) unlisten();
        else unlistenItemsChanged = unlisten;
      });
      const invalidatedRegistration = listen<{ deletedIds?: string[] }>(
        "clipboard-history-invalidated",
        (event) => {
          if (disposed) return;
          itemStore.current = removeItems(
            itemStore.current,
            new Set(event.payload.deletedIds ?? []),
          );
          reload();
        },
      ).then((unlisten) => {
        if (disposed) unlisten();
        else unlistenHistoryInvalidated = unlisten;
      });
      // The first read may predate native listener registration. Re-read after
      // every registration settles to recover changes missed in that gap.
      void Promise.allSettled([
        addedRegistration,
        changedRegistration,
        invalidatedRegistration,
      ]).then((results) => {
        for (const result of results) {
          if (result.status === "rejected") {
            console.error("Unable to listen for float history changes", result.reason);
          }
        }
        reload();
      });
      void resolveFloatWindow().then((win) => {
        if (disposed || !win) return;
        if (typeof win.onFocusChanged === "function") {
          win
            .onFocusChanged(({ payload: focused }) => {
              if (focused) reload();
            })
            .then((unlisten) => {
              if (disposed) unlisten();
              else unlistenFocus = unlisten;
            })
            .catch(() => {});
        }
        if (typeof win.onResized !== "function") return;
        win
          .onResized(() => {
            clearResizeSaveTimer();
            resizeSaveTimer = window.setTimeout(() => {
              resizeSaveTimer = undefined;
              if (!disposed) void saveCurrentFloatBounds(win);
            }, 250);
          })
          .then((unlisten) => {
            if (disposed) unlisten();
            else unlistenResized = unlisten;
          })
          .catch(() => {});
      });
    }
    return () => {
      disposed = true;
      loadRequestId += 1;
      searchRequestId += 1;
      clearSearchTimer();
      clearResizeSaveTimer();
      endHeaderDrag();
      window.removeEventListener("keydown", onKeyDown);
      unlistenAdded?.();
      unlistenItemsChanged?.();
      unlistenHistoryInvalidated?.();
      unlistenFocus?.();
      unlistenResized?.();
    };
  });

  /** Hides the panel through its own window handle; failures are logged only. */
  async function hideFloatPanel() {
    previewOpen = false;
    const win = await resolveFloatWindow();
    if (!win) return;
    await saveCurrentFloatBounds(win);
    try {
      await win.hide();
    } catch (error) {
      console.error("Unable to hide the float panel", error);
    }
  }

  function close() {
    previewOpen = false;
    void resolveFloatWindow().then(async (win) => {
      if (!win) {
        showToast(_t("float.closeFailed"), "error");
        return;
      }
      await saveCurrentFloatBounds(win);
      return win.close().catch((error) => {
        console.error("Unable to close the float panel", error);
        showToast(_t("float.closeFailed"), "error");
      });
    });
  }

  /**
   * Own window handle, resolved by label rather than ambient context: the
   * label lookup goes through invoke (proven working in this webview) while
   * `getCurrentWindow()` metadata has proven unreliable here. Falls back to
   * the ambient window, then to null with visible feedback at call sites.
   */
  let floatWin: Window | null = null;

  async function resolveFloatWindow(): Promise<Window | null> {
    if (floatWin) return floatWin;
    if (!isTauriRuntime()) return null;
    try {
      floatWin = await WebviewWindow.getByLabel("float");
    } catch {
      floatWin = null;
    }
    if (!floatWin) {
      try {
        floatWin = getCurrentWindow();
      } catch {
        floatWin = null;
      }
    }
    return floatWin;
  }

  /**
   * Shows and focuses the own window. The backend builds it hidden (see
   * `open_float_panel`), so the first reveal happens here on mount. A
   * redundant show on an already-visible window is harmless: mount only
   * runs at creation (or page reload), never on plain show/hide toggles.
   * A refused focus is non-fatal: the visible panel stays usable and the
   * next toggle focuses it.
   */
  async function revealFloatPanel(isAlive: () => boolean): Promise<void> {
    const win = await resolveFloatWindow();
    if (!win || !isAlive()) return;
    const webview = getCurrentWebview();
    // The panel is opaque, so seed the window brush and the webview default
    // surface with the theme color: whatever the native surface shows before the
    // first composited frame is the panel color instead of black or white (the
    // same reason the settings window passes `backgroundColor` at creation).
    const backdrop = resolveThemeColors($generalSettings.themeColors, $generalSettings.theme).bg;
    await Promise.allSettled([
      getCurrentWindow().setBackgroundColor(backdrop),
      webview.setBackgroundColor(backdrop),
    ]);
    try {
      await win.show();
    } catch (error) {
      console.error("Unable to show the float panel", error);
      return;
    }
    try {
      await win.setFocus();
    } catch {
      // Foreground rules may refuse the steal; visibility is what matters.
    }
  }

  /**
   * Header drag uses manual pointer tracking instead of the native drag
   * region: presses on empty header space (title/gaps) move the window via
   * `setPosition`, while presses resolving to a button keep native behavior
   * (target may be a text node, so walk up to the nearest element first).
   * Pointer capture on the header guarantees `pointerup`/`pointercancel`
   * delivery even when the cursor outruns the moving window (the async
   * `setPosition` round-trip lags fast mouse movement, so a plain `mouseup`
   * listener on the DOM window can miss the release and leave the panel
   * stuck following the cursor).
   */
  function isButtonPress(event: MouseEvent): boolean {
    let node: Node | null = event.target instanceof Node ? event.target : null;
    while (node instanceof Element) {
      if (node.tagName === "BUTTON" || node.closest("button")) return true;
      node = node.parentNode;
    }
    return false;
  }

  let dragState: {
    startX: number;
    startY: number;
    winX: number;
    winY: number;
    lastX: number;
    lastY: number;
    width: number;
    height: number;
    scale: number;
  } | null = null;

  // Cancels a drag whose async window lookup resolves after the panel closed
  // (or after another pointerdown), so its window-level listeners cannot leak.
  let dragRequestId = 0;

  async function startHeaderDrag(event: PointerEvent) {
    if (
      !isTauriRuntime() ||
      event.button !== 0 ||
      event.isPrimary === false ||
      isButtonPress(event)
    )
      return;
    if (dragState) return;
    const requestId = ++dragRequestId;
    // `event.currentTarget` is nulled once dispatch leaves this handler, and
    // the awaits below yield — capture the header reference up front so
    // pointer capture actually runs instead of always being skipped.
    const header = event.currentTarget instanceof Element ? event.currentTarget : null;
    const win = await resolveFloatWindow();
    if (requestId !== dragRequestId) return;
    if (!win) return;
    try {
      const [pos, size, scale] = await Promise.all([
        win.outerPosition(),
        win.outerSize(),
        win.scaleFactor(),
      ]);
      if (requestId !== dragRequestId) return;
      dragState = {
        startX: event.screenX,
        startY: event.screenY,
        winX: pos.x,
        winY: pos.y,
        lastX: pos.x,
        lastY: pos.y,
        width: size.width,
        height: size.height,
        scale,
      };
      try {
        header?.setPointerCapture(event.pointerId);
      } catch {
        // Pointer capture is best-effort; the window-level listeners below
        // still end the drag for releases inside the webview.
      }
      window.addEventListener("pointermove", onHeaderDragMove);
      window.addEventListener("pointerup", endHeaderDrag);
      window.addEventListener("pointercancel", endHeaderDrag);
      window.addEventListener("lostpointercapture", endHeaderDrag);
    } catch {
      dragState = null;
    }
  }

  function onHeaderDragMove(event: PointerEvent) {
    if (!dragState || !floatWin) return;
    if (event.buttons === 0 && event.pointerType === "mouse") {
      // Safety net: the release was missed (e.g. outside the webview), so a
      // button-less move must end the drag instead of following the cursor.
      endHeaderDrag();
      return;
    }
    const x = Math.round(dragState.winX + (event.screenX - dragState.startX) * dragState.scale);
    const y = Math.round(dragState.winY + (event.screenY - dragState.startY) * dragState.scale);
    dragState.lastX = x;
    dragState.lastY = y;
    void floatWin.setPosition(new PhysicalPosition(x, y)).catch(() => {});
  }

  function endHeaderDrag() {
    const finished = dragState;
    dragRequestId += 1;
    dragState = null;
    window.removeEventListener("pointermove", onHeaderDragMove);
    window.removeEventListener("pointerup", endHeaderDrag);
    window.removeEventListener("pointercancel", endHeaderDrag);
    window.removeEventListener("lostpointercapture", endHeaderDrag);
    if (finished) {
      void saveFloatBounds({
        x: finished.lastX,
        y: finished.lastY,
        width: Math.max(1, Math.round(finished.width)),
        height: Math.max(1, Math.round(finished.height)),
      });
    }
  }

  function handleDevtoolsKeydown(event: KeyboardEvent) {
    if (isDevtoolsHotkey(event) && $generalSettings.devtoolsShortcutEnabled) {
      event.preventDefault();
      openDevtools();
    }
  }
</script>

<svelte:window onkeydown={handleDevtoolsKeydown} />

{#snippet highlightedText(text: string, terms: readonly string[] | undefined)}
  {#each splitHighlightSegments(text, terms) as segment}
    {#if segment.match}<mark>{segment.text}</mark>{:else}{segment.text}{/if}
  {/each}
{/snippet}

<div class="float-shell">
  <!-- svelte-ignore a11y_no_static_element_interactions: header is a window drag handle; inner buttons keep native semantics -->
  <!-- No data-tauri-drag-region: the native modal drag loop would race the
       manual pointer tracking below and swallow its pointerup, leaving a
       stale dragState that blocks the next drag. -->
  <header class="float-header" onpointerdown={startHeaderDrag}>
    <span class="float-title">{_t("float.title")}</span>
    <div class="float-tabs" role="tablist" aria-label={_t("float.title")}>
      <button
        type="button"
        role="tab"
        aria-selected={filter === "all"}
        class:active={filter === "all"}
        onclick={() => switchFilter("all")}
      >
        {_t("float.all")}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={filter === "favorite"}
        class:active={filter === "favorite"}
        onclick={() => switchFilter("favorite")}
      >
        {_t("float.favorites")}
      </button>
    </div>
    <button type="button" class="float-close" aria-label={_t("float.close")} onclick={close}>
      ×
    </button>
  </header>

  <div class="float-search">
    <AppIcon name="search" size={14} />
    <input
      bind:this={searchInput}
      type="text"
      value={query}
      placeholder={_t("float.searchPlaceholder")}
      aria-label={_t("float.searchPlaceholder")}
      autocomplete="off"
      spellcheck="false"
      oninput={(event) => {
        if (composing) return;
        query = event.currentTarget.value;
        applyQuery();
      }}
      oncompositionstart={() => {
        composing = true;
      }}
      oncompositionend={(event) => {
        composing = false;
        query = event.currentTarget.value;
        applyQuery();
      }}
      onfocus={() => (searchFocused = true)}
      onblur={() => (searchFocused = false)}
    />
    {#if query}
      <button
        type="button"
        class="float-search-clear"
        aria-label={_t("app.clearSearch")}
        onclick={() => {
          query = "";
          applyQuery();
          searchInput?.focus();
        }}
      >
        ×
      </button>
    {/if}
  </div>

  <main class="float-list" aria-label={_t("float.title")}>
    {#if loading || (searching && searchPending && items.length === 0)}
      <p class="float-empty">{_t("status.searching")}</p>
    {:else if items.length === 0}
      <div class="float-empty">
        <span class="float-empty-icon">
          <AppIcon name={searching ? "search" : "clipboard"} size={22} />
        </span>
        {#if searching}
          <strong>{_t("app.noMatchRecords")}</strong>
          <span class="float-empty-hint">{_t("app.noMatchRecordsHint")}</span>
        {:else}
          <strong>{_t("float.empty")}</strong>
        {/if}
      </div>
    {:else}
      {#each items as item, index (item.id)}
        {@const thumb =
          item.kind === "image" || isImageFilePreview(item) ? imageUrl(item) : undefined}
        <button
          type="button"
          class="float-row"
          class:selected={index === selectedIndex}
          title={rowTitle(item)}
          disabled={copyingIds.has(item.id)}
          onmouseenter={() => (activeIndex = index)}
          onclick={(event) => handleRowClick(item.id, event)}
          oncontextmenu={(event) => {
            event.preventDefault();
            void runClickAction(item.id, $generalSettings.floatPanelRightClick ?? "none");
          }}
          onauxclick={(event) => {
            if (event.button === 1) {
              event.preventDefault();
              void runClickAction(item.id, $generalSettings.floatPanelMiddleClick ?? "none");
            }
          }}
        >
          {#if thumb && !brokenImages.has(thumb)}
            <img
              class="float-row-thumb"
              src={thumb}
              alt=""
              loading="lazy"
              decoding="async"
              onerror={() => brokenImages.add(thumb)}
            />
          {:else}
            <AppIcon name={item.kind} size={14} />
          {/if}
          <span class="float-row-body">
            <span class="float-row-title">
              {@render highlightedText(rowTitle(item), item.searchMatch?.terms)}
            </span>
            {#if item.searchMatch && item.searchMatch.field !== "title"}
              <span class="float-row-match" title={item.searchMatch.excerpt}>
                <span class="float-row-match-field">
                  {searchMatchFieldLabel(item.searchMatch.field)}
                </span>
                <span class="float-row-match-text">
                  {@render highlightedText(item.searchMatch.excerpt, item.searchMatch.terms)}
                </span>
              </span>
            {/if}
          </span>
          {#if !searching && !searchFocused && index < 9}
            <kbd class="float-row-index">{index + 1}</kbd>
          {/if}
          {#if item.favorite}
            <AppIcon name="star" size={12} filled={true} />
          {/if}
        </button>
      {/each}
      {#if hasMore}
        <button
          type="button"
          class="float-load-more"
          disabled={loadingMore || searchPending}
          onclick={() => void loadMore()}
        >
          {loadingMore ? _t("status.searching") : _t("float.loadMore")}
        </button>
      {/if}
    {/if}
  </main>

  {#if previewItem}
    <div class="float-preview-layer">
      <div
        class="float-preview-backdrop"
        aria-hidden="true"
        onclick={() => (previewOpen = false)}
      ></div>
      <div class="float-preview" role="dialog" aria-modal="true" aria-label={_t("detail.preview")}>
        <header class="float-preview-header">
          <span class="float-preview-title" title={rowTitle(previewItem)}>
            {rowTitle(previewItem)}
          </span>
          <button
            type="button"
            class="float-preview-close"
            aria-label={_t("float.closePreview")}
            onclick={() => (previewOpen = false)}
          >
            ×
          </button>
        </header>
        {#if previewItem.kind === "image" || isImageFilePreview(previewItem)}
          {#if previewImageUrl && !brokenImages.has(previewImageUrl)}
            <img
              class="float-preview-image"
              src={previewImageUrl}
              alt={previewItem.preview || rowTitle(previewItem)}
              onerror={() => brokenImages.add(previewImageUrl)}
            />
          {:else}
            <div class="float-preview-placeholder">
              <AppIcon name="image" size={28} strokeWidth={1.5} />
            </div>
          {/if}
        {:else if previewText(previewItem)}
          <pre class="float-preview-text">{previewText(previewItem)}</pre>
        {:else}
          <p class="float-preview-empty">
            {previewItem.sourceApp} · {previewItem.sizeLabel}
          </p>
        {/if}
      </div>
    </div>
  {/if}
</div>

<Toast />

<style>
  .float-shell {
    position: relative;
    display: flex;
    flex-direction: column;
    height: 100vh;
    overflow: hidden;
    border-radius: 10px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-app);
    color: var(--text-primary);
    font-size: var(--font-size-small);
  }

  .float-header {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 6px 6px 10px;
    border-bottom: 1px solid var(--border-subtle);
    user-select: none;
  }

  .float-title {
    color: var(--text-muted);
    font-weight: 600;
    white-space: nowrap;
  }

  .float-tabs {
    display: flex;
    gap: 2px;
    margin-left: auto;
  }

  .float-tabs button {
    padding: 3px 10px;
    border: 1px solid transparent;
    border-radius: 6px;
    color: var(--text-secondary);
    background: transparent;
    cursor: pointer;
    font-size: var(--font-size-small);
  }

  .float-tabs button:hover {
    background: var(--hover-bg);
  }

  .float-tabs button.active {
    color: var(--text-primary);
    background: var(--hover-bg);
    border-color: var(--border-subtle);
  }

  .float-close {
    padding: 2px 8px;
    border: none;
    border-radius: 6px;
    color: var(--text-muted);
    background: transparent;
    cursor: pointer;
    font-size: 14px;
    line-height: 1.4;
  }

  .float-close:hover {
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  .float-search {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 6px 8px 2px;
    padding: 0 8px;
    border: 1px solid var(--border-subtle);
    border-radius: 7px;
    background: var(--input-bg);
    color: var(--text-muted);
  }

  .float-search:focus-within {
    border-color: var(--accent);
  }

  .float-search input {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0;
    border: 0;
    outline: none;
    color: var(--text-primary);
    background: transparent;
    font-size: var(--font-size-small);
  }

  .float-search input::placeholder {
    color: var(--placeholder-color);
    opacity: 1;
  }

  .float-search-clear {
    flex: 0 0 auto;
    padding: 0 4px;
    border: 0;
    border-radius: 4px;
    color: var(--text-muted);
    background: transparent;
    cursor: pointer;
    font-size: 14px;
    line-height: 1;
  }

  .float-search-clear:hover {
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  .float-list {
    flex: 1;
    overflow-y: auto;
    padding: 4px;
  }

  .float-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 24px 8px;
    color: var(--text-faint);
    text-align: center;
  }

  .float-empty-icon {
    display: inline-flex;
  }

  .float-empty strong {
    color: var(--text-secondary);
    font-size: var(--font-size-cardTitle);
  }

  .float-empty-hint {
    max-width: 260px;
    color: var(--text-faint);
  }

  .float-row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 6px 8px;
    border: none;
    border-radius: 6px;
    color: var(--text-secondary);
    background: transparent;
    cursor: pointer;
    text-align: left;
    font-size: var(--font-size-small);
  }

  .float-row:hover:not(:disabled),
  .float-row.selected:not(:disabled) {
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  .float-row:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .float-row-thumb {
    flex: 0 0 auto;
    width: 28px;
    height: 22px;
    border: 1px solid var(--border-subtle);
    border-radius: 4px;
    background: var(--input-bg);
    object-fit: cover;
  }

  .float-row-title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .float-row-body {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .float-row-match {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    overflow: hidden;
    color: var(--text-muted);
    font-size: var(--font-size-tiny);
    line-height: 1.35;
    white-space: nowrap;
  }

  .float-row-match-field {
    flex: 0 0 auto;
    color: var(--text-secondary);
  }

  .float-row-match-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .float-row mark {
    padding: 0 1px;
    border-radius: 2px;
    color: var(--text-primary);
    background: color-mix(in srgb, var(--selection-color) 26%, transparent);
  }

  .float-row-index {
    flex: 0 0 auto;
    min-width: 16px;
    padding: 0 4px;
    border: 1px solid var(--border-subtle);
    border-radius: 4px;
    color: var(--text-muted);
    font-size: var(--font-size-tiny);
    font-variant-numeric: tabular-nums;
    text-align: center;
  }

  .float-load-more {
    display: block;
    width: calc(100% - 8px);
    margin: 4px 4px 2px;
    padding: 5px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: 6px;
    color: var(--text-secondary);
    background: transparent;
    cursor: pointer;
    font-size: var(--font-size-small);
  }

  .float-load-more:hover:not(:disabled) {
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  .float-load-more:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .float-preview-layer {
    position: absolute;
    inset: 0;
    z-index: 20;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 12px;
  }

  .float-preview-backdrop {
    position: absolute;
    inset: 0;
    background: color-mix(in srgb, var(--bg-app) 88%, transparent);
    backdrop-filter: blur(2px);
  }

  .float-preview {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
    max-height: 100%;
    padding: 10px;
    overflow: hidden;
    border: 1px solid var(--border-color);
    border-radius: 8px;
    background: var(--surface-bg);
    box-shadow: var(--shadow-float);
  }

  .float-preview-header {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .float-preview-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--text-primary);
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .float-preview-close {
    flex: 0 0 auto;
    padding: 2px 8px;
    border: none;
    border-radius: 6px;
    color: var(--text-muted);
    background: transparent;
    cursor: pointer;
    font-size: 14px;
    line-height: 1.4;
  }

  .float-preview-close:hover {
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  .float-preview-image {
    display: block;
    max-width: 100%;
    max-height: calc(100vh - 108px);
    margin: 0 auto;
    border-radius: 6px;
    background: var(--input-bg);
    object-fit: contain;
  }

  .float-preview-placeholder {
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 120px;
    border: 1px dashed var(--border-subtle);
    border-radius: 6px;
    color: var(--text-muted);
  }

  .float-preview-text {
    margin: 0;
    padding: 8px;
    max-height: calc(100vh - 108px);
    overflow: auto;
    border: 1px solid var(--border-subtle);
    border-radius: 6px;
    background: var(--input-bg);
    color: var(--text-primary);
    font-family: inherit;
    font-size: var(--font-size-small);
    line-height: 1.45;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
  }

  .float-preview-empty {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--font-size-small);
  }
</style>
