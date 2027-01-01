<script lang="ts">
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import {
    startupFailureReasonKey,
    type StartupDirectory,
    type StartupRestartResult,
    type StartupStatus,
  } from "#lib/services/startup-status.ts";
  import { onMount } from "svelte";

  interface Props {
    status: StartupStatus;
    onopen: (target: StartupDirectory) => Promise<boolean>;
    onretry: () => Promise<StartupRestartResult>;
    onexit: () => Promise<boolean>;
  }

  let { status, onopen, onretry, onexit }: Props = $props();

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  let cardEl = $state<HTMLElement | null>(null);
  let busy = $state<"retry" | "exit" | StartupDirectory | null>(null);
  let feedback = $state<"blocked" | "failed" | "folder" | null>(null);

  const reason = $derived(status.failure?.reason ?? "unknown");
  const paths = $derived(status.paths);
  const feedbackText = $derived(
    feedback === "blocked"
      ? _t("app.restartBlockedInDev")
      : feedback === "folder"
        ? _t("startup.folderOpenFailed")
        : feedback === "failed"
          ? _t("startup.actionFailed")
          : "",
  );

  onMount(() => {
    cardEl?.querySelector<HTMLButtonElement>("[data-autofocus]")?.focus();
  });

  async function openFolder(target: StartupDirectory) {
    if (busy) return;
    busy = target;
    feedback = null;
    const opened = await onopen(target);
    busy = null;
    if (!opened) feedback = "folder";
  }

  async function retry() {
    if (busy) return;
    busy = "retry";
    feedback = null;
    const result = await onretry();
    busy = null;
    if (result === "blocked") feedback = "blocked";
    else if (result === "failed") feedback = "failed";
  }

  async function exit() {
    if (busy) return;
    busy = "exit";
    feedback = null;
    const closed = await onexit();
    busy = null;
    if (!closed) feedback = "failed";
  }
</script>

