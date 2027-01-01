import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import MainPage from "./+page.svelte";
import type { HotkeyRegistrationFailure } from "#lib/services/hotkey-notice.ts";

const bridge = vi.hoisted(() => ({
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
  failures: vi.fn<() => Promise<HotkeyRegistrationFailure[]>>(),
  dismiss: vi.fn(async () => {}),
  openSettings: vi.fn(async () => {}),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, callback: (event: { payload: unknown }) => void) => {
    bridge.listeners.set(name, callback);
    return () => bridge.listeners.delete(name);
  }),
}));
vi.mock("#lib/services/keyboard.ts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("#lib/services/keyboard.ts")>()),
  getHotkeyRegistrationFailures: bridge.failures,
  dismissHotkeyRegistrationFailures: bridge.dismiss,
}));
vi.mock("#lib/services/settings-window.ts", () => ({
  openSettingsWindow: bridge.openSettings,
}));

let app: ReturnType<typeof mount> | undefined;
let target: HTMLDivElement;

async function settle(rounds = 16) {
  for (let i = 0; i < rounds; i++) {
    await Promise.resolve();
    flushSync();
  }
}

async function open() {
  target = document.createElement("div");
  document.body.append(target);
  app = mount(MainPage, { target });
  flushSync();
  await settle();
}

const emit = (name: string, payload: unknown) => bridge.listeners.get(name)?.({ payload });
const messageTexts = () =>
  [...target.querySelectorAll(".hotkey-notice-message")].map((message) =>
    message.textContent?.trim(),
  );

beforeEach(() => {
  bridge.listeners.clear();
  bridge.failures.mockReset().mockResolvedValue([]);
  bridge.dismiss.mockClear();
  bridge.openSettings.mockClear();
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
    measureText: (text: string) => ({ width: text.length * 7 }),
  } as unknown as CanvasRenderingContext2D);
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
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("main window hotkey registration notice", () => {
  it("shows a rollback failure, opens shortcut settings and dismisses through the backend", async () => {
    await open();
    expect(target.querySelector(".hotkey-notice")).toBeNull();

    emit("hotkey-registration-failed", {
      action: "toggleWindow",
      error: "RegisterHotKey failed for id=1",
      fallback: "previous",
      restoredShortcuts: ["Alt+C"],
    });
    await settle();
    expect(messageTexts()).toEqual([
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. Restored previous binding: Alt+C',
    ]);
    expect(target.querySelector(".app-shell")?.classList.contains("has-hotkey-notice")).toBe(true);

    target.querySelector<HTMLButtonElement>(".hotkey-notice-action")!.click();
    await settle();
    expect(bridge.openSettings).toHaveBeenCalledWith("keyboard_system");

    target.querySelector<HTMLButtonElement>(".hotkey-notice-close")!.click();
    await settle();
    expect(bridge.dismiss).toHaveBeenCalledTimes(1);
    expect(target.querySelector(".hotkey-notice")).toBeNull();
    expect(target.querySelector(".app-shell")?.classList.contains("has-hotkey-notice")).toBe(false);
  });

  it("ignores malformed payloads, updates per action and clears on the backend event", async () => {
    await open();
    emit("hotkey-registration-failed", { action: "", error: "malformed" });
    emit("hotkey-registration-failed", "not-an-object");
    await settle();
    expect(target.querySelector(".hotkey-notice")).toBeNull();

    emit("hotkey-registration-failed", {
      action: "toggleWindow",
      error: "occupied",
      fallback: "disabled",
      restoredShortcuts: [],
    });
    await settle();
    expect(messageTexts()).toEqual([
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. The binding was disabled.',
    ]);

    emit("hotkey-registration-failed", {
      action: "toggleWindow",
      error: "occupied",
      fallback: "previous",
      restoredShortcuts: ["Alt+C"],
    });
    emit("hotkey-registration-failed", {
      action: "toggleFloatPanel",
      error: "occupied",
      fallback: "default",
      restoredShortcuts: ["Alt+V"],
    });
    await settle();
    expect(messageTexts()).toEqual([
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. Restored previous binding: Alt+C',
      '"Toggle or hide float panel" failed to register — another app may already own this shortcut. Restored default binding: Alt+V',
    ]);

    emit("hotkey-registration-cleared", null);
    await settle();
    expect(target.querySelector(".hotkey-notice")).toBeNull();
  });

  it("loads startup failures from the backend when no event was observed", async () => {
    bridge.failures.mockResolvedValueOnce([
      {
        action: "toggleWindow",
        error: "occupied",
        fallback: "disabled",
        restoredShortcuts: [],
      },
    ]);
    await open();

    expect(messageTexts()).toEqual([
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. The binding was disabled.',
    ]);
  });

  it("keeps a failure event received during the startup read over the stale response", async () => {
    let resolveFailures!: (value: HotkeyRegistrationFailure[]) => void;
    bridge.failures.mockReturnValueOnce(
      new Promise((resolve) => {
        resolveFailures = resolve;
      }),
    );
    await open();
    emit("hotkey-registration-failed", {
      action: "toggleWindow",
      error: "occupied",
      fallback: "previous",
      restoredShortcuts: ["Alt+C"],
    });
    await settle();
    resolveFailures([
      {
        action: "toggleWindow",
        error: "occupied",
        fallback: "disabled",
        restoredShortcuts: [],
      },
    ]);
    await settle();

    expect(messageTexts()).toEqual([
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. Restored previous binding: Alt+C',
    ]);
  });

  it("keeps the notice across a rolled-back config broadcast and stacks with the capture notice", async () => {
    await open();
    emit("capture-notice", { reason: "paused" });
    emit("hotkey-registration-failed", {
      action: "toggleWindow",
      error: "occupied",
      fallback: "previous",
      restoredShortcuts: ["Alt+C"],
    });
    await settle();

    emit("keyboard-config-changed", { shortcuts: { toggleWindow: ["Alt+C"] } });
    await settle();
    expect(target.querySelector(".capture-notice")).not.toBeNull();
    expect(target.querySelector(".hotkey-notice")).not.toBeNull();
    expect(target.querySelector(".notice-stack")?.children).toHaveLength(2);
    const shell = target.querySelector(".app-shell")!;
    expect(shell.classList.contains("has-capture-notice")).toBe(true);
    expect(shell.classList.contains("has-hotkey-notice")).toBe(true);
  });
});
