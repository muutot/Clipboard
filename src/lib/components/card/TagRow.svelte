<script lang="ts">
  import type { TagInfo } from "#lib/services/clipboard.ts";
  import { messages, resolvePath } from "#lib/i18n/index.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  interface Props {
    tag: TagInfo;
    busy?: boolean;
    confirmDelete: boolean;
    colorPopoverOpen: boolean;
    ontoggleColorPopover: (name: string, event: MouseEvent) => void;
    oncommitRename: (tag: TagInfo, value: string) => void | Promise<void>;
    oncommitDelete: (tag: TagInfo) => void | Promise<void>;
    onreset: () => void;
  }

  let {
    tag,
    busy = false,
    confirmDelete,
    colorPopoverOpen,
    ontoggleColorPopover,
    oncommitRename,
    oncommitDelete,
    onreset,
  }: Props = $props();
</script>

<section class="setting-card tag-row" aria-busy={busy}>
  <button
    type="button"
    disabled={busy}
    class="tag-color-trigger"
    style={tag.color ? `--tag-accent: ${tag.color}` : undefined}
    aria-haspopup="dialog"
    aria-expanded={colorPopoverOpen}
    aria-label={_t("tags.color")}
    title={_t("tags.color")}
    onclick={(e) => ontoggleColorPopover(tag.name, e)}
  ></button>
  <input
    class="tag-name-input"
    disabled={busy}
    value={tag.name}
    aria-label={_t("tags.renamePlaceholder")}
    onblur={(e) => {
      const input = e.currentTarget as HTMLInputElement;
      void oncommitRename(tag, input.value);
      // The one-way `value` binding never rewrites an unchanged expression,
      // so a canceled or failed rename would otherwise leave the stale draft
      // in the DOM and commit it on the next blur. Restore it explicitly;
      // after a successful rename this row is re-keyed and destroyed anyway.
      input.value = tag.name;
    }}
    onkeydown={(e) => {
      if (e.key === "Enter") {
        (e.currentTarget as HTMLInputElement).blur();
      } else if (e.key === "Escape") {
        // Cancel the draft before reset so the following blur is a no-op.
        // Keep the cancel keystroke inside the row so a host window's Escape
        // handler (e.g. the settings shell) does not also close.
        e.stopPropagation();
        (e.currentTarget as HTMLInputElement).value = tag.name;
        onreset();
      }
    }}
  />
  <span class="tag-sep" aria-hidden="true"></span>
  <span class="tag-count">{_t("tags.count", { count: tag.count })}</span>
  <button
    type="button"
    class="tag-delete"
    disabled={busy}
    class:confirm={confirmDelete}
    onclick={() => oncommitDelete(tag)}
  >
    {confirmDelete ? _t("tags.deleteConfirm") : _t("tags.delete")}
  </button>
</section>

<style>
  .tag-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .tag-color-trigger {
    flex-shrink: 0;
    width: 16px;
    height: 16px;
    padding: 0;
    border: 1px solid var(--border-color);
    border-radius: 50%;
    background: color-mix(in srgb, var(--tag-accent) 45%, var(--surface-bg));
    cursor: pointer;
  }

  .tag-color-trigger:hover {
    box-shadow: 0 0 0 2px var(--hover-bg);
  }

  .tag-color-trigger[aria-expanded="true"] {
    outline: 2px solid var(--text-faint);
    outline-offset: 1px;
  }

  .tag-name-input {
    flex: 1;
    min-width: 0;
    padding: 4px 8px;
    border: 1px solid transparent;
    border-radius: 6px;
    color: var(--text-primary);
    background: transparent;
    font-size: var(--font-size-cardTitle);
    font-weight: 600;
  }

  .tag-sep {
    flex-shrink: 0;
    width: 1px;
    height: 14px;
    background: var(--border-subtle);
  }

  .tag-name-input:hover {
    border-color: var(--border-color);
  }

  .tag-name-input:focus {
    outline: none;
    border-color: var(--text-faint);
    background: var(--input-bg, var(--surface-bg));
  }

  .tag-count {
    flex-shrink: 0;
    font-size: var(--font-size-secondary);
    color: var(--text-faint);
    white-space: nowrap;
  }

  .tag-delete {
    flex-shrink: 0;
    padding: 5px 10px;
    border: 1px solid var(--border-color);
    border-radius: 6px;
    color: var(--text-secondary);
    background: transparent;
    font-size: var(--font-size-small);
    cursor: pointer;
  }

  .tag-delete:hover {
    color: var(--danger-text);
    border-color: var(--danger-color);
  }

  .tag-delete.confirm {
    color: var(--danger-text);
    border-color: var(--danger-color);
  }
</style>
