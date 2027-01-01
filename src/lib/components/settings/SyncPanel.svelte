<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import { onDestroy, onMount } from "svelte";
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import SelectEntry from "#lib/components/settings/settings-entries/SelectEntry.svelte";
  import TextEntry from "#lib/components/settings/settings-entries/TextEntry.svelte";
  import ToggleEntry from "#lib/components/settings/settings-entries/ToggleEntry.svelte";
  import NumberEntry from "#lib/components/settings/settings-entries/NumberEntry.svelte";
  import SizeEntry from "#lib/components/settings/settings-entries/SizeEntry.svelte";
  import HeadingEntry from "#lib/components/settings/settings-entries/HeadingEntry.svelte";
  import EntryHeading from "#lib/components/settings/settings-entries/EntryHeading.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { getPrivacySettings, isLocalOnlyBlockedError } from "#lib/services/capture.ts";
  import { isTauriRuntime } from "#lib/services/runtime.ts";
  import { fromDisplaySize, toDisplaySize } from "#lib/utils/content/size.ts";
  import {
    createOperationMonitor,
    isOperationCancelled,
  } from "#lib/services/background-operations.svelte.ts";
  import BackgroundOperationStatus from "../layout/BackgroundOperationStatus.svelte";
  import {
    getSyncConfig,
    isPlaintextUploadConfirmationError,
    rotateSyncNamespace,
    runSync,
    setSyncConfig,
    testSyncConnection,
    type SyncConfig,
    type SyncResourceGcMode,
    type SyncRunResult,
  } from "#lib/services/storage.ts";
  import {
    parseSyncRunFinished,
    SYNC_RUN_FINISHED_EVENT,
    type SyncRunFinishedPayload,
  } from "#lib/services/sync-run.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  /** Which second-level sync page is being rendered. */
  export type SyncTab = "cloud" | "advanced" | "s3";

  interface Props {
    tab?: SyncTab;
    onfeedback: (message: string, success: boolean) => void;
  }

  let { tab = "cloud", onfeedback }: Props = $props();

  let syncProvider = $state<"off" | "s3">("off");
  let syncEndpoint = $state("");
  let syncRemotePath = $state("");
  let syncTesting = $state(false);
  let syncing = $state(false);
  const operation = createOperationMonitor("sync");
  const syncBusy = $derived(syncing || operation.active);
  let syncLastMs = $state<number | null>(null);
  let syncStatus = $state<string | null>(null);
  let syncSkippedResources = $state(0);
  let syncPendingEntries = $state(0);
  let syncAutoSync = $state(false);
  let syncAutoInterval = $state(300);
  let syncSegmentMaxEntries = $state(512);
  let syncResourceGcMode = $state<SyncResourceGcMode>("off");
  let syncMaxImageBytes = $state(5242880);
  let syncMaxImageUnit = $state<"byte" | "KB" | "MB" | "GB">("MB");
  let syncMaxImageDisplay = $state(5);
  let syncMaxFileBytes = $state(10485760);
  let syncMaxFileUnit = $state<"byte" | "KB" | "MB" | "GB">("MB");
  let syncMaxFileDisplay = $state(10);
  let syncS3Region = $state("");
  let syncS3Bucket = $state("");
  let syncS3AccessKey = $state("");
  let syncS3SecretKey = $state("");
  let syncEncryptPassword = $state("");
  let syncHasS3SecretKey = $state(false);
  let syncHasEncryptionPassword = $state(false);
  let syncAllowPlaintextUpload = $state(false);
  let syncHasEncryption = $derived(syncHasEncryptionPassword || syncEncryptPassword.length > 0);
  let syncPlaintextUnconfirmed = $derived(
    syncProvider === "s3" && !syncHasEncryption && !syncAllowPlaintextUpload,
  );
  // Hold the sync controls until the stored config arrives so a saved
  // provider/auto-sync value does not render as the default and then flip.
  let syncConfigLoaded = $state(false);
  // A failed load must block editing: rendering the editable panel over the
  // in-code defaults would let one stray blur save those defaults on top of
  // the user's real sync configuration.
  let syncConfigError = $state(false);
  let localOnly = $state(false);
  // Namespace rotation state. The run itself is a Sync-kind background
  // operation, so `operation` drives its progress and cancel button.
  let rotateDialogEl = $state<HTMLDialogElement | null>(null);
  let rotatePassword = $state("");
  let rotating = $state(false);
  let persistQueue: Promise<void> = Promise.resolve();
  let disposed = false;
  let listenerStopped = false;
  let unlistenSyncRun: (() => void) | undefined;

  onMount(() => {
    // Register before fetching the configuration so an automatic run that
    // finishes during hydration cannot be missed.
    if (isTauriRuntime()) {
      void listen<SyncRunFinishedPayload>(SYNC_RUN_FINISHED_EVENT, (event) => {
        handleSyncRunFinished(event.payload);
      })
        .then((unlisten) => {
          if (listenerStopped) {
            unlisten();
            return;
          }
          unlistenSyncRun = unlisten;
        })
        .catch((error) => {
          // A missing event permission must not prevent manual sync feedback;
          // command results still update the panel.
          console.warn("Unable to listen for sync run events", error);
        });
    }
    void loadSyncConfig();
    void loadLocalOnly();
  });

  onDestroy(() => {
    disposed = true;
    listenerStopped = true;
    unlistenSyncRun?.();
    unlistenSyncRun = undefined;
  });

  function openRotateDialog() {
    rotatePassword = "";
    rotateDialogEl?.showModal();
  }

  function closeRotateDialog() {
    rotateDialogEl?.close();
  }

  async function handleRotateNamespace() {
    if (!isTauriRuntime() || rotating || disposed) return;
    rotating = true;
    try {
      await rotateSyncNamespace(rotatePassword);
      if (disposed) return;
      closeRotateDialog();
      rotatePassword = "";
      onfeedback(_t("storage.syncRotateSuccess"), true);
      // The backend rewrote the prefix and password; re-read so the panel
      // shows the new values instead of the stale pre-rotation ones.
      await loadSyncConfig();
    } catch (e) {
      if (disposed) return;
      // A failed rotation leaves the old prefix and password configured, so
      // the panel stays valid; surface the reason and keep the dialog open
      // for a retry.
      console.error("Namespace rotation failed", e);
      onfeedback(isLocalOnlyBlockedError(e) ? _t("localOnly.syncBlocked") : String(e), false);
    } finally {
      if (!disposed) rotating = false;
    }
  }

  async function loadLocalOnly(): Promise<void> {
    if (disposed || !isTauriRuntime()) return;
    try {
      const settings = await getPrivacySettings();
      if (!disposed && settings) localOnly = settings.localOnly;
    } catch (error) {
      // The inline hint is optional; sync actions still report the localized
      // local-only error when the backend rejects them.
      console.warn("Unable to read privacy settings", error);
    }
  }

  function updateSyncMaxImageFromDisplay() {
    syncMaxImageBytes = fromDisplaySize(syncMaxImageDisplay, syncMaxImageUnit);
  }

  // Switching the unit must keep the configured bytes fixed and re-derive the
  // display number. Reusing the display number as if it were already in the
  // new unit (the old code) silently rewrote the byte limit: 5 MB became 5 KB.
  function setSyncMaxImageUnit(unit: "byte" | "KB" | "MB" | "GB") {
    syncMaxImageUnit = unit;
    syncMaxImageDisplay = toDisplaySize(syncMaxImageBytes, unit);
  }

  function updateSyncMaxFileFromDisplay() {
    syncMaxFileBytes = fromDisplaySize(syncMaxFileDisplay, syncMaxFileUnit);
  }

  function setSyncMaxFileUnit(unit: "byte" | "KB" | "MB" | "GB") {
    syncMaxFileUnit = unit;
    syncMaxFileDisplay = toDisplaySize(syncMaxFileBytes, unit);
  }

  // HTML min/max attributes never block typed values, and the SizeEntry
  // setters below only receive the display number: normalize the byte values
  // here so the inputs show what is actually persisted. The backend clamps
  // the same 1 KiB–2 GiB window as the authoritative guard.
  function clampSyncBytes(value: number, fallback: number): number {
    if (!Number.isFinite(value) || value <= 0) return fallback;
    return Math.min(2_147_483_648, Math.max(1024, Math.round(value)));
  }

  async function loadSyncConfig() {
    if (disposed) return;
    if (!isTauriRuntime()) {
      syncConfigLoaded = true;
      return;
    }
    try {
      const cfg: SyncConfig = await getSyncConfig();
      if (disposed) return;
      syncProvider = cfg.provider;
      syncEndpoint = cfg.endpoint ?? "";
      syncRemotePath = cfg.remotePath ?? "";
      syncLastMs = cfg.lastSyncMs ?? null;
      syncStatus = cfg.lastSyncStatus ?? null;
      syncSkippedResources = cfg.lastSyncSkippedResources ?? 0;
      syncPendingEntries = cfg.pendingEntries ?? 0;
      syncAutoSync = cfg.autoSync ?? false;
      syncAutoInterval = cfg.autoSyncIntervalSecs ?? 300;
      syncSegmentMaxEntries = cfg.segmentMaxEntries ?? 512;
      syncResourceGcMode = cfg.resourceGcMode ?? "off";
      syncMaxImageBytes = cfg.maxSyncImageBytes ?? 5242880;
      syncMaxImageDisplay = toDisplaySize(syncMaxImageBytes, syncMaxImageUnit);
      syncMaxFileBytes = cfg.maxSyncFileBytes ?? 10485760;
      syncMaxFileDisplay = toDisplaySize(syncMaxFileBytes, syncMaxFileUnit);
      syncS3Region = cfg.s3Region ?? "";
      syncS3Bucket = cfg.s3Bucket ?? "";
      syncS3AccessKey = cfg.s3AccessKey ?? "";
      syncHasS3SecretKey = cfg.hasS3SecretKey;
      syncHasEncryptionPassword = cfg.hasSyncPassword;
      syncAllowPlaintextUpload = cfg.allowPlaintextUpload ?? false;
      syncS3SecretKey = "";
      syncEncryptPassword = "";
    } catch (e) {
      if (disposed) return;
      console.error("Failed to load sync config", e);
      syncConfigError = true;
    } finally {
      if (!disposed) syncConfigLoaded = true;
    }
  }

  function clampSyncNumber(value: number, min: number, max: number, fallback: number): number {
    // HTML min/max attributes never block typed values; normalize here so
    // the inputs show the value that is actually persisted. The backend
    // setters clamp again as the authoritative guard.
    if (!Number.isFinite(value)) return fallback;
    return Math.min(max, Math.max(min, Math.round(value)));
  }

  async function persistSyncConfigNow() {
    if (!isTauriRuntime() || disposed) return;
    syncAutoInterval = clampSyncNumber(syncAutoInterval, 10, 86_400, 300);
    syncSegmentMaxEntries = clampSyncNumber(syncSegmentMaxEntries, 16, 10_000, 512);
    syncMaxImageBytes = clampSyncBytes(syncMaxImageBytes, 5_242_880);
    syncMaxFileBytes = clampSyncBytes(syncMaxFileBytes, 10_485_760);
    syncMaxImageDisplay = toDisplaySize(syncMaxImageBytes, syncMaxImageUnit);
    syncMaxFileDisplay = toDisplaySize(syncMaxFileBytes, syncMaxFileUnit);
    const submittedS3SecretKey = syncS3SecretKey || null;
    const submittedEncryptionPassword = syncEncryptPassword || null;
    await setSyncConfig({
      provider: syncProvider,
      endpoint: syncEndpoint || null,
      remotePath: syncRemotePath || null,
      autoSync: syncAutoSync,
      autoSyncIntervalSecs: syncAutoInterval,
      segmentMaxEntries: syncSegmentMaxEntries,
      resourceGcMode: syncResourceGcMode,
      maxSyncImageBytes: syncMaxImageBytes,
      maxSyncFileBytes: syncMaxFileBytes,
      s3Region: syncS3Region || null,
      s3Bucket: syncS3Bucket || null,
      s3AccessKey: syncS3AccessKey || null,
      s3SecretKey: submittedS3SecretKey,
      syncPassword: submittedEncryptionPassword,
      allowPlaintextUpload: syncAllowPlaintextUpload,
    });
    if (disposed) return;
    if (submittedS3SecretKey) syncHasS3SecretKey = true;
    if (submittedEncryptionPassword) syncHasEncryptionPassword = true;
    // Keep a draft entered while this request was in flight; it belongs to the
    // next save rather than being erased by an older successful response.
    if (syncS3SecretKey === (submittedS3SecretKey ?? "")) syncS3SecretKey = "";
    if (syncEncryptPassword === (submittedEncryptionPassword ?? "")) syncEncryptPassword = "";
  }

  function persistSyncConfig(): Promise<void> {
    const request = persistQueue.then(persistSyncConfigNow, persistSyncConfigNow);
    persistQueue = request.catch(() => {});
    return request;
  }

  async function saveSyncConfig() {
    try {
      await persistSyncConfig();
    } catch (e) {
      if (disposed) return;
      // A silent failure would leave the panel claiming values the backend
      // never stored; surface it through the shared settings feedback.
      console.error("Failed to save sync config", e);
      onfeedback(_t("storage.syncSaveFailed"), false);
    }
  }

  async function handleTestConnection() {
    if (!isTauriRuntime() || syncTesting || disposed) return;

    syncTesting = true;
    try {
      await persistSyncConfig();
      if (disposed) return;
      const result = await testSyncConnection();
      if (disposed) return;
      onfeedback(result.message, result.success);
    } catch (e) {
      if (disposed) return;
      onfeedback(isLocalOnlyBlockedError(e) ? _t("localOnly.syncBlocked") : String(e), false);
    } finally {
      if (!disposed) syncTesting = false;
    }
  }

  function syncRunFeedback(result: SyncRunResult): { message: string; success: boolean } {
    let message: string;
    let success = true;
    if (result.failedPeers > 0) {
      success = false;
      message = _t("storage.syncRunPartial", {
        failed: String(result.failedPeers),
        uploaded: String(result.uploadedEntries),
        downloaded: String(result.downloadedEntries),
        applied: String(result.appliedEntries),
      });
    } else if (
      result.uploadedEntries === 0 &&
      result.downloadedEntries === 0 &&
      result.deletedRemoteObjects === 0
    ) {
      message = _t("storage.syncNoChanges");
    } else {
      message = _t("storage.syncRunSummary", {
        uploaded: String(result.uploadedEntries),
        downloaded: String(result.downloadedEntries),
        applied: String(result.appliedEntries),
        bytesUp: (result.bytesUploaded / 1024).toFixed(1),
        bytesDown: (result.bytesDownloaded / 1024).toFixed(1),
      });
    }
    if (result.skippedResources > 0) {
      message += ` · ${_t("storage.syncSkippedResources", { count: result.skippedResources })}`;
    }
    return { message, success };
  }

  function handleSyncRunFinished(payload: unknown) {
    if (disposed) return;
    const event = parseSyncRunFinished(payload);
    if (!event) return;
    syncLastMs = event.timestampMs;
    syncStatus = event.status;
    syncPendingEntries = event.pendingEntries;
    syncSkippedResources = event.skippedResources;
    // A manual run started from this panel reports through handleSyncNow;
    // suppressing manual events here avoids duplicate feedback when the
    // broadcast arrives before the command result.
    if (event.source === "manual") return;
    if (event.status === "cancelled") {
      onfeedback(_t("operations.cancelled"), true);
      return;
    }
    if (event.status === "failed") {
      onfeedback(
        event.error
          ? _t("storage.syncAutoRunFailed", { error: event.error })
          : _t("storage.syncRunFailed"),
        false,
      );
      return;
    }
    const feedback = syncRunFeedback(event);
    onfeedback(feedback.message, feedback.success);
  }

  async function handleSyncNow() {
    if (!isTauriRuntime() || syncBusy || disposed) return;
    syncing = true;
    try {
      await persistSyncConfig();
      if (disposed) return;
      const result = await runSync();
      if (disposed) return;
      const feedback = syncRunFeedback(result);
      onfeedback(feedback.message, feedback.success);
      syncLastMs = Date.now();
      syncStatus = result.failedPeers === 0 ? "success" : "partial";
      syncPendingEntries = result.pendingEntries ?? 0;
      syncSkippedResources = result.skippedResources ?? 0;
    } catch (e) {
      if (disposed) return;
      const cancelled = isOperationCancelled(e);
      onfeedback(
        cancelled
          ? _t("operations.cancelled")
          : isLocalOnlyBlockedError(e)
            ? _t("localOnly.syncBlocked")
            : isPlaintextUploadConfirmationError(e)
              ? _t("storage.syncPlaintextBlocked")
              : _t("storage.syncRunFailed") + `: ${String(e)}`,
        cancelled,
      );
      syncStatus = cancelled ? "cancelled" : "failed";
    } finally {
      if (!disposed) {
        syncing = false;
        await operation.refresh();
      }
    }
  }
