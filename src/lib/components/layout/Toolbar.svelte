<script lang="ts">
  import { tick } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { generalSettings } from "#lib/services/settings.ts";
  import { alignDropdownOptionText } from "#lib/utils/settings/dropdown.ts";
  import type { ClipboardFilter, IconName } from "#lib/types/clipboard.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  export interface ToolbarFilter {
    id: ClipboardFilter;
    label: string;
    icon: IconName;
  }

  export interface DateFilterOption {
    id: string;
    label: string;
  }

  export interface ToolbarRecordingStatus {
    label: string;
    title?: string;
    tone: "paused" | "skipNext";
  }

  interface Props {
    filters: ToolbarFilter[];
    activeFilter: ClipboardFilter;
    filterShortcutBindings: Record<string, string[]>;
    onselectfilter: (id: ClipboardFilter) => void;
    sourceApps: string[];
    sourceAppFilter: string;
    onsourceapp: (app: string) => void;
    dateFilter: string;
    dateFilterOptions: DateFilterOption[];
    ondatefilter: (id: string) => void;
    tags: string[];
    tagFilter: string | null;
    ontagfilter: (tag: string | null) => void;
    onsettings: () => void;
    onsavedsearches?: () => void;
    recordingStatus?: ToolbarRecordingStatus | null;
    onrecordingstatus?: () => void;
  }

  let {
    filters,
    activeFilter,
    filterShortcutBindings,
    onselectfilter,
    sourceApps,
    sourceAppFilter,
    onsourceapp,
    dateFilter,
    dateFilterOptions,
    ondatefilter,
    tags,
    tagFilter,
    ontagfilter,
    onsettings,
    onsavedsearches,
    recordingStatus = null,
    onrecordingstatus,
  }: Props = $props();

  let sourceAppDropdownOpen = $state(false);
  let sourceAppSearch = $state("");
  let dateDropdownOpen = $state(false);
  let tagDropdownOpen = $state(false);
  let tagSearch = $state("");
  let sourceAppDropdownEl: HTMLDivElement | undefined = $state();
  let dateDropdownEl: HTMLDivElement | undefined = $state();
  let tagDropdownEl: HTMLDivElement | undefined = $state();
  let sourceAppButtonEl: HTMLButtonElement | undefined = $state();
  let dateButtonEl: HTMLButtonElement | undefined = $state();
  let tagButtonEl: HTMLButtonElement | undefined = $state();

  const filteredSourceApps = $derived(
    sourceAppSearch
      ? sourceApps.filter((a) => a.toLowerCase().includes(sourceAppSearch.toLowerCase()))
      : sourceApps,
  );

  // Keep a filter that came from a saved search or a renamed registry entry
  // selectable even when the backend tag list no longer contains it.
  const tagOptions = $derived(tagFilter && !tags.includes(tagFilter) ? [tagFilter, ...tags] : tags);
  const filteredTags = $derived(
    tagSearch
      ? tagOptions.filter((tag) => tag.toLowerCase().includes(tagSearch.toLowerCase()))
      : tagOptions,
  );

  // Escape closes the open dropdown before the route's Escape chain can hide
  // the window, regardless of where focus sits (the route registers its window
  // keydown capture earlier in the template, and it does not stop the event, so
  // this capture handler always gets a turn; stopImmediatePropagation then
  // keeps hide-window and other route Escape actions out of the same press).
  // Focus returns to the toggle so keyboard flow stays in place.
  function closeOpenDropdownOnEscape(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    if (sourceAppDropdownOpen) {
      event.stopImmediatePropagation();
      event.preventDefault();
      sourceAppDropdownOpen = false;
      sourceAppButtonEl?.focus();
    } else if (dateDropdownOpen) {
      event.stopImmediatePropagation();
      event.preventDefault();
      dateDropdownOpen = false;
      dateButtonEl?.focus();
    } else if (tagDropdownOpen) {
      event.stopImmediatePropagation();
      event.preventDefault();
      tagDropdownOpen = false;
      tagButtonEl?.focus();
    }
  }

  function clearSourceAppFilter() {
    onsourceapp("");
    sourceAppDropdownOpen = false;
    sourceAppButtonEl?.focus();
  }

  function clearDateFilter() {
    ondatefilter("all");
    dateDropdownOpen = false;
    dateButtonEl?.focus();
  }

  function clearTagFilter() {
    ontagfilter(null);
    tagDropdownOpen = false;
    tagButtonEl?.focus();
  }

  $effect(() => {
    if (!sourceAppDropdownOpen) return;
    void filteredSourceApps;
    tick().then(() => {
      if (sourceAppDropdownEl) alignDropdownOptionText(sourceAppDropdownEl);
    });
  });

  $effect(() => {
    if (!dateDropdownOpen || !dateDropdownEl) return;
    const el = dateDropdownEl;
    tick().then(() => alignDropdownOptionText(el));
  });

  $effect(() => {
    if (!tagDropdownOpen || !tagDropdownEl) return;
    const el = tagDropdownEl;
    void filteredTags;
    tick().then(() => alignDropdownOptionText(el));
  });
