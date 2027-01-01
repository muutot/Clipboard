import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import MainPage from "./+page.svelte";
import type { PersistedClipboardItem } from "#lib/types/clipboard.ts";

const bridge = vi.hoisted(() => ({
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
  invoke: vi.fn(async (_name: string, _args?: unknown): Promise<unknown> => null),
  openSettings: vi.fn(async () => {}),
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
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    label: "main",
    setAlwaysOnTop: async () => {},
    setDecorations: async () => {},
    onMoved: async () => () => {},
    onResized: async () => () => {},
    onFocusChanged: async () => () => {},
  }),
}));
vi.mock("#lib/services/runtime.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/runtime.ts")>()),
  isTauriRuntime: () => false,
}));
vi.mock("#lib/services/settings-window.ts", () => ({
  openSettingsWindow: bridge.openSettings,
}));

let app: ReturnType<typeof mount> | undefined;
let target: HTMLDivElement;

async function settle() {
  flushSync();
  await vi.advanceTimersByTimeAsync(0);
  for (let i = 0; i < 8; i++) {
    await Promise.resolve();
    flushSync();
  }
}

const emit = (name: string, payload: unknown) => bridge.listeners.get(name)?.({ payload });

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  bridge.listeners.clear();
  bridge.openSettings.mockClear();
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
  app = undefined;
  target?.remove();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

async function open() {
  target = document.createElement("div");
  document.body.append(target);
  app = mount(MainPage, { target });
  await settle();
}

describe("main capture notice strip", () => {
  it("shows the reason, opens the matching settings section and can be dismissed", async () => {
    await open();
    expect(target.querySelector(".capture-notice")).toBeNull();

    emit("capture-notice", { reason: "sensitiveContent", sensitiveKind: "jwt" });
    await settle();
    expect(target.querySelector(".capture-notice-message")?.textContent).toBe(
      "This copy looks like a JWT and was not saved.",
    );
    expect(target.querySelector(".app-shell")?.classList.contains("has-capture-notice")).toBe(true);

    emit("capture-notice", { reason: "sensitiveContent", sensitiveKind: "unknown" });
    await settle();
    expect(target.querySelector(".capture-notice-message")?.textContent).toBe(
      "This copy matched a sensitive-content rule and was not saved.",
    );

    target.querySelector<HTMLButtonElement>(".capture-notice-action")!.click();
    await settle();
    expect(bridge.openSettings).toHaveBeenCalledWith("capture_privacy");

    target.querySelector<HTMLButtonElement>(".capture-notice-close")!.click();
    await settle();
    expect(target.querySelector(".capture-notice")).toBeNull();
    expect(target.querySelector(".app-shell")?.classList.contains("has-capture-notice")).toBe(
      false,
    );
  });

  it("ignores malformed payloads and clears on a successful capture", async () => {
    await open();
    emit("capture-notice", { reason: "unknown" });
    await settle();
    expect(target.querySelector(".capture-notice")).toBeNull();

    emit("capture-notice", { reason: "paused", text: "secret body" });
    await settle();
    expect(target.querySelector(".capture-notice-message")?.textContent).toBe(
      "Capture is paused, so new clipboard content is not saved.",
    );
    expect(target.textContent).not.toContain("secret body");

    emit("clipboard-item-added", {
      id: "notice-clear",
      kind: "text",
      title: "new item",
      textContent: "new item",
      contentHash: "notice-clear",
      sourceApp: "test",
      sizeBytes: 8,
      createdAtMs: 1,
      lastUsedAtMs: 1,
      isFavorite: false,
    } as PersistedClipboardItem);
    await settle();
    expect(target.querySelector(".capture-notice")).toBeNull();
  });
});
