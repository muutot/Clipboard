import { flushSync, mount, unmount } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import MainPage from "./+page.svelte";
import type { PersistedClipboardItem } from "#lib/types/clipboard.ts";

type EventHandler = (event: { payload: unknown }) => void;

const bridge = vi.hoisted(() => ({
  listeners: new Map<string, EventHandler>(),
  listAllTags: vi.fn(async () => [
    { name: "urgent", count: 1, color: "" },
    { name: "work", count: 1, color: "#ff0000" },
  ]),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (event: string, handler: EventHandler) => {
    bridge.listeners.set(event, handler);
    return () => bridge.listeners.delete(event);
  }),
}));

vi.mock("#lib/services/clipboard.ts", async (importOriginal) => {
  const actual = await importOriginal<typeof import("#lib/services/clipboard.ts")>();
  return { ...actual, listAllTags: bridge.listAllTags };
});

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
  bridge.listeners.clear();
  bridge.listAllTags.mockClear();
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  vi.unstubAllGlobals();
});

async function settle(rounds = 16) {
  for (let i = 0; i < rounds; i++) {
    await Promise.resolve();
    flushSync();
  }
}

function record(id: string, tags: string[]): PersistedClipboardItem {
  return {
    id,
    kind: "text",
    title: `title ${id}`,
    textContent: `title ${id}`,
    contentHash: `hash-${id}`,
    sourceApp: "test",
    sizeBytes: 10,
    createdAtMs: 1,
    lastUsedAtMs: 1,
    isFavorite: false,
    metadataJson: JSON.stringify({ tags }),
  } as PersistedClipboardItem;
}

describe("main window toolbar tag filter", () => {
  it("lists backend tags, filters history by a chosen tag, and clears in one click", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    const target = document.createElement("div");
    document.body.append(target);
    const app = mount(MainPage, { target });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    flushSync();
    await settle();

    bridge.listeners.get("clipboard-item-added")?.({ payload: record("tagged-work", ["work"]) });
    flushSync();
    await settle();

    const toggles = target.querySelectorAll<HTMLButtonElement>(".filter-dropdown-btn");
    const tagToggle = toggles[2]!;
    tagToggle.click();
    flushSync();
    const option = [
      ...target.querySelectorAll<HTMLButtonElement>(".dropdown-popover [role='menuitem']"),
    ].find((item) => item.textContent?.trim() === "work");
    expect(option).toBeDefined();
    option!.click();
    flushSync();
    await settle();

    expect(tagToggle.textContent?.trim()).toBe("work");
    expect(tagToggle.classList.contains("active")).toBe(true);
    const visibleIds = [...target.querySelectorAll<HTMLElement>("[data-id]")].map(
      (row) => row.dataset.id,
    );
    expect(visibleIds).toEqual(["tagged-work"]);

    const clear = target.querySelector<HTMLButtonElement>(".filter-clear-btn")!;
    expect(clear.getAttribute("aria-label")).toBe("Clear tag filter");
    clear.click();
    flushSync();
    await settle();

    expect(tagToggle.textContent?.trim()).toBe("Tags");
    expect(target.querySelector(".filter-clear-btn")).toBeNull();
    expect(target.querySelectorAll<HTMLElement>("[data-id]").length).toBeGreaterThan(1);
  });
});
