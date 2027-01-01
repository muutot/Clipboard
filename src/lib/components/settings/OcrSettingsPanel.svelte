<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import CustomSelect from "#lib/components/common/CustomSelect.svelte";
  import SelectEntry from "#lib/components/settings/settings-entries/SelectEntry.svelte";
  import SliderEntry from "#lib/components/settings/settings-entries/SliderEntry.svelte";
  import EntryHeading from "#lib/components/settings/settings-entries/EntryHeading.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { getPrivacySettings, isLocalOnlyBlockedError } from "#lib/services/capture.ts";
  import { isTauriRuntime } from "#lib/services/runtime.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  interface Props {
    onfeedback: (message: string, success: boolean) => void;
  }

  let { onfeedback }: Props = $props();

  let ocrEngine = $state("ppocr");
  let ocrEngineAvailable = $state(false);
  let ocrHasEngine = $state(false);
  let ocrStatusLoading = $state(false);
  let ocrTaskStatusLoading = $state(false);
  let ocrStatusRefreshGeneration = 0;
  // The engine/model/detection controls must not render the placeholder
  // defaults and then jump to the stored values once `loadOcrStatus`
  // resolves; gate them until configuration and engine status load successfully.
  let ocrReady = $state(false);
  let ocrLoadFailed = $state(false);
  let ocrTotal = $state(0);
  let ocrPending = $state(0);
  let ocrCompleted = $state(0);
  let ocrFailed = $state(0);
  let failedTasks = $state<FailedOcrTask[]>([]);
  let failedTasksLoading = $state(false);
  let failedTasksLoadFailed = $state(false);
  let failedTasksLoadedForCount = -1;
  let failedTasksGeneration = 0;
  let retryingFailedOcr = $state(false);
  let installedVariants = $state<string[]>([]);
  let activeVariant = $state<string>("");
  let ocrInstalling = $state(false);
  let ocrProgressLabel = $state("");
  let ocrProgressPct = $state(-1);
  let ocrProgressCurrent = $state(0);
  let ocrProgressTotal = $state(0);
  let modelVariant = $state("small");
  let modelVariantInitialized = $state(false);
  let ocrDownloadUnlisten: (() => void) | undefined;
  let ocrInstallRequestId = 0;
  let destroyed = false;
  let detScoreThreshold = $state(0.3);
  let detBoxThreshold = $state(0.6);
  let detUnclipRatio = $state(1.5);
  let idleReleaseSecs = $state(600);
  let localOnly = $state(false);
  let ocrConfigSaveTail: Promise<void> = Promise.resolve();

  function queueOcrConfigWrite<T>(write: () => Promise<T>): Promise<T> {
    const request = ocrConfigSaveTail.then(write, write);
    ocrConfigSaveTail = request.then(
      () => undefined,
      () => undefined,
    );
    return request;
  }

  interface OcrStatusResult {
    totalTasks: number;
    pendingTasks: number;
    completedTasks: number;
    failedTasks: number;
    engine: string;
    engineAvailable: boolean;
    hasEngine: boolean;
    ppocrModelVariant: string;
    installedVariants: string[];
  }

  interface OcrConfigResult {
    engine: string;
    ppocrModelVariant: string;
    detScoreThreshold: number;
    detBoxThreshold: number;
    detUnclipRatio: number;
    idleReleaseSecs: number;
  }

  interface FailedOcrTask {
    itemId: string;
    title: string;
    errorMessage: string | null;
  }

  const FAILED_OCR_LIST_LIMIT = 50;

  /// Idle-release choices for the ppocr session. `0` releases as soon as the
  /// task queue drains; `4294967295` (`u32::MAX`) never releases and follows
  /// the app lifetime. The backend normalizes unknown values to 600.
  const IDLE_RELEASE_OPTIONS: { value: number; label: string }[] = [
    { value: 0, label: _t("storage.ocrIdleReleaseImmediately") },
    { value: 30, label: _t("storage.ocrIdleRelease30s") },
    { value: 60, label: _t("storage.ocrIdleRelease1m") },
    { value: 180, label: _t("storage.ocrIdleRelease3m") },
    { value: 300, label: _t("storage.ocrIdleRelease5m") },
    { value: 600, label: _t("storage.ocrIdleRelease10m") },
    { value: 4294967295, label: _t("storage.ocrIdleReleaseNever") },
  ];

  function releaseOcrDownloadListener(): void {
    if (!ocrDownloadUnlisten) return;
    ocrDownloadUnlisten();
    ocrDownloadUnlisten = undefined;
  }

  onDestroy(() => {
    destroyed = true;
    ocrInstallRequestId += 1;
    failedTasksGeneration += 1;
    releaseOcrDownloadListener();
  });

  $effect(() => {
    // Load once on mount. The call must be untracked because it updates
    // loading and data state that would otherwise register a self-dependency,
    // re-running this effect after every IPC round-trip and collapsing the
    // 2 s task poll into an IPC-speed reload loop.
    untrack(() => {
      void loadOcrStatus();
      void loadLocalOnly();
    });
    const interval = setInterval(() => void loadOcrTaskStatus(), 2000);
    return () => clearInterval(interval);
  });

  async function loadLocalOnly(): Promise<void> {
    if (destroyed || !isTauriRuntime()) return;
    try {
      const settings = await getPrivacySettings();
      if (!destroyed && settings) localOnly = settings.localOnly;
    } catch (error) {
      // The hint is optional; model installation still reports the
      // localized local-only error from its own request.
      console.warn("Unable to read privacy settings", error);
    }
  }

  function clearFailedTasks(): void {
    failedTasksGeneration += 1;
    failedTasksLoading = false;
    failedTasksLoadFailed = false;
    failedTasksLoadedForCount = 0;
    failedTasks = [];
  }

  function applyOcrTaskStatus(result: OcrStatusResult): void {
    const failedChanged = ocrFailed !== result.failedTasks;
    ocrTotal = result.totalTasks;
    ocrPending = result.pendingTasks;
    ocrCompleted = result.completedTasks;
    ocrFailed = result.failedTasks;
    if (result.failedTasks === 0) {
      clearFailedTasks();
    } else if (failedChanged) {
      failedTasksLoadedForCount = -1;
    }
  }

  function maybeLoadFailedTasks(): void {
    if (destroyed || ocrFailed === 0) return;
    if (failedTasksLoadedForCount === ocrFailed) return;
    failedTasksLoadedForCount = ocrFailed;
    void loadFailedTasks();
  }

  async function loadFailedTasks(): Promise<void> {
    if (destroyed) return;
    const generation = ++failedTasksGeneration;
    failedTasksLoading = true;
    failedTasksLoadFailed = false;
    try {
      const result = await invoke<FailedOcrTask[]>("list_failed_ocr", {
        limit: FAILED_OCR_LIST_LIMIT,
      });
      if (destroyed || generation !== failedTasksGeneration) return;
      failedTasks = Array.isArray(result) ? result : [];
      failedTasksLoadedForCount = ocrFailed;
    } catch (error) {
      if (destroyed || generation !== failedTasksGeneration) return;
      console.error("Unable to load failed OCR tasks", error);
      failedTasksLoadFailed = true;
    } finally {
      if (!destroyed && generation === failedTasksGeneration) {
        failedTasksLoading = false;
      }
    }
  }

  function retryFailedTasksLoad(): void {
    if (destroyed || failedTasksLoading) return;
    failedTasksLoadedForCount = ocrFailed;
    void loadFailedTasks();
  }

  async function retryFailedOcr(ids: string[] | null): Promise<void> {
    if (destroyed || retryingFailedOcr) return;
    retryingFailedOcr = true;
    try {
      const retried = await invoke<number>("retry_failed_ocr", { ids });
      if (destroyed) return;
      if (retried > 0) {
        ocrFailed = Math.max(0, ocrFailed - retried);
        ocrPending += retried;
        if (ids === null) {
          clearFailedTasks();
          if (ocrFailed > 0) {
            failedTasksLoadedForCount = -1;
            maybeLoadFailedTasks();
          }
        } else {
          const selected = new Set(ids);
          failedTasks = failedTasks.filter((task) => !selected.has(task.itemId));
          failedTasksLoadedForCount = ocrFailed;
          if (ocrFailed === 0) clearFailedTasks();
        }
        onfeedback(_t("storage.ocrRetryQueued", { count: retried }), true);
      } else {
        failedTasksLoadedForCount = ocrFailed;
        void loadFailedTasks();
        onfeedback(_t("storage.ocrRetryNone"), true);
      }
    } catch (error) {
      if (destroyed) return;
      console.error("Unable to retry failed OCR tasks", error);
      onfeedback(
        _t("storage.ocrRetryFailed", {
          error: error instanceof Error ? error.message : String(error),
        }),
        false,
      );
    } finally {
      if (!destroyed) retryingFailedOcr = false;
    }
  }

  async function loadOcrTaskStatus() {
    if (destroyed || ocrTaskStatusLoading || !ocrReady) return;
    ocrTaskStatusLoading = true;
    try {
      const result = await invoke<OcrStatusResult>("get_ocr_status");
      if (!destroyed) {
        applyOcrTaskStatus(result);
        maybeLoadFailedTasks();
      }
    } catch {
      /* ignore */
    } finally {
      if (!destroyed) ocrTaskStatusLoading = false;
    }
  }

  async function loadOcrStatus() {
    if (destroyed) return;
    const generation = ++ocrStatusRefreshGeneration;
    ocrStatusLoading = true;
    ocrLoadFailed = false;
    try {
      const [statusResult, configResult] = await Promise.allSettled([
        invoke<OcrStatusResult>("get_ocr_status"),
        invoke<OcrConfigResult>("get_ocr_config"),
      ]);
      if (destroyed || generation !== ocrStatusRefreshGeneration) return;
      if (statusResult.status === "rejected") throw statusResult.reason;
      if (configResult.status === "rejected") throw configResult.reason;
      if (!statusResult.value || !configResult.value) throw new Error("Missing OCR configuration");
      if (statusResult.status === "fulfilled") {
        const result = statusResult.value;
        applyOcrTaskStatus(result);
        ocrEngine = result.engine;
        ocrEngineAvailable = result.engineAvailable;
        ocrHasEngine = result.hasEngine;
        installedVariants = result.installedVariants;
        activeVariant = result.ppocrModelVariant;
        // Sync the selector to the configured variant once, before the user
        // picks one; the previous `if (!modelVariant)` guard never fired
        // because `modelVariant` defaulted to a truthy "small".
        if (!modelVariantInitialized && result.ppocrModelVariant) {
          modelVariant = result.ppocrModelVariant;
          modelVariantInitialized = true;
        }
      } else {
        installedVariants = [];
      }
      if (configResult.status === "fulfilled") {
        const cfg = configResult.value;
        ocrEngine = cfg.engine;
        detScoreThreshold = cfg.detScoreThreshold;
        detBoxThreshold = cfg.detBoxThreshold;
        detUnclipRatio = cfg.detUnclipRatio;
        idleReleaseSecs = cfg.idleReleaseSecs;
        if (cfg.ppocrModelVariant) {
          activeVariant = cfg.ppocrModelVariant;
          if (!modelVariantInitialized) {
            modelVariant = cfg.ppocrModelVariant;
            modelVariantInitialized = true;
          }
        }
      }
      ocrReady = true;
      maybeLoadFailedTasks();
    } catch (error) {
      if (destroyed || generation !== ocrStatusRefreshGeneration) return;
      ocrReady = false;
      ocrLoadFailed = true;
      onfeedback(error instanceof Error ? error.message : String(error), false);
    } finally {
      if (!destroyed && generation === ocrStatusRefreshGeneration) {
        ocrStatusLoading = false;
      }
    }
  }

  async function installPpocr() {
    const requestId = ++ocrInstallRequestId;
    releaseOcrDownloadListener();
    ocrInstalling = true;
    ocrProgressPct = -1;
    ocrProgressLabel = "";
    ocrProgressCurrent = 0;
    ocrProgressTotal = 0;
    try {
      const unlisten = await listen<{
        filename: string;
        label: string;
        current: number;
        total: number;
        percentage: number;
      }>("ppocr-download-progress", (event) => {
        if (destroyed || requestId !== ocrInstallRequestId) return;
        ocrProgressLabel = event.payload.label;
        ocrProgressPct = event.payload.percentage;
        ocrProgressCurrent = event.payload.current;
        ocrProgressTotal = event.payload.total;
      });
      if (destroyed || requestId !== ocrInstallRequestId) {
        unlisten();
        return;
      }
      ocrDownloadUnlisten = unlisten;
      await invoke<string>("install_ppocr", { variant: modelVariant });
      if (destroyed || requestId !== ocrInstallRequestId) return;
      onfeedback(_t("storage.ocrModelInstalled", { variant: modelVariant }), true);
      await loadOcrStatus();
    } catch (e) {
      if (!destroyed && requestId === ocrInstallRequestId) {
        onfeedback(
          isLocalOnlyBlockedError(e)
            ? _t("localOnly.ocrBlocked")
            : _t("storage.ocrModelInstallFailed", { error: String(e) }),
          false,
        );
      }
    } finally {
      if (requestId === ocrInstallRequestId) {
        releaseOcrDownloadListener();
        if (!destroyed) {
          ocrInstalling = false;
          ocrProgressPct = -1;
        }
      }
    }
  }

  async function applyModel() {
    if (destroyed) return;
    if (activeVariant === modelVariant) {
      onfeedback(_t("storage.ocrModelAlreadyApplied"), true);
      return;
    }
    const requestedVariant = modelVariant;
    try {
      await queueOcrConfigWrite(async () => {
        if (destroyed) return;
        await invoke("set_ocr_config", {
          settings: {
            engine: "ppocr",
            ppocrModelVariant: requestedVariant,
          },
        });
      });
      if (destroyed) return;
      await loadOcrStatus();
      if (destroyed) return;
      ocrEngine = "ppocr";
      onfeedback(_t("storage.ocrModelApplied"), true);
    } catch (e) {
      if (destroyed) return;
      await loadOcrStatus();
      if (destroyed) return;
      onfeedback(_t("storage.ocrModelApplyFailed", { error: String(e) }), false);
    }
  }

  async function saveOcrEngine(engine: string) {
    if (destroyed) return;
    const requestedVariant = modelVariant;
    try {
      await queueOcrConfigWrite(async () => {
        if (destroyed) return;
        await invoke("set_ocr_config", {
          settings: {
            engine,
            ...(engine === "ppocr" ? { ppocrModelVariant: requestedVariant } : {}),
          },
        });
      });
      if (destroyed) return;
      ocrEngine = engine;
      await loadOcrStatus();
      if (destroyed) return;
      onfeedback(
        _t("storage.ocrEngineChanged", {
          engine: engine === "ppocr" ? "PP-OCRv6" : "Tesseract",
        }),
        true,
      );
    } catch (error) {
      if (destroyed) return;
      console.error("Unable to save OCR config", error);
      await loadOcrStatus();
      if (destroyed) return;
      onfeedback(_t("storage.ocrEngineChangeFailed", { error: String(error) }), false);
    }
  }

  async function saveDetConfig() {
    if (destroyed) return;
    try {
      await queueOcrConfigWrite(async () => {
        if (destroyed) return;
        await invoke("set_ocr_config", {
          settings: {
            engine: ocrEngine,
            detScoreThreshold,
            detBoxThreshold,
            detUnclipRatio,
          },
        });
      });
      if (destroyed) return;
      onfeedback(_t("storage.ocrDetectionSaved"), true);
    } catch (error) {
      if (destroyed) return;
      console.error("Unable to save detection config", error);
      await loadOcrStatus();
      if (destroyed) return;
      onfeedback(_t("storage.ocrDetectionSaveFailed", { error: String(error) }), false);
    }
  }

  async function saveIdleRelease(secs: number) {
    if (destroyed) return;
    const previous = idleReleaseSecs;
    idleReleaseSecs = secs;
    try {
      await queueOcrConfigWrite(async () => {
        if (destroyed) return;
        await invoke("set_ocr_config", {
          settings: {
            engine: ocrEngine,
            idleReleaseSecs: secs,
          },
        });
      });
      if (destroyed) return;
      onfeedback(_t("storage.ocrIdleReleaseSaved"), true);
    } catch (error) {
      if (destroyed) return;
      idleReleaseSecs = previous;
      console.error("Unable to save OCR idle release", error);
      await loadOcrStatus();
      if (destroyed) return;
      onfeedback(_t("storage.ocrIdleReleaseSaveFailed", { error: String(error) }), false);
    }
  }
