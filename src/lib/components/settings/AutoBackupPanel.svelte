<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import { onDestroy, onMount } from "svelte";
  import CustomSelect from "#lib/components/common/CustomSelect.svelte";
  import EntryHeading from "./settings-entries/EntryHeading.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { isOperationCancelled } from "#lib/services/background-operations.svelte.ts";
  import { isTauriRuntime } from "#lib/services/runtime.ts";
  import {
    getExportConfig,
    runAutoBackupNow,
    setExportConfig,
    type AutoBackupConfigInfo,
    type ExportConfigUpdate,
  } from "#lib/services/storage.ts";
  import { formatBytes } from "#lib/utils/content/format.ts";

  let { onfeedback }: { onfeedback: (message: string, success: boolean) => void } = $props();
  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  const INTERVAL_HOURS = [1, 6, 12, 24, 72, 168] as const;
  const KEEP_COUNTS = [1, 2, 3, 5, 10, 20] as const;
  const INTERVAL_KEYS: Record<(typeof INTERVAL_HOURS)[number], string> = {
    1: "backup.autoInterval1h",
    6: "backup.autoInterval6h",
    12: "backup.autoInterval12h",
    24: "backup.autoInterval24h",
    72: "backup.autoInterval72h",
    168: "backup.autoInterval168h",
  };

  const runtimeAvailable = isTauriRuntime();

  // Hold the editable controls behind a load gate: a saved schedule must
  // hydrate before it renders so a placeholder default never flashes and an
  // immediate blur cannot save defaults over the stored configuration.
  let loaded = $state(false);
  let loadFailed = $state(false);
  let saved = $state<AutoBackupConfigInfo | null>(null);
  let enabled = $state(false);
  let intervalHours = $state(24);
  let directory = $state("");
  let keepCount = $state(3);
  let password = $state("");
  let saving = $state(false);
  let running = $state(false);
  let pendingSaves = 0;
  let persistQueue: Promise<void> = Promise.resolve();
  let disposed = false;
  let unlisten: (() => void) | undefined;

  const unavailable = $derived(saving || running);
  const intervalOptions = $derived(
    INTERVAL_HOURS.map((hours) => ({ value: String(hours), label: _t(INTERVAL_KEYS[hours]) })),
  );
  const keepOptions = $derived(
    KEEP_COUNTS.map((count) => ({ value: String(count), label: String(count) })),
  );

  onMount(() => {
    // Register before fetching the configuration so a scheduled run that
    // finishes during hydration cannot be missed.
    if (runtimeAvailable) {
      void listen("export-config-changed", () => {
        void refreshSavedStatus();
      })
        .then((stop) => {
          if (disposed) {
            stop();
            return;
          }
          unlisten = stop;
        })
        .catch((error) => {
          console.warn("Unable to listen for export config changes", error);
        });
    }
    void loadConfig();
  });

  onDestroy(() => {
    disposed = true;
    unlisten?.();
    unlisten = undefined;
    password = "";
  });

  function applyConfig(next: AutoBackupConfigInfo) {
    saved = next;
    enabled = next.enabled;
    intervalHours = next.intervalHours;
    directory = next.directory ?? "";
    keepCount = next.keepCount;
    password = "";
  }

  async function loadConfig(): Promise<void> {
    if (disposed) return;
    if (!runtimeAvailable) {
      loaded = true;
      loadFailed = false;
      return;
    }
    try {
      const info = await getExportConfig();
      if (disposed) return;
      const next = info?.autoBackup;
      if (!next) throw new Error("invalid export configuration response");
      applyConfig(next);
      loadFailed = false;
      loaded = true;
    } catch (error) {
      if (disposed) return;
      console.error("Failed to load scheduled backup settings", error);
      if (!loaded) loadFailed = true;
    }
  }

  function retryLoad() {
    if (disposed) return;
    loadFailed = false;
    void loadConfig();
  }

  // A worker-triggered run only changes the run metadata; keep unsaved field
  // drafts intact while refreshing the last/next run display.
  async function refreshSavedStatus(): Promise<void> {
    if (disposed || saving || running || !runtimeAvailable) return;
    try {
      const info = await getExportConfig();
      if (disposed || saving || running) return;
      const next = info?.autoBackup;
      if (next) saved = next;
    } catch (error) {
      console.warn("Unable to refresh scheduled backup status", error);
    }
  }

  async function persistNow(): Promise<void> {
    const submitted = { enabled, intervalHours, directory, keepCount, password };
    const update: ExportConfigUpdate = {
      enabled: submitted.enabled,
      intervalHours: submitted.intervalHours,
      directory: submitted.directory.trim() || null,
      keepCount: submitted.keepCount,
      password: submitted.password || null,
    };
    try {
      const info = await setExportConfig(update);
      if (disposed) return;
      const next = info?.autoBackup;
      if (!next) throw new Error("invalid export configuration response");
      saved = next;
      // Adopt normalized values unless the user changed a draft while the
      // request was in flight; newer drafts belong to the next queued save.
      if (enabled === submitted.enabled) enabled = next.enabled;
      if (intervalHours === submitted.intervalHours) intervalHours = next.intervalHours;
      if (keepCount === submitted.keepCount) keepCount = next.keepCount;
      if (directory === submitted.directory) directory = next.directory ?? "";
      if (password === submitted.password) password = "";
    } catch (error) {
      if (disposed) throw error;
      if (saved) {
        if (enabled === submitted.enabled) enabled = saved.enabled;
        if (intervalHours === submitted.intervalHours) intervalHours = saved.intervalHours;
        if (keepCount === submitted.keepCount) keepCount = saved.keepCount;
        if (directory === submitted.directory) directory = saved.directory ?? "";
      }
      throw error;
    }
  }

  async function saveChange(): Promise<boolean> {
    if (disposed || !runtimeAvailable) return false;
    pendingSaves += 1;
    saving = true;
    const request = persistQueue.then(persistNow, persistNow);
    persistQueue = request.catch(() => {});
    try {
      await request;
      return true;
    } catch (error) {
      if (!disposed) onfeedback(describeError(error), false);
      return false;
    } finally {
      pendingSaves -= 1;
      if (!disposed) saving = pendingSaves > 0;
    }
  }

  function setIntervalHours(value: string | number) {
    intervalHours = Number(value);
    void saveChange();
  }

  function setKeepCount(value: string | number) {
    keepCount = Number(value);
    void saveChange();
  }

  async function toggleEnabled() {
    if (unavailable || !runtimeAvailable) return;
    const next = !enabled;
    if (next) {
      if (!directory.trim()) {
        onfeedback(_t("backup.autoDirectoryRequired"), false);
        return;
      }
      if (!saved?.hasPassword && !password) {
        onfeedback(_t("backup.autoPasswordRequired"), false);
        return;
      }
    }
    enabled = next;
    await saveChange();
  }

  function saveDirectoryIfChanged() {
    if (unavailable || !runtimeAvailable) return;
    if (directory.trim() !== (saved?.directory ?? "")) void saveChange();
  }

  function savePasswordIfEntered() {
    if (unavailable || !runtimeAvailable || !password) return;
    void saveChange();
  }

  async function chooseDirectory() {
    if (unavailable || disposed || !runtimeAvailable) return;
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const selected = await open({ multiple: false, directory: true });
      if (disposed || typeof selected !== "string") return;
      directory = selected;
      await saveChange();
    } catch (error) {
      if (!disposed) onfeedback(describeError(error), false);
    }
  }

  async function runNow() {
    if (unavailable || disposed || !runtimeAvailable) return;
    if (!directory.trim()) {
      onfeedback(_t("backup.autoDirectoryRequired"), false);
      return;
    }
    if (!saved?.hasPassword && !password) {
      onfeedback(_t("backup.autoPasswordRequired"), false);
      return;
    }
    running = true;
    try {
      if (!(await saveChange())) return;
      if (disposed) return;
      const result = await runAutoBackupNow();
      if (disposed) return;
      onfeedback(
        _t("backup.autoRunSuccess", {
          size: formatBytes(result.byteCount),
          path: result.path,
        }),
        true,
      );
      await loadConfig();
    } catch (error) {
      if (disposed) return;
      onfeedback(describeError(error), false);
      // The backend records a failed last run before returning, so refresh
      // the status line even when the command rejects.
      await loadConfig();
    } finally {
      if (!disposed) running = false;
    }
  }

  function describeError(error: unknown): string {
    if (isOperationCancelled(error)) return _t("operations.cancelled");
    const message = error instanceof Error ? error.message : String(error);
    if (
      message.includes("scheduled backup folder is required") ||
      message.includes("scheduled backup folder is missing")
    ) {
      return _t("backup.autoDirectoryRequired");
    }
    if (message.includes("scheduled backup folder must be an absolute path")) {
      return _t("backup.autoDirectoryAbsolute");
    }
    if (message.includes("scheduled backup folder is not a directory")) {
      return _t("backup.autoDirectoryNotDirectory");
    }
    if (
      message.includes("scheduled backup password is required") ||
      message.includes("scheduled backup password is missing")
    ) {
      return _t("backup.autoPasswordRequired");
    }
    if (message.includes("password is too long")) return _t("backup.passwordTooLong");
    if (message.includes("operation already in progress")) return _t("backup.autoBusy");
    return message;
  }
