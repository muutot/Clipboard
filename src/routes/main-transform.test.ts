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

describe("main window text transforms", () => {
  it("transforms a text record from the card context submenu and copies the result", async () => {
    stubResizeObserver();
    const target = document.createElement("div");
    document.body.append(target);
    const app = mount(MainPage, { target });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    flushSync();
    const record = {
      id: "transform-record",
      kind: "text",
      title: "HELLO WORLD",
      textContent: "HELLO WORLD",
      contentHash: "transform-hash",
      sourceApp: "test",
      sizeBytes: 11,
      createdAtMs: 1,
      lastUsedAtMs: 1,
      isFavorite: false,
    } as PersistedClipboardItem;
    bridge.listeners.get("clipboard-item-added")?.({ payload: record });
    flushSync();
    Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
    bridge.invoke.mockImplementation(async (name: string, rawArgs?: unknown) => {
      if (name === "transform_text") {
        const args = rawArgs as Record<string, unknown> | undefined;
        return { input: args?.input, operation: args?.operation, result: "hello world" };
      }
      return true;
    });

    const card = target.querySelector<HTMLElement>(`[data-id="${record.id}"]`)!;
    card.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 12, clientY: 12 }));
    flushSync();
    const parent = [
      ...target.querySelectorAll<HTMLElement>(".context-menu .menu-item-parent"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transform"));
    expect(parent).toBeDefined();
    parent!.dispatchEvent(new MouseEvent("mouseenter"));
    flushSync();
    const action = [
      ...target.querySelectorAll<HTMLButtonElement>(".context-menu .submenu button"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transformLowerCase"));
    expect(action).toBeDefined();
    action!.click();
    await settle();

    expect(bridge.invoke).toHaveBeenCalledWith("transform_text", {
      operation: "toLowerCase",
      input: "HELLO WORLD",
    });
    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_text", { text: "hello world" });
  });

  it("transforms and pastes a record through the card context submenu", async () => {
    stubResizeObserver();
    const target = document.createElement("div");
    document.body.append(target);
    const app = mount(MainPage, { target });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    flushSync();
    const record = {
      id: "transform-paste-record",
      kind: "text",
      title: "HELLO WORLD",
      textContent: "HELLO WORLD",
      contentHash: "transform-paste-hash",
      sourceApp: "test",
      sizeBytes: 11,
      createdAtMs: 1,
      lastUsedAtMs: 1,
      isFavorite: false,
    } as PersistedClipboardItem;
    bridge.listeners.get("clipboard-item-added")?.({ payload: record });
    flushSync();
    Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
    bridge.invoke.mockImplementation(async (name: string, rawArgs?: unknown) => {
      if (name === "transform_text") {
        const args = rawArgs as Record<string, unknown> | undefined;
        return { input: args?.input, operation: args?.operation, result: "hello world" };
      }
      return true;
    });

    const card = target.querySelector<HTMLElement>(`[data-id="${record.id}"]`)!;
    card.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 12, clientY: 12 }));
    flushSync();
    const parent = [
      ...target.querySelectorAll<HTMLElement>(".context-menu .menu-item-parent"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transformPaste"));
    expect(parent).toBeDefined();
    parent!.dispatchEvent(new MouseEvent("mouseenter"));
    flushSync();
    const action = [
      ...target.querySelectorAll<HTMLButtonElement>(".context-menu .submenu button"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transformLowerCase"));
    expect(action).toBeDefined();
    action!.click();
    await settle();

    expect(bridge.invoke).toHaveBeenCalledWith("transform_text", {
      operation: "toLowerCase",
      input: "HELLO WORLD",
    });
    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_text", { text: "hello world" });
    expect(bridge.invoke).toHaveBeenCalledWith("paste_to_previous_application", undefined);
  });

  it("exposes the remaining transforms in a nested More submenu", async () => {
    stubResizeObserver();
    const target = document.createElement("div");
    document.body.append(target);
    const app = mount(MainPage, { target });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    flushSync();
    const record = {
      id: "transform-more-record",
      kind: "text",
      title: "hello",
      textContent: "hello",
      contentHash: "transform-more-hash",
      sourceApp: "test",
      sizeBytes: 5,
      createdAtMs: 1,
      lastUsedAtMs: 1,
      isFavorite: false,
    } as PersistedClipboardItem;
    bridge.listeners.get("clipboard-item-added")?.({ payload: record });
    flushSync();
    Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
    bridge.invoke.mockImplementation(async (name: string, rawArgs?: unknown) => {
      if (name === "transform_text") {
        const args = rawArgs as Record<string, unknown> | undefined;
        return {
          input: args?.input,
          operation: args?.operation,
          result: "5d41402abc4b2a76b9719d911017c592",
        };
      }
      return true;
    });

    const card = target.querySelector<HTMLElement>(`[data-id="${record.id}"]`)!;
    card.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 12, clientY: 12 }));
    flushSync();
    const transformParent = [
      ...target.querySelectorAll<HTMLElement>(".context-menu .menu-item-parent"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transform"));
    transformParent!.dispatchEvent(new MouseEvent("mouseenter"));
    flushSync();
    const moreParent = [
      ...target.querySelectorAll<HTMLElement>(".context-menu .menu-item-parent"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transformMore"));
    expect(moreParent).toBeDefined();
    moreParent!.dispatchEvent(new MouseEvent("mouseenter"));
    flushSync();
    const action = [
      ...target.querySelectorAll<HTMLButtonElement>(".context-menu .submenu button"),
    ].find((candidate) => candidate.textContent?.trim() === t("card.transformMd5"));
    expect(action).toBeDefined();
    action!.click();
    await settle();

    expect(bridge.invoke).toHaveBeenCalledWith("transform_text", {
      operation: "md5",
      input: "hello",
    });
    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_text", {
      text: "5d41402abc4b2a76b9719d911017c592",
    });
  });

  it("does not offer text transforms for media records", async () => {
    stubResizeObserver();
    const target = document.createElement("div");
    document.body.append(target);
    const app = mount(MainPage, { target });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    flushSync();
    const record = {
      id: "image-record",
      kind: "image",
      title: "image.png",
      contentHash: "image-hash",
      resourcePath: "C:/fixture/image.png",
      sourceApp: "test",
      sizeBytes: 20,
      createdAtMs: 1,
      lastUsedAtMs: 1,
      isFavorite: false,
    } as PersistedClipboardItem;
    bridge.listeners.get("clipboard-item-added")?.({ payload: record });
    flushSync();

    const card = target.querySelector<HTMLElement>(`[data-id="${record.id}"]`)!;
    card.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 12, clientY: 12 }));
    flushSync();
    expect(
      [...target.querySelectorAll<HTMLElement>(".context-menu .menu-item-parent")].some(
        (candidate) => candidate.textContent?.trim() === t("card.transform"),
      ),
    ).toBe(false);
  });
});
