import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { t } from "#lib/i18n/index.ts";
import Panel from "./SensitiveContentSettingsPanel.svelte";

const bridge = vi.hoisted(() => ({ get: vi.fn(), save: vi.fn(), os: "windows" }));
vi.mock("#lib/services/capture.ts", () => ({
  getPrivacySettings: bridge.get,
  setPrivacySettings: bridge.save,
}));
vi.mock("#lib/services/settings.ts", async () => {
  const { writable } = await import("svelte/store");
  return { generalSettings: writable({ colorIcons: false }) };
});
vi.mock("#lib/services/runtime.ts", () => ({
  isTauriRuntime: () => true,
  getRuntimeInfo: vi.fn(async () => ({ operatingSystem: bridge.os })),
  invokeTauri: vi.fn(async (command: string) => {
    if (command === "get_privacy_status")
      return {
        paused: false,
        pauseUntilMs: null,
        skipNextCapture: false,
        masterPasswordHashSet: false,
      };
    return null;
  }),
  invokeTauriRequired: vi.fn(),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));

let target: HTMLDivElement;
let app: ReturnType<typeof mount>;
async function settle() {
  for (let i = 0; i < 12; i++) {
    await Promise.resolve();
    flushSync();
  }
}
function settings(overrides: Record<string, unknown> = {}) {
  return {
    paused: false,
    localOnly: true,
    sensitivePatterns: ["stored"],
    autoClearClipboardMinutes: 0,
    ...overrides,
  };
}
const trigger = () =>
  target.querySelector<HTMLButtonElement>(
    '[data-settings-search-id="capture.auto-clear-clipboard"] .settings-select',
  );
function openAndPick(minutes: number) {
  trigger()!.click();
  flushSync();
  const label = t("capture.autoClearMinutes", { minutes });
  const option = [...target.querySelectorAll<HTMLButtonElement>('[role="option"]')].find(
    (button) => button.textContent?.trim() === label,
  );
  expect(option).toBeDefined();
  option!.click();
}
beforeEach(() => {
  bridge.os = "windows";
  bridge.get.mockReset().mockResolvedValue(settings());
  bridge.save
    .mockReset()
    .mockImplementation(async (patch: Record<string, unknown>) =>
      settings({ ...patch, sensitivePatterns: ["stored"] }),
    );
  target = document.createElement("div");
  document.body.append(target);
  app = mount(Panel, { target, props: { onclose() {}, showHeader: false } });
});
afterEach(async () => {
  await unmount(app);
  target.remove();
});

it("hydrates the stored interval before rendering the select", async () => {
  let finish!: (value: unknown) => void;
  bridge.get.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  await unmount(app);
  app = mount(Panel, { target, props: { onclose() {}, showHeader: false } });
  await settle();
  expect(trigger()).toBeNull();
  finish(settings({ autoClearClipboardMinutes: 15 }));
  await settle();
  expect(trigger()!.textContent).toContain(t("capture.autoClearMinutes", { minutes: 15 }));
});

it("persists the chosen auto-clear interval and shows the new value", async () => {
  await settle();
  expect(trigger()!.textContent).toContain(t("capture.autoClearOff"));

  openAndPick(15);
  await settle();

  expect(bridge.save).toHaveBeenCalledWith({ autoClearClipboardMinutes: 15 });
  expect(trigger()!.textContent).toContain(t("capture.autoClearMinutes", { minutes: 15 }));
  expect(target.textContent).toContain(t("capture.autoClearSaved", { minutes: 15 }));
});

it("keeps the previous interval when saving fails", async () => {
  await settle();
  bridge.save.mockRejectedValueOnce(new Error("fixture save failure"));

  openAndPick(5);
  await settle();

  expect(bridge.save).toHaveBeenCalledWith({ autoClearClipboardMinutes: 5 });
  expect(trigger()!.textContent).toContain(t("capture.autoClearOff"));
  expect(target.textContent).toContain("fixture save failure");
});

it("disables the select and explains the limitation on non-Windows desktops", async () => {
  bridge.os = "linux";
  await unmount(app);
  bridge.get.mockResolvedValue(settings());
  app = mount(Panel, { target, props: { onclose() {}, showHeader: false } });
  await settle();

  expect(
    target.querySelector('[data-settings-search-id="capture.auto-clear-clipboard"]'),
  ).not.toBeNull();
  expect(trigger()!.disabled).toBe(true);
  expect(target.textContent).toContain(t("capture.autoClearUnsupportedNote"));
});