</script>

<div class="settings-scroll">
  {#if !ocrReady}
    <div class="settings-state" role="status">
      {#if ocrLoadFailed}
        <p>{_t("storage.configLoadFailed")}</p>
        <button
          type="button"
          class="settings-action-btn"
          disabled={ocrStatusLoading}
          onclick={loadOcrStatus}
        >
          {_t("storage.retryLoad")}
        </button>
      {:else}
        {_t("storage.readingConfig")}
      {/if}
    </div>
  {:else}
    <SelectEntry
      searchId="ocr.engine"
      config={{
        type: "select",
        variant: "row",
        icon: "eye",
        label: _t("storage.ocrEngineLabel"),
        options: [
          { value: "ppocr", label: "PP-OCRv6" },
          { value: "tesseract", label: "Tesseract" },
        ],
        get: () => ocrEngine,
        set: (v) => saveOcrEngine(v as string),
      }}
    />

    <section class="setting-card setting-card-row" data-settings-search-id="ocr.model">
      <span class="setting-icon"><AppIcon name="download" size={17} /></span>
      <span class="setting-label">{_t("storage.ocrModelLabel")}</span>
      <CustomSelect
        className="ocr-model-select"
        value={modelVariant}
        disabled={ocrInstalling}
        options={[
          {
            value: "tiny",
            label: `tiny (~6MB)${installedVariants.includes("tiny") ? " ✓" : ""}`,
          },
          {
            value: "small",
            label: `small (~30MB)${installedVariants.includes("small") ? " ✓" : ""}`,
          },
          {
            value: "medium",
            label: `medium (~135MB)${installedVariants.includes("medium") ? " ✓" : ""}`,
          },
        ]}
        onchange={(v) => (modelVariant = v as string)}
      />
      {#if installedVariants.includes(modelVariant)}
        <button
          type="button"
          disabled={ocrInstalling || activeVariant === modelVariant}
          onclick={applyModel}
        >
          {activeVariant === modelVariant
            ? _t("storage.ocrModelApplied")
            : _t("storage.ocrModelApply")}
        </button>
      {:else}
        <button type="button" disabled={ocrInstalling} onclick={() => installPpocr()}>
          {ocrInstalling
            ? ocrProgressPct >= 0
              ? `${ocrProgressLabel} ${Math.round(ocrProgressPct)}%`
              : _t("storage.ocrModelInstalling")
            : _t("storage.ocrModelDownload")}
        </button>
      {/if}
    </section>

    {#if localOnly}
      <p class="settings-platform-note" role="status">{_t("localOnly.ocrBlocked")}</p>
    {/if}

    <section class="setting-card">
      <EntryHeading
        icon="search"
        label={_t("storage.ocrDetectionTitle")}
        desc={_t("storage.ocrDetectionDesc")}
      />
      <div class="parameter-grid">
        <div class="parameter-item">
          <SliderEntry
            config={{
              type: "slider",
              label: _t("storage.ocrScoreThreshold"),
              min: 0.05,
              max: 0.95,
              step: 0.05,
              display: (v) => v.toFixed(2),
              scale: [_t("storage.ocrLow"), _t("storage.ocrHigh")],
              get: () => detScoreThreshold,
              set: (v) => (detScoreThreshold = v),
              onchange: () => void saveDetConfig(),
            }}
          />
        </div>
        <div class="parameter-item">
          <SliderEntry
            config={{
              type: "slider",
              label: _t("storage.ocrBoxThreshold"),
              min: 0.1,
              max: 0.95,
              step: 0.05,
              display: (v) => v.toFixed(2),
              scale: [_t("storage.ocrLow"), _t("storage.ocrHigh")],
              get: () => detBoxThreshold,
              set: (v) => (detBoxThreshold = v),
              onchange: () => void saveDetConfig(),
            }}
          />
        </div>
        <div class="parameter-item">
          <SliderEntry
            config={{
              type: "slider",
              label: _t("storage.ocrUnclip"),
              min: 1.0,
              max: 4.0,
              step: 0.1,
              display: (v) => v.toFixed(1),
              scale: [_t("storage.ocrSmall"), _t("storage.ocrLarge")],
              get: () => detUnclipRatio,
              set: (v) => (detUnclipRatio = v),
              onchange: () => void saveDetConfig(),
            }}
          />
        </div>
      </div>
    </section>

    <SelectEntry
      searchId="ocr.idle-release"
      config={{
        type: "select",
        variant: "row",
        icon: "clock",
        label: _t("storage.ocrIdleReleaseLabel"),
        desc: _t("storage.ocrIdleReleaseDesc"),
        options: IDLE_RELEASE_OPTIONS,
        get: () => idleReleaseSecs,
        set: (v) => void saveIdleRelease(v as number),
      }}
    />

    <section class="setting-card">
      <EntryHeading
        icon="search"
        label={_t("storage.ocrTaskStatus")}
        desc={_t("storage.ocrTaskStatusDesc")}
      />
      <div class="stats-grid">
        <div class="stat-item">
          <span class="stat-value">{ocrTotal}</span><span class="stat-label">
            {_t("statistics.ocrTotal")}
          </span>
        </div>
        <div class="stat-item">
          <span class="stat-value">{ocrPending}</span><span class="stat-label">
            {_t("statistics.ocrPending")}
          </span>
        </div>
        <div class="stat-item">
          <span class="stat-value">{ocrCompleted}</span><span class="stat-label">
            {_t("statistics.ocrCompleted")}
          </span>
        </div>
        <div class="stat-item">
          <span class="stat-value">{ocrFailed}</span><span class="stat-label">
            {_t("statistics.ocrFailed")}
          </span>
        </div>
      </div>
      <div class:available={ocrEngineAvailable} class="status-pill">
        <span class="status-pill-label">{_t("statistics.ocrEngine")}</span>
        <strong>{ocrEngine === "ppocr" ? "PP-OCRv6" : "Tesseract"}</strong>
        <span class="status-pill-state">
          {ocrEngineAvailable
            ? _t("statistics.ocrEngineAvailable")
            : ocrHasEngine
              ? _t("statistics.ocrEngineUnavailable")
              : _t("statistics.ocrNoEngine")}
        </span>
      </div>
    </section>

    {#if ocrFailed > 0}
      <section class="setting-card" data-settings-search-id="ocr.failed-tasks">
        <EntryHeading
          icon="scan"
          label={_t("storage.ocrFailedTasksTitle")}
          desc={_t("storage.ocrFailedTasksDesc")}
        >
          <button
            type="button"
            class="settings-action-btn"
            disabled={retryingFailedOcr}
            onclick={() => void retryFailedOcr(null)}
          >
            {retryingFailedOcr ? _t("storage.ocrRetrying") : _t("storage.ocrRetryAll")}
          </button>
        </EntryHeading>
        {#if failedTasksLoadFailed}
          <div class="settings-state" role="status">
            <p>{_t("storage.ocrFailedListLoadFailed")}</p>
            <button
              type="button"
              class="settings-action-btn"
              disabled={failedTasksLoading}
              onclick={retryFailedTasksLoad}
            >
              {_t("storage.retryLoad")}
            </button>
          </div>
        {:else if failedTasksLoading && failedTasks.length === 0}
          <div class="settings-state" role="status">{_t("storage.ocrFailedListLoading")}</div>
        {:else if failedTasks.length === 0}
          <p class="ocr-failed-note">{_t("storage.ocrFailedListEmpty")}</p>
        {:else}
          <ul class="ocr-failed-list">
            {#each failedTasks as task (task.itemId)}
              <li class="ocr-failed-item">
                <div class="ocr-failed-info">
                  <span class="ocr-failed-title">{task.title}</span>
                  <span class="ocr-failed-error">
                    {task.errorMessage || _t("storage.ocrFailedUnknownError")}
                  </span>
                </div>
                <button
                  type="button"
                  class="settings-action-btn"
                  disabled={retryingFailedOcr}
                  onclick={() => void retryFailedOcr([task.itemId])}
                >
                  {_t("storage.ocrRetry")}
                </button>
              </li>
            {/each}
          </ul>
          {#if ocrFailed > failedTasks.length}
            <p class="ocr-failed-note">
              {_t("storage.ocrFailedTasksTruncated", {
                shown: failedTasks.length,
                total: ocrFailed,
              })}
            </p>
          {/if}
        {/if}
      </section>
    {/if}
  {/if}
</div>

<style>
  .ocr-failed-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .ocr-failed-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    min-width: 0;
    padding: 9px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--settings-card-radius);
    background: var(--input-bg);
  }

  .ocr-failed-info {
    display: flex;
    flex: 1 1 180px;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .ocr-failed-title {
    color: var(--text-primary);
    font-size: var(--settings-control-size);
    font-weight: 560;
    overflow-wrap: anywhere;
  }

  .ocr-failed-error {
    color: var(--danger-text);
    font-size: var(--settings-description-size);
    overflow-wrap: anywhere;
  }

  .ocr-failed-note {
    margin: 8px 0 0;
    color: var(--text-faint);
    font-size: var(--settings-note-size);
  }
</style>
