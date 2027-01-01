import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import Panel from "../settings/SensitiveContentSettingsPanel.svelte";
const bridge = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn(), unlisten: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: bridge.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: bridge.listen }));
vi.mock("#lib/services/capture.ts", () => ({
  getPrivacySettings: vi.fn().mockResolvedValue({
    paused: false,
    localOnly: true,
    sensitivePatterns: [],
    autoClearClipboardMinutes: 0,
  }),
  setPrivacySettings: vi.fn(),
}));
vi.mock("#lib/services/settings.ts", async () => {
  const { writable } = await import("svelte/store");
  return { generalSettings: writable({ colorIcons: false }) };
});
vi.mock("#lib/services/runtime.ts", () => ({
  isTauriRuntime: () => true,
  getRuntimeInfo: vi.fn().mockResolvedValue({ operatingSystem: "windows" }),
  invokeTauri: (command: string, args?: Record<string, unknown>) =>
    args === undefined ? bridge.invoke(command) : bridge.invoke(command, args),
  invokeTauriRequired: (command: string, args?: Record<string, unknown>) =>
    args === undefined ? bridge.invoke(command) : bridge.invoke(command, args),
}));
const activeStatus = {
  paused: false,
  pauseUntilMs: null,
  skipNextCapture: false,
  masterPasswordHashSet: false,
};
let target: HTMLDivElement;
let app: ReturnType<typeof mount> | undefined;
let emit: (event: { payload: unknown }) => void;
async function settle() {
  for (let i = 0; i < 10; i++) {
    await Promise.resolve();
    flushSync();
  }
}
const pauseButton = () =>
  target.querySelector<HTMLButtonElement>('[data-settings-search-id="recording.pause"] button');
beforeEach(() => {
  bridge.invoke.mockReset().mockResolvedValue(activeStatus);
  bridge.unlisten.mockReset();
  bridge.listen.mockReset().mockImplementation(async (_, callback) => {
    emit = callback;
    return bridge.unlisten;
  });
  target = document.createElement("div");
  document.body.append(target);
});
afterEach(async () => {
  if (app) await unmount(app);
  app = undefined;
  target.remove();
});
function render() {
  app = mount(Panel, { target, props: { onclose() {}, showHeader: false } });
  flushSync();
}
it("registers the listener before requesting the snapshot and preserves newer pause events", async () => {
  let registered!: (value: () => void) => void;
  bridge.listen.mockImplementation((_, callback) => {
    emit = callback;
    return new Promise((resolve) => {
      registered = resolve;
    });
  });
  let snapshot!: (value: {
    paused: boolean;
    pauseUntilMs: number | null;
    skipNextCapture: boolean;
    masterPasswordHashSet: boolean;
  }) => void;
  bridge.invoke.mockReturnValue(
    new Promise((resolve) => {
      snapshot = resolve;
    }),
  );
  render();
  await settle();
  expect(bridge.invoke).not.toHaveBeenCalled();
  registered(bridge.unlisten);
  await settle();
  expect(bridge.invoke).toHaveBeenCalledWith("get_privacy_status");
  emit({ payload: { paused: true, pauseUntilMs: null, skipNextCapture: false } });
  snapshot({ ...activeStatus, paused: false });
  await settle();
  expect(pauseButton()!.getAttribute("aria-checked")).toBe("false");
});
it("does not present active recording after a failed status read and can retry", async () => {
  bridge.invoke.mockRejectedValueOnce(new Error("fixture status failure"));
  render();
  await settle();
  expect(pauseButton()).toBeNull();
  bridge.invoke.mockResolvedValue({ ...activeStatus, paused: true });
  target.querySelector<HTMLButtonElement>(".settings-state button")!.click();
  await settle();
  expect(pauseButton()!.getAttribute("aria-checked")).toBe("false");
});
it("cleans a listener that registers after unmount without starting a snapshot", async () => {
  let registered!: (value: () => void) => void;
  bridge.listen.mockReturnValue(
    new Promise((resolve) => {
      registered = resolve;
    }),
  );
  render();
  await settle();
  await unmount(app!);
  app = undefined;
  registered(bridge.unlisten);
  await settle();
  expect(bridge.unlisten).toHaveBeenCalledOnce();
  expect(bridge.invoke).not.toHaveBeenCalled();
});
it("pauses for a timed duration and shows when the pause ends", async () => {
  const until = new Date(2027, 0, 2, 14, 32, 0).getTime();
  bridge.invoke.mockImplementation(async (command: string) => {
    if (command === "pause_privacy_for") {
      return { ...activeStatus, paused: true, pauseUntilMs: until };
    }
    return activeStatus;
  });
  render();
  await settle();
  const button = Array.from(
    target.querySelectorAll<HTMLButtonElement>(
      '[data-settings-search-id="recording.pause"] .pause-actions button',
    ),
  ).find((candidate) => candidate.getAttribute("aria-label") === "Pause recording for 30 minutes")!;
  expect(button.textContent?.trim()).toBe("30 min");
  button.click();
  await settle();
  expect(bridge.invoke).toHaveBeenCalledWith("pause_privacy_for", { minutes: 30 });
  expect(pauseButton()!.getAttribute("aria-checked")).toBe("false");
  expect(target.querySelector(".pause-state")?.textContent).toContain("Paused until");
});
it("toggles skip-next capture and reflects the armed state", async () => {
  let armed = false;
  bridge.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === "set_skip_next_capture") {
      armed = Boolean(args?.enabled);
      return { paused: false, pauseUntilMs: null, skipNextCapture: armed };
    }
    return activeStatus;
  });
  render();
  await settle();
  const skip = target.querySelector<HTMLButtonElement>(".skip-next-button")!;
  expect(skip.getAttribute("aria-pressed")).toBe("false");
  skip.click();
  await settle();
  expect(bridge.invoke).toHaveBeenCalledWith("set_skip_next_capture", { enabled: true });
  expect(skip.getAttribute("aria-pressed")).toBe("true");
  expect(skip.textContent?.trim()).toBe("Cancel skip next");
  skip.click();
  await settle();
  expect(bridge.invoke).toHaveBeenLastCalledWith("set_skip_next_capture", { enabled: false });
  expect(skip.getAttribute("aria-pressed")).toBe("false");
});
