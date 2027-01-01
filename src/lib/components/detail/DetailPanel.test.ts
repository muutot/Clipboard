import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import DetailPanel from "./DetailPanel.svelte";
import { t } from "#lib/i18n/index.ts";
import type { ClipboardItem } from "#lib/types/clipboard.ts";
import Probe, { type DetailProbeState } from "./DetailPanel.probe.svelte";

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ label: "main" }),
}));

// bind:clientWidth/clientHeight on the header title span requires
// ResizeObserver, which jsdom does not implement. Measurements stay 0 in
// tests; the input falls back to its minimum box.
beforeAll(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
  vi.unstubAllGlobals();
});

function item(overrides: Partial<ClipboardItem>): ClipboardItem {
  return {
    id: "record",
    kind: "text",
    title: "record",
    preview: "",
    sourceApp: "test",
    sourceTone: "neutral",
    sizeLabel: "1 B",
    createdAt: 1,
    favorite: false,
    ...overrides,
  };
}

function mountPanel(record: ClipboardItem, props: Record<string, unknown> = {}): HTMLElement {
  const target = document.createElement("div");
  document.body.append(target);
  const app = mount(DetailPanel, {
    target,
    props: {
      item: record,
      onclose: () => {},
      oncopy: () => {},
      onedit: () => {},
      onsaveedit: async () => true,
      onrenametitle: () => {},
      onplainpaste: () => {},
      onformatpaste: () => {},
      oncleanpaste: () => {},
      ontransform: () => {},
      ontransformpaste: () => {},
      onduplicate: () => {},
      onsaveasnew: () => {},
      oncopyfilename: () => {},
      oncopyPath: () => {},
      onsavetags: () => {},
      onocrupdate: () => {},
      ...props,
    },
  });
  cleanups.push(async () => {
    await unmount(app);
    target.remove();
  });
  flushSync();
  return target;
}

const tabLabels = (target: HTMLElement) =>
  [...target.querySelectorAll<HTMLButtonElement>(".detail-tabs button")].map((button) =>
    button.textContent?.trim(),
  );

/** Drains the microtask queue so the find signal/highlight tick chains settle. */
async function settle(): Promise<void> {
  for (let i = 0; i < 12; i++) {
    await Promise.resolve();
    flushSync();
  }
}

const navButton = (bar: Element, title: string) =>
  bar.querySelector<HTMLButtonElement>(`button[title="${title}"]`)!;

// jsdom does not implement scrollIntoView (used by the current-match marker).
beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
});

/** Types a find query into the bar and waits for the marks to settle. */
async function typeQuery(target: HTMLElement, query: string): Promise<HTMLElement> {
  const input = target.querySelector<HTMLInputElement>(".find-bar input")!;
  input.value = query;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  await settle();
  return target.querySelector(".find-bar")!;
}

