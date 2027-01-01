<script lang="ts">
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import {
    captureNoticeMessageKey,
    captureNoticeTone,
    type CaptureNoticeReason,
    type SensitiveContentKind,
  } from "#lib/services/capture-notice.ts";

  interface Props {
    reason: CaptureNoticeReason;
    sensitiveKind?: SensitiveContentKind;
    onsettings: () => void;
    onclose: () => void;
  }

  let { reason, sensitiveKind, onsettings, onclose }: Props = $props();

  const _t = (path: string) => resolvePath($messages, path);
  const tone = $derived(captureNoticeTone(reason));
</script>

<div class="capture-notice" class:error={tone === "error"}>
  <AppIcon name="info" size={14} mono />
  <span class="capture-notice-message" role="status" aria-live="polite">
    {_t(captureNoticeMessageKey(reason, sensitiveKind))}
  </span>
  <button type="button" class="capture-notice-action" onclick={onsettings}>
    <AppIcon name="settings" size={13} mono />
    <span>{_t("captureNotice.openSettings")}</span>
  </button>
  <button
    type="button"
    class="capture-notice-close"
    onclick={onclose}
    aria-label={_t("captureNotice.dismiss")}
    title={_t("captureNotice.dismiss")}
  >
    <AppIcon name="x" size={13} strokeWidth={2.5} mono />
  </button>
</div>

<style>
  .capture-notice {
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

  .capture-notice.error {
    border-color: color-mix(in srgb, var(--danger-color) 28%, transparent);
    color: var(--danger-text);
    background: color-mix(in srgb, var(--danger-color) 9%, transparent);
  }

  .capture-notice-message {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .capture-notice-action,
  .capture-notice-close {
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

  .capture-notice-action {
    gap: 5px;
    padding: 2px 8px;
  }

  .capture-notice-close {
    padding: 3px 6px;
  }

  .capture-notice-action:hover,
  .capture-notice-close:hover {
    background: color-mix(in srgb, currentColor 12%, transparent);
  }
</style>
