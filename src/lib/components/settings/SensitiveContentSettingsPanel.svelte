<script lang="ts">
  import { onMount } from "svelte";
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import CustomSelect from "#lib/components/common/CustomSelect.svelte";
  import CustomEntry from "#lib/components/settings/settings-entries/CustomEntry.svelte";
  import ToggleEntry from "#lib/components/settings/settings-entries/ToggleEntry.svelte";
  import {
    getPrivacySettings,
    setPrivacySettings,
    type PrivacySettings,
  } from "#lib/services/capture.ts";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { createFeedback } from "#lib/utils/settings/feedback.svelte.ts";
  import {
    PRIVACY_PAUSE_CHANGED_EVENT,
    TIMED_PAUSE_MINUTES,
    formatPauseUntil,
    getPrivacyStatus,
    parsePrivacyPauseState,
    pausePrivacyFor,
    setSkipNextCapture as setSkipNextCaptureCommand,
    togglePrivacyPause as togglePrivacyPauseCommand,
    type PrivacyPauseState,
    type TimedPauseMinutes,
  } from "#lib/services/privacy-pause.ts";
  import { listen } from "@tauri-apps/api/event";
  import { getRuntimeInfo, isTauriRuntime } from "#lib/services/runtime.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  interface Props {
    onclose: () => void;
    showHeader?: boolean;
  }

  let { onclose, showHeader = true }: Props = $props();

  let privacy = $state<PrivacySettings | null>(null);
  let loading = $state(true);
  let patternsText = $state("");
  let patternsSaving = $state(false);
  let autoClearSaving = $state(false);
  let privacyPaused = $state(false);
  let pauseUntilMs = $state<number | null>(null);
  let skipNextCapture = $state(false);
  let pauseLoading = $state(true);
  let pauseSaving = $state(false);
  let pauseReady = $state(false);
  let pauseRevision = 0;
  let disposed = false;
  // True on desktop macOS/Linux, where clipboard capture polls instead of
  // using native monitoring and self-trigger marking is unavailable.
  let nonWindowsDesktop = $state(false);
  const feedback = createFeedback(3000);

  let pauseStatusLabel = $derived.by(() => {
    if (!privacyPaused) return _t("capture.active");
    if (pauseUntilMs == null) return _t("capture.paused");
    return _t("capture.pausedUntil", { time: formatPauseUntil(pauseUntilMs) });
  });

  const AUTO_CLEAR_MINUTES = [0, 1, 5, 15, 30] as const;
  let autoClearOptions = $derived(
    AUTO_CLEAR_MINUTES.map((minutes) => ({
      value: String(minutes),
      label:
        minutes === 0 ? _t("capture.autoClearOff") : _t("capture.autoClearMinutes", { minutes }),
    })),
  );

  function applyPauseState(next: PrivacyPauseState) {
    privacyPaused = next.paused;
    pauseUntilMs = next.pauseUntilMs;
    skipNextCapture = next.skipNextCapture;
  }

  onMount(() => {
    void loadPrivacy();
    let unlistenPrivacyPause: (() => void) | undefined;
    if (isTauriRuntime()) {
      void getRuntimeInfo()
        .then((runtime) => {
          if (!disposed && runtime && runtime.operatingSystem !== "windows") {
            nonWindowsDesktop = true;
          }
        })
        .catch((error) => console.error("Unable to load runtime capabilities", error));
      // Subscribe before reading; an event received during the read is newer
      // than its snapshot and must not be overwritten by that response.
      void listen<unknown>(PRIVACY_PAUSE_CHANGED_EVENT, (event) => {
        if (disposed) return;
        const state = parsePrivacyPauseState(event.payload);
        if (!state) return;
        pauseRevision += 1;
        applyPauseState(state);
        pauseReady = true;
      })
        .then((unlisten) => {
          if (disposed) {
            unlisten();
            return;
          }
          unlistenPrivacyPause = unlisten;
          return loadPrivacyStatus();
        })
        .catch((error) => {
          if (disposed) return;
          feedback.show(error instanceof Error ? error.message : String(error), false);
          void loadPrivacyStatus();
        });
    } else {
      void loadPrivacyStatus();
    }
    return () => {
      disposed = true;
      unlistenPrivacyPause?.();
      feedback.dispose();
    };
  });

  async function loadPrivacyStatus() {
    if (disposed) return;
    if (!isTauriRuntime()) {
      pauseReady = true;
      pauseLoading = false;
      return;
    }
    pauseLoading = true;
    const revision = pauseRevision;
    try {
      const status = await getPrivacyStatus();
      if (disposed) return;
      if (status) {
        if (revision === pauseRevision) applyPauseState(status);
        pauseReady = true;
      }
    } catch (error) {
      if (!disposed) console.error("Unable to load privacy status", error);
    } finally {
      if (!disposed) pauseLoading = false;
    }
  }

  function retryConfiguration() {
    void loadPrivacy();
    void loadPrivacyStatus();
  }

  async function togglePrivacyPause() {
    if (!isTauriRuntime() || pauseSaving) return;
    pauseSaving = true;

    const revision = pauseRevision;
    try {
      const status = await togglePrivacyPauseCommand();
      if (disposed) return;
      if (revision === pauseRevision) applyPauseState(status);
      feedback.show(_t(status.paused ? "capture.paused" : "capture.resumed"), true);
    } catch (error) {
      console.error("Unable to toggle privacy pause", error);
      feedback.show(error instanceof Error ? error.message : String(error), false);
    } finally {
      if (!disposed) pauseSaving = false;
    }
  }

  async function pauseFor(minutes: TimedPauseMinutes) {
    if (!isTauriRuntime() || pauseSaving) return;
    pauseSaving = true;

    const revision = pauseRevision;
    try {
      const status = await pausePrivacyFor(minutes);
      if (disposed) return;
      if (revision === pauseRevision) applyPauseState(status);
      feedback.show(_t("capture.pausedFor", { minutes }), true);
    } catch (error) {
      console.error("Unable to pause privacy for a timed duration", error);
      feedback.show(error instanceof Error ? error.message : String(error), false);
    } finally {
      if (!disposed) pauseSaving = false;
    }
  }

  async function toggleSkipNextCapture() {
    if (!isTauriRuntime() || pauseSaving) return;
    pauseSaving = true;

    const revision = pauseRevision;
    try {
      const next = await setSkipNextCaptureCommand(!skipNextCapture);
      if (disposed) return;
      if (revision === pauseRevision) skipNextCapture = next.skipNextCapture;
      feedback.show(
        _t(
          next.skipNextCapture ? "capture.skipNextCaptureArmed" : "capture.skipNextCaptureCleared",
        ),
        true,
      );
    } catch (error) {
      console.error("Unable to update skip-next capture", error);
      feedback.show(error instanceof Error ? error.message : String(error), false);
    } finally {
      if (!disposed) pauseSaving = false;
    }
  }

  async function loadPrivacy() {
    if (disposed) return;
    loading = true;
    try {
      const loaded = await getPrivacySettings();
      if (disposed) return;
      privacy = loaded;
      patternsText = loaded.sensitivePatterns.join("\n");
    } catch (error) {
      if (disposed) return;
      console.error("Unable to load privacy settings", error);
      feedback.show(error instanceof Error ? error.message : String(error), false);
    } finally {
      if (!disposed) loading = false;
    }
  }

  async function applyLocalOnly(next: boolean): Promise<boolean> {
    if (!privacy) return false;
    try {
      const updated = await setPrivacySettings({ localOnly: next });
      // The response is a snapshot; another setting may have changed meanwhile.
      privacy = { ...privacy!, localOnly: updated.localOnly };
      return true;
    } catch (error) {
      feedback.show(error instanceof Error ? error.message : String(error), false);
      return false;
    }
  }

  async function saveAutoClearClipboard(value: string | number) {
    if (!privacy || autoClearSaving) return;
    const minutes = Number(value);
    if (!Number.isInteger(minutes) || minutes === privacy.autoClearClipboardMinutes) return;
    autoClearSaving = true;
    try {
      const updated = await setPrivacySettings({ autoClearClipboardMinutes: minutes });
      if (disposed) return;
      privacy = { ...privacy!, autoClearClipboardMinutes: updated.autoClearClipboardMinutes };
      feedback.show(
        updated.autoClearClipboardMinutes === 0
          ? _t("capture.autoClearDisabled")
          : _t("capture.autoClearSaved", { minutes: updated.autoClearClipboardMinutes }),
        true,
      );
    } catch (error) {
      if (disposed) return;
      feedback.show(error instanceof Error ? error.message : String(error), false);
    } finally {
      if (!disposed) autoClearSaving = false;
    }
  }

  async function savePatterns() {
    if (!privacy || patternsSaving) return;
    patternsSaving = true;
    const submittedText = patternsText;
    const lines = submittedText
      .split("\n")
      .map((line) => line.trim())
      .filter((line) => line.length > 0);
    try {
      const updated = await setPrivacySettings({ sensitivePatterns: lines });
      privacy = { ...privacy!, sensitivePatterns: updated.sensitivePatterns };
      if (patternsText === submittedText) {
        patternsText = updated.sensitivePatterns.join("\n");
      }
      feedback.show(_t("capture.sensitivePatternsSaved"), true);
    } catch (error) {
      feedback.show(error instanceof Error ? error.message : String(error), false);
    } finally {
      patternsSaving = false;
    }
  }
