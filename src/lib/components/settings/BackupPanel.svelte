<script lang="ts">
  import { onDestroy } from "svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { isTauriRuntime } from "#lib/services/runtime.ts";
  import {
    createResourceBackup,
    inspectResourceBackup,
    previewResourceBackup,
    restoreResourceBackup,
    type BackupFormat,
    type BackupPreview,
  } from "#lib/services/storage.ts";
  import { formatBytes } from "#lib/utils/content/format.ts";
  import {
    createOperationMonitor,
    isOperationCancelled,
  } from "#lib/services/background-operations.svelte.ts";
  import BackgroundOperationStatus from "../layout/BackgroundOperationStatus.svelte";
  import CustomSelect from "#lib/components/common/CustomSelect.svelte";
  import EntryHeading from "./settings-entries/EntryHeading.svelte";
  let {
    onfeedback,
    onadjustlimit,
  }: { onfeedback: (message: string, success: boolean) => void; onadjustlimit: () => void } =
    $props();
  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);
  let busy = $state(false);
  const operation = createOperationMonitor("backup");
  const unavailable = $derived(busy || operation.active);
  let mode = $state<"encrypted" | "legacy">("encrypted");
  let createPassword = $state("");
  let confirmPassword = $state("");
  let restorePassword = $state("");
  let preview = $state<BackupPreview | null>(null);
  let selectedPath = $state("");
  let selectedFormat = $state<BackupFormat | null>(null);
  let truncated = $state(0);
  let disposed = false;

  const modeOptions = $derived([
    { value: "encrypted", label: _t("backup.modeEncrypted") },
    { value: "legacy", label: _t("backup.modeLegacy") },
  ]);

  onDestroy(() => {
    disposed = true;
    createPassword = "";
    confirmPassword = "";
    restorePassword = "";
  });

  function describeError(error: unknown): string {
    if (isOperationCancelled(error)) return _t("operations.cancelled");
    const message = error instanceof Error ? error.message : String(error);
    if (message.includes("wrong password or damaged backup")) return _t("backup.authFailed");
    if (message.includes("password is required") || message.includes("non-empty password")) {
      return _t("backup.passwordRequired");
    }
    if (message.includes("password is too long")) return _t("backup.passwordTooLong");
    return message;
  }

  function resetPreview() {
    preview = null;
    selectedPath = "";
    selectedFormat = null;
    restorePassword = "";
  }

  function setMode(value: string | number) {
    const next = value === "legacy" ? "legacy" : "encrypted";
    if (next === mode) return;
    mode = next;
    createPassword = "";
    confirmPassword = "";
    resetPreview();
  }

  function setRestorePassword(value: string) {
    restorePassword = value;
    if (preview && selectedFormat === "encrypted") preview = null;
  }

  async function run(action: "create" | "preview" | "validate" | "restore") {
    if (disposed || unavailable || !isTauriRuntime()) return;
    if (action === "create" && mode === "encrypted") {
      if (!createPassword) {
        onfeedback(_t("backup.passwordRequired"), false);
        return;
      }
      if (createPassword !== confirmPassword) {
        onfeedback(_t("backup.passwordMismatch"), false);
        return;
      }
    }
    if (
      action === "validate" &&
      (!selectedPath || selectedFormat !== "encrypted" || !restorePassword)
    ) {
      onfeedback(_t("backup.passwordRequired"), false);
      return;
    }
    if (action === "restore" && preview && selectedFormat === "encrypted" && !restorePassword) {
      onfeedback(_t("backup.passwordRequired"), false);
      return;
    }
    busy = true;
    try {
      const { open, save } = await import("@tauri-apps/plugin-dialog");
      if (disposed) return;
      const filters = [{ name: "Clipboard backup", extensions: ["clipbackup"] }];
      if (action === "create") {
        const path = await save({ defaultPath: "clipboard.clipbackup", filters });
        if (disposed || !path) return;
        const result =
          mode === "encrypted"
            ? await createResourceBackup(path, createPassword)
            : await createResourceBackup(path);
        if (disposed) return;
        onfeedback(
          _t("storage.exportSuccess", { path, size: formatBytes(result.byteCount) }),
          true,
        );
      } else if (action === "preview") {
        const path = await open({ multiple: false, directory: false, filters });
        if (disposed || typeof path !== "string") return;
        resetPreview();
        const format = await inspectResourceBackup(path);
        if (disposed) return;
        if (format === "zip") {
          const nextPreview = await previewResourceBackup(path);
          if (disposed) return;
          preview = nextPreview;
          selectedPath = path;
          selectedFormat = "zip";
        } else if (format === "encrypted") {
          selectedPath = path;
          selectedFormat = "encrypted";
        } else {
          throw new Error("unsupported backup format");
        }
      } else if (action === "validate") {
        const nextPreview = await previewResourceBackup(selectedPath, restorePassword);
        if (disposed) return;
        preview = nextPreview;
      } else if (action === "restore" && preview) {
        const result =
          selectedFormat === "encrypted"
            ? await restoreResourceBackup(selectedPath, preview.fingerprint, restorePassword)
            : await restoreResourceBackup(selectedPath, preview.fingerprint);
        if (disposed) return;
        resetPreview();
        truncated = result.pendingTruncation;
        onfeedback(
          result.errors.length
            ? result.errors.join("; ")
            : _t("storage.importSuccess", {
                imported: result.importedCount,
                skipped: result.skippedCount,
              }),
          result.errors.length === 0,
        );
      }
    } catch (error) {
      if (disposed) return;
      const cancelled = isOperationCancelled(error);
      if (action === "restore") resetPreview();
      if (action === "validate") restorePassword = "";
      onfeedback(describeError(error), cancelled);
    } finally {
      if (!disposed) {
        busy = false;
        if (action === "create") {
          createPassword = "";
          confirmPassword = "";
        }
      }
      await operation.refresh();
    }
  }
