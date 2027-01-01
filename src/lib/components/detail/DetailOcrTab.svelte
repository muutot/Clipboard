<script lang="ts">
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import Checkbox from "#lib/components/common/Checkbox.svelte";
  import OcrImageOverlay from "#lib/components/detail/OcrImageOverlay.svelte";
  import { ocrBlockMatches, selectedOcrText } from "#lib/utils/content/ocr-blocks.ts";
  import { assetUrl } from "#lib/utils/content/format.ts";
  import { showToast } from "#lib/services/toast.ts";
  import type { ClipboardItem, OcrTextBlock } from "#lib/types/clipboard.ts";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { writeClipboardText } from "#lib/services/clipboard.ts";
  import { isTauriRuntime } from "#lib/services/runtime.ts";
  import { openSettingsWindow } from "#lib/services/settings-window.ts";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";

  interface Props {
    item: ClipboardItem;
    onocrupdate: (id: string, patch: Partial<ClipboardItem>) => void;
    query?: string;
  }

  interface OcrItemRecord {
    fullText: string;
    blocks: OcrTextBlock[];
    status: "pending" | "processing" | "completed" | "failed";
    errorMessage: string | null;
  }

  interface OcrStatusSnapshot {
    usableEngine?: boolean;
  }

  let { item, onocrupdate, query = "" }: Props = $props();

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  let ocrFeedbackTimer: ReturnType<typeof setTimeout> | undefined;
  let regeneratingOcr = $state(false);
  let ocrFeedback = $state("");
  let ocrUsable = $state<boolean | null>(null);
  let openingOcrSettings = $state(false);
  let selected = $state<Set<number>>(new Set());
  const showOcrToolbar = $derived(
    item.kind === "image" &&
      ((item.ocrStatus === "completed" && Boolean(item.ocrText)) ||
        (item.ocrStatus !== "failed" && ocrUsable !== false)),
  );
  $effect(() => {
    void item.id;
    void item.ocrBlocks;
    selected = new Set();
  });
  function toggleBlock(index: number) {
    const next = new Set(selected);
    if (next.has(index)) next.delete(index);
    else next.add(index);
    selected = next;
  }

  async function loadOcrEngineAvailability() {
    if (!isTauriRuntime()) return;
    try {
      const status = await invoke<OcrStatusSnapshot>("get_ocr_status");
      ocrUsable = typeof status?.usableEngine === "boolean" ? status.usableEngine : null;
    } catch (error) {
      console.warn("Unable to read OCR engine status", error);
    }
  }

  async function refreshOcrResult(targetId: string) {
    if (!isTauriRuntime()) return;
    try {
      const result = await invoke<OcrItemRecord | null>("get_clipboard_item_ocr", { id: targetId });
      if (item.id !== targetId) return;
      if (result) {
        onocrupdate(targetId, {
          ocrStatus: result.status,
          ocrError: result.errorMessage ?? undefined,
          ocrText: result.fullText || undefined,
          ocrBlocks: result.blocks ?? [],
        });
      } else if (item.ocrStatus !== "completed") {
        onocrupdate(targetId, {
          ocrStatus: "none",
          ocrText: undefined,
          ocrBlocks: undefined,
          ocrError: undefined,
        });
      }
    } catch (error) {
      console.warn("Unable to refresh OCR result", error);
    }
  }

  $effect(() => {
    const targetId = item.id;
    if (item.kind !== "image") {
      ocrUsable = null;
      return;
    }
    if (!isTauriRuntime()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void loadOcrEngineAvailability();
    void listen("ocr-config-changed", () => {
      if (disposed) return;
      void (async () => {
        await loadOcrEngineAvailability();
        if (!disposed) await refreshOcrResult(targetId);
      })();
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch((error) => console.error("Unable to listen for OCR config changes", error));
    return () => {
      disposed = true;
      unlisten?.();
    };
  });

  function ocrFailureKey(error: string | undefined): string | null {
    const raw = (error ?? "").toLowerCase();
    if (!raw) return null;
    if (raw.includes("no ocr engine configured") || raw.includes("ocr engine unavailable")) {
      return "detail.ocrReasonNoEngine";
    }
    if (raw.includes("model files are not installed")) return "detail.ocrReasonModelMissing";
    if (raw.includes("tesseract is not available") || raw.includes("failed to run tesseract")) {
      return "detail.ocrReasonTesseractUnavailable";
    }
    if (
      raw.includes("image file not found") ||
      raw.includes("failed to load image") ||
      raw.includes("failed to open image")
    ) {
      return "detail.ocrReasonImageUnreadable";
    }
    if (raw.includes("timed out")) return "detail.ocrReasonTimeout";
    if (
      raw.includes("ocr returned no text") ||
      raw.includes("ocr returned empty text") ||
      raw.includes("ocr returned no results")
    ) {
      return "detail.ocrReasonNoText";
    }
    return null;
  }

  function ocrFailureReason(error: string | undefined): string {
    const key = ocrFailureKey(error);
    return key ? _t(key) : _t("detail.ocrFailed");
  }

  function hasTechnicalOcrError(error: string | undefined): boolean {
    return Boolean(error && !ocrFailureKey(error));
  }

  async function openOcrSettings() {
    if (openingOcrSettings) return;
    openingOcrSettings = true;
    try {
      await openSettingsWindow("ocr");
    } catch (error) {
      console.error("Unable to open OCR settings", error);
      showToast(_t("app.settingsOpenFailed"), "error");
    } finally {
      openingOcrSettings = false;
    }
  }

  function copyText(text: string) {
    void writeClipboardText(text)
      .then(() => showToast(_t("toast.copySuccess"), "success"))
      .catch((err) => {
        console.error("Copy to clipboard failed:", err);
        showToast(_t("toast.copyFailed"), "error");
      });
  }

  async function regenerateOcr() {
    if (item.kind !== "image" || regeneratingOcr) return;

    const targetId = item.id;
    regeneratingOcr = true;
    ocrFeedback = "";
    try {
      const queued = await invoke<boolean>("regenerate_clipboard_item_ocr", { id: targetId });
      if (!queued) {
        throw new Error(
          ocrUsable === false ? _t("detail.ocrReasonNoEngine") : _t("detail.ocrUnavailable"),
        );
      }

      // Route the patch through the parent so every copy of the entry
      // (items/indexedItems/searchCache/detailItem) stays in sync instead of
      // relying on this prop being a live deep proxy.
      onocrupdate(targetId, {
        ocrStatus: "pending",
        ocrText: undefined,
        ocrBlocks: undefined,
        ocrError: undefined,
      });
      if (item.id === targetId) {
        ocrFeedback = _t("detail.regenerationQueued");
      }
    } catch (error) {
      if (item.id === targetId) {
        ocrFeedback = error instanceof Error ? error.message : String(error);
      }
    } finally {
      regeneratingOcr = false;
      if (ocrFeedbackTimer !== undefined) clearTimeout(ocrFeedbackTimer);
      if (item.id === targetId) {
        ocrFeedbackTimer = setTimeout(() => {
          ocrFeedbackTimer = undefined;
          if (item.id === targetId) ocrFeedback = "";
        }, 3000);
      }
    }
  }

  $effect(() => {
    return () => {
      if (ocrFeedbackTimer !== undefined) {
        clearTimeout(ocrFeedbackTimer);
        ocrFeedbackTimer = undefined;
      }
    };
  });
</script>

<div class="ocr-section">
  {#if showOcrToolbar}
    <div class="ocr-toolbar">
      {#if item.ocrStatus === "completed" && item.ocrText}
        <div class="ocr-status ocr-completed">
          <span class="ocr-dot"></span>
          {_t("detail.completed")}
        </div>
      {/if}
      <div class="ocr-actions">
        {#if item.ocrStatus !== "failed" && ocrUsable !== false}
          <button
            type="button"
            class="ocr-regenerate-btn"
            disabled={regeneratingOcr ||
              item.ocrStatus === "pending" ||
              item.ocrStatus === "processing"}
            onclick={regenerateOcr}
          >
            {regeneratingOcr ? _t("detail.regenerating") : _t("detail.regenerate")}
          </button>
        {/if}
        {#if item.ocrStatus === "completed" && item.ocrText}
          <button type="button" class="ocr-copy-btn" onclick={() => copyText(item.ocrText ?? "")}>
            {_t("detail.copyOcrText")}
          </button>
          {#if item.ocrBlocks?.length}
            <button
              type="button"
              class="ocr-copy-btn"
              disabled={selected.size === 0}
              onclick={() => copyText(selectedOcrText(item.ocrBlocks ?? [], selected))}
            >
              {_t("ocrBlocks.copySelected", { count: selected.size })}
            </button>
          {/if}
        {/if}
      </div>
    </div>
  {/if}
  {#if item.kind === "image" && ocrFeedback}
    <div class="ocr-feedback">{ocrFeedback}</div>
  {/if}
  {#if item.ocrStatus === "completed" && item.ocrText}
    {#if item.ocrBlocks?.length}
      <p class="ocr-hint">{_t("ocrBlocks.hint")}</p>
      {#if assetUrl(item.previewPath || item.resourcePath)}
        <OcrImageOverlay {item} {query} {selected} ontoggle={toggleBlock} />
      {/if}
      <div class="ocr-block-list">
        {#each item.ocrBlocks as block, index}
          <label class:matched={ocrBlockMatches(block, query)}>
            <Checkbox
              checked={selected.has(index)}
              onchange={() => toggleBlock(index)}
              ariaLabel={block.text}
            />
            <span>{block.text}</span>
          </label>
        {/each}
      </div>
    {:else}
      <pre class="ocr-content">{item.ocrText}</pre>
    {/if}
  {:else if (item.ocrStatus === "pending" || item.ocrStatus === "processing") && ocrUsable !== false}
    <div class="ocr-status ocr-pending">
      <span class="ocr-dot"></span>
      {_t("detail.pending")}
    </div>
  {:else if item.ocrStatus === "failed"}
    <div class="ocr-empty ocr-failed">
      <AppIcon name="scan" size={32} strokeWidth={1.5} />
      <span>{ocrFailureReason(item.ocrError)}</span>
      {#if hasTechnicalOcrError(item.ocrError)}<small>{item.ocrError}</small>{/if}
      <div class="ocr-state-actions">
        <button
          type="button"
          class="ocr-regenerate-btn"
          disabled={regeneratingOcr || ocrUsable === false}
          onclick={regenerateOcr}
        >
          {regeneratingOcr ? _t("detail.regenerating") : _t("detail.retryOcr")}
        </button>
        <button
          type="button"
          class="ocr-regenerate-btn"
          disabled={openingOcrSettings}
          onclick={() => void openOcrSettings()}
        >
          {_t("detail.openOcrSettings")}
        </button>
      </div>
    </div>
  {:else if ocrUsable === false}
    <div class="ocr-empty ocr-no-engine">
      <AppIcon name="scan" size={32} strokeWidth={1.5} />
      <span>{_t("detail.ocrNoEngine")}</span>
      <button
        type="button"
        class="ocr-regenerate-btn"
        disabled={openingOcrSettings}
        onclick={() => void openOcrSettings()}
      >
        {_t("detail.openOcrSettings")}
      </button>
    </div>
  {:else}
    <div class="ocr-empty">
      <AppIcon name="image" size={32} strokeWidth={1.5} />
      <span>{_t("detail.noOcr")}</span>
    </div>
  {/if}
</div>

<style>
  .ocr-block-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .ocr-block-list label {
    display: flex;
    align-items: start;
    gap: 8px;
    padding: 6px;
    border-radius: 4px;
    font-size: var(--font-size-secondary);
  }
  .ocr-block-list span {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    min-width: 0;
  }
  .ocr-block-list .matched {
    background: color-mix(in srgb, var(--warning-color) 18%, transparent);
  }
  .ocr-hint {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--font-size-secondary);
  }
  .ocr-section {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .ocr-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .ocr-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .ocr-regenerate-btn {
    padding: 5px 10px;
    border: 1px solid var(--border-color);
    border-radius: 5px;
    color: var(--text-secondary);
    background: var(--card-bg);
    font-size: var(--font-size-secondary);
    cursor: pointer;
    transition:
      background 100ms ease,
      color 100ms ease,
      border-color 100ms ease;
  }

  .ocr-regenerate-btn:hover:not(:disabled) {
    border-color: var(--text-faint);
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  .ocr-regenerate-btn:disabled {
    cursor: default;
    opacity: 0.55;
  }

  .ocr-feedback {
    color: var(--selection-color);
    font-size: var(--font-size-secondary);
  }

  .ocr-status {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: var(--font-size-small);
  }

  .ocr-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
  }

  .ocr-completed {
    color: var(--success-text);
  }

  .ocr-completed .ocr-dot {
    background: var(--success-color);
    box-shadow: 0 0 6px color-mix(in srgb, var(--success-color) 40%, transparent);
  }

  .ocr-copy-btn {
    padding: 2px 8px;
    font-size: var(--font-size-secondary);
    background: var(--card-bg);
    border: 1px solid var(--border-color);
    border-radius: 4px;
    color: var(--text-secondary);
    cursor: pointer;
    transition:
      background 0.15s,
      color 0.15s;
  }

  .ocr-copy-btn:hover {
    background: var(--hover-bg);
    color: var(--text-primary);
  }

  .ocr-pending {
    color: var(--warning-text);
  }

  .ocr-pending .ocr-dot {
    background: var(--warning-color);
    box-shadow: 0 0 6px color-mix(in srgb, var(--warning-color) 40%, transparent);
  }

  .ocr-content {
    margin: 0;
    padding: 14px;
    border: 1px solid var(--border-subtle);
    border-radius: 8px;
    color: var(--text-secondary);
    background: var(--input-bg);
    font:
      12px/1.6 "Cascadia Code",
      Consolas,
      monospace;
    white-space: pre-wrap;
    overflow-wrap: break-word;
  }

  .ocr-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    min-height: 140px;
    color: var(--text-faint);
    font-size: var(--font-size-small);
  }

  .ocr-failed {
    color: var(--danger-text);
  }

  .ocr-failed small {
    max-width: 100%;
    color: var(--danger-text);
    text-align: center;
    overflow-wrap: anywhere;
  }

  .ocr-failed > span,
  .ocr-no-engine > span {
    max-width: 340px;
    text-align: center;
    overflow-wrap: anywhere;
  }

  .ocr-no-engine > span {
    color: var(--text-secondary);
  }

  .ocr-state-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
  }
</style>
