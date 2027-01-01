<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import EntryHeading from "#lib/components/settings/settings-entries/EntryHeading.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import {
    getStorageKindStats,
    permanentlyDeleteStorageKind,
    type StorageKind,
    type StorageKindStats,
  } from "#lib/services/storage.ts";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { formatBytes } from "#lib/utils/content/format.ts";
  import { confirmDialog } from "#lib/services/ui/confirm.svelte.ts";
  import { generalSettings } from "#lib/services/settings.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  interface Props {
    onfeedback: (message: string, success: boolean) => void;
  }

  let { onfeedback }: Props = $props();

  const storageKinds: readonly {
    kind: StorageKind;
    labelKey: "filter.text" | "filter.link" | "filter.image" | "filter.file";
    icon: "text" | "link" | "image" | "file";
  }[] = [
    { kind: "text", labelKey: "filter.text", icon: "text" },
    { kind: "link", labelKey: "filter.link", icon: "link" },
    { kind: "image", labelKey: "filter.image", icon: "image" },
    { kind: "file", labelKey: "filter.file", icon: "file" },
  ];

  let retentionPeriodDays = $state(90);
  let maxItemCount = $state(10000);
  let recycleBinDays = $state(30);
  // Hold the number inputs until the stored history config arrives so they do
  // not render the placeholder defaults and then jump to the real values.
  let historyConfigLoaded = $state(false);
  let historyConfigLoading = $state(false);
  let historyConfigLoadFailed = $state(false);
  let storageKindStats = $state<Record<StorageKind, StorageKindStats>>({
    text: { itemCount: 0, sizeBytes: 0 },
    link: { itemCount: 0, sizeBytes: 0 },
    image: { itemCount: 0, sizeBytes: 0 },
    file: { itemCount: 0, sizeBytes: 0 },
  });
  let storageKindStatsAvailable = $state(false);
  let deletingStorageKind = $state<StorageKind | null>(null);
  let historyCleanupBusy = $state<"history" | "recycleBin" | null>(null);
  let storageKindStatsGeneration = 0;
  let historySaveInFlight = false;
  let historySavePending = false;

  onMount(() => {
    void loadHistoryConfig();
    void loadStorageKindStats();

    // Keep the per-kind statistics fresh while this panel is visible.
    listen("clipboard-item-added", scheduleRefresh).then((unlisten) => {
      if (disposed) unlisten();
      else unlistenAdd = unlisten;
    });
    listen("clipboard-history-invalidated", scheduleRefresh).then((unlisten) => {
      if (disposed) unlisten();
      else unlistenInvalidated = unlisten;
    });
  });

  let disposed = false;
  const deleteConfirmation = new AbortController();
  let refreshTimer: ReturnType<typeof setTimeout> | undefined;
  let unlistenAdd: (() => void) | undefined;
  let unlistenInvalidated: (() => void) | undefined;
  const scheduleRefresh = () => {
    if (disposed) return;
    if (refreshTimer !== undefined) clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => {
      refreshTimer = undefined;
      if (!disposed) void loadStorageKindStats();
    }, 250);
  };
  onDestroy(() => {
    disposed = true;
    deleteConfirmation.abort();
    if (refreshTimer !== undefined) clearTimeout(refreshTimer);
    unlistenAdd?.();
    unlistenInvalidated?.();
  });

  async function loadHistoryConfig() {
    if (disposed || historyConfigLoading) return;
    historyConfigLoading = true;
    historyConfigLoadFailed = false;
    try {
      const result = await invoke<{
        maxItems: number;
        retentionDays: number;
        recycleBinDays: number;
      }>("get_history_config");
      if (disposed) return;
      if (!result) throw new Error("History configuration is unavailable");
      maxItemCount = result.maxItems;
      retentionPeriodDays = result.retentionDays;
      recycleBinDays = result.recycleBinDays;
      historyConfigLoaded = true;
    } catch (error) {
      if (disposed) return;
      console.error("Unable to load history config", error);
      historyConfigLoadFailed = true;
    } finally {
      if (!disposed) historyConfigLoading = false;
    }
  }

  async function saveHistoryConfig(): Promise<void> {
    if (disposed || !historyConfigLoaded) return;
    historySavePending = true;
    if (historySaveInFlight) return;

    historySaveInFlight = true;
    let lastError: unknown;
    try {
      while (historySavePending && !disposed) {
        historySavePending = false;
        // HTML min/max attributes never block typed values; normalize here so
        // the inputs show the value that is actually persisted. A request
        // snapshots all three fields only after the previous write settles.
        maxItemCount = clampHistoryNumber(maxItemCount, 100, 1_000_000, 100);
        retentionPeriodDays = clampHistoryNumber(retentionPeriodDays, 1, 365, 1);
        recycleBinDays = clampHistoryNumber(recycleBinDays, 0, 365, 0);
        const snapshot = {
          maxItems: maxItemCount,
          retentionDays: retentionPeriodDays,
          recycleBinDays: recycleBinDays,
        };
        try {
          await invoke("set_history_config", snapshot);
          lastError = undefined;
        } catch (error) {
          lastError = error;
        }
      }
    } finally {
      historySaveInFlight = false;
    }

    if (disposed || lastError === undefined) return;
    console.error("Unable to save history config", lastError);
    onfeedback(lastError instanceof Error ? lastError.message : String(lastError), false);
  }
  function clampHistoryNumber(value: number, min: number, max: number, fallback: number): number {
    if (!Number.isFinite(value)) return fallback;
    return Math.min(max, Math.max(min, Math.round(value)));
  }

  // Mirrors NumberEntry's input handling: an emptied field must not push a
  // non-finite value into the state — the previous save would then silently
  // persist the clamp fallback (e.g. a 1-day retention) instead of keeping
  // the user's stored setting.
  function handleHistoryNumberInput(event: Event, set: (value: number) => void) {
    const raw = (event.currentTarget as HTMLInputElement).value;
    if (raw === "") return;
    const value = Number(raw);
    if (Number.isNaN(value)) return;
    set(value);
  }

  async function loadStorageKindStats(): Promise<boolean> {
    if (disposed) return false;
    const generation = ++storageKindStatsGeneration;
    try {
      const entries = await Promise.all(
        storageKinds.map(async ({ kind }) => {
          const stats = await getStorageKindStats(kind);
          if (!stats) throw new Error("Storage kind statistics are unavailable");
          return [kind, stats] as const;
        }),
      );
      if (disposed || generation !== storageKindStatsGeneration) return false;
      storageKindStats = Object.fromEntries(entries) as Record<StorageKind, StorageKindStats>;
      storageKindStatsAvailable = true;
      return true;
    } catch (error) {
      if (disposed || generation !== storageKindStatsGeneration) return false;
      console.error("Unable to load storage kind statistics", error);
      storageKindStats = {
        text: { itemCount: 0, sizeBytes: 0 },
        link: { itemCount: 0, sizeBytes: 0 },
        image: { itemCount: 0, sizeBytes: 0 },
        file: { itemCount: 0, sizeBytes: 0 },
      };
      storageKindStatsAvailable = false;
      return false;
    }
  }

  function storageKindLabel(kind: StorageKind): string {
    return _t(storageKinds.find((entry) => entry.kind === kind)?.labelKey ?? "filter.text");
  }

  async function clearHistory() {
    if (disposed || historyCleanupBusy) return;
    const useRecycleBin = $generalSettings.useRecycleBin;
    historyCleanupBusy = "history";
    try {
      const confirmed = await confirmDialog(
        {
          title: _t("confirm.title"),
          message: _t(
            useRecycleBin
              ? "storage.clearHistoryConfirmRecycleBin"
              : "storage.clearHistoryConfirmPermanent",
          ),
          confirmLabel: _t(useRecycleBin ? "confirm.delete" : "confirm.permanentDelete"),
          danger: true,
        },
        deleteConfirmation.signal,
      );
      if (disposed || !confirmed) return;

      const count = await invoke<number>("clear_all_non_favorite_items");
      if (disposed) return;
      if (count > 0) {
        onfeedback(_t("storage.clearHistorySuccess", { count }), true);
        void loadStorageKindStats();
      } else {
        onfeedback(_t("storage.clearHistoryNothing"), true);
      }
    } catch (error) {
      if (disposed) return;
      console.error("Unable to clear history", error);
      onfeedback(
        _t("storage.clearHistoryFailed", {
          error: error instanceof Error ? error.message : String(error),
        }),
        false,
      );
    } finally {
      if (!disposed) historyCleanupBusy = null;
    }
  }

  async function emptyRecycleBin() {
    if (disposed || historyCleanupBusy) return;
    historyCleanupBusy = "recycleBin";
    try {
      const confirmed = await confirmDialog(
        {
          title: _t("confirm.title"),
          message: _t("storage.emptyRecycleBinConfirm"),
          confirmLabel: _t("confirm.permanentDelete"),
          danger: true,
        },
        deleteConfirmation.signal,
      );
      if (disposed || !confirmed) return;

      const count = await invoke<number>("empty_recycle_bin");
      if (disposed) return;
      if (count > 0) {
        onfeedback(_t("storage.emptyRecycleBinSuccess", { count }), true);
        void loadStorageKindStats();
      } else {
        onfeedback(_t("storage.emptyRecycleBinNothing"), true);
      }
    } catch (error) {
      if (disposed) return;
      console.error("Unable to empty recycle bin", error);
      onfeedback(
        _t("storage.emptyRecycleBinFailed", {
          error: error instanceof Error ? error.message : String(error),
        }),
        false,
      );
    } finally {
      if (!disposed) historyCleanupBusy = null;
    }
  }

  async function deleteStorageKind(kind: StorageKind) {
    if (disposed || deletingStorageKind) return;

    const label = storageKindLabel(kind);
    deletingStorageKind = kind;

    try {
      const freshStats = await getStorageKindStats(kind);
      if (disposed) return;
      if (!freshStats) throw new Error(_t("storage.storageUnavailable"));
      storageKindStatsGeneration += 1;
      storageKindStats = { ...storageKindStats, [kind]: freshStats };
      storageKindStatsAvailable = true;
      if (freshStats.itemCount === 0) {
        onfeedback(_t("storage.deleteKindNoData", { kind: label }), true);
        return;
      }

      const confirmed = await confirmDialog(
        {
          title: _t("confirm.title"),
          message: _t("storage.deleteKindConfirm", {
            kind: label,
            count: freshStats.itemCount,
            size: formatBytes(freshStats.sizeBytes),
          }),
          confirmLabel: _t("confirm.delete"),
          danger: true,
        },
        deleteConfirmation.signal,
      );
      if (disposed || !confirmed) return;

      const result = await permanentlyDeleteStorageKind(kind, freshStats);
      if (disposed) return;
      const warnings = [...result.warnings];
      try {
        const updatedStats = await getStorageKindStats(kind);
        if (disposed) return;
        storageKindStatsGeneration += 1;
        storageKindStats = { ...storageKindStats, [kind]: updatedStats };
      } catch (error) {
        if (disposed) return;
        console.error("Unable to refresh storage statistics after deletion", error);
        warnings.push(_t("storage.deleteKindRefreshFailed"));
      }
      if (disposed) return;

      const params = {
        kind: label,
        count: result.deletedCount,
        size: formatBytes(result.deletedSizeBytes),
        files: result.removedFiles,
      };
      if (warnings.length > 0) {
        onfeedback(
          _t("storage.deleteKindPartial", {
            ...params,
            warning: warnings.join("; "),
          }),
          false,
        );
      } else {
        onfeedback(_t("storage.deleteKindSuccess", params), true);
      }
    } catch (error) {
      if (disposed) return;
      console.error(`Unable to permanently delete ${kind} storage`, error);
      await loadStorageKindStats();
      if (disposed) return;
      onfeedback(
        _t("storage.deleteKindFailed", {
          kind: label,
          error: error instanceof Error ? error.message : String(error),
        }),
        false,
      );
    } finally {
      if (!disposed) deletingStorageKind = null;
    }
  }