</script>

{#if showHeader}
  <header>
    <div>
      <span class="eyebrow">{_t("capture.settings")}</span>
      <h2>{_t("capture.sensitiveContentTitle")}</h2>
      <p>{_t("capture.sensitiveSectionDescription")}</p>
    </div>
    <button class="close-button" type="button" aria-label={_t("actions.close")} onclick={onclose}>
      <AppIcon name="x" size={14} strokeWidth={2} />
    </button>
  </header>
{/if}

<div class="settings-scroll">
  {#if loading || pauseLoading}
    <div class="settings-state">{_t("storage.readingConfig")}</div>
  {:else if !privacy || !pauseReady}
    <div class="settings-state" role="status">
      <p>{_t("storage.configLoadFailed")}</p>
      <button type="button" class="settings-action-btn" onclick={retryConfiguration}>
        {_t("storage.retryLoad")}
      </button>
    </div>
  {:else}
    <CustomEntry
      searchId="recording.pause"
      config={{
        type: "custom",
        variant: "column",
        icon: "pause",
        label: _t("capture.pauseTitle"),
        desc: _t("capture.pauseDescription"),
      }}
    >
      <div class="pause-controls">
        <div class="pause-row">
          <span class="pause-state">{pauseStatusLabel}</span>
          <button
            type="button"
            class="toggle-switch"
            class:active={!privacyPaused}
            role="switch"
            aria-checked={!privacyPaused}
            aria-label={_t(privacyPaused ? "capture.resumeAction" : "capture.pauseAction")}
            title={_t(privacyPaused ? "capture.resumeAction" : "capture.pauseAction")}
            disabled={pauseLoading || pauseSaving || !isTauriRuntime()}
            onclick={togglePrivacyPause}
          >
            <span class="toggle-knob"></span>
          </button>
        </div>
        <div class="pause-actions">
          {#each TIMED_PAUSE_MINUTES as minutes}
            <button
              type="button"
              class="settings-action-btn"
              disabled={pauseSaving || !isTauriRuntime()}
              aria-label={_t("capture.pauseForMinutes", { minutes })}
              title={_t("capture.pauseForMinutes", { minutes })}
              onclick={() => void pauseFor(minutes)}
            >
              {_t("capture.pauseMinutes", { minutes })}
            </button>
          {/each}
          <button
            type="button"
            class="settings-action-btn skip-next-button"
            class:active={skipNextCapture}
            aria-pressed={skipNextCapture}
            disabled={pauseSaving || !isTauriRuntime()}
            onclick={() => void toggleSkipNextCapture()}
          >
            {_t(skipNextCapture ? "capture.cancelSkipNextCapture" : "capture.skipNextCapture")}
          </button>
        </div>
      </div>
      {#if nonWindowsDesktop}
        <p class="settings-platform-note">{_t("capture.pollingNote")}</p>
      {/if}
    </CustomEntry>

    <ToggleEntry
      searchId="capture.local-only"
      config={{
        type: "toggle",
        variant: "card",
        icon: "lock",
        label: _t("capture.localOnly"),
        desc: _t("capture.localOnlyDescription"),
        get: () => privacy!.localOnly,
        set: (v) => void applyLocalOnly(v),
      }}
    />

    <CustomEntry
      searchId="capture.sensitive-patterns"
      config={{
        type: "custom",
        variant: "column",
        icon: "filter",
        label: _t("capture.sensitivePatternsLabel"),
        desc: _t("capture.sensitiveContentDescription"),
      }}
    >
      <textarea
        class="entry-textarea"
        bind:value={patternsText}
        placeholder={_t("capture.sensitivePatternsPlaceholder")}
        spellcheck="false"
        rows="6"></textarea>
      <div class="entry-actions">
        <button
          type="button"
          class="settings-action-btn"
          disabled={patternsSaving}
          onclick={savePatterns}
        >
          {_t("actions.save")}
        </button>
      </div>
    </CustomEntry>

    <CustomEntry
      searchId="capture.auto-clear-clipboard"
      config={{
        type: "custom",
        variant: "column",
        icon: "clock",
        label: _t("capture.autoClearClipboardLabel"),
        desc: _t("capture.autoClearClipboardDesc"),
      }}
    >
      <CustomSelect
        value={String(privacy.autoClearClipboardMinutes)}
        options={autoClearOptions}
        ariaLabel={_t("capture.autoClearClipboardLabel")}
        disabled={autoClearSaving || nonWindowsDesktop || !isTauriRuntime()}
        onchange={(value) => void saveAutoClearClipboard(value)}
      />
      {#if nonWindowsDesktop}
        <p class="settings-platform-note">{_t("capture.autoClearUnsupportedNote")}</p>
      {/if}
    </CustomEntry>
  {/if}
</div>

{#if feedback.message}
  <div class:success={feedback.success} class="settings-feedback">{feedback.message}</div>
{/if}

<style>
  header p {
    max-width: 570px;
  }

  .pause-controls {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .pause-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .pause-state {
    min-width: 0;
    color: var(--text-muted);
    font-size: var(--settings-control-size, var(--font-size-secondary, 11px));
    overflow-wrap: anywhere;
  }

  .pause-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .skip-next-button.active {
    border-color: var(--warning-color);
    color: var(--warning-text);
    background: color-mix(in srgb, var(--warning-color) 12%, transparent);
  }
</style>
