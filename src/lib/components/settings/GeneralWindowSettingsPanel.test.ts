import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { locale } from "#lib/i18n/index.ts";
import { DEFAULT_GENERAL_SETTINGS } from "#lib/services/settings/defaults.ts";
import { generalSettings } from "#lib/services/settings.ts";
import Panel from "./GeneralWindowSettingsPanel.svelte";

const bridge = vi.hoisted(() => ({
  invoke: vi.fn(),
  effectListeners: new Map<string, (event: { payload: unknown }) => void>(),
}));

vi.mock("#lib/services/runtime.ts", () => ({
  isTauriRuntime: () => true,
  invokeTauri: bridge.invoke,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, handler: (event: { payload: unknown }) => void) => {
    bridge.effectListeners.set(name, handler);
    return () => bridge.effectListeners.delete(name);
  }),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ label: "settings", setBackgroundColor: vi.fn() }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ setBackgroundColor: vi.fn() }),
}));
vi.mock("#lib/services/settings.ts", async () => {
  const { writable } = await import("svelte/store");
  const store = writable(DEFAULT_GENERAL_SETTINGS);
  return { generalSettings: Object.assign(store, { updateSetting: vi.fn() }) };
});

let target: HTMLDivElement;
let component: ReturnType<typeof mount>;

async function settle() {
  for (let i = 0; i < 12; i++) {
    await Promise.resolve();
    flushSync();
  }
}

function setEffect(effect: "off" | "acrylic" | "mica") {
  (generalSettings as unknown as { set: (value: unknown) => void }).set({
    ...DEFAULT_GENERAL_SETTINGS,
    windowEffect: effect,
  });
}

function effectOptions(): HTMLButtonElement[] {
  target.querySelector<HTMLButtonElement>('button[aria-label="Frosted Glass"]')!.click();
  flushSync();
  return [...target.querySelectorAll<HTMLButtonElement>('[role="option"]')];
}

beforeEach(() => {
  locale.set("en");
  bridge.invoke.mockReset().mockResolvedValue({ acrylic: true, mica: false });
  bridge.effectListeners.clear();
  setEffect("off");
  target = document.createElement("div");
  document.body.append(target);
});

afterEach(async () => {
  if (component) await unmount(component);
  target.remove();
  vi.clearAllMocks();
});

it("disables native effects the platform cannot apply", async () => {
  component = mount(Panel, { target, props: { onclose() {}, showHeader: false } });
  await settle();

  const options = effectOptions();
  const byLabel = (label: string) =>
    options.find((option) => option.textContent?.trim() === label)!;
  expect(byLabel("Acrylic").disabled).toBe(false);
  expect(byLabel("Mica").disabled).toBe(true);
});

it("explains why a saved unsupported effect stays opaque", async () => {
  setEffect("mica");
  component = mount(Panel, { target, props: { onclose() {}, showHeader: false } });
  await settle();

  expect(target.textContent).toContain(
    "This glass effect is not supported on this device, so the window stays opaque.",
  );
});

it("reports a native apply failure and disables the failed effect", async () => {
  const onfeedback = vi.fn();
  component = mount(Panel, {
    target,
    props: { onclose() {}, showHeader: false, onfeedback },
  });
  await settle();

  bridge.effectListeners.get("window-effect-result")?.({
    payload: { effect: "acrylic", applied: false, error: "DwmSetWindowAttribute failed" },
  });
  flushSync();

  expect(onfeedback).toHaveBeenCalledWith(
    "This glass effect is not supported on this device, so the window stays opaque.",
    false,
  );
  expect(effectOptions().find((option) => option.textContent?.trim() === "Acrylic")!.disabled).toBe(
    true,
  );
});