</script>

<div class="settings-scroll">
  {#if !syncConfigLoaded}
    <div class="settings-state">{_t("storage.readingConfig")}</div>
  {:else if syncConfigError}
    <div class="settings-state" role="alert">{_t("storage.storageUnavailable")}</div>
  {:else if tab === "cloud"}
    {#if localOnly}
      <p class="settings-platform-note" role="status">{_t("localOnly.syncBlocked")}</p>
    {/if}
    <SelectEntry
      config={{
        type: "select",
        variant: "row",
        icon: "cloud",
        label: _t("storage.syncProvider"),
        ariaLabel: _t("storage.syncProvider"),
        options: [
          { value: "off", label: _t("storage.syncProviderOff") },
          { value: "s3", label: _t("storage.syncProviderS3") },
        ],
        get: () => syncProvider,
        set: (v) => {
          syncProvider = v as "off" | "s3";
          void saveSyncConfig();
        },
      }}
      searchId="sync.provider"
    />

    <TextEntry
      config={{
        type: "text",
        variant: "row",
        icon: "lock",
        label: _t("storage.syncEncryption"),
        inputType: "password",
        placeholder: syncHasEncryptionPassword
          ? _t("storage.syncEncryptionStored")
          : _t("storage.syncEncryptionPlaceholder"),
        get: () => syncEncryptPassword,
        set: (v) => (syncEncryptPassword = v),
        onblur: saveSyncConfig,
      }}
      searchId="sync.encryption"
    />

    {#if syncProvider === "s3" && !syncHasEncryption}
      <ToggleEntry
        config={{
          type: "toggle",
          icon: "lock",
          label: _t("storage.syncPlaintextConfirm"),
          desc: _t("storage.syncPlaintextConfirmDesc"),
          get: () => syncAllowPlaintextUpload,
          set: (v) => (syncAllowPlaintextUpload = v),
          onchange: () => void saveSyncConfig(),
        }}
        searchId="sync.plaintext-confirm"
      />
      {#if !syncAllowPlaintextUpload}
        <p class="settings-warning-note" role="alert">
          {_t("storage.syncPlaintextBlocked")}
        </p>
      {/if}
    {/if}

    <ToggleEntry
      config={{
        type: "toggle",
        variant: "row",
        icon: "settings",
        label: _t("storage.syncAutoSync"),
        get: () => syncAutoSync,
        set: (v) => (syncAutoSync = v),
        onchange: () => void saveSyncConfig(),
      }}
      searchId="sync.auto-sync"
    />

    {#if syncAutoSync}
      <NumberEntry
        config={{
          type: "number",
          variant: "row",
          icon: "clock",
          label: _t("storage.syncAutoInterval"),
          min: 10,
          max: 86400,
          suffix: _t("storage.syncSecondsUnit"),
          get: () => syncAutoInterval,
          set: (v) => (syncAutoInterval = v),
          onblur: saveSyncConfig,
        }}
        searchId="sync.auto-interval"
      />
    {/if}

    <section class="setting-card" data-settings-search-id="sync.now">
      <div class="setting-heading">
        <span class="setting-icon"><AppIcon name="upload" size={17} /></span>
        <div class="sync-now-info">
          <strong>{_t("storage.syncNow")}</strong>
          <p class="sync-now-desc">
            {_t("storage.syncPendingCount", {
              count: syncPendingEntries,
            })}{#if syncLastMs}
              | {_t("storage.syncLastTime", {
                time: new Date(syncLastMs).toLocaleString(),
              })}{/if}{#if syncStatus}
              | {syncStatus === "success"
                ? _t("storage.syncStatusSuccess")
                : syncStatus === "partial"
                  ? _t("storage.syncStatusPartial")
                  : syncStatus === "cancelled"
                    ? _t("storage.syncStatusCancelled")
                    : _t("storage.syncStatusFailed")}{/if}{#if syncSkippedResources > 0}
              | {_t("storage.syncSkippedResources", {
                count: syncSkippedResources,
              })}{/if}
          </p>
          {#if syncSkippedResources > 0}
            <p class="sync-now-desc">{_t("storage.syncSkippedResourcesNote")}</p>
          {/if}
        </div>
        <button
          type="button"
          class="settings-action-btn"
          disabled={syncBusy || syncTesting || syncPlaintextUnconfirmed}
          onclick={handleSyncNow}
        >
          {syncBusy ? _t("storage.syncing") : _t("storage.syncNow")}
        </button>
      </div>
      <BackgroundOperationStatus {operation} />
    </section>
  {:else if tab === "advanced"}
    <SelectEntry
      config={{
        type: "select",
        variant: "row",
        icon: "trash",
        label: _t("storage.syncResourceGc"),
        ariaLabel: _t("storage.syncResourceGc"),
        options: [
          { value: "off", label: _t("storage.syncResourceGcOff") },
          { value: "referenceScan", label: _t("storage.syncResourceGcReferenceScan") },
          { value: "manifest", label: _t("storage.syncResourceGcManifest") },
        ],
        get: () => syncResourceGcMode,
        set: (v) => {
          syncResourceGcMode = v as SyncResourceGcMode;
          void saveSyncConfig();
        },
      }}
      searchId="sync.resource-gc"
    />

    <p class="settings-platform-note">{_t("storage.syncResourceGcNote")}</p>

    <NumberEntry
      config={{
        type: "number",
        variant: "row",
        icon: "file",
        label: _t("storage.syncSegmentMaxEntries"),
        min: 16,
        max: 10000,
        suffix: _t("storage.syncEntriesUnit"),
        get: () => syncSegmentMaxEntries,
        set: (v) => (syncSegmentMaxEntries = v),
        onblur: saveSyncConfig,
      }}
      searchId="sync.segment-max-entries"
    />

    <SizeEntry
      config={{
        type: "size",
        icon: "image",
        label: _t("storage.syncMaxImageBytes"),
        min: 0,
        get: () => syncMaxImageDisplay,
        // Recompute the byte value on every keystroke: onchange persists the
        // bytes directly, so a display-only update would save a stale value.
        set: (v) => {
          syncMaxImageDisplay = v;
          updateSyncMaxImageFromDisplay();
        },
        getUnit: () => syncMaxImageUnit,
        setUnit: setSyncMaxImageUnit,
        onchange: saveSyncConfig,
      }}
      searchId="sync.max-image-bytes"
    />

    <SizeEntry
      config={{
        type: "size",
        icon: "file",
        label: _t("storage.syncMaxFileBytes"),
        min: 0,
        get: () => syncMaxFileDisplay,
        // Recompute the byte value on every keystroke: onchange persists the
        // bytes directly, so a display-only update would save a stale value.
        set: (v) => {
          syncMaxFileDisplay = v;
          updateSyncMaxFileFromDisplay();
        },
        getUnit: () => syncMaxFileUnit,
        setUnit: setSyncMaxFileUnit,
        onchange: saveSyncConfig,
      }}
      searchId="sync.max-file-bytes"
    />
  {:else if tab === "s3"}
    {#if localOnly}
      <p class="settings-platform-note" role="status">{_t("localOnly.syncBlocked")}</p>
    {/if}
    <section class="setting-card setting-card-row" data-settings-search-id="sync.test-connection">
      <span class="setting-icon"><AppIcon name="link" size={17} /></span>
      <span class="setting-label">{_t("storage.syncTest")}</span>
      <button
        type="button"
        class="settings-action-btn"
        disabled={syncTesting || syncBusy}
        onclick={handleTestConnection}
      >
        {syncTesting ? _t("storage.syncTesting") : _t("storage.syncTest")}
      </button>
    </section>
    <TextEntry
      config={{
        type: "text",
        variant: "row",
        icon: "globe",
        label: _t("storage.syncEndpoint"),
        inputType: "url",
        placeholder: "http://127.0.0.1:9000",
        get: () => syncEndpoint,
        set: (v) => (syncEndpoint = v),
        onblur: saveSyncConfig,
      }}
      searchId="sync.endpoint"
    />
    <TextEntry
      config={{
        type: "text",
        variant: "row",
        icon: "link",
        label: _t("storage.syncRemotePath"),
        placeholder: "clipboard-sync",
        get: () => syncRemotePath,
        set: (v) => (syncRemotePath = v),
        onblur: saveSyncConfig,
      }}
      searchId="sync.remote-path"
    />
    <TextEntry
      config={{
        type: "text",
        variant: "row",
        icon: "cloud",
        label: _t("storage.syncS3Region"),
        placeholder: "us-east-1",
        get: () => syncS3Region,
        set: (v) => (syncS3Region = v),
        onblur: saveSyncConfig,
      }}
      searchId="sync.s3-region"
    />
    <TextEntry
      config={{
        type: "text",
        variant: "row",
        icon: "layers",
        label: _t("storage.syncS3Bucket"),
        placeholder: "clipboard",
        get: () => syncS3Bucket,
        set: (v) => (syncS3Bucket = v),
        onblur: saveSyncConfig,
      }}
      searchId="sync.s3-bucket"
    />
    <TextEntry
      config={{
        type: "text",
        variant: "row",
        icon: "type",
        label: _t("storage.syncS3AccessKey"),
        get: () => syncS3AccessKey,
        set: (v) => (syncS3AccessKey = v),
        onblur: saveSyncConfig,
      }}
      searchId="sync.s3-access-key"
    />
    <TextEntry
      config={{
        type: "text",
        variant: "row",
        icon: "lock",
        label: _t("storage.syncS3SecretKey"),
        inputType: "password",
        placeholder: syncHasS3SecretKey ? _t("storage.syncSecretStored") : "",
        get: () => syncS3SecretKey,
        set: (v) => (syncS3SecretKey = v),
        onblur: saveSyncConfig,
      }}
      searchId="sync.s3-secret-key"
    />
    {#if syncProvider === "s3"}
      <section class="setting-card" data-settings-search-id="sync.rotate">
        {#snippet trailing()}
          <button
            type="button"
            class="settings-action-btn"
            disabled={syncBusy || syncTesting}
            onclick={openRotateDialog}
          >
            {_t("storage.syncRotate")}
          </button>
        {/snippet}
        <EntryHeading
          icon="lock"
          label={_t("storage.syncRotate")}
          desc={_t("storage.syncRotateDesc")}
          textClass="sync-now-info"
          descClass="sync-now-desc"
          {trailing}
        />
      </section>
    {/if}
  {/if}
  <dialog
    bind:this={rotateDialogEl}
    aria-label={_t("storage.syncRotate")}
    oncancel={(event) => {
      event.preventDefault();
      closeRotateDialog();
    }}
    onkeydown={(event) => event.stopPropagation()}
    onclick={(event) => {
      if (event.target === rotateDialogEl) closeRotateDialog();
    }}
  >
    <header>
      <strong>{_t("storage.syncRotate")}</strong><button
        type="button"
        onclick={closeRotateDialog}
        aria-label={_t("storage.syncRotateCancel")}
      >
        ×
      </button>
    </header>
    <p class="hint">{_t("storage.syncRotateDesc")}</p>
    <form
      onsubmit={(event) => {
        event.preventDefault();
        void handleRotateNamespace();
      }}
    >
      <input
        bind:value={rotatePassword}
        type="password"
        autocomplete="new-password"
        placeholder={_t("storage.syncRotateNewPassword")}
        aria-label={_t("storage.syncRotateNewPassword")}
      />
      <div class="rotate-actions">
        <button type="submit" disabled={rotating || syncBusy}>
          {rotating ? _t("storage.syncRotating") : _t("storage.syncRotateConfirm")}
        </button>
        <button type="button" onclick={closeRotateDialog}>{_t("storage.syncRotateCancel")}</button>
      </div>
    </form>
    <BackgroundOperationStatus {operation} />
  </dialog>
</div>