</script>

<section class="setting-card" data-settings-search-id="storage.auto-backup" aria-busy={unavailable}>
  <EntryHeading label={_t("backup.autoTitle")} desc={_t("backup.autoDescription")} />
  {#if !loaded}
    {#if loadFailed}
      <div class="settings-state auto-backup-gate" role="status">
        <p>{_t("storage.configLoadFailed")}</p>
        <button type="button" class="settings-action-btn" onclick={retryLoad}>
          {_t("storage.retryLoad")}
        </button>
      </div>
    {:else}
      <div class="settings-state" role="status">{_t("storage.readingConfig")}</div>
    {/if}
  {:else}
    <div class="auto-backup-toggle-row">
      <span class="auto-backup-toggle-label">{_t("backup.autoEnable")}</span>
      <button
        type="button"
        class="toggle-switch"
        class:active={enabled}
        role="switch"
        aria-checked={enabled}
        aria-label={_t("backup.autoEnable")}
        disabled={unavailable || !runtimeAvailable}
        onclick={() => void toggleEnabled()}
      >
        <span class="toggle-knob"></span>
      </button>
    </div>
    <div class="auto-backup-field">
      <label class="auto-backup-field-label" for="auto-backup-directory">
        {_t("backup.autoDirectory")}
      </label>
      <div class="auto-backup-directory">
        <input
          id="auto-backup-directory"
          class="settings-text-input"
          type="text"
          spellcheck="false"
          placeholder={_t("backup.autoDirectoryPlaceholder")}
          disabled={unavailable || !runtimeAvailable}
          bind:value={directory}
          onblur={saveDirectoryIfChanged}
          onkeydown={(event) => {
            if (event.key === "Enter") event.currentTarget.blur();
          }}
        />
        <button
          type="button"
          class="settings-action-btn"
          disabled={unavailable || !runtimeAvailable}
          onclick={() => void chooseDirectory()}
        >
          {_t("backup.autoChooseDirectory")}
        </button>
      </div>
    </div>
    <div class="auto-backup-field">
      <span class="auto-backup-field-label">{_t("backup.autoInterval")}</span>
      <CustomSelect
        value={String(intervalHours)}
        options={intervalOptions}
        ariaLabel={_t("backup.autoInterval")}
        className="auto-backup-select"
        disabled={unavailable || !runtimeAvailable}
        onchange={setIntervalHours}
      />
    </div>
    <div class="auto-backup-field">
      <span class="auto-backup-field-label">{_t("backup.autoKeep")}</span>
      <CustomSelect
        value={String(keepCount)}
        options={keepOptions}
        ariaLabel={_t("backup.autoKeep")}
        className="auto-backup-select"
        disabled={unavailable || !runtimeAvailable}
        onchange={setKeepCount}
      />
    </div>
    <div class="auto-backup-field">
      <label class="auto-backup-field-label" for="auto-backup-password">
        {_t("backup.password")}
      </label>
      <input
        id="auto-backup-password"
        class="settings-text-input"
        type="password"
        autocomplete="new-password"
        maxlength="1024"
        spellcheck="false"
        placeholder={saved?.hasPassword
          ? _t("backup.autoPasswordStored")
          : _t("backup.autoPasswordPlaceholder")}
        disabled={unavailable || !runtimeAvailable}
        bind:value={password}
        onblur={savePasswordIfEntered}
        onkeydown={(event) => {
          if (event.key === "Enter") event.currentTarget.blur();
        }}
      />
    </div>
    <p class="settings-platform-note">{_t("backup.encryptedNote")}</p>
    <div class="auto-backup-status" role="status">
      {#if saved?.lastRunMs}
        <p class="settings-platform-note">
          {_t("backup.autoLastRun", {
            time: new Date(saved.lastRunMs).toLocaleString(),
          })} · {saved.lastStatus === "success"
            ? _t("backup.autoLastSuccess")
            : _t("backup.autoLastFailed")}
        </p>
        {#if saved.lastStatus === "failed" && saved.lastError}
          <p class="settings-platform-note auto-backup-error" role="alert">
            {describeError(saved.lastError)}
          </p>
        {/if}
      {:else}
        <p class="settings-platform-note">{_t("backup.autoNever")}</p>
      {/if}
      {#if saved?.enabled && saved.nextRunMs}
        <p class="settings-platform-note">
          {_t("backup.autoNextRun", {
            time: new Date(saved.nextRunMs).toLocaleString(),
          })}
        </p>
      {/if}
    </div>
    <div class="setting-actions-row">
      <button
        type="button"
        class="settings-action-btn"
        disabled={unavailable || !runtimeAvailable}
        onclick={() => void runNow()}
      >
        {running ? _t("backup.autoRunning") : _t("backup.autoRunNow")}
      </button>
    </div>
  {/if}
</section>

<style>
  .auto-backup-gate {
    gap: 8px;
  }

  .auto-backup-toggle-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 4px;
  }

  .auto-backup-toggle-label {
    color: var(--text-primary);
    font-size: var(--settings-control-size, var(--font-size-secondary, 11px));
  }

  .auto-backup-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-top: 10px;
  }

  .auto-backup-field-label {
    color: var(--text-muted);
    font-size: var(--settings-description-size, var(--font-size-secondary, 11px));
  }

  .auto-backup-directory {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .auto-backup-directory .settings-text-input {
    flex: 1;
    min-width: 0;
  }

  :global(.auto-backup-select) {
    display: flex;
    width: 100%;
  }

  :global(.auto-backup-select .settings-select) {
    width: 100%;
  }

  .auto-backup-status {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-top: 8px;
  }

  .auto-backup-status .settings-platform-note {
    margin-top: 0;
  }

  .auto-backup-error {
    color: var(--danger-text);
  }
</style>