describe("DetailPanel find in detail", () => {
  it.each([
    { body: "const value = 1;\nconst value = 2;", query: "const value" },
    { body: "**alpha** beta\n\n**alpha** beta", query: "alpha beta" },
  ])("finds and navigates phrases across inline markup in $body", async ({ body, query }) => {
    const target = mountPanel(item({ textContent: body }), { findRequest: { seq: 1 } });
    await settle();
    const bar = await typeQuery(target, query);
    expect(bar.querySelector(".match-count")?.textContent).toBe("1/2");
    const currentText = () =>
      [...target.querySelectorAll("mark.find-current")].map((mark) => mark.textContent).join("");
    expect(currentText()).toBe(query);
    navButton(bar, t("detail.findNext")).click();
    flushSync();
    expect(bar.querySelector(".match-count")?.textContent).toBe("2/2");
    expect(currentText()).toBe(query);
    navButton(bar, t("detail.findNext")).click();
    flushSync();
    expect(bar.querySelector(".match-count")?.textContent).toBe("1/2");
  });

  it.each([
    { body: "const alpha = 1;\nconst beta = 2;", query: "1;const" },
    { body: "**alpha**\n\nbeta", query: "alphabeta" },
  ])("keeps separate rendered blocks apart in $body", async ({ body, query }) => {
    const target = mountPanel(item({ textContent: body }), { findRequest: { seq: 1 } });
    await settle();
    const bar = await typeQuery(target, query);
    expect(bar.querySelector(".match-count")?.textContent).toBe("0/0");
  });

  it.each([
    { body: "İ alpha", query: "alpha", matches: ["alpha"] },
    { body: "İ alpha İ", query: "İ", matches: ["İ", "İ"] },
    { body: "𝔸 İ [a.*]+ İ", query: "[a.*]+", matches: ["[a.*]+"] },
    { body: "literal .* and XX", query: ".*", matches: [".*"] },
  ])(
    "highlights original offsets for literal query $query in $body",
    async ({ body, query, matches }) => {
      const target = mountPanel(item({ textContent: body }), { findRequest: { seq: 1 } });
      await settle();
      const bar = await typeQuery(target, query);
      expect(
        [...target.querySelectorAll("mark[data-find-match]")].map((mark) => mark.textContent),
      ).toEqual(matches);
      expect(target.querySelector(".content-full")?.textContent).toBe(body);
      expect(bar.querySelector(".match-count")?.textContent).toBe(`1/${matches.length}`);
    },
  );

  it("counts code text without counting its line numbers", async () => {
    const target = mountPanel(item({ textContent: "const value = 1;" }), {
      findRequest: { seq: 1 },
    });
    await settle();
    const bar = await typeQuery(target, "1");
    expect(bar.querySelector(".match-count")?.textContent).toBe("1/1");
    expect(target.querySelectorAll(".line-number mark[data-find-match]")).toHaveLength(0);
  });

  it("does not find the preview language label as content", async () => {
    const target = mountPanel(item({ textContent: "const value = 7;" }), {
      findRequest: { seq: 1 },
    });
    await settle();
    const bar = await typeQuery(target, "JavaScript");
    expect(bar.querySelector(".match-count")?.textContent).toBe("0/0");
    expect(target.querySelectorAll(".code-lang-label mark[data-find-match]")).toHaveLength(0);
  });

  it("does not find the previous match counter as content", async () => {
    const target = mountPanel(item({ textContent: "alpha alpha alpha" }), {
      findRequest: { seq: 1 },
    });
    await settle();
    await typeQuery(target, "alpha");
    const bar = await typeQuery(target, "1");
    expect(bar.querySelector(".match-count")?.textContent).toBe("0/0");
    expect(bar.querySelectorAll("mark[data-find-match]")).toHaveLength(0);
  });

  it("opens from the Ctrl+F signal, counts matches, and navigates with wrap-around", async () => {
    const target = mountPanel(item({ textContent: "alpha beta alpha gamma alpha" }), {
      findRequest: { seq: 1 },
    });
    await settle();
    const bar = await typeQuery(target, "alpha");
    expect(target.querySelectorAll("mark[data-find-match]")).toHaveLength(3);
    expect(bar.querySelector(".match-count")?.textContent).toBe("1/3");
    const next = navButton(bar, t("detail.findNext"));
    next.click();
    flushSync();
    expect(bar.querySelector(".match-count")?.textContent).toBe("2/3");
    next.click();
    flushSync();
    expect(bar.querySelector(".match-count")?.textContent).toBe("3/3");
    next.click();
    flushSync();
    expect(bar.querySelector(".match-count")?.textContent).toBe("1/3");
    navButton(bar, t("detail.findPrev")).click();
    flushSync();
    expect(bar.querySelector(".match-count")?.textContent).toBe("3/3");
  });

  it("recounts matches when the query changes", async () => {
    const target = mountPanel(item({ textContent: "alpha beta alpha gamma alpha" }), {
      findRequest: { seq: 1 },
    });
    await settle();
    const input = target.querySelector<HTMLInputElement>(".find-bar input")!;
    input.value = "gamma";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    expect(target.querySelectorAll("mark[data-find-match]")).toHaveLength(1);
    expect(target.querySelector(".find-bar .match-count")?.textContent).toBe("1/1");
  });

  // Regression: two query changes flushed back-to-back queue two highlight
  // passes. Without unwrapping inside the deferred pass, the second pass
  // wrapped over the first pass's fresh marks, counted 0, and left the bar
  // showing "1/0" next to live highlights.
  it("keeps the count correct when two highlight passes overlap", async () => {
    const target = mountPanel(item({ textContent: "a2b a2c 23" }), {
      findRequest: { seq: 1 },
    });
    await settle();
    const input = target.querySelector<HTMLInputElement>(".find-bar input")!;
    input.value = "2";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    input.value = "23";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    await settle();
    expect(target.querySelectorAll("mark[data-find-match]")).toHaveLength(1);
    expect(target.querySelector(".find-bar .match-count")?.textContent).toBe("1/1");
  });

  it("shows 0/0 when the query has no matches", async () => {
    const target = mountPanel(item({ textContent: "alpha beta" }), {
      findRequest: { seq: 1 },
    });
    await settle();
    const bar = await typeQuery(target, "zz");
    expect(bar.querySelector(".match-count")?.textContent).toBe("0/0");
  });

  it("closes on Escape without closing the panel and unwraps the marks", async () => {
    const target = mountPanel(item({ textContent: "alpha beta alpha" }), {
      findRequest: { seq: 1 },
    });
    await settle();
    await typeQuery(target, "alpha");
    expect(target.querySelectorAll("mark[data-find-match]")).toHaveLength(2);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
    await settle();
    expect(target.querySelector(".find-bar")).toBeNull();
    expect(target.querySelectorAll("mark[data-find-match]")).toHaveLength(0);
    expect(target.querySelector(".detail-panel")).not.toBeNull();
  });

  it("ignores the find signal for kinds without a text preview", async () => {
    const target = mountPanel(item({ kind: "image" }), { findRequest: { seq: 1 } });
    await settle();
    expect(target.querySelector(".find-bar")).toBeNull();
    expect(target.querySelectorAll("mark[data-find-match]")).toHaveLength(0);
  });
});