</script>

<section
  class="setting-card"
  data-settings-search-id="storage.resource-backup"
  aria-busy={unavailable}
>
  <EntryHeading label={_t("backup.title")} desc={_t("backup.description")} />
  <div class="backup-field">
    <span class="backup-field-label">{_t("backup.mode")}</span>
    <CustomSelect
      value={mode}
      options={modeOptions}
      ariaLabel={_t("backup.mode")}
      className="backup-mode-select"
      disabled={unavailable}
      onchange={setMode}
    />
  </div>
  {#if mode === "encrypted"}
    <div class="backup-field">
      <label class="backup-field-label" for="backup-create-password">
        {_t("backup.password")}
      </label>
      <input
        id="backup-create-password"
        class="settings-text-input"
        type="password"
        autocomplete="new-password"
        maxlength="1024"
        spellcheck="false"
        disabled={unavailable}
        bind:value={createPassword}
      />
    </div>
    <div class="backup-field">
      <label class="backup-field-label" for="backup-create-confirm">
        {_t("backup.confirmPassword")}
      </label>
      <input
        id="backup-create-confirm"
        class="settings-text-input"
        type="password"
        autocomplete="new-password"
        maxlength="1024"
        spellcheck="false"
        disabled={unavailable}
        bind:value={confirmPassword}
      />
    </div>
    <p class="settings-platform-note">{_t("backup.encryptedNote")}</p>
    <p class="settings-platform-note">{_t("backup.localPlaintextNote")}</p>
  {:else}
    <p class="settings-platform-note">{_t("backup.legacyNote")}</p>
  {/if}
  <div class="setting-actions-row">
    <button
      class="settings-action-btn"
      disabled={unavailable || !isTauriRuntime()}
      onclick={() => run("create")}
    >
      {_t("backup.create")}
    </button>
    <button
      class="settings-action-btn"
      disabled={unavailable || !isTauriRuntime()}
      onclick={() => run("preview")}
    >
      {_t("backup.preview")}
    </button>
  </div>
  <BackgroundOperationStatus {operation} />
  {#if busy && !operation.active}<p class="settings-state" role="status">
      {_t("backup.working")}
    </p>{/if}
  {#if selectedPath}
    <p class="settings-state">{selectedPath}</p>
  {/if}
  {#if selectedFormat === "encrypted" && selectedPath}
    <div class="backup-field">
      <label class="backup-field-label" for="backup-restore-password">
        {_t("backup.restorePassword")}
      </label>
      <input
        id="backup-restore-password"
        class="settings-text-input"
        type="password"
        autocomplete="current-password"
        maxlength="1024"
        spellcheck="false"
        disabled={unavailable}
        value={restorePassword}
        oninput={(event) => setRestorePassword(event.currentTarget.value)}
      />
    </div>
    {#if !preview}
      <p class="settings-platform-note">{_t("backup.encryptedFileNote")}</p>
      <div class="setting-actions-row backup-password-actions">
        <button
          class="settings-action-btn"
          disabled={unavailable || !isTauriRuntime()}
          onclick={() => run("validate")}
        >
          {_t("backup.validateEncrypted")}
        </button>
      </div>
    {/if}
  {/if}
  {#if preview}
    <p class="settings-state">
      {_t("backup.summary", {
        items: preview.itemCount,
        duplicates: preview.duplicateCount,
        resources: preview.resourceCount,
        size: formatBytes(preview.resourceBytes),
      })}
    </p>
    <button class="settings-action-btn" disabled={unavailable} onclick={() => run("restore")}>
      {_t("backup.restore")}
    </button>
  {/if}
  {#if truncated > 0}<p class="settings-state">{_t("backup.retention", { count: truncated })}</p>
    <button class="settings-action-btn" onclick={onadjustlimit}>
      {_t("storage.importAdjustLimit")}
    </button>{/if}
</section>

<style>
  .backup-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-top: 10px;
  }

  .backup-field-label {
    color: var(--text-muted);
    font-size: var(--settings-description-size, var(--font-size-secondary, 11px));
  }

  :global(.backup-mode-select) {
    display: flex;
    width: 100%;
  }

  :global(.backup-mode-select .settings-select) {
    width: 100%;
  }

  .backup-password-actions {
    margin-top: 8px;
  }
</style>
