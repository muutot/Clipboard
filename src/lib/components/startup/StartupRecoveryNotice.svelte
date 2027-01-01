<script lang="ts">
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import {
    startupBackupGenerationKey,
    startupRecoveryCauseKey,
    type StartupDirectory,
    type StartupStatus,
  } from "#lib/services/startup-status.ts";
  import { trapTabFocus } from "#lib/utils/keyboard/focus.ts";
  import { onMount } from "svelte";

  interface Props {
    status: StartupStatus;
    ondismiss: () => void;
    onopen: (target: StartupDirectory) => Promise<boolean>;
  }

  let { status, ondismiss, onopen }: Props = $props();

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  let panelEl = $state<HTMLElement | null>(null);
  let busy = $state<StartupDirectory | null>(null);
  let actionError = $state(false);

  const recovery = $derived(status.recovery);
  const isSchemaReset = $derived(status.state === "schema-reset");
  const cause = $derived(recovery?.cause ?? (isSchemaReset ? "schema-reset" : "database-corrupt"));
  const restoredFrom = $derived(recovery?.restoredFrom ?? null);
  const generationKey = $derived(startupBackupGenerationKey(recovery?.backupGeneration ?? null));
  const oldDatabasePath = $derived(recovery?.oldDatabasePath ?? null);
  const quarantinedSearchIndex = $derived(recovery?.quarantinedSearchIndex ?? null);
  const databasePath = $derived(status.paths.databasePath);

  onMount(() => {
    panelEl?.querySelector<HTMLButtonElement>("[data-autofocus]")?.focus();
  });

  async function openFolder(target: StartupDirectory) {
    if (busy) return;
    busy = target;
    actionError = false;
    const opened = await onopen(target);
    busy = null;
    if (!opened) actionError = true;
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === "Tab") {
      trapTabFocus(panelEl, event);
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      ondismiss();
    }
  }
</script>

<div class="startup-recovery-backdrop" aria-hidden="true"></div>
<div
  class="startup-recovery-panel"
  role="dialog"
  aria-modal="true"
  aria-labelledby="startup-recovery-title"
  bind:this={panelEl}
  onkeydowncapture={handleKeydown}