describe("DetailPanel OCR tab applicability", () => {
  it("hides the OCR tab for text records", () => {
    const target = mountPanel(item({ kind: "text", textContent: "hello" }));
    expect(tabLabels(target)).not.toContain(t("detail.ocr"));
  });

  it("hides the OCR tab for file records", () => {
    const target = mountPanel(item({ kind: "file", fileName: "clip.mp4" }));
    expect(tabLabels(target)).not.toContain(t("detail.ocr"));
  });

  it("keeps the OCR tab for image records", () => {
    const target = mountPanel(item({ kind: "image" }));
    expect(tabLabels(target)).toContain(t("detail.ocr"));
  });

  it("shows the OCR tab for supported image file records", () => {
    const target = mountPanel(
      item({
        kind: "file",
        title: "photo.png",
        fileName: "photo.png",
        mimeType: "image/png",
        resourcePath: "/files/photo.png",
        fileMeta: [{ name: "photo.png", size: 1, sizeBytes: 1, mimeType: "image/png" }],
      }),
    );
    expect(tabLabels(target)).toContain(t("detail.ocr"));
  });
});

describe("DetailPanel tab switching", () => {
  it("switches to the details tab on click", () => {
    const target = mountPanel(item({ kind: "text", textContent: "hello body" }));
    const tabs = [...target.querySelectorAll<HTMLButtonElement>(".detail-tabs button")];
    tabs.find((button) => button.textContent?.trim() === t("detail.details"))!.click();
    flushSync();

    const active = target.querySelector(".detail-tabs button.active");
    expect(active?.textContent?.trim()).toBe(t("detail.details"));
  });
});