</script>

<div class="settings-scroll">
  {#if !historyConfigLoaded}
    <div class="settings-state" role="status">
      {#if historyConfigLoadFailed}
        <p>{_t("storage.configLoadFailed")}</p>
        <button
          type="button"
          class="settings-action-btn"
          disabled={historyConfigLoading}
          onclick={loadHistoryConfig}
        >
          {_t("storage.retryLoad")}
        </button>
      {:else}
        {_t("storage.readingConfig")}
      {/if}
    </div>
  {:else}
    <section
      class="setting-card setting-card-row"
      data-settings-search-id="storage.retention-period"
    >
      <span class="setting-icon"><AppIcon name="filter" size={17} /></span>
      <span class="setting-label">{_t("captureSettings.retentionPeriod")}</span>
      <input
        type="number"
        value={retentionPeriodDays}
        min="1"
        max="365"
        oninput={(e) => handleHistoryNumberInput(e, (v) => (retentionPeriodDays = v))}
        onchange={saveHistoryConfig}
      />
      <span class="number-suffix">{_t("captureSettings.days")}</span>
    </section>

    <section class="setting-card setting-card-row" data-settings-search-id="storage.max-item-count">
      <span class="setting-icon"><AppIcon name="file" size={17} /></span>
      <span class="setting-label">{_t("captureSettings.maxItemCount")}</span>
      <input
        type="number"
        value={maxItemCount}
        min="100"
        step="100"
        oninput={(e) => handleHistoryNumberInput(e, (v) => (maxItemCount = v))}
        onchange={saveHistoryConfig}
      />
      <span class="number-suffix">{_t("storage.recordCountUnit")}</span>
    </section>

    <section
      class="setting-card setting-card-row"
      data-settings-search-id="storage.recycle-bin-days"
    >
      <span class="setting-icon"><AppIcon name="trash" size={17} /></span>
      <span class="setting-label">{_t("captureSettings.recycleBinDays")}</span>
      <input
        type="number"
        value={recycleBinDays}
        min="0"
        max="365"
        oninput={(e) => handleHistoryNumberInput(e, (v) => (recycleBinDays = v))}
        onchange={saveHistoryConfig}
      />
      <span class="number-suffix">{_t("captureSettings.days")}</span>
    </section>
  {/if}

  <section
    class="setting-card storage-kind-delete-card"
    data-settings-search-id="storage.delete-by-kind"
  >
    <EntryHeading
      icon="trash"
      label={_t("storage.deleteByKindTitle")}
      desc={_t("storage.deleteByKindDesc")}
    />
    <div class="storage-kind-delete-list">
      {#each storageKinds as entry (entry.kind)}
        <div class="storage-kind-delete-row">
          <span class="storage-kind-icon"><AppIcon name={entry.icon} size={15} /></span>
          <div class="storage-kind-delete-copy">
            <strong>{_t(entry.labelKey)}</strong>
            <span>
              {storageKindStatsAvailable
                ? _t("storage.deleteKindCount", {
                    count: storageKindStats[entry.kind].itemCount,
                    size: formatBytes(storageKindStats[entry.kind].sizeBytes),
                  })
                : "—"}
            </span>
          </div>
          <button
            type="button"
            class="danger-action"
            disabled={!storageKindStatsAvailable ||
              deletingStorageKind !== null ||
              storageKindStats[entry.kind].itemCount === 0}
            onclick={() => deleteStorageKind(entry.kind)}
          >
            {deletingStorageKind === entry.kind
              ? _t("storage.deletingKind")
              : _t("storage.deleteKindAction")}
          </button>
        </div>
      {/each}
    </div>
    <p class="storage-kind-delete-scope">{_t("storage.deleteByKindScope")}</p>
  </section>

  <section class="setting-card" data-settings-search-id="storage.clear-history">
    <EntryHeading
      icon="trash"
      label={_t("storage.clearHistoryTitle")}
      desc={_t("storage.clearHistoryDesc")}
    />
    <div class="history-cleanup-list">
      <div class="history-cleanup-row">
        <span class="history-cleanup-icon"><AppIcon name="restore" size={15} /></span>
        <div class="history-cleanup-copy">
          <strong>{_t("storage.clearHistoryAction")}</strong>
          <span>
            {_t(
              $generalSettings.useRecycleBin
                ? "storage.clearHistoryRecycleNote"
                : "storage.clearHistoryPermanentNote",
            )}
          </span>
        </div>
        <button
          type="button"
          class="danger-action"
          disabled={historyCleanupBusy !== null}
          onclick={() => void clearHistory()}
        >
          {historyCleanupBusy === "history"
            ? _t("storage.clearHistoryClearing")
            : _t("storage.clearHistoryAction")}
        </button>
      </div>
      <div class="history-cleanup-row">
        <span class="history-cleanup-icon"><AppIcon name="trash" size={15} /></span>
        <div class="history-cleanup-copy">
          <strong>{_t("storage.emptyRecycleBinTitle")}</strong>
          <span>{_t("storage.emptyRecycleBinNote")}</span>
        </div>
        <button
          type="button"
          class="danger-action"
          disabled={historyCleanupBusy !== null}
          onclick={() => void emptyRecycleBin()}
        >
          {historyCleanupBusy === "recycleBin"
            ? _t("storage.emptyRecycleBinEmptying")
            : _t("storage.emptyRecycleBinAction")}
        </button>
      </div>
    </div>
  </section>
</div>

<style>
  .storage-kind-delete-list {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
    margin-top: 12px;
  }

  .history-cleanup-list {
    display: grid;
    gap: 8px;
    margin-top: 12px;
  }

  .storage-kind-delete-row,
  .history-cleanup-row {
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
    padding: 9px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--settings-control-radius);
    background: var(--input-bg);
  }

  .storage-kind-icon,
  .history-cleanup-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 27px;
    height: 27px;
    flex-shrink: 0;
    border-radius: var(--settings-icon-radius);
    color: var(--text-muted);
    background: transparent;
  }

  .storage-kind-delete-copy,
  .history-cleanup-copy {
    display: grid;
    min-width: 0;
    flex: 1;
    gap: 2px;
  }

  .storage-kind-delete-copy strong,
  .history-cleanup-copy strong {
    color: var(--text-primary);
    font-size: var(--settings-heading-size);
    font-weight: 560;
  }

  .storage-kind-delete-copy span,
  .history-cleanup-copy span,
  .storage-kind-delete-scope {
    color: var(--text-muted);
    font-size: var(--settings-description-size);
  }

  .storage-kind-delete-scope {
    margin: 9px 0 0;
    line-height: 1.45;
  }

  .danger-action {
    min-width: 68px;
    padding: 6px 9px;
    border: 1px solid color-mix(in srgb, var(--danger-color) 35%, transparent);
    border-radius: var(--settings-control-radius);
    color: var(--danger-text);
    background: color-mix(in srgb, var(--danger-color) 12%, var(--surface-bg));
    font: inherit;
    font-size: var(--settings-control-size);
    white-space: nowrap;
  }

  .danger-action:hover:not(:disabled) {
    color: var(--text-primary);
    background: color-mix(in srgb, var(--danger-color) 35%, var(--surface-bg));
  }

  .danger-action:disabled {
    opacity: 0.45;
    cursor: default;
  }
</style>
