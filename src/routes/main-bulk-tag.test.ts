import { flushSync, mount, unmount } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import MainPage from "./+page.svelte";
import { t } from "#lib/i18n/index.ts";
import type { PersistedClipboardItem } from "#lib/types/clipboard.ts";

const bridge = vi.hoisted(() => ({
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
  invoke: vi.fn(async (_name: string, _args?: unknown): Promise<unknown> => true),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: bridge.invoke,
  convertFileSrc: (path: string) => path,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name, callback) => {
    bridge.listeners.set(name, callback);
    return () => bridge.listeners.delete(name);
  }),
}));

const cleanups: (() => Promise<void>)[] = [];
Object.defineProperty(HTMLDialogElement.prototype, "showModal", {
  configurable: true,
  value(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  },
});
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
  bridge.listeners.clear();
  bridge.invoke.mockReset().mockResolvedValue(true);
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  vi.unstubAllGlobals();
});

async function settle(rounds = 16) {
  for (let i = 0; i < rounds; i++) {
    await Promise.resolve();
    flushSync();
  }
}

function stubResizeObserver() {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
}

function record(id: string): PersistedClipboardItem {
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
  } as PersistedClipboardItem;
}

describe("main window bulk tagging", () => {
  it("opens from the bulk bar and Ctrl+T, closes on Escape, and applies tags", async () => {
    stubResizeObserver();
    const target = document.createElement("div");
    document.body.append(target);
    const app = mount(MainPage, { target });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    flushSync();
    await settle();

    const first = record("bulk-a");
    const second = record("bulk-b");
    bridge.listeners.get("clipboard-item-added")?.({ payload: first });
    bridge.listeners.get("clipboard-item-added")?.({ payload: second });
    flushSync();
    await settle();
    Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
    bridge.invoke.mockImplementation(async (name: string) => {
      if (name === "list_all_tags") return [{ name: "work", count: 2, color: "" }];
      return true;
    });

    for (const id of [first.id, second.id]) {
      target
        .querySelector<HTMLElement>(`[data-id="${id}"] .card-select`)!
        .dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: true }));
      flushSync();
    }

    const bulkButton = [...target.querySelectorAll<HTMLButtonElement>(".bulk-bar button")].find(
      (candidate) => candidate.textContent?.trim() === t("bulk.tag"),
    );
    expect(bulkButton).toBeDefined();
    bulkButton!.click();
    await settle();
    expect(target.querySelector("dialog.bulk-tag-dialog")).not.toBeNull();

    const dialog = target.querySelector<HTMLDialogElement>("dialog.bulk-tag-dialog")!;
    dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await settle();
    expect(target.querySelector("dialog.bulk-tag-dialog")).toBeNull();

    window.dispatchEvent(new KeyboardEvent("keydown", { key: "t", ctrlKey: true }));
    await settle();
    const reopened = target.querySelector<HTMLDialogElement>("dialog.bulk-tag-dialog");
    expect(reopened).not.toBeNull();

    const input = reopened!.querySelector<HTMLInputElement>(".entry input")!;
    input.value = "urgent";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    const apply = [...reopened!.querySelectorAll<HTMLButtonElement>("footer button")].find(
      (candidate) => candidate.textContent?.trim() === t("bulk.tagApply"),
    )!;
    apply.click();
    await settle();

    expect(bridge.invoke).toHaveBeenCalledWith("batch_add_tags", {
      ids: [first.id, second.id],
      tags: ["urgent"],
    });
    expect(target.querySelector("dialog.bulk-tag-dialog")).toBeNull();
    expect(target.querySelector(".bulk-bar")).toBeNull();
    expect(target.textContent).toContain("urgent");
  });
});