describe("DetailPanel Ctrl+S save", () => {
  it("saves the content edit on Ctrl+S and exits edit mode", async () => {
    const onsaveedit = vi.fn(async () => true);
    const target = mountPanel(item({ kind: "text", textContent: "hello body" }), { onsaveedit });
    [...target.querySelectorAll<HTMLButtonElement>(".detail-actions button")]
      .find((button) => button.textContent?.trim() === t("edit.edit"))!
      .click();
    flushSync();

    window.dispatchEvent(
      new KeyboardEvent("keydown", { key: "s", ctrlKey: true, cancelable: true }),
    );
    await settle();

    expect(onsaveedit).toHaveBeenCalledWith("record", "hello body");
    expect(target.querySelector(".code-input")).toBeNull();
  });

  it("ignores Ctrl+S outside edit mode", async () => {
    const onsaveedit = vi.fn(async () => true);
    mountPanel(item({ kind: "text", textContent: "hello body" }), { onsaveedit });

    window.dispatchEvent(
      new KeyboardEvent("keydown", { key: "s", ctrlKey: true, cancelable: true }),
    );
    await settle();

    expect(onsaveedit).not.toHaveBeenCalled();
  });
});

describe("DetailPanel pending saves", () => {
  it.each(["different-record", "cancel-reopen", "cancel-reopen-same", "draft-edited", "unchanged"])(
    "retains a newer draft while an old save finishes (%s)",
    async (change) => {
      const target = document.createElement("div");
      document.body.append(target);
      const out: DetailProbeState = {};
      let finish!: (ok: boolean) => void;
      const save = vi.fn(
        () =>
          new Promise<boolean>((resolve) => {
            finish = resolve;
          }),
      );
      const original = item({ id: "old", textContent: "original body" });
      const app = mount(Probe, { target, props: { out, initial: original, save } });
      cleanups.push(async () => {
        await unmount(app);
        target.remove();
      });
      flushSync();
      const begin = () => {
        [...target.querySelectorAll<HTMLButtonElement>(".detail-actions button")]
          .find((button) => button.textContent?.trim() === t("edit.edit"))!
          .click();
        flushSync();
      };
      begin();
      target.querySelector<HTMLButtonElement>(".edit-save")!.click();
      expect(save).toHaveBeenCalledWith("old", "original body");
      if (change === "different-record") {
        out.setItem!(item({ id: "new", textContent: "new body" }));
        flushSync();
        begin();
      } else if (change.startsWith("cancel-reopen")) {
        target.querySelector<HTMLButtonElement>(".edit-cancel")!.click();
        flushSync();
        begin();
      }
      const expectedDraft =
        change === "cancel-reopen-same" || change === "unchanged"
          ? "original body"
          : "UNSAVED NEW DRAFT";
      const draft = target.querySelector<HTMLElement>(".code-input")!;
      draft.textContent = expectedDraft;
      draft.dispatchEvent(new Event("input", { bubbles: true }));
      flushSync();
      finish(true);
      for (let i = 0; i < 12; i++) {
        await Promise.resolve();
        flushSync();
      }
      if (change === "unchanged") expect(target.querySelector(".code-input")).toBeNull();
      else
        expect(target.querySelector<HTMLElement>(".code-input")?.textContent).toBe(expectedDraft);
    },
  );
});

describe("DetailPanel code language override", () => {
  const enterEdit = (target: HTMLElement) => {
    [...target.querySelectorAll<HTMLButtonElement>(".detail-actions button")]
      .find((button) => button.textContent?.trim() === t("edit.edit"))!
      .click();
    flushSync();
  };
  const languageTrigger = (target: HTMLElement) =>
    target.querySelector<HTMLButtonElement>(".code-editor-toolbar .custom-select button")!;
  const languageTriggerLabel = (target: HTMLElement) =>
    languageTrigger(target).querySelector(".custom-select-value")?.textContent?.trim();
  const chooseLanguage = async (target: HTMLElement, label: string) => {
    languageTrigger(target).click();
    flushSync();
    [...target.querySelectorAll<HTMLButtonElement>('[role="option"]')]
      .find((button) => button.textContent?.trim() === label)!
      .click();
    flushSync();
    await settle();
  };

  it("applies the stored language in the preview label and the editor", async () => {
    const target = mountPanel(
      // Content itself auto-detects as JavaScript; the stored override wins.
      item({ textContent: "const value = 1;", metadataJson: '{"codeLanguage":"Python"}' }),
    );
    await settle();
    expect(target.querySelector(".code-lang-label")?.textContent?.trim()).toBe("Python");

    enterEdit(target);
    expect(languageTriggerLabel(target)).toBe("Python");
  });

  it("falls back to auto detection when no override is stored", async () => {
    const target = mountPanel(item({ textContent: "const value = 1;" }));
    await settle();
    enterEdit(target);
    // AUTO resolves to the detected language for the editor session.
    expect(languageTriggerLabel(target)).toBe("JavaScript");
  });

  it("persists a manual choice through oncodelanguagechange", async () => {
    const oncodelanguagechange = vi.fn();
    const target = mountPanel(item({ textContent: "const value = 1;" }), { oncodelanguagechange });
    await settle();
    enterEdit(target);

    await chooseLanguage(target, "Rust");
    expect(oncodelanguagechange).toHaveBeenCalledWith("record", "Rust");
  });

  it("offers the selector for plain-text edits that miss code detection", async () => {
    const oncodelanguagechange = vi.fn();
    const target = mountPanel(item({ textContent: "hello body" }), { oncodelanguagechange });
    await settle();
    enterEdit(target);

    expect(languageTriggerLabel(target)).toBe("text");
    await chooseLanguage(target, "Python");
    expect(oncodelanguagechange).toHaveBeenCalledWith("record", "Python");
  });
});