<div class="startup-failure-shell">
  <main class="startup-failure-card" aria-labelledby="startup-failure-title" bind:this={cardEl}>
    <header class="startup-failure-header">
      <span class="startup-failure-icon">
        <AppIcon name="info" size={22} mono />
      </span>
      <div class="startup-failure-heading">
        <span class="startup-eyebrow">{_t("startup.failureEyebrow")}</span>
        <h1 id="startup-failure-title">{_t("startup.failureTitle")}</h1>
      </div>
    </header>

    <p class="startup-failure-reason">{_t(startupFailureReasonKey(reason))}</p>

    <dl class="startup-failure-paths">
      {#if paths.databasePath}
        <div class="startup-failure-path-row">
          <dt>{_t("startup.databasePathLabel")}</dt>
          <dd><code>{paths.databasePath}</code></dd>
        </div>
      {/if}
      {#if paths.dataDirectory}
        <div class="startup-failure-path-row">
          <dt>{_t("startup.dataFolderLabel")}</dt>
          <dd><code>{paths.dataDirectory}</code></dd>
        </div>
      {/if}
      {#if paths.logsDirectory}
        <div class="startup-failure-path-row">
          <dt>{_t("startup.logsFolderLabel")}</dt>
          <dd><code>{paths.logsDirectory}</code></dd>
        </div>
      {/if}
    </dl>

    <p class="startup-failure-hint">{_t("startup.failureLogHint")}</p>

    {#if feedback}
      <p class="startup-failure-feedback" role="status" aria-live="polite">{feedbackText}</p>
    {/if}

    <div class="startup-failure-actions">
      <button
        type="button"
        class="startup-btn"
        disabled={busy !== null || !paths.dataDirectory}
        onclick={() => void openFolder("data")}
      >
        {_t("startup.openDataFolder")}
      </button>
      <button
        type="button"
        class="startup-btn"
        disabled={busy !== null || !paths.quarantineDirectory}
        onclick={() => void openFolder("quarantine")}
      >
        {_t("startup.openQuarantineFolder")}
      </button>
      <button
        type="button"
        class="startup-btn"
        disabled={busy !== null || !paths.logsDirectory}
        onclick={() => void openFolder("logs")}
      >
        {_t("startup.openLogsFolder")}
      </button>
      <button
        type="button"
        class="startup-btn"
        disabled={busy !== null}
        onclick={() => void exit()}
      >
        {_t("startup.exit")}
      </button>
      <button
        type="button"
        class="startup-btn primary"
        data-autofocus
        disabled={busy !== null}
        onclick={() => void retry()}
      >
        {busy === "retry" ? _t("startup.restarting") : _t("startup.retry")}
      </button>
    </div>
  </main>
</div>

<style>
  .startup-failure-shell {
    display: grid;
    place-items: center;
    width: 100%;
    min-width: 320px;
    height: 100vh;
    min-height: 480px;
    padding: 24px;
    overflow: auto;
    border: 1px solid var(--border-color);
    color: var(--text-primary);
    background: color-mix(in srgb, var(--bg-app) var(--window-opacity-shell, 98.5%), transparent);
  }

  .startup-failure-card {
    width: min(620px, 100%);
    padding: 22px 24px 20px;
    border: 1px solid var(--border-color);
    border-radius: 12px;
    color: var(--text-primary);
    background: var(--surface-bg);
    box-shadow: var(--shadow-float);
  }

  .startup-failure-header {
    display: flex;
    align-items: flex-start;
    gap: 13px;
  }

  .startup-failure-icon {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    justify-content: center;
    width: 42px;
    height: 42px;
    border-radius: 10px;
    color: var(--danger-text);
    background: color-mix(in srgb, var(--danger-color) 12%, transparent);
  }

  .startup-failure-heading {
    min-width: 0;
  }

  .startup-eyebrow {
    color: var(--text-muted);
    font-size: var(--font-size-tiny);
    letter-spacing: 0.08em;
    text-transform: uppercase;
  }

  .startup-failure-heading h1 {
    margin: 4px 0 0;
    font-size: 17px;
    font-weight: 600;
    line-height: 1.35;
  }

  .startup-failure-reason {
    margin: 14px 0 0;
    color: var(--text-secondary);
    font-size: var(--font-size-small);
    line-height: 1.65;
  }

  .startup-failure-paths {
    display: flex;
    flex-direction: column;
    gap: 9px;
    margin: 16px 0 0;
    padding: 12px 13px;
    border: 1px solid var(--border-subtle);
    border-radius: 8px;
    background: var(--input-bg);
  }

  .startup-failure-path-row {
    display: grid;
    grid-template-columns: minmax(92px, 128px) minmax(0, 1fr);
    gap: 10px;
    align-items: start;
  }

  .startup-failure-path-row dt {
    color: var(--text-muted);
    font-size: var(--font-size-secondary);
    line-height: 1.55;
  }

  .startup-failure-path-row dd {
    min-width: 0;
    margin: 0;
  }

  .startup-failure-path-row code {
    display: inline-block;
    max-width: 100%;
    overflow-wrap: anywhere;
    color: var(--text-primary);
    font-family: ui-monospace, SFMono-Regular, Consolas, "Liberation Mono", monospace;
    font-size: var(--font-size-secondary);
    user-select: text;
  }

  .startup-failure-hint {
    margin: 12px 0 0;
    color: var(--text-muted);
    font-size: var(--font-size-secondary);
    line-height: 1.55;
  }

  .startup-failure-feedback {
    margin: 12px 0 0;
    padding: 8px 10px;
    border: 1px solid color-mix(in srgb, var(--danger-color) 26%, transparent);
    border-radius: 7px;
    color: var(--danger-text);
    background: color-mix(in srgb, var(--danger-color) 8%, transparent);
    font-size: var(--font-size-secondary);
    line-height: 1.5;
  }

  .startup-failure-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 18px;
  }

  .startup-btn {
    height: 30px;
    box-sizing: border-box;
    padding: 5px 14px;
    border: 1px solid var(--border-color);
    border-radius: 6px;
    color: var(--text-secondary);
    background: var(--hover-bg);
    font: inherit;
    font-size: var(--font-size-secondary);
    white-space: nowrap;
    cursor: pointer;
    transition:
      background 100ms ease,
      color 100ms ease;
  }

  .startup-btn:hover {
    color: var(--text-primary);
  }

  .startup-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .startup-btn.primary {
    border-color: var(--selection-solid);
    color: #ffffff;
    background: var(--selection-solid);
  }

  .startup-btn.primary:hover {
    border-color: var(--selection-solid-hover);
    color: #ffffff;
    background: var(--selection-solid-hover);
  }
</style>
