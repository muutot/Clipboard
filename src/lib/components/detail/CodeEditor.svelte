<script lang="ts">
  import { onMount } from "svelte";
  import CustomSelect from "#lib/components/common/CustomSelect.svelte";
  import EditableContextMenu from "#lib/components/common/EditableContextMenu.svelte";
  import { t } from "#lib/i18n/index.ts";
  import { detectCodeLang, tokenizeCode } from "#lib/utils/content/code-tokenize.ts";
  import { FILE_PREVIEW_LIMIT } from "#lib/utils/content/file-preview.ts";

  interface Props {
    content: string;
    language?: string | null;
    editorLabel: string;
    placeholder?: string;
    /** Provided only in code mode — turns the language chip into a selector. */
    onlanguagechange?: (lang: string) => void;
    oncontentchange: (content: string) => void;
  }

  let {
    content,
    language = null,
    editorLabel,
    placeholder = "",
    onlanguagechange,
    oncontentchange,
  }: Props = $props();

  // Manual language overrides — ids are display names, mapped to highlight.js
  // grammars in code-tokenize.ts. "text"/"markdown" opt out of highlighting.
  const LANGUAGE_OPTIONS = [
    "JavaScript",
    "TypeScript",
    "Python",
    "Rust",
    "SQL",
    "HTML",
    "CSS",
    "JSON",
    "Shell",
    "YAML",
    "Go",
    "Java",
    "C",
    "C++",
    "C#",
    "markdown",
    "text",
  ];

  /** Shared-dropdown options: AUTO (empty value) first, then every grammar. */
  const LANGUAGE_SELECT_OPTIONS = [
    { value: "", label: "AUTO" },
    ...LANGUAGE_OPTIONS.map((option) => ({ value: option, label: option })),
  ];

  let editor = $state<HTMLElement | null>(null);
  let contextMenu = $state<{ x: number; y: number } | null>(null);
  let composing = $state(false);
  let lastEditorValue = "";
  // Only this owned, non-editable node is presentation. U+200B in user text
  // must survive editing, paste and save just like any other character.
  let trailingBreak: HTMLSpanElement | null = null;

  /** 0-based line the caret sits on — drives the active-line highlight. */
  let caretLine = $state(0);
  /** Measured pixel top of each backdrop line — keeps the gutter aligned
   * even in wrap mode, where soft-wrapped rows shift line positions. */
  let lineTops = $state<number[]>([]);
  let wrap = $state(localStorage.getItem("clipboard.codeEditor.wrap") === "1");

  const LINE_HEIGHT_PX = 20.8; // 13px * 1.6

  function measureLineTops() {
    if (!editor) {
      lineTops = [];
      return;
    }
    const backdrop = editor.parentElement?.querySelector(".highlight-backdrop");
    if (!backdrop) {
      lineTops = [];
      return;
    }
    lineTops = Array.from(backdrop.querySelectorAll<HTMLElement>(".code-line")).map(
      (line) => line.offsetTop,
    );
  }

  function toggleWrap() {
    wrap = !wrap;
    try {
      localStorage.setItem("clipboard.codeEditor.wrap", wrap ? "1" : "0");
    } catch {
      // Storage unavailable — the toggle just stays session-scoped.
    }
  }

  function updateCaretLine() {
    if (!editor) return;
    const selection = window.getSelection();
    if (!selection || selection.rangeCount === 0 || !editor.contains(selection.anchorNode)) return;
    const caret = selection.getRangeAt(0);
    const before = document.createRange();
    before.selectNodeContents(editor);
    before.setEnd(caret.endContainer, caret.endOffset);
    const offset = before.toString().length;
    caretLine = Math.min(
      content.slice(0, offset).split("\n").length - 1,
      Math.max(lineCount - 1, 0),
    );
  }

  function handleContextMenu(event: MouseEvent) {
    if (!editor) return;
    event.preventDefault();
    contextMenu = { x: event.clientX, y: event.clientY };
  }

  // A trailing newline IS a line box now — the editor mirrors it with a
  // display-only zero-width space (see normalizeTrailingBreak) — so the
  // gutter counts it like any other line.
  const lineCount = $derived(Math.max(1, content.split("\n").length));
  const languageLabel = $derived(language || "CODE");

  // Live highlight backdrop: the editor paints its own text transparently on
  // top of a token-colored mirror, so native caret, IME and undo stay intact.
  // Oversized content skips the backdrop — tokenizing every keystroke on a
  // multi-hundred-KB draft would lag the input.
  const highlightEnabled = $derived(content.length <= FILE_PREVIEW_LIMIT && content.length > 0);

  function escapeHtml(text: string): string {
    return text
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;");
  }

  const backdropHtml = $derived.by(() => {
    if (!highlightEnabled) return "";
    const lang = language || detectCodeLang(content);
    const lines = tokenizeCode(content, lang);
    // The editor renders the trailing break as an empty line box (kept alive
    // by its zero-width space), so the backdrop mirrors it to keep the gutter
    // and the active-line highlight aligned.
    if (content.endsWith("\n")) lines.push([]);
    // Active-line marker is applied to the DOM separately (see the effect
    // below) so caret moves never re-tokenize the whole document.
    return lines
      .map((line) => {
        const html = line
          .map((token) =>
            token.classes
              ? `<span class="${token.classes}">${escapeHtml(token.text)}</span>`
              : escapeHtml(token.text),
          )
          .join("");
        // Empty lines get a zero-width space so the block keeps line height.
        return `<div class="code-line">${line.length === 0 ? "\u200b" : html}</div>`;
      })
      .join("");
  });

  $effect(() => {
    const currentEditor = editor;
    const nextContent = content;
    if (!currentEditor || nextContent === lastEditorValue) return;

    if (readEditorContent(currentEditor) !== nextContent) {
      // Keep the display-only zero-width space in sync so a trailing break
      // renders its line box here too, not just after user edits.
      currentEditor.textContent = nextContent;
      trailingBreak = null;
      normalizeTrailingBreak(currentEditor);
    }
    lastEditorValue = nextContent;
  });

  $effect(() => {
    // Re-measure gutter line positions whenever the rendered lines change.
    // DOM reads below are plain (non-reactive); only these three states are
    // dependencies.
    content;
    wrap;
    highlightEnabled;
    queueMicrotask(measureLineTops);
  });

  $effect(() => {
    // Active-line highlight is a DOM class toggle, not part of backdropHtml:
    // a caret move must not re-tokenize the whole document. Depending on
    // backdropHtml re-applies the marker after {@html} rebuilds the lines.
    const marker = caretLine;
    backdropHtml;
    queueMicrotask(() => {
      const backdrop = editor?.parentElement?.querySelector(".highlight-backdrop");
      if (!backdrop) return;
      const lines = backdrop.querySelectorAll<HTMLElement>(".code-line");
      lines.forEach((line, index) => {
        line.classList.toggle("code-line-active", index === marker);
      });
    });
  });

  onMount(() => {
    queueMicrotask(() => {
      if (!editor) return;
      editor.focus();
      moveCaretToEnd(editor);
      updateCaretLine();
      measureLineTops();
    });
    document.addEventListener("selectionchange", updateCaretLine);
    window.addEventListener("resize", measureLineTops);
    return () => {
      document.removeEventListener("selectionchange", updateCaretLine);
      window.removeEventListener("resize", measureLineTops);
    };
  });

  function readEditorContent(element: HTMLElement): string {
    const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
    let text = "";
    while (walker.nextNode()) {
      if (!trailingBreak?.contains(walker.currentNode)) {
        text += walker.currentNode.textContent ?? "";
      }
    }
    return text.replace(/\r\n?/g, "\n");
  }

  function readSelectedText(range: Range): string {
    const readable = range.cloneRange();
    // The owned marker is always last. Only shorten a selection that actually
    // intersects it; normal selections and real U+200B remain untouched.
    if (trailingBreak && readable.intersectsNode(trailingBreak)) {
      readable.setEndBefore(trailingBreak);
    }
    return readable.toString();
  }

  function handleClipboardSelection(event: ClipboardEvent, cut: boolean) {
    const selection = window.getSelection();
    const range = selection?.rangeCount ? selection.getRangeAt(0) : null;
    if (
      !editor ||
      !range ||
      range.collapsed ||
      !event.clipboardData ||
      !trailingBreak ||
      !editor.contains(range.startContainer) ||
      !editor.contains(range.endContainer) ||
      !range.intersectsNode(trailingBreak)
    )
      return;

    const text = readSelectedText(range);
    event.preventDefault();
    if (!text) return;
    event.clipboardData.setData("text/plain", text);
    if (cut) {
      // Retain the browser's undo-aware edit where supported. The DOM fallback
      // still removes only this selection and synchronizes the draft.
      if (!document.execCommand?.("delete")) {
        range.deleteContents();
        range.collapse(true);
        selection!.removeAllRanges();
        selection!.addRange(range);
        syncContent(editor);
      }
    }
  }

  /** `pre-wrap` collapses a forced break at the very end into no line box, so
   * pressing Enter at the bottom looked like a no-op until the second press.
   * Mirror the break with a zero-width space (stripped by readEditorContent,
   * never saved) and remove it again once the break is gone. */
  function normalizeTrailingBreak(element: HTMLElement) {
    if (trailingBreak && !element.contains(trailingBreak)) trailingBreak = null;
    if (readEditorContent(element).endsWith("\n")) {
      if (!trailingBreak) {
        trailingBreak = document.createElement("span");
        trailingBreak.setAttribute("contenteditable", "false");
        trailingBreak.setAttribute("aria-hidden", "true");
        trailingBreak.textContent = "\u200b";
      }
      if (element.lastChild !== trailingBreak) element.appendChild(trailingBreak);
    } else {
      trailingBreak?.remove();
      trailingBreak = null;
    }
  }

  function syncContent(element: HTMLElement) {
    normalizeTrailingBreak(element);
    const nextContent = readEditorContent(element);
    lastEditorValue = nextContent;
    oncontentchange(nextContent);
  }

  function handleInput(event: Event) {
    syncContent(event.currentTarget as HTMLElement);
  }

  function handleKeydown(event: KeyboardEvent) {
    // Never touch keys while an IME composition is active — Enter confirms
    // the composition and must reach the IME, not insert a literal newline.
    if (event.isComposing) return;

    if (event.key === "Tab") {
      event.preventDefault();
      insertTextAtSelection("  ");
      return;
    }

    if (event.key === "Enter" && event.shiftKey) {
      // Shift+Enter breaks at the end of the current line wherever the caret
      // sits mid-line — the same result as pressing Enter at the line end.
      event.preventDefault();
      insertLineBreakAtLineEnd();
      return;
    }

    if (event.key === "Enter") {
      event.preventDefault();
      insertTextAtSelection("\n");
    }
  }

  function insertLineBreakAtLineEnd() {
    if (!editor) return;

    const selection = window.getSelection();
    if (!selection || selection.rangeCount === 0 || !editor.contains(selection.anchorNode)) {
      insertTextAtSelection("\n");
      return;
    }

    const range = selection.getRangeAt(0);
    const before = document.createRange();
    before.selectNodeContents(editor);
    before.setEnd(range.startContainer, range.startOffset);
    const caretOffset = before.toString().length;

    const text = readEditorContent(editor);
    const lineEnd = text.indexOf("\n", caretOffset);
    moveCaretToOffset(editor, lineEnd === -1 ? text.length : lineEnd);
    insertTextAtSelection("\n");
  }

  function moveCaretToOffset(element: HTMLElement, target: number) {
    const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
    let remaining = target;
    let node: Text | null = null;
    while (walker.nextNode()) {
      const current = walker.currentNode as Text;
      if (trailingBreak?.contains(current)) continue;
      if (remaining <= current.data.length) {
        node = current;
        break;
      }
      remaining -= current.data.length;
    }

    const selection = window.getSelection();
    if (!selection) return;

    const range = document.createRange();
    if (node) {
      range.setStart(node, remaining);
    } else {
      range.selectNodeContents(element);
      range.collapse(false);
    }
    range.collapse(true);
    selection.removeAllRanges();
    selection.addRange(range);
  }

  function handlePaste(event: ClipboardEvent) {
    const text = event.clipboardData?.getData("text/plain");
    if (text === undefined) return;

    event.preventDefault();
    insertTextAtSelection(text.replace(/\r\n?/g, "\n"));
  }

  function insertTextAtSelection(text: string) {
    if (!editor) return;

    const selection = window.getSelection();
    if (!selection || selection.rangeCount === 0 || !editor.contains(selection.anchorNode)) {
      editor.textContent = `${readEditorContent(editor)}${text}`;
      moveCaretToEnd(editor);
      syncContent(editor);
      return;
    }

    const range = selection.getRangeAt(0);
    range.deleteContents();

    const textNode = document.createTextNode(text);
    range.insertNode(textNode);
    range.setStart(textNode, textNode.length);
    range.collapse(true);
    selection.removeAllRanges();
    selection.addRange(range);
    syncContent(editor);
  }

  function moveCaretToEnd(element: HTMLElement) {
    const selection = window.getSelection();
    if (!selection) return;

    const range = document.createRange();
    range.selectNodeContents(element);
    if (trailingBreak && element.contains(trailingBreak)) range.setEndBefore(trailingBreak);
    range.collapse(false);
    selection.removeAllRanges();
    selection.addRange(range);
  }
