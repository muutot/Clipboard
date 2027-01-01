<script lang="ts">
  import { tick } from "svelte";
  import type { IconName } from "#lib/types/clipboard.ts";
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  export interface ContextMenuItem {
    id: string;
    label: string;
    icon: IconName;
    destructive?: boolean;
    disabled?: boolean;
    children?: ContextMenuItem[];
  }

  interface Props {
    x: number;
    y: number;
    items: ContextMenuItem[];
    onclose: () => void;
    onaction: (id: string) => void;
  }

  let { x, y, items, onclose, onaction }: Props = $props();

  let menuEl = $state<HTMLDivElement>();
  let posX = $state(0);
  let posY = $state(0);
  let positioned = $state(false);

  // Path of the currently expanded submenu chain, e.g. "transform/more".
  // Keeping the ancestor prefix open lets arbitrarily deep submenus (such as
  // the transform menu's "More" group) nest and close independently.
  let activeSub = $state<string | null>(null);
  let subOpenLeft = $state(false);

  function adjustPosition(width: number, height: number) {
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    posX = Math.max(8, Math.min(x, vw - width - 8));
    posY = Math.max(8, Math.min(y, vh - height - 8));
    positioned = true;
  }

  $effect(() => {
    if (menuEl) {
      const rect = menuEl.getBoundingClientRect();
      adjustPosition(rect.width, rect.height);
    }
  });

  function submenuDepth(list: ContextMenuItem[], depth = 0): number {
    let deepest = depth;
    for (const item of list) {
      if (item.children?.length) {
        deepest = Math.max(deepest, submenuDepth(item.children, depth + 1));
      }
    }
    return deepest;
  }

  function openSub(path: string) {
    if (activeSub === path) return;
    const menuRect = menuEl?.getBoundingClientRect();
    if (menuRect) {
      const needed = 8 + 188 * Math.max(1, submenuDepth(items));
      const spaceRight = window.innerWidth - menuRect.right;
      const spaceLeft = menuRect.left;
      subOpenLeft = spaceRight < needed && spaceLeft > spaceRight;
    }
    activeSub = path;
  }

  function closeSub(path: string, parentPath: string) {
    if (activeSub === path || activeSub?.startsWith(`${path}/`)) {
      activeSub = parentPath || null;
    }
  }

  function isSubOpen(path: string): boolean {
    return activeSub === path || Boolean(activeSub?.startsWith(`${path}/`));
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopImmediatePropagation();
      onclose();
    }
  }

  // Keyboard support for submenu parents (they are plain divs, not buttons):
  // Enter/Space/ArrowRight expand the submenu, ArrowLeft collapses it.
  // (Escape intentionally keeps closing the entire context menu.)
  function focusFirstSubItem(element: HTMLElement | null) {
    void tick().then(() => {
      const first = element?.querySelector<HTMLElement>(".submenu .menu-item:not([disabled])");
      first?.focus();
    });
  }

  function handleParentKeydown(
    e: KeyboardEvent,
    path: string,
    parentPath: string,
    element: HTMLElement | null,
  ) {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      openSub(path);
      focusFirstSubItem(element);
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      openSub(path);
      focusFirstSubItem(element);
    } else if (e.key === "ArrowLeft") {
      closeSub(path, parentPath);
    }
  }

  function handleClickOutside(e: MouseEvent) {
    if (menuEl && !menuEl.contains(e.target as Node)) {
      onclose();
    }
  }
</script>

<svelte:window onkeydowncapture={handleKeydown} onclick={handleClickOutside} />

{#snippet renderItems(list: ContextMenuItem[], parentPath: string)}
  {#each list as item (item.id)}
    {@const path = parentPath ? `${parentPath}/${item.id}` : item.id}
    {#if item.children?.length}
      <div
        class="menu-item menu-item-parent"
        class:destructive={item.destructive}
        role="menuitem"
        tabindex="0"
        aria-haspopup="menu"
        aria-expanded={isSubOpen(path)}
        onmouseenter={() => openSub(path)}
        onmouseleave={() => closeSub(path, parentPath)}
        onkeydown={(e) => handleParentKeydown(e, path, parentPath, e.currentTarget)}
      >
        <span class="menu-icon"><AppIcon name={item.icon} size={15} /></span>
        <span class="menu-label">{item.label}</span>
        <span class="menu-chevron"><AppIcon name="chevron-right" size={13} /></span>
        {#if isSubOpen(path)}
          <div class="submenu" class:open-left={subOpenLeft} role="menu">
            {@render renderItems(item.children, path)}
          </div>
        {/if}
      </div>
    {:else}
      <button
        type="button"
        class="menu-item"
        class:destructive={item.destructive}
        role="menuitem"
        disabled={item.disabled}
        onmouseenter={() => {
          if (activeSub !== (parentPath || null)) activeSub = parentPath || null;
        }}
        onclick={() => {
          onaction(item.id);
          onclose();
        }}
      >
        <span class="menu-icon"><AppIcon name={item.icon} size={15} /></span>
        <span class="menu-label">{item.label}</span>
      </button>
    {/if}
  {/each}
{/snippet}

<div
  class="context-menu"
  bind:this={menuEl}
  style:left="{positioned ? posX : x}px"
  style:top="{positioned ? posY : y}px"
  role="menu"
  aria-label={_t("actions.contextMenu")}
>
  {@render renderItems(items, "")}
</div>

<style>
  .context-menu {
    position: fixed;
    z-index: 9999;
    min-width: 160px;
    background: var(--surface-bg);
    border: 1px solid var(--border-color);
    border-radius: 8px;
    padding: 4px;
    box-shadow: var(--shadow-float);
    backdrop-filter: blur(12px);
  }

  .menu-item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 7px 10px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text-primary);
    font-size: 12.5px;
    cursor: pointer;
    text-align: left;
    transition: background 80ms ease;
  }

  .menu-item-parent {
    position: relative;
    box-sizing: border-box;
  }

  .menu-item-parent::after {
    content: "";
    position: absolute;
    top: 0;
    bottom: 0;
    left: 100%;
    width: 10px;
  }

  .menu-item:hover {
    background: var(--hover-bg);
  }

  .menu-item:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .menu-item:disabled:hover {
    background: transparent;
  }

  .menu-item.destructive {
    color: var(--danger-text);
  }

  .menu-item.destructive:hover {
    background: color-mix(in srgb, var(--danger-color) 12%, transparent);
  }

  .menu-icon {
    display: inline-flex;
    align-items: center;
    width: 18px;
    flex-shrink: 0;
  }

  .menu-label {
    flex: 1;
  }

  .menu-chevron {
    display: inline-flex;
    align-items: center;
    color: var(--text-muted);
  }

  .submenu {
    position: absolute;
    top: 0;
    left: calc(100% + 8px);
    z-index: 10000;
    min-width: 180px;
    background: var(--surface-bg);
    border: 1px solid var(--border-color);
    border-radius: 8px;
    padding: 4px;
    box-shadow: var(--shadow-float);
    backdrop-filter: blur(12px);
  }

  .submenu.open-left {
    left: auto;
    right: calc(100% + 8px);
  }
</style>
