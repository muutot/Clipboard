import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { locale } from "#lib/i18n/index.ts";
import type { ClipboardItem } from "#lib/types/clipboard.ts";
import ClipboardCard from "./ClipboardCard.svelte";

function item(overrides: Partial<ClipboardItem> = {}): ClipboardItem {
  return {
    id: "item",
    kind: "text",
    title: "Release notes",
    preview: "Release notes",
    textContent: "Release notes",
    sourceApp: "test",
    sourceTone: "neutral",
    sizeLabel: "1 B",
    createdAt: 0,
    favorite: false,
    ...overrides,
  };
}

let host: HTMLDivElement;
let app: ReturnType<typeof mount> | null = null;

function render(record: ClipboardItem) {
  host = document.createElement("div");
  document.body.append(host);
  app = mount(ClipboardCard, {
    target: host,
    props: {
      item: record,
      index: 0,
      now: 0,
      selected: false,
      checked: false,
      showCheckbox: false,
      onselect: vi.fn(),
      ontoggleSelect: vi.fn(),
      ontoggleFavorite: vi.fn(),
      ondelete: vi.fn(),
      oncopy: vi.fn(),
      ondetail: vi.fn(),
      onedit: vi.fn(),
      onsaveedit: vi.fn(),
      onplainpaste: vi.fn(),
      onformatpaste: vi.fn(),
      oncleanpaste: vi.fn(),
      ondblclickpaste: vi.fn(),
      onsaveasnew: vi.fn(),
      oncanceledit: vi.fn(),
    },
  });
  flushSync();
}

beforeEach(() => {
  locale.set("en");
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

afterEach(async () => {
  if (app) await unmount(app);
  app = null;
  host?.remove();
  vi.unstubAllGlobals();
});

describe("ClipboardCard search match", () => {
  it("shows the matched OCR field and highlights the keyword in the excerpt", () => {
    render(
      item({
        id: "receipt",
        kind: "image",
        title: "Receipt screenshot",
        searchMatch: {
          field: "ocr",
          excerpt: "发票号码 20260101",
          terms: ["发票号码"],
        },
      }),
    );

    expect(host.querySelector(".search-match-field")?.textContent).toBe("OCR");
    expect(host.querySelector(".search-match-text")?.textContent).toBe("发票号码 20260101");
    expect(host.querySelector(".search-match-text mark")?.textContent).toBe("发票号码");
    expect(host.querySelector(".search-match")?.getAttribute("title")).toBe("发票号码 20260101");
  });

  it("highlights matching query terms in the title and preview", () => {
    render(
      item({
        title: "Release notes",
        textContent: "Release notes\nSecond line",
        searchMatch: {
          field: "title",
          excerpt: "Release notes",
          terms: ["release"],
        },
      }),
    );

    expect(host.querySelector(".text-preview mark")?.textContent).toBe("Release");
  });
});