</script>

<div class="code-editor-shell" class:wrap>
  <div class="code-editor-toolbar">
    {#if onlanguagechange}
      <CustomSelect
        value={language ?? ""}
        options={LANGUAGE_SELECT_OPTIONS}
        onchange={(value) => onlanguagechange(String(value))}
        ariaLabel={editorLabel}
      />
    {:else}
      <span class="language-label">{languageLabel}</span>
    {/if}
    <button
      type="button"
      class="wrap-toggle"
      class:on={wrap}
      onclick={toggleWrap}
      title={t("edit.wrap")}
      aria-pressed={wrap}
    >
      {t("edit.wrap")}
    </button>
    <span class="editing-label">{editorLabel}</span>
  </div>

  <div class="code-source-pane">
    <div class="line-numbers" aria-hidden="true">
      {#each Array(lineCount) as _, index}
        <span style:top={`${lineTops[index] ?? index * LINE_HEIGHT_PX}px`}>{index + 1}</span>
      {/each}
    </div>
    <div class="editor-stack" class:composing>
      {#if backdropHtml}
        <div class="highlight-backdrop" aria-hidden="true">
          {@html backdropHtml}
        </div>
      {/if}
      <div
        bind:this={editor}
        class="code-input"
        class:highlighted={!!backdropHtml}
        contenteditable="true"
        role="textbox"
        tabindex="0"
        aria-label={editorLabel}
        aria-multiline="true"
        spellcheck="false"
        data-placeholder={placeholder}
        oninput={handleInput}
        onkeydown={handleKeydown}
        onpaste={handlePaste}
        oncopy={(event) => handleClipboardSelection(event, false)}
        oncut={(event) => handleClipboardSelection(event, true)}
        oncontextmenu={handleContextMenu}
        oncompositionstart={() => (composing = true)}
        oncompositionend={(event) => {
          composing = false;
          handleInput(event);
        }}
      ></div>
    </div>
  </div>
</div>

{#if contextMenu && editor}
  <EditableContextMenu
    x={contextMenu.x}
    y={contextMenu.y}
    target={editor}
    {readSelectedText}
    onclose={() => (contextMenu = null)}
  />
{/if}

<style>
  .code-editor-shell {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    border: 1px solid var(--border-color);
    border-radius: 8px;
    background: var(--code-bg);
    box-shadow: 0 0 0 1px color-mix(in srgb, var(--selection-color) 12%, transparent);
  }

  .code-editor-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 38px;
    padding: 0 10px;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--statusbar-bg);
  }

  .language-label {
    padding: 4px 9px;
    border: 1px solid var(--border-color);
    border-radius: 5px;
    color: var(--text-muted);
    font-size: var(--font-size-secondary);
    letter-spacing: 0.05em;
    text-transform: uppercase;
  }

  .editing-label {
    color: var(--text-faint);
    font-size: var(--font-size-secondary);
  }

  .wrap-toggle {
    margin-left: auto;
    padding: 4px 8px;
    border: 1px solid var(--border-color);
    border-radius: 5px;
    color: var(--text-faint);
    background: var(--input-bg);
    font: inherit;
    font-size: var(--font-size-secondary);
    letter-spacing: 0.05em;
    cursor: pointer;
  }

  .wrap-toggle.on {
    color: var(--selection-color);
    border-color: var(--selection-color);
  }

  /* Wrap mode: text soft-wraps inside the pane. The gutter stays visible —
     numbers are pixel-positioned from the backdrop's per-line offsets. */
  .code-editor-shell.wrap .code-input,
  .code-editor-shell.wrap .highlight-backdrop {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .code-editor-shell.wrap .editor-stack {
    width: 100%;
  }

  /* Active-line highlight lives in the {@html} backdrop — :global required. */
  .highlight-backdrop :global(.code-line-active) {
    background: color-mix(in srgb, var(--selection-color) 16%, transparent);
  }

  .code-source-pane {
    display: grid;
    flex: 1;
    grid-template-columns: auto minmax(0, 1fr);
    min-height: 16em;
    overflow: auto;
  }

  .line-numbers {
    position: relative;
    min-width: 38px;
    padding: 10px 0;
    border-right: 1px solid var(--border-subtle);
    color: var(--code-line-number);
    background: var(--code-gutter-bg);
    font:
      13px/1.6 "Cascadia Code",
      Consolas,
      "SFMono-Regular",
      monospace;
    text-align: right;
    user-select: none;
  }

  .line-numbers span {
    position: absolute;
    right: 0;
    height: 20.8px;
    line-height: 20.8px;
    padding: 0 9px 0 6px;
  }

  .editor-stack {
    position: relative;
    width: max-content;
    min-width: 100%;
  }

  /* Token-colored mirror underneath the editor. Geometry must match
     .code-input exactly (font, padding, white-space, tab-size) so the
     transparent editor glyphs align with the visible ones. */
  .highlight-backdrop {
    position: absolute;
    inset: 0;
    padding: 10px 12px;
    color: var(--code-fg);
    font:
      13px/1.6 "Cascadia Code",
      Consolas,
      "SFMono-Regular",
      monospace;
    tab-size: 2;
    white-space: pre;
    pointer-events: none;
  }

  .code-input {
    min-height: 8em;
    margin: 0;
    padding: 10px 12px;
    outline: none;
    color: var(--code-fg);
    background: transparent;
    caret-color: var(--selection-color);
    font:
      13px/1.6 "Cascadia Code",
      Consolas,
      "SFMono-Regular",
      monospace;
    tab-size: 2;
    white-space: pre;
  }

  /* With the backdrop painting the glyphs, the editor text itself becomes
     transparent; selection restores the color so selected text stays
     readable above the selection background. */
  .code-input.highlighted {
    color: transparent;
  }

  .code-input.highlighted::selection {
    background: color-mix(in srgb, var(--selection-color) 40%, transparent);
    color: var(--code-fg);
  }

  /* IME composition text would be invisible over the backdrop — fall back
     to plain opaque text while composing. */
  .editor-stack.composing .highlight-backdrop {
    visibility: hidden;
  }

  .editor-stack.composing .code-input.highlighted {
    color: var(--code-fg);
  }

  .code-input:focus {
    outline: none;
  }

  .code-input:empty::before {
    color: var(--placeholder-color);
    content: attr(data-placeholder);
    pointer-events: none;
  }
</style>
