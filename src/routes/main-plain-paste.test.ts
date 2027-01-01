import { flushSync, mount, unmount } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import MainPage from "./+page.svelte";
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
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
  bridge.listeners.clear();
  bridge.invoke.mockReset().mockResolvedValue(true);
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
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

async function openWithRecord(record: PersistedClipboardItem) {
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
  bridge.listeners.get("clipboard-item-added")?.({ payload: record });
  flushSync();
  Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
  bridge.invoke.mockImplementation(async (name: string, rawArgs?: unknown) => {
    if (name === "get_clipboard_item") {
      const id = (rawArgs as { id?: string } | undefined)?.id;
      return id === record.id ? record : null;
    }
    if (name === "get_runtime_info") {
      return { capabilities: { quickPaste: true } };
    }
    if (name === "paste_to_previous_application") return true;
    return true;
  });
  const card = target.querySelector<HTMLElement>(`[data-id="${record.id}"]`)!;
  card
    .querySelector<HTMLElement>(".card-select")!
    .dispatchEvent(new MouseEvent("click", { bubbles: true }));
  flushSync();
  return target;
}

const record = {
  id: "plain-paste-record",
  kind: "text",
  title: "plain title",
  textContent: "plain body",
  htmlContent: "<b>plain body</b>",
  contentHash: "plain-hash",
  sourceApp: "test",
  sizeBytes: 10,
  createdAtMs: 1,
  lastUsedAtMs: 1,
  isFavorite: false,
} as PersistedClipboardItem;

describe("main window plain-text paste shortcut", () => {
  it("plain-pastes the selected item instead of the rich format", async () => {
    const target = await openWithRecord(record);
    window.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "v",
        ctrlKey: true,
        shiftKey: true,
        bubbles: true,
        cancelable: true,
      }),
    );
    await settle();

    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_text", { text: "plain body" });
    expect(bridge.invoke).not.toHaveBeenCalledWith("write_clipboard_html", expect.anything());
    expect(bridge.invoke).toHaveBeenCalledWith("paste_to_previous_application", undefined);
    target.remove();
  });

  it("leaves Ctrl+Shift+V native inside the search input", async () => {
    const target = await openWithRecord(record);
    const input = target.querySelector<HTMLInputElement>(".search-box input")!;
    input.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "v",
        ctrlKey: true,
        shiftKey: true,
        bubbles: true,
        cancelable: true,
      }),
    );
    await settle();

    expect(bridge.invoke).not.toHaveBeenCalledWith("write_clipboard_text", expect.anything());
    expect(bridge.invoke).not.toHaveBeenCalledWith(
      "paste_to_previous_application",
      expect.anything(),
    );
    target.remove();
  });
});