>
  <header class="startup-recovery-header">
    <span class="startup-recovery-icon">
      <AppIcon name={isSchemaReset ? "restore" : "info"} size={20} mono />
    </span>
    <div class="startup-recovery-heading">
      <span class="startup-eyebrow">{_t("startup.recoveryEyebrow")}</span>
      <h2 id="startup-recovery-title">
        {_t(isSchemaReset ? "startup.schemaResetTitle" : "startup.recoveryTitle")}
      </h2>
    </div>
  </header>

  <div class="startup-recovery-body">
    <p class="startup-recovery-cause">{_t(startupRecoveryCauseKey(cause))}</p>

    <dl class="startup-details">
      {#if restoredFrom}
        <div class="startup-detail-row">
          <dt>{_t("startup.restoredFromLabel")}</dt>
          <dd>
            <code>{restoredFrom}</code>
            {#if generationKey}
              <span class="startup-badge">{_t(generationKey)}</span>
            {/if}
          </dd>
        </div>
      {/if}
      {#if oldDatabasePath}
        <div class="startup-detail-row">
          <dt>{_t("startup.oldDatabaseLabel")}</dt>
          <dd><code>{oldDatabasePath}</code></dd>
        </div>
      {:else if cause === "database-missing"}
        <div class="startup-detail-row">
          <dt>{_t("startup.oldDatabaseLabel")}</dt>
          <dd class="startup-muted">{_t("startup.oldDatabaseMissing")}</dd>
        </div>
      {/if}
      {#if quarantinedSearchIndex}
        <div class="startup-detail-row">
          <dt>{_t("startup.searchIndexLabel")}</dt>
          <dd><code>{quarantinedSearchIndex}</code></dd>
        </div>
      {/if}
      {#if isSchemaReset && databasePath}
        <div class="startup-detail-row">
          <dt>{_t("startup.databasePathLabel")}</dt>
          <dd><code>{databasePath}</code></dd>
        </div>
      {/if}
    </dl>

    <p class="startup-impact">
      {_t(isSchemaReset ? "startup.impactSchemaReset" : "startup.impactRecovered")}
    </p>
  </div>

  <footer class="startup-recovery-footer">
    {#if actionError}
      <p class="startup-feedback" role="status" aria-live="polite">
        {_t("startup.folderOpenFailed")}
      </p>
    {/if}
    <div class="startup-actions">
      <button
        type="button"
        class="startup-btn"
        disabled={busy !== null}
        onclick={() => void openFolder("data")}
      >
        {_t("startup.openDataFolder")}
      </button>
      {#if oldDatabasePath}
        <button
          type="button"
          class="startup-btn"
          disabled={busy !== null}
          onclick={() => void openFolder("quarantine")}
        >
          {_t("startup.openQuarantineFolder")}
        </button>
      {/if}
      <button type="button" class="startup-btn primary" data-autofocus onclick={ondismiss}>
        {_t("startup.dismiss")}
      </button>
    </div>
  </footer>
</div>

<style>
  .startup-recovery-backdrop {
    position: fixed;
    z-index: 400;
    inset: 0;
    background: var(--modal-scrim);
    backdrop-filter: var(--modal-scrim-filter);
  }

  .startup-recovery-panel {
    position: fixed;
    z-index: 401;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    display: flex;
    flex-direction: column;
    width: min(540px, calc(100vw - 32px));
    max-height: min(640px, calc(100vh - 32px));
    overflow: hidden;
    border: 1px solid var(--border-color);
    border-radius: 12px;
    color: var(--text-primary);
    background: var(--surface-bg);
    box-shadow: var(--shadow-float);
    animation: startup-recovery-in 160ms ease-out;
  }

  @keyframes startup-recovery-in {
    from {
      opacity: 0;
      transform: translate(-50%, calc(-50% + 6px));
    }
    to {
      opacity: 1;
      transform: translate(-50%, -50%);
    }
  }

  .startup-recovery-header {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 18px 20px 0;
  }

  .startup-recovery-icon {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    justify-content: center;
    width: 38px;
    height: 38px;
    border-radius: 9px;
    color: var(--selection-color);
    background: color-mix(in srgb, var(--selection-color) 13%, transparent);
  }

  .startup-recovery-heading {
    min-width: 0;
  }

  .startup-eyebrow {
    color: var(--text-muted);
    font-size: var(--font-size-tiny);
    letter-spacing: 0.08em;
    text-transform: uppercase;
  }

  .startup-recovery-heading h2 {
    margin: 4px 0 0;
    font-size: 15px;
    font-weight: 600;
    line-height: 1.35;
  }

  .startup-recovery-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px 20px 16px;
  }

  .startup-recovery-cause {
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--font-size-small);
    line-height: 1.6;
  }

  .startup-details {
    display: flex;
    flex-direction: column;
    gap: 9px;
    margin: 14px 0 0;
    padding: 0;
  }

  .startup-detail-row {
    display: grid;
    grid-template-columns: minmax(96px, 132px) minmax(0, 1fr);
    gap: 10px;
    align-items: start;
  }

  .startup-detail-row dt {
    color: var(--text-muted);
    font-size: var(--font-size-secondary);
    line-height: 1.55;
  }

  .startup-detail-row dd {
    min-width: 0;
    margin: 0;
    color: var(--text-primary);
    font-size: var(--font-size-secondary);
    line-height: 1.55;
  }

  .startup-detail-row code {
    display: inline-block;
    max-width: 100%;
    overflow-wrap: anywhere;
    color: var(--text-primary);
    font-family: ui-monospace, SFMono-Regular, Consolas, "Liberation Mono", monospace;
    font-size: var(--font-size-secondary);
    user-select: text;
  }

  .startup-muted {
    color: var(--text-muted) !important;
  }

  .startup-badge {
    display: inline-block;
    margin-left: 6px;
    padding: 1px 6px;
    border: 1px solid color-mix(in srgb, var(--selection-color) 30%, transparent);
    border-radius: 5px;
    color: var(--text-secondary);
    background: color-mix(in srgb, var(--selection-color) 8%, transparent);
    font-size: var(--font-size-tiny);
    white-space: nowrap;
  }

  .startup-impact {
    margin: 14px 0 0;
    padding: 9px 11px;
    border: 1px solid color-mix(in srgb, var(--warning-color) 26%, transparent);
    border-radius: 7px;
    color: var(--text-primary);
    background: color-mix(in srgb, var(--warning-color) 9%, transparent);
    font-size: var(--font-size-secondary);
    line-height: 1.55;
  }

  .startup-recovery-footer {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 20px;
    border-top: 1px solid var(--border-subtle);
    background: var(--statusbar-bg);
  }

  .startup-feedback {
    margin: 0;
    color: var(--danger-text);
    font-size: var(--font-size-secondary);
    line-height: 1.5;
  }

  .startup-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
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
