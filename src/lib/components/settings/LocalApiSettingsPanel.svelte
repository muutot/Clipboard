<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import EntryHeading from "#lib/components/settings/settings-entries/EntryHeading.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { writeClipboardText } from "#lib/services/clipboard.ts";
  import {
    getLocalApiSettings,
    resetLocalApiToken,
    setLocalApiEnabled,
    type LocalApiSettingsInfo,
  } from "#lib/services/local-api.ts";
  import { confirmDialog } from "#lib/services/ui/confirm.svelte.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  interface Props {
    onfeedback: (message: string, success: boolean) => void;
  }

  let { onfeedback }: Props = $props();

  let info = $state<LocalApiSettingsInfo | null>(null);
  let loading = $state(true);
  let toggling = $state(false);
  let copying = $state(false);
  let resetting = $state(false);
  let disposed = false;
  const resetConfirmation = new AbortController();

  onMount(() => {
    void loadSettings();
  });

  onDestroy(() => {
    disposed = true;
    resetConfirmation.abort();
  });

  function errorMessage(error: unknown): string {
    return error instanceof Error ? error.message : String(error);
  }

  async function loadSettings() {
    if (disposed) return;
    loading = true;
    try {
      const loaded = await getLocalApiSettings();
      if (disposed) return;
      info = loaded;
    } catch (error) {
      if (disposed) return;
      console.error("Unable to load Local API settings", error);
      info = null;
    } finally {
      if (!disposed) loading = false;
    }
  }

  async function toggleEnabled() {
    if (disposed || toggling || !info) return;
    const next = !info.enabled;
    toggling = true;
    try {
      const updated = await setLocalApiEnabled(next);
      if (disposed) return;
      info = updated;
      onfeedback(_t(next ? "localApi.enabledSaved" : "localApi.disabledSaved"), true);
    } catch (error) {
      if (disposed) return;
      console.error("Unable to update Local API", error);
      onfeedback(_t("localApi.toggleFailed", { error: errorMessage(error) }), false);
    } finally {
      if (!disposed) toggling = false;
    }
  }

  async function copyToken() {
    if (disposed || copying || !info) return;
    copying = true;
    try {
      await writeClipboardText(info.token);
      if (disposed) return;
      onfeedback(_t("localApi.tokenCopied"), true);
    } catch (error) {
      if (disposed) return;
      console.error("Unable to copy Local API token", error);
      onfeedback(_t("localApi.tokenCopyFailed", { error: errorMessage(error) }), false);
    } finally {
      if (!disposed) copying = false;
    }
  }

  async function resetToken() {
    if (disposed || resetting || !info) return;
    resetting = true;
    try {
      const confirmed = await confirmDialog(
        {
          title: _t("confirm.title"),
          message: _t("localApi.resetTokenConfirm"),
          confirmLabel: _t("localApi.resetToken"),
          danger: true,
        },
        resetConfirmation.signal,
      );
      if (disposed || !confirmed) return;
      const updated = await resetLocalApiToken();
      if (disposed) return;
      info = updated;
      onfeedback(_t("localApi.tokenReset"), true);
    } catch (error) {
      if (disposed) return;
      console.error("Unable to reset Local API token", error);
      onfeedback(_t("localApi.tokenResetFailed", { error: errorMessage(error) }), false);
    } finally {
      if (!disposed) resetting = false;
    }
  }
</script>

<div class="settings-scroll">
  {#if loading}
    <div class="settings-state">{_t("storage.readingConfig")}</div>
  {:else if !info}
    <div class="settings-state" role="status">
      <p>{_t("localApi.loadFailed")}</p>
      <button type="button" class="settings-action-btn" onclick={loadSettings}>
        {_t("storage.retryLoad")}
      </button>
    </div>
  {:else}
    <section class="setting-card toggle-card" data-settings-search-id="localApi.enabled">
      <EntryHeading
        icon="sliders"
        label={_t("localApi.enabledTitle")}
        desc={_t("localApi.enabledDescription")}
      />
      <div class="api-toggle-control">
        <span class="api-state" class:active={info.running}>
          {_t(info.running ? "localApi.running" : "localApi.stopped")}
        </span>
        <button
          type="button"
          class="toggle-switch"
          class:active={info.enabled}
          role="switch"
          aria-checked={info.enabled}
          aria-label={_t("localApi.enabledTitle")}
          disabled={toggling}
          onclick={toggleEnabled}
        >
          <span class="toggle-knob"></span>
        </button>
      </div>
    </section>

    <section class="setting-card" data-settings-search-id="localApi.endpoint">
      <EntryHeading
        icon="link"
        label={_t("localApi.endpointTitle")}
        desc={_t("localApi.endpointDescription")}
      />
      {#if info.running}
        <div class="api-value-row">
          <code class="api-endpoint">http://127.0.0.1:{info.port}</code>
        </div>
      {:else}
        <p class="api-inactive">{_t("localApi.notRunning")}</p>
      {/if}
    </section>

    <section class="setting-card" data-settings-search-id="localApi.token">
      <EntryHeading
        icon="lock"
        label={_t("localApi.tokenTitle")}
        desc={_t("localApi.tokenDescription")}
      />
      <div class="api-token-row">
        <input
          class="settings-text-input api-token-input"
          type="text"
          readonly
          value={info.token}
          aria-label={_t("localApi.tokenLabel")}
          spellcheck="false"
        />
        <div class="api-token-actions">
          <button type="button" class="settings-action-btn" disabled={copying} onclick={copyToken}>
            {_t(copying ? "localApi.copyingToken" : "localApi.copyToken")}
          </button>
          <button
            type="button"
            class="settings-action-btn"
            disabled={resetting}
            onclick={resetToken}
          >
            {_t(resetting ? "localApi.resettingToken" : "localApi.resetToken")}
          </button>
        </div>
      </div>
    </section>
  {/if}
</div>

<style>
  .api-toggle-control {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: 0 0 auto;
  }

  .api-state {
    color: var(--text-muted);
    font-size: var(--settings-control-size, var(--font-size-secondary, 11px));
  }

  .api-state.active {
    color: color-mix(in srgb, var(--success-color) 75%, white);
  }

  .api-value-row {
    display: flex;
    align-items: center;
    min-width: 0;
  }

  .api-endpoint {
    min-width: 0;
    padding: 6px 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--settings-control-radius);
    background: var(--input-bg);
    color: var(--text-primary);
    font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
    font-size: var(--settings-description-size);
    overflow-wrap: anywhere;
  }

  .api-inactive {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--settings-description-size);
  }

  .api-token-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .api-token-input {
    flex: 1 1 220px;
    min-width: 0;
    font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
    font-size: var(--settings-note-size, var(--font-size-tiny, 10px));
  }

  .api-token-actions {
    display: flex;
    align-items: center;
    flex: 0 0 auto;
    gap: 8px;
  }
</style>