describe("DetailPanel editor trailing break", () => {
  const enterEdit = (target: HTMLElement) => {
    [...target.querySelectorAll<HTMLButtonElement>(".detail-actions button")]
      .find((button) => button.textContent?.trim() === t("edit.edit"))!
      .click();
    flushSync();
  };

  const paste = (draft: HTMLElement, text: string) => {
    const event = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(event, "clipboardData", {
      value: { getData: () => text },
    });
    draft.dispatchEvent(event);
    flushSync();
  };

  it.each(["alpha\u200b", "alpha\n\u200b", "\u200b"])(
    "preserves a real trailing zero-width character in %j after editing and saving",
    async (body) => {
      const onsaveedit = vi.fn(async () => true);
      const target = mountPanel(item({ textContent: body }), { onsaveedit });
      await settle();
      enterEdit(target);
      await settle();
      const draft = target.querySelector<HTMLElement>(".code-input")!;
      const range = document.createRange();
      range.setStart(draft.firstChild!, 0);
      range.collapse(true);
      range.insertNode(document.createTextNode("edited "));
      draft.dispatchEvent(new Event("input", { bubbles: true }));
      flushSync();
      target.querySelector<HTMLButtonElement>(".edit-save")!.click();
      await settle();
      expect(onsaveedit).toHaveBeenCalledWith("record", `edited ${body}`);
    },
  );

  it("preserves a pasted trailing zero-width character", async () => {
    const onsaveedit = vi.fn(async () => true);
    const target = mountPanel(item({ textContent: "alpha" }), { onsaveedit });
    await settle();
    enterEdit(target);
    await settle();
    paste(target.querySelector<HTMLElement>(".code-input")!, "beta\u200b");
    target.querySelector<HTMLButtonElement>(".edit-save")!.click();
    await settle();
    expect(onsaveedit).toHaveBeenCalledWith("record", "alphabeta\u200b");
  });

  it("does not save the display marker when continuing a trailing line", async () => {
    const onsaveedit = vi.fn(async () => true);
    const target = mountPanel(item({ textContent: "alpha\n" }), { onsaveedit });
    await settle();
    enterEdit(target);
    await settle();
    paste(target.querySelector<HTMLElement>(".code-input")!, "next");
    target.querySelector<HTMLButtonElement>(".edit-save")!.click();
    await settle();
    expect(onsaveedit).toHaveBeenCalledWith("record", "alpha\nnext");
  });

  it("keeps a trailing break visible with a display-only zero-width space", async () => {
    const target = mountPanel(item({ textContent: "const a = 1;" }));
    await settle();
    enterEdit(target);

    const draft = target.querySelector<HTMLElement>(".code-input")!;
    // Without the zero-width space, pre-wrap collapses the forced break at
    // the very end into no line box — Enter looked like a no-op.
    draft.textContent = "const a = 1;\n";
    draft.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    expect(draft.textContent).toBe("const a = 1;\n\u200b");
    expect(target.querySelectorAll(".line-numbers span")).toHaveLength(2);

    // Removing the break removes the mirror again.
    draft.textContent = "const a = 1;";
    draft.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    expect(draft.textContent).toBe("const a = 1;");
    expect(target.querySelectorAll(".line-numbers span")).toHaveLength(1);
  });

  it("saves the clean content without the zero-width space", async () => {
    const onsaveedit = vi.fn(async () => true);
    const target = mountPanel(item({ textContent: "const a = 1;" }), { onsaveedit });
    await settle();
    enterEdit(target);

    const draft = target.querySelector<HTMLElement>(".code-input")!;
    draft.textContent = "const a = 1;\n";
    draft.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();

    target.querySelector<HTMLButtonElement>(".edit-save")!.click();
    flushSync();
    await settle();
    // String.trim does not strip U+200B, so this fails if the display-only
    // mirror ever leaks into the saved content.
    expect(onsaveedit).toHaveBeenCalledWith("record", "const a = 1;");
  });
});