</script>

<svelte:window onkeydowncapture={closeOpenDropdownOnEscape} />

<div
  class="toolbar"
  role="presentation"
  aria-label={_t("actions.dragWindow")}
  onmousedown={(e) => {
    if (e.target === e.currentTarget) void getCurrentWindow().startDragging();
  }}
>
  <div class="filters" role="tablist" aria-label={_t("filter.all")}>
    {#each filters as filter}
      <button
        type="button"
        role="tab"
        tabindex={activeFilter === filter.id ? 0 : -1}
        aria-selected={activeFilter === filter.id}
        class:active={activeFilter === filter.id}
        title={filterShortcutBindings[filter.id]?.[0]
          ? `${filter.label} (${filterShortcutBindings[filter.id]?.[0]})`
          : filter.label}
        onclick={() => onselectfilter(filter.id)}
      >
        {#if $generalSettings.groupDisplayMode !== "textOnly"}
          <AppIcon
            name={filter.icon}
            size={16}
            filled={filter.id === "favorite" && activeFilter === filter.id}
          />
        {/if}
        {#if $generalSettings.groupDisplayMode !== "iconOnly"}
          <span>{filter.label}</span>
        {/if}
      </button>
    {/each}
  </div>

  <div class="toolbar-right">
    {#if recordingStatus}
      <button
        type="button"
        class="recording-status"
        class:paused={recordingStatus.tone === "paused"}
        class:skip-next={recordingStatus.tone === "skipNext"}
        aria-label={recordingStatus.title ?? recordingStatus.label}
        title={recordingStatus.title ?? recordingStatus.label}
        onclick={onrecordingstatus}
      >
        <AppIcon name={recordingStatus.tone === "paused" ? "pause" : "filter"} size={14} />
        <span>{recordingStatus.label}</span>
      </button>
    {/if}
    <div class="filter-dropdowns">
      <!-- Source app filter -->
      <div class="filter-control">
        <div class="dropdown-wrapper">
          <button
            type="button"
            class="filter-dropdown-btn"
            class:active={sourceAppFilter !== ""}
            bind:this={sourceAppButtonEl}
            onclick={() => {
              sourceAppDropdownOpen = !sourceAppDropdownOpen;
              dateDropdownOpen = false;
              tagDropdownOpen = false;
            }}
            aria-label={_t("sourceApp.all")}
            aria-haspopup="menu"
            aria-expanded={sourceAppDropdownOpen}
            title={_t("sourceApp.all")}
          >
            {#if !sourceAppFilter}
              <AppIcon name="filter" size={15} />
            {/if}
            <span class="dropdown-label">{sourceAppFilter || _t("sourceApp.all")}</span>
            {#if !sourceAppFilter}
              <AppIcon name="chevron-down" size={12} strokeWidth={2.5} />
            {/if}
          </button>
          {#if sourceAppDropdownOpen}
            <div
              class="dropdown-popover popover-surface"
              role="menu"
              bind:this={sourceAppDropdownEl}
            >
              <div
                class="dropdown-backdrop"
                onclick={() => (sourceAppDropdownOpen = false)}
                aria-hidden="true"
              ></div>
              <div class="dropdown-search">
                <AppIcon name="search" size={13} />
                <input
                  type="text"
                  bind:value={sourceAppSearch}
                  placeholder={_t("sourceApp.placeholder")}
                  autocomplete="off"
                />
              </div>
              <div class="dropdown-items">
                <button
                  type="button"
                  role="menuitem"
                  class:selected={sourceAppFilter === ""}
                  onclick={() => {
                    onsourceapp("");
                    sourceAppDropdownOpen = false;
                  }}
                >
                  <span>{_t("sourceApp.all")}</span>
                </button>
                {#each filteredSourceApps as app}
                  <button
                    type="button"
                    role="menuitem"
                    class:selected={sourceAppFilter === app}
                    onclick={() => {
                      onsourceapp(app);
                      sourceAppDropdownOpen = false;
                    }}
                  >
                    <span>{app}</span>
                  </button>
                {/each}
              </div>
            </div>
          {/if}
        </div>
        {#if sourceAppFilter}
          <button
            type="button"
            class="filter-clear-btn"
            aria-label={_t("sourceApp.clear")}
            title={_t("sourceApp.clear")}
            onclick={clearSourceAppFilter}
          >
            <AppIcon name="x" size={12} strokeWidth={2.5} />
          </button>
        {/if}
      </div>

      <!-- Date filter -->
      <div class="filter-control">
        <div class="dropdown-wrapper">
          <button
            type="button"
            class="filter-dropdown-btn"
            class:active={dateFilter !== "all"}
            bind:this={dateButtonEl}
            onclick={() => {
              dateDropdownOpen = !dateDropdownOpen;
              sourceAppDropdownOpen = false;
              tagDropdownOpen = false;
            }}
            aria-label={_t("dateFilter.all")}
            aria-haspopup="menu"
            aria-expanded={dateDropdownOpen}
            title={_t("dateFilter.all")}
          >
            {#if dateFilter === "all"}
              <AppIcon name="calendar" size={15} />
            {/if}
            <span class="dropdown-label">
              {dateFilter === "all"
                ? _t("dateFilter.all")
                : (dateFilterOptions.find((o) => o.id === dateFilter)?.label ??
                  _t("dateFilter.all"))}
            </span>
            {#if dateFilter === "all"}
              <AppIcon name="chevron-down" size={12} strokeWidth={2.5} />
            {/if}
          </button>
          {#if dateDropdownOpen}
            <div class="dropdown-popover popover-surface" role="menu" bind:this={dateDropdownEl}>
              <div
                class="dropdown-backdrop"
                onclick={() => (dateDropdownOpen = false)}
                aria-hidden="true"
              ></div>
              {#each dateFilterOptions as option}
                <button
                  type="button"
                  role="menuitem"
                  class:selected={dateFilter === option.id}
                  onclick={() => {
                    ondatefilter(option.id);
                    dateDropdownOpen = false;
                  }}
                >
                  <span>{option.label}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
        {#if dateFilter !== "all"}
          <button
            type="button"
            class="filter-clear-btn"
            aria-label={_t("dateFilter.clear")}
            title={_t("dateFilter.clear")}
            onclick={clearDateFilter}
          >
            <AppIcon name="x" size={12} strokeWidth={2.5} />
          </button>
        {/if}
      </div>

      <!-- Tag filter -->
      <div class="filter-control">
        <div class="dropdown-wrapper">
          <button
            type="button"
            class="filter-dropdown-btn"
            class:active={tagFilter !== null}
            bind:this={tagButtonEl}
            onclick={() => {
              tagDropdownOpen = !tagDropdownOpen;
              sourceAppDropdownOpen = false;
              dateDropdownOpen = false;
            }}
            aria-label={tagFilter
              ? _t("tagFilter.active", { tag: tagFilter })
              : _t("tagFilter.all")}
            aria-haspopup="menu"
            aria-expanded={tagDropdownOpen}
            title={tagFilter ? _t("tagFilter.active", { tag: tagFilter }) : _t("tagFilter.all")}
          >
            {#if !tagFilter}
              <AppIcon name="tag" size={15} />
            {/if}
            <span class="dropdown-label">{tagFilter ?? _t("tagFilter.all")}</span>
            {#if !tagFilter}
              <AppIcon name="chevron-down" size={12} strokeWidth={2.5} />
            {/if}
          </button>
          {#if tagDropdownOpen}
            <div class="dropdown-popover popover-surface" role="menu" bind:this={tagDropdownEl}>
              <div
                class="dropdown-backdrop"
                onclick={() => (tagDropdownOpen = false)}
                aria-hidden="true"
              ></div>
              <div class="dropdown-search">
                <AppIcon name="search" size={13} />
                <input
                  type="text"
                  bind:value={tagSearch}
                  placeholder={_t("tagFilter.placeholder")}
                  autocomplete="off"
                />
              </div>
              <div class="dropdown-items">
                <button
                  type="button"
                  role="menuitem"
                  class:selected={tagFilter === null}
                  onclick={() => {
                    ontagfilter(null);
                    tagDropdownOpen = false;
                  }}
                >
                  <span>{_t("tagFilter.allOption")}</span>
                </button>
                {#each filteredTags as tag (tag)}
                  <button
                    type="button"
                    role="menuitem"
                    class:selected={tagFilter === tag}
                    onclick={() => {
                      ontagfilter(tag);
                      tagDropdownOpen = false;
                    }}
                  >
                    <span>{tag}</span>
                  </button>
                {:else}
                  <div class="dropdown-empty">
                    {tags.length === 0 ? _t("tagFilter.empty") : _t("tagFilter.noMatches")}
                  </div>
                {/each}
              </div>
            </div>
          {/if}
        </div>
        {#if tagFilter}
          <button
            type="button"
            class="filter-clear-btn"
            aria-label={_t("tagFilter.clear")}
            title={_t("tagFilter.clear")}
            onclick={clearTagFilter}
          >
            <AppIcon name="x" size={12} strokeWidth={2.5} />
          </button>
        {/if}
      </div>
    </div>

    <div class="toolbar-actions">
      {#if onsavedsearches}
        <button
          type="button"
          aria-label={_t("savedSearches.title")}
          class="saved-search-trigger"
          title={_t("savedSearches.title")}
          onclick={onsavedsearches}
        >
          <AppIcon name="search" size={17} />
        </button>
      {/if}
      <button
        type="button"
        class:active={$generalSettings.alwaysOnTop}
        aria-label={_t("toolbar.pinWindow")}
        title={_t("toolbar.pinWindow")}
        onclick={() => generalSettings.updateSetting("alwaysOnTop", !$generalSettings.alwaysOnTop)}
      >
        <AppIcon name="window-top" size={17} />
      </button>
      <button
        type="button"
        aria-label={_t("toolbar.settings")}
        title={_t("toolbar.settings")}
        onclick={onsettings}
      >
        <AppIcon name="settings" size={17} />
      </button>
    </div>
  </div>
</div>

<style>
  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 2px 8px 8px;
  }

  .filters,
  .filter-dropdowns,
  .toolbar-actions,
  .toolbar-right {
    display: flex;
    align-items: center;
  }

  .toolbar-right {
    gap: 8px;
    margin-left: auto;
    flex: 0 0 auto;
  }

  .recording-status {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 5px;
    max-width: 180px;
    height: 29px;
    padding: 0 9px;
    border: 1px solid var(--border-subtle);
    border-radius: 6px;
    color: var(--text-secondary);
    background: transparent;
    cursor: pointer;
    font-size: var(--font-size-small);
    white-space: nowrap;
    transition:
      color 100ms ease,
      border-color 100ms ease,
      background 100ms ease;
  }

  .recording-status span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .recording-status:hover {
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  .recording-status.paused {
    border-color: color-mix(in srgb, var(--warning-color) 35%, var(--border-subtle));
    color: var(--warning-text);
    background: color-mix(in srgb, var(--warning-color) 10%, transparent);
  }

  .recording-status.paused:hover {
    background: color-mix(in srgb, var(--warning-color) 16%, transparent);
  }

  .filters {
    gap: 2px;
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .filters::-webkit-scrollbar {
    display: none;
  }

  .filters button,
  .toolbar-actions button {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    justify-content: center;
    border: 0;
    color: var(--text-secondary);
    background: transparent;
    cursor: pointer;
  }

  .filters button {
    gap: 5px;
    height: 30px;
    padding: 3px 8px;
    border-radius: 6px;
    font-size: var(--font-size-small);
  }

  .filters button:hover,
  .filters button.active {
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  .filters button.active:first-child {
    color: var(--selection-color);
  }

  /* Monochrome filter icons (`general.colorIcons` off) inherit the button
     color instead of fixed per-tab hues; colored mode resolves each icon's
     theme-aware palette color inside AppIcon. */

  .filter-dropdowns {
    gap: 6px;
  }

  .filter-control {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .dropdown-wrapper {
    position: relative;
  }

  .filter-dropdown-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    height: 29px;
    width: 80px;
    padding: 0 8px;
    border: 1px solid transparent;
    border-radius: 6px;
    color: var(--text-muted);
    background: transparent;
    cursor: pointer;
    font-size: var(--font-size-small);
    white-space: nowrap;
    transition:
      color 100ms ease,
      border-color 100ms ease,
      background 100ms ease;
  }

  .filter-dropdown-btn:hover {
    color: var(--text-secondary);
    border-color: var(--border-color);
    background: var(--hover-bg);
  }

  .filter-dropdown-btn.active,
  .filter-dropdown-btn.active:hover {
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  .filter-clear-btn {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 29px;
    padding: 0;
    border: 1px solid transparent;
    border-radius: 6px;
    color: var(--text-muted);
    background: transparent;
    cursor: pointer;
    transition:
      color 100ms ease,
      border-color 100ms ease,
      background 100ms ease;
  }

  .filter-clear-btn:hover {
    color: var(--text-primary);
    border-color: var(--border-color);
    background: var(--hover-bg);
  }

  .dropdown-label {
    min-width: 0;
    max-width: 80px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .dropdown-popover {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    min-width: 100%;
    max-width: 150px;
    overflow: hidden;
  }

  .dropdown-backdrop {
    position: fixed;
    inset: 0;
    z-index: -1;
  }

  .dropdown-search {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 10px;
    border-bottom: 1px solid var(--border-subtle);
    color: var(--text-faint);
  }

  .dropdown-search input {
    flex: 1;
    min-width: 0;
    border: 0;
    color: var(--text-primary);
    background: transparent;
    font-size: var(--font-size-small);
  }

  .dropdown-search input::placeholder {
    color: var(--placeholder-color);
  }

  .dropdown-items {
    max-height: 180px;
    overflow-y: auto;
  }

  .dropdown-empty {
    padding: 7px 12px;
    color: var(--text-muted);
    font-size: var(--font-size-small);
    text-align: center;
    white-space: nowrap;
  }

  .toolbar-actions {
    flex: 0 0 auto;
    gap: 2px;
  }

  .toolbar-actions button {
    width: 30px;
    height: 30px;
    padding: 0;
    border-radius: 6px;
    color: var(--text-faint);
  }

  .toolbar-actions button:hover {
    color: var(--text-secondary);
    background: var(--hover-bg);
  }

  .toolbar-actions button.active {
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  /* Spans the route's split-detail grid: the grid belongs to the route, and
     it is the only cross-scope rule for this bar. */
  :global(.app-shell.split-detail) > .toolbar {
    grid-column: 1 / -1;
  }
  /* Narrow-window behavior lives with the component: page-scoped selectors
     cannot reach component internals. Breakpoint mirrors the route (660px). */
  @media (max-width: 660px) {
    .filter-dropdowns {
      display: none;
    }
    .toolbar-actions {
      display: flex;
    }
    .toolbar-actions button:not(.saved-search-trigger) {
      display: none;
    }
  }
</style>
