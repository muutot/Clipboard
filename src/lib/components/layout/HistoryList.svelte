<script lang="ts">
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import ClipboardCard from "#lib/components/card/ClipboardCard.svelte";
  import Checkbox from "#lib/components/common/Checkbox.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import type { ClipboardItem } from "#lib/types/clipboard.ts";
  import type { TextTransformOperation } from "#lib/services/clipboard.ts";
  import type { VirtualListResult } from "#lib/utils/layout/virtual-scroll.ts";
  import { selectionOrder } from "#lib/utils/store/selection-order.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  interface Props {
    items: ClipboardItem[];
    /**
     * Whether the filtered result set is non-empty. The empty state must key
     * off the full filtered count, not `items` (the virtual-scroll page
     * slice), otherwise a zero-height container yields an empty slice and the
     * list never mounts to be measured.
     */
    hasItems: boolean;
    useVirtualScroll: boolean;
    virtualList: VirtualListResult;
    indexById: Map<string, number>;
    currentTime: number;
    selectedIds: Set<string>;
    allSelected: boolean;
    someSelected: boolean;
    onselectall: (checked: boolean) => void;
    recycleBinMode?: boolean;
    emptyRecycleBinBusy?: boolean;
    onemptyrecycle?: () => void;
    selectedId: string;
    splitDetail: boolean;
    cardPaddingTop: number;
    cardPaddingBottom: number;
    cardGap: number;
    cardBorderRadius: number;
    maxTextLines: number;
    showSecondaryText: boolean;
    alwaysShowActions: boolean;
    quickCopyBadgeAlwaysVisible: boolean;
    doubleClickPaste: boolean;
    tagColors: Record<string, string>;
    tagAddSignal: { seq: number; itemId: string } | null;
    panelLabel: string;
    emptyTitle: string;
    emptyHint: string;
    cardHeightFor: (item: ClipboardItem) => number;
    cardLayoutSignature: (item: ClipboardItem) => string;
    onscroll: () => void;
    onheightchange: (id: string, height: number, immediate?: boolean) => void;
    onselect: (id: string, event?: MouseEvent) => void;
    ontoggleSelect: (id: string) => void;
    ontoggleFavorite: (id: string) => void;
    ondelete: (id: string) => void;
    oncopy: (id: string) => void;
    onsave: (id: string) => void;
    ondetail: (id: string) => void;
    onimagefullscreen: (id: string) => void;
    onmaterialize: (id: string) => void;
    onedit: (id: string) => void;
    editingId?: string | null;
    editDraft?: { content: string; title: string } | null;
    oneditingdraftchange?: (id: string, content: string, title: string) => void;
    onsaveedit: (id: string, content: string) => void | Promise<boolean>;
    onsaveasnew: (id: string, title: string, content: string) => void;
    oncanceledit: (id: string) => void;
    onplainpaste: (id: string) => void;
    onformatpaste: (id: string) => void;
    oncleanpaste: (id: string) => void;
    ontransform: (id: string, operation: TextTransformOperation) => void;
    ontransformpaste: (id: string, operation: TextTransformOperation) => void;
    ondblclickpaste: (id: string) => void;
    onrestore: (id: string) => void;
    oncopyPath: (id: string) => void;
    onsavetags: (id: string, tags: string[]) => void;
    ontoggleTagFilter: (tag: string) => void;
    oneditTag: (tag: string) => void;
    listEl?: HTMLElement | null;
  }

  let {
    items,
    hasItems,
    useVirtualScroll,
    virtualList,
    indexById,
    currentTime,
    selectedIds,
    allSelected,
    someSelected,
    onselectall,
    recycleBinMode = false,
    emptyRecycleBinBusy = false,
    onemptyrecycle,
    selectedId,
    splitDetail,
    cardPaddingTop,
    cardPaddingBottom,
    cardGap,
    cardBorderRadius,
    maxTextLines,
    showSecondaryText,
    alwaysShowActions,
    quickCopyBadgeAlwaysVisible,
    doubleClickPaste,
    tagColors,
    tagAddSignal,
    panelLabel,
    emptyTitle,
    emptyHint,
    cardHeightFor,
    cardLayoutSignature,
    onscroll,
    onheightchange,
    onselect,
    ontoggleSelect,
    ontoggleFavorite,
    ondelete,
    oncopy,
    onsave,
    ondetail,
    onimagefullscreen,
    onmaterialize,
    onedit,
    editingId = null,
    editDraft = null,
    oneditingdraftchange,
    onsaveedit,
    onsaveasnew,
    oncanceledit,
    onplainpaste,
    onformatpaste,
    oncleanpaste,
    ontransform,
    ontransformpaste,
    ondblclickpaste,
    onrestore,
    oncopyPath,
    onsavetags,
    ontoggleTagFilter,
    oneditTag,
    listEl = $bindable(null),
  }: Props = $props();
  // The multi-selection doubles as the paste queue, so selected cards show
  // their 1-based paste position in selection order.
  const selectOrder = $derived(selectionOrder(selectedIds));
</script>