describe("DetailPanel truncated captures", () => {
  it("shows the truncation notice and the original size", async () => {
    const target = mountPanel(
      item({
        textContent: "prefix body",
        truncated: true,
        originalSizeBytes: 1_572_864,
        sizeLabel: "11 chars",
      }),
    );
    await settle();
    expect(target.querySelector(".truncated-notice")?.textContent?.trim()).toBe(
      t("detail.truncatedNotice"),
    );

    [...target.querySelectorAll<HTMLButtonElement>(".detail-tabs button")]
      .find((button) => button.textContent?.trim() === t("detail.details"))!
      .click();
    flushSync();

    expect(target.querySelector(".truncated-badge")?.textContent?.trim()).toBe(t("card.truncated"));
    expect(target.textContent).toContain(t("detail.originalSize"));
    expect(target.textContent).toContain("1.5 MB");
  });

  it("omits the truncation notice for complete records", async () => {
    const target = mountPanel(item({ textContent: "complete body" }));
    await settle();
    expect(target.querySelector(".truncated-notice")).toBeNull();
  });
});

describe("DetailPanel text transform entry", () => {
  it("offers copy and paste transforms from the action row", async () => {
    const ontransform = vi.fn();
    const ontransformpaste = vi.fn();
    const target = mountPanel(item({ textContent: "hello" }), {
      ontransform,
      ontransformpaste,
    });
    await settle();

    const transformButton = [
      ...target.querySelectorAll<HTMLButtonElement>(".detail-actions button"),
    ].find((button) => button.textContent?.trim() === t("card.transform"))!;
    expect(transformButton).toBeDefined();

    transformButton.click();
    flushSync();
    const copyParent = [
      ...target.querySelectorAll<HTMLElement>(".context-menu .menu-item-parent"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transformCopy"))!;
    expect(copyParent).toBeDefined();
    copyParent.dispatchEvent(new MouseEvent("mouseenter"));
    flushSync();
    const copyAction = [
      ...target.querySelectorAll<HTMLButtonElement>(".context-menu .submenu button"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transformStripHtml"))!;
    expect(copyAction).toBeDefined();
    copyAction.click();
    flushSync();
    expect(ontransform).toHaveBeenCalledWith("record", "stripHtml");
    expect(transformMenu(target)).toBeNull();

    transformButton.click();
    flushSync();
    const pasteParent = [
      ...target.querySelectorAll<HTMLElement>(".context-menu .menu-item-parent"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transformPaste"))!;
    expect(pasteParent).toBeDefined();
    pasteParent.dispatchEvent(new MouseEvent("mouseenter"));
    flushSync();
    const pasteAction = [
      ...target.querySelectorAll<HTMLButtonElement>(".context-menu .submenu button"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transformJsonCompact"))!;
    expect(pasteAction).toBeDefined();
    pasteAction.click();
    flushSync();
    expect(ontransformpaste).toHaveBeenCalledWith("record", "jsonCompact");
    expect(transformMenu(target)).toBeNull();
  });
});

function transformMenu(target: HTMLElement): HTMLElement | null {
  return target.querySelector<HTMLElement>(".context-menu");
}
