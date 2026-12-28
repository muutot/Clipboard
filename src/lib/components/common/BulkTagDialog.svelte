<script lang="ts">
  import { onMount } from "svelte";
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import TagChip from "#lib/components/card/TagChip.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { listAllTags } from "#lib/services/clipboard.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  interface Props {
    selectedCount: number;
    tagColors: Record<string, string>;
    onapply: (tags: string[]) => Promise<boolean>;
    onclose: () => void;
  }

  let { selectedCount, tagColors, onapply, onclose }: Props = $props();

  let dialog = $state<HTMLDialogElement | null>(null);
  let input = $state<HTMLInputElement | null>(null);
  let draft = $state("");
  let draftTags = $state<string[]>([]);
  let existingTags = $state<string[]>([]);
  let busy = $state(false);
  let disposed = false;

  const normalizedDraft = $derived(draft.trim());
  const pendingTags = $derived([
    ...new Set([...draftTags, ...(normalizedDraft ? [normalizedDraft] : [])]),
  ]);
  const suggestions = $derived(
    existingTags.filter(
      (tag) =>
        !draftTags.includes(tag) &&
        (!normalizedDraft || tag.toLocaleLowerCase().includes(normalizedDraft.toLocaleLowerCase())),
    ),
  );

  onMount(() => {
    queueMicrotask(() => {
      if (disposed) return;
      dialog?.showModal();
      input?.focus();
    });
    void listAllTags()
      .then((tags) => {
        if (disposed || !Array.isArray(tags)) return;
        existingTags = tags
          .slice()
          .sort((left, right) => right.count - left.count || left.name.localeCompare(right.name))
          .map((tag) => tag.name);
      })
      .catch((error) => console.warn("Unable to load tag suggestions:", error));
    return () => {
      disposed = true;
    };
  });

  function addTags(names: string[]) {
    const incoming = names.map((name) => name.trim()).filter(Boolean);
    if (incoming.length === 0) return;
    draftTags = [...new Set([...draftTags, ...incoming])];
  }

  function addDraft() {
    const value = normalizedDraft;
    if (!value) return;
    addTags([value]);
    draft = "";
    input?.focus();
  }

  function selectSuggestion(tag: string) {
    addTags([tag]);
    draft = "";
    input?.focus();
  }

  function close() {
    if (busy) return;
    onclose();
  }

  async function apply() {
    if (busy) return;
    const tags = pendingTags;
    if (tags.length === 0) return;
    busy = true;
    let applied = false;
    try {
      applied = await onapply(tags);
    } catch {
      applied = false;
    }
    if (disposed) return;
    busy = false;
    if (applied) onclose();
  }
</script>

<dialog
  bind:this={dialog}
  class="bulk-tag-dialog"
  aria-label={_t("bulk.tagTitle", { count: selectedCount })}
  {onclose}
  oncancel={(event) => {
    event.preventDefault();
    close();
  }}
  onclick={(event) => {
    if (event.target === event.currentTarget) close();
  }}
  onkeydown={(event) => {
    event.stopPropagation();
    if (event.key === "Escape") {
      event.preventDefault();
      close();
    }
  }}
>
  <div class="bulk-tag-content">
    <header>
      <h2>{_t("bulk.tagTitle", { count: selectedCount })}</h2>
      <button
        type="button"
        class="close"
        aria-label={_t("actions.closeViewer")}
        disabled={busy}
        onclick={close}
      >
        <AppIcon name="x" size={14} />
      </button>
    </header>
    <p class="description">{_t("bulk.tagDescription")}</p>

    <form
      class="entry"
      onsubmit={(event) => {
        event.preventDefault();
        addDraft();
      }}
    >
      <input
        bind:this={input}
        bind:value={draft}
        maxlength={64}
        disabled={busy}
        aria-label={_t("bulk.tagPlaceholder")}
        placeholder={_t("bulk.tagPlaceholder")}
      />
      <button type="submit" disabled={busy || !normalizedDraft}>
        {_t("bulk.tagAdd")}
      </button>
    </form>

    {#if draftTags.length > 0}
      <div class="draft-tags">
        {#each draftTags as tag (tag)}
          <TagChip
            {tag}
            accent={tagColors[tag]}
            removeAriaLabel={_t("card.removeTag")}
            onremove={busy
              ? undefined
              : (removed) => (draftTags = draftTags.filter((entry) => entry !== removed))}
          />
        {/each}
      </div>
    {/if}

    {#if suggestions.length > 0}
      <div class="suggestions">
        <span class="section-label">{_t("bulk.tagExisting")}</span>
        <div class="suggestion-list">
          {#each suggestions as tag (tag)}
            <button
              type="button"
              class="suggestion"
              disabled={busy}
              onclick={() => selectSuggestion(tag)}
            >
              {tag}
            </button>
          {/each}
        </div>
      </div>
    {/if}

    <footer>
      <button type="button" disabled={busy} onclick={close}>
        {_t("confirm.cancel")}
      </button>
      <button
        type="button"
        class="primary"
        disabled={busy || pendingTags.length === 0}
        onclick={() => void apply()}
      >
        {busy ? _t("bulk.tagApplying") : _t("bulk.tagApply")}
      </button>
    </footer>
  </div>
</dialog>

<style>
  .bulk-tag-dialog {
    margin: auto;
    padding: 0;
    border: 1px solid var(--border-color);
    border-radius: 10px;
    color: var(--text-primary);
    background: var(--surface-bg);
    box-shadow: var(--shadow-float);
    width: min(380px, calc(100vw - 32px));
  }

  .bulk-tag-content {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px;
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  h2 {
    margin: 0;
    font-size: var(--font-size-cardTitle);
    font-weight: 600;
    color: var(--text-primary);
  }

  .close {
    flex-shrink: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 1px solid transparent;
    border-radius: 6px;
    color: var(--text-secondary);
    background: transparent;
    cursor: pointer;
  }

  .close:hover:not(:disabled) {
    color: var(--text-primary);
    border-color: var(--border-color);
  }

  .description {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--font-size-secondary);
    line-height: 1.45;
  }

  .entry {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  input {
    flex: 1;
    min-width: 0;
    padding: 6px 8px;
    border: 1px solid var(--border-color);
    border-radius: 6px;
    color: var(--text-primary);
    background: var(--input-bg);
    font-size: var(--font-size-secondary);
    outline: none;
  }

  input:focus {
    border-color: var(--text-faint);
  }

  button {
    padding: 6px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: 6px;
    color: var(--text-secondary);
    background: transparent;
    cursor: pointer;
    font-size: var(--font-size-secondary);
  }

  button:hover:not(:disabled) {
    color: var(--text-primary);
    background: var(--hover-bg);
  }

  button:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .draft-tags,
  .suggestion-list {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .suggestions {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 160px;
    overflow: auto;
  }

  .section-label {
    color: var(--text-muted);
    font-size: var(--font-size-secondary);
  }

  .suggestion {
    padding: 3px 8px;
    border-radius: 999px;
    font-size: var(--font-size-secondary);
  }

  footer {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }

  .primary {
    border-color: transparent;
    background: var(--selection-color);
    color: white;
  }

  .primary:hover:not(:disabled) {
    background: var(--selection-color);
    color: white;
    filter: brightness(1.08);
  }
</style>