<section class="history-panel" aria-label={panelLabel}>
  {#if hasItems}
    <div class="section-heading">
      <div class="selection-controls">
        <label class="select-all-label">
          <Checkbox
            checked={allSelected}
            indeterminate={someSelected && !allSelected}
            onchange={(checked) => onselectall(checked)}
            size={14}
          />
          <span>{_t("bulk.selectAll")}</span>
        </label>
        <span class="selected-count" aria-live="polite">
          {_t("bulk.selectedN", { count: selectedIds.size })}
        </span>
      </div>
      {#if recycleBinMode && onemptyrecycle}
        <button
          type="button"
          class="empty-recycle-btn"
          disabled={emptyRecycleBinBusy}
          onclick={onemptyrecycle}
        >
          <AppIcon name="trash" size={13} />
          <span>
            {emptyRecycleBinBusy
              ? _t("storage.emptyRecycleBinEmptying")
              : _t("storage.emptyRecycleBinAction")}
          </span>
        </button>
      {/if}
    </div>
  {/if}
  {#snippet historyCard(item: ClipboardItem)}
    <ClipboardCard
      {item}
      index={indexById.get(item.id) ?? 0}
      now={currentTime}
      selected={selectedIds.has(item.id) || item.id === selectedId}
      checked={selectedIds.has(item.id)}
      selectIndex={selectOrder.get(item.id)}
      showCheckbox={selectedIds.size > 0}
      hideActions={selectedIds.size > 0 || splitDetail}
      hideMetaRow={splitDetail}
      {cardPaddingTop}
      {cardPaddingBottom}
      {cardGap}
      {cardBorderRadius}
      cardHeight={cardHeightFor(item)}
      {maxTextLines}
      {showSecondaryText}
      {alwaysShowActions}
      quickCopyBadgeAlwaysVisible={quickCopyBadgeAlwaysVisible && !splitDetail}
      {onheightchange}
      heightMeasurementKey={cardLayoutSignature(item)}
      {onselect}
      {ontoggleSelect}
      {ontoggleFavorite}
      {ondelete}
      {oncopy}
      {onsave}
      {ondetail}
      {onimagefullscreen}
      {onmaterialize}
      {onedit}
      {editingId}
      {editDraft}
      {oneditingdraftchange}
      {onsaveedit}
      {onsaveasnew}
      {oncanceledit}
      {onplainpaste}
      {onformatpaste}
      {oncleanpaste}
      {ontransform}
      {ontransformpaste}
      {ondblclickpaste}
      {doubleClickPaste}
      {onrestore}
      {oncopyPath}
      {onsavetags}
      {tagColors}
      {ontoggleTagFilter}
      {oneditTag}
      tagAddSignal={tagAddSignal?.itemId === item.id ? tagAddSignal.seq : 0}
    />
  {/snippet}

  {#if hasItems}
    <div class="history-list" role="listbox" aria-label={panelLabel} bind:this={listEl} {onscroll}>
      <div
        class="virtual-container"
        style="height: {useVirtualScroll
          ? virtualList.totalHeight + 'px'
          : 'auto'}; position: {useVirtualScroll ? 'relative' : 'static'};"
      >
        {#each items as item, visibleIdx (item.id)}
          {#if useVirtualScroll}
            <div
              style="position: absolute; top: {virtualList.visibleItems[visibleIdx]
                .top}px; left: 0; right: 0;"
            >
              {@render historyCard(item)}
            </div>
          {:else}
            {@render historyCard(item)}
          {/if}
        {/each}
      </div>
    </div>
  {:else}
    <div class="empty-state">
      <span class="empty-icon"><AppIcon name="clipboard" size={28} /></span>
      <strong>{emptyTitle}</strong>
      <p>{emptyHint}</p>
    </div>
  {/if}
</section>

<style>
  .history-panel {
    display: flex;
    min-height: 0;
    flex-direction: column;
    overflow: hidden;
  }

  .section-heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 26px;
    padding: 2px 6px 4px;
    color: var(--text-muted);
    font-size: var(--font-size-small);
  }

  .selection-controls {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .select-all-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text-secondary);
    white-space: nowrap;
    cursor: pointer;
    user-select: none;
  }

  .selected-count {
    min-width: 0;
    overflow: hidden;
    color: var(--text-muted);
    font-size: var(--font-size-small);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .empty-recycle-btn {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 8px;
    border: 1px solid color-mix(in srgb, var(--danger-color) 30%, transparent);
    border-radius: 6px;
    color: var(--danger-text);
    background: transparent;
    cursor: pointer;
    font-size: var(--font-size-small);
    font-weight: 500;
    line-height: 1;
    white-space: nowrap;
    transition:
      background 100ms ease,
      border-color 100ms ease;
  }

  .empty-recycle-btn:hover:not(:disabled) {
    border-color: color-mix(in srgb, var(--danger-color) 50%, transparent);
    background: color-mix(in srgb, var(--danger-color) 10%, transparent);
  }

  .empty-recycle-btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .history-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 4px 6px;
  }

  .virtual-container {
    width: 100%;
  }

  .empty-state {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    flex-direction: column;
    color: var(--text-muted);
    text-align: center;
  }

  .empty-icon {
    display: inline-flex;
    margin-bottom: 12px;
    color: var(--text-faint);
  }

  .empty-state strong {
    color: var(--text-secondary);
    font-size: var(--font-size-base);
  }

  .empty-state p {
    margin: 6px 0;
    font-size: var(--font-size-small);
  }
</style>
