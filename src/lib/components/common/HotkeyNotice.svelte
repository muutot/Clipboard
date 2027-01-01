<script lang="ts">
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import {
    hotkeyRegistrationMessage,
    type HotkeyRegistrationFailure,
  } from "#lib/services/hotkey-notice.ts";

  interface Props {
    failures: HotkeyRegistrationFailure[];
    onsettings: () => void;
    onclose: () => void;
  }

  let { failures, onsettings, onclose }: Props = $props();

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);
</script>

<div class="hotkey-notice">
  <AppIcon name="keyboard" size={14} mono />
  <div class="hotkey-notice-messages" role="status" aria-live="polite">
    {#each failures as failure (failure.action)}
      <span class="hotkey-notice-message">{hotkeyRegistrationMessage(failure, _t)}</span>
    {/each}
  </div>
  <button type="button" class="hotkey-notice-action" onclick={onsettings}>
    <AppIcon name="settings" size={13} mono />
    <span>{_t("hotkeyNotice.openSettings")}</span>
  </button>
  <button
    type="button"
    class="hotkey-notice-close"
    onclick={onclose}
    aria-label={_t("hotkeyNotice.dismiss")}
    title={_t("hotkeyNotice.dismiss")}
  >
    <AppIcon name="x" size={13} strokeWidth={2.5} mono />
  </button>
</div>

<style>
  .hotkey-notice {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    padding: 6px 14px;
    border-top: 1px solid color-mix(in srgb, var(--warning-color) 28%, transparent);
    border-bottom: 1px solid color-mix(in srgb, var(--warning-color) 28%, transparent);
    color: var(--warning-text);
    background: color-mix(in srgb, var(--warning-color) 9%, transparent);
    font-size: var(--font-size-small);
  }

  .hotkey-notice-messages {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .hotkey-notice-message {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .hotkey-notice-action,
  .hotkey-notice-close {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    justify-content: center;
    border: 1px solid color-mix(in srgb, currentColor 28%, transparent);
    border-radius: 6px;
    color: inherit;
    background: transparent;
    cursor: pointer;
    font-size: var(--font-size-small);
    transition: background 100ms ease;
  }

  .hotkey-notice-action {
    gap: 5px;
    padding: 2px 8px;
  }

  .hotkey-notice-close {
    padding: 3px 6px;
  }

  .hotkey-notice-action:hover,
  .hotkey-notice-close:hover {
    background: color-mix(in srgb, currentColor 12%, transparent);
  }
</style>
