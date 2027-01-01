import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import Panel from "./KeyboardSettingsPanel.svelte";
import { locale } from "#lib/i18n/index.ts";

const bridge = vi.hoisted(() => ({
  get: vi.fn(),
  configure: vi.fn(),
  reset: vi.fn(),
  getFailures: vi.fn(),
}));
const eventBridge = vi.hoisted(() => ({
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}));
const runtimeBridge = vi.hoisted(() => ({ getRuntimeInfo: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, callback: (event: { payload: unknown }) => void) => {
    eventBridge.listeners.set(name, callback);
    return () => eventBridge.listeners.delete(name);
  }),
}));
vi.mock("#lib/services/runtime.ts", () => ({
  isTauriRuntime: () => true,
  getRuntimeInfo: runtimeBridge.getRuntimeInfo,
}));
vi.mock("#lib/services/keyboard.ts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("#lib/services/keyboard.ts")>()),
  getKeyboardConfig: bridge.get,
  configureKeyboardShortcuts: bridge.configure,
  resetKeyboardConfig: bridge.reset,
  getHotkeyRegistrationFailures: bridge.getFailures,
}));

const conflict = {
  kind: "shortcut-conflict",
  shortcut: "Alt+5",
  firstAction: "switchFilter1",
  secondAction: "switchFilter5",
};
let target: HTMLDivElement;
let panel: ReturnType<typeof mount> | undefined;
async function settle() {
  for (let index = 0; index < 12; index++) {
    await Promise.resolve();
    flushSync();
  }
}
async function open(category: "item" | "switch" | "system" = "switch") {
  panel = mount(Panel, { target, props: { onclose() {}, showHeader: false, category } });
  await settle();
}
function allCard() {
  return [...target.querySelectorAll<HTMLElement>(".setting-card")].find((card) =>
    /切换到全部|Switch to All/.test(card.querySelector("strong")?.textContent ?? ""),
  )!;
}
function cardFor(label: RegExp) {
  return [...target.querySelectorAll<HTMLElement>(".setting-card")].find((card) =>
    label.test(card.querySelector("strong")?.textContent ?? ""),
  )!;
}
const emit = (name: string, payload: unknown) => eventBridge.listeners.get(name)?.({ payload });
async function record(key = "5", modifiers: KeyboardEventInit = { altKey: true }) {
  allCard().querySelector<HTMLButtonElement>(".binding-add")!.click();
  window.dispatchEvent(new KeyboardEvent("keydown", { key, ...modifiers }));
  await settle();
}
beforeEach(() => {
  locale.set("zh-CN");
  eventBridge.listeners.clear();
  bridge.get.mockReset().mockResolvedValue({
    shortcuts: { switchFilter1: ["Alt+1"], switchFilter5: ["Alt+5"] },
  });
  bridge.configure.mockReset().mockRejectedValue(conflict);
  bridge.reset.mockReset();
  bridge.getFailures.mockReset().mockResolvedValue([]);
  runtimeBridge.getRuntimeInfo.mockReset().mockResolvedValue({
    capabilities: { globalShortcut: true, quickPaste: true },
  });
  vi.spyOn(console, "warn").mockImplementation(() => {});
  target = document.createElement("div");
  document.body.append(target);
});
afterEach(async () => {
  if (panel) await unmount(panel);
  panel = undefined;
  target.remove();
  vi.restoreAllMocks();
});

it.each([
  ["zh-CN", "快捷键 Alt+5 已被「切换到全部」和「切换到文件」同时使用"],
  ["en", 'Shortcut Alt+5 is assigned to both "Switch to All" and "Switch to File"'],
] as const)(
  "localizes shortcut conflict feedback in %s and retains saved bindings",
  async (lang, expected) => {
    locale.set(lang);
    await open();
    await record();
    expect(bridge.configure).toHaveBeenCalledWith("switchFilter1", ["Alt+1", "Alt+5"]);
    expect(target.querySelector(".settings-feedback")?.textContent).toBe(expected);
    expect(allCard().querySelector("kbd")?.textContent).toBe("Alt+1");
    expect(allCard().querySelectorAll("kbd")).toHaveLength(1);
  },
);

it("resolves numbered action labels and retains unknown custom identifiers", async () => {
  bridge.configure.mockRejectedValue({
    ...conflict,
    firstAction: "quickCopy3",
    secondAction: "customAction",
  });
  await open();
  await record();
  expect(target.querySelector(".settings-feedback")?.textContent).toBe(
    "快捷键 Alt+5 已被「快速复制列表第 3 条」和「customAction」同时使用",
  );
});

it.each([
  { kind: "failed", message: "disk unavailable" },
  "disk unavailable",
  {
    ...conflict,
    firstAction: null,
  },
])("shows localized save failure for other or malformed rejections", async (error) => {
  bridge.configure.mockRejectedValue(error);
  await open();
  await record();
  expect(target.querySelector(".settings-feedback")?.textContent).toBe("保存快捷键失败，请重试");
  expect(allCard().querySelector("kbd")?.textContent).toBe("Alt+1");
});

it("accepts a valid binding after a rejected conflict", async () => {
  bridge.configure.mockRejectedValueOnce(conflict).mockResolvedValueOnce(["Alt+1", "Ctrl+F12"]);
  await open();
  await record();
  await record("F12", { ctrlKey: true });
  expect(bridge.configure).toHaveBeenLastCalledWith("switchFilter1", ["Alt+1", "Ctrl+F12"]);
  expect([...allCard().querySelectorAll("kbd")].map((kbd) => kbd.textContent)).toEqual([
    "Alt+1",
    "Ctrl+F12",
  ]);
});

it("queues a keyboard reset behind an in-flight binding mutation", async () => {
  let finishConfigure!: (value: string[]) => void;
  bridge.configure.mockImplementation(
    () =>
      new Promise((resolve) => {
        finishConfigure = resolve;
      }),
  );
  bridge.reset.mockResolvedValue({ shortcuts: { switchFilter1: ["Alt+1"] } });
  await open("system");

  target.querySelector<HTMLButtonElement>(".binding-add")!.click();
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "F12", ctrlKey: true }));
  await settle();
  expect(bridge.configure).toHaveBeenCalledTimes(1);

  target.querySelectorAll<HTMLButtonElement>(".config-bar-btn")[1].click();
  await settle();
  expect(bridge.reset).not.toHaveBeenCalled();

  finishConfigure(["Ctrl+F12"]);
  await settle();
  expect(bridge.reset).toHaveBeenCalledTimes(1);
});

it.each([
  [
    "zh-CN",
    "当前桌面环境没有可用的快速粘贴后端，粘贴操作会降级为复制。Wayland 下需要 Sway 或 Hyprland 及 wtype。",
  ],
  [
    "en",
    "Quick paste has no working backend on this desktop, so Paste falls back to copying. On Wayland it requires Sway or Hyprland with wtype.",
  ],
] as const)("explains unsupported quick paste in %s", async (lang, expected) => {
  locale.set(lang);
  runtimeBridge.getRuntimeInfo.mockResolvedValue({
    capabilities: { globalShortcut: true, quickPaste: false },
  });
  await open("item");
  expect(target.querySelector(".settings-platform-note")?.textContent).toBe(expected);
});

it("omits the quick-paste note when the backend supports it", async () => {
  await open("item");
  expect(target.querySelector(".settings-platform-note")).toBeNull();
});

it("restores the previous binding and shows the persistent notice when a global chord is refused", async () => {
  bridge.get.mockResolvedValue({
    shortcuts: { toggleWindow: ["Alt+C"], toggleFloatPanel: ["Alt+V"] },
  });
  bridge.configure.mockRejectedValue({
    kind: "registration-failed",
    config: { shortcuts: { toggleWindow: ["Alt+C"], toggleFloatPanel: ["Alt+V"] } },
    failures: [
      {
        action: "toggleWindow",
        error: "RegisterHotKey failed for id=1",
        fallback: "previous",
        restoredShortcuts: ["Alt+C"],
      },
    ],
  });
  await open("system");
  const card = cardFor(/唤起或隐藏主窗口/);
  card.querySelector<HTMLButtonElement>(".binding-add")!.click();
  window.dispatchEvent(new KeyboardEvent("keydown", { key: " ", altKey: true }));
  await settle();

  expect(bridge.configure).toHaveBeenCalledWith("toggleWindow", ["Alt+C", "Alt+Space"]);
  expect(target.querySelector(".settings-feedback")?.textContent).toBe(
    "「唤起或隐藏主窗口」注册失败：该快捷键可能已被其他应用占用，已恢复为上一可用绑定：Alt+C",
  );
  expect(card.querySelector("kbd")?.textContent).toBe("Alt+C");
  expect(card.querySelectorAll("kbd")).toHaveLength(1);
});

it("replaces bindings with the fallback config when resetting global shortcuts is refused", async () => {
  bridge.get.mockResolvedValue({
    shortcuts: { toggleWindow: ["Alt+Space"], toggleFloatPanel: ["Alt+V"] },
  });
  bridge.reset.mockRejectedValue({
    kind: "registration-failed",
    config: { shortcuts: { toggleWindow: ["Alt+C"], toggleFloatPanel: ["Alt+V"] } },
    failures: [
      {
        action: "toggleWindow",
        error: "RegisterHotKey failed for id=1",
        fallback: "previous",
        restoredShortcuts: ["Alt+C"],
      },
    ],
  });
  await open("system");
  target.querySelectorAll<HTMLButtonElement>(".config-bar-btn")[1].click();
  await settle();

  expect(cardFor(/唤起或隐藏主窗口/).querySelector("kbd")?.textContent).toBe("Alt+C");
  expect(target.querySelector(".settings-feedback")?.textContent).toContain(
    "已恢复为上一可用绑定：Alt+C",
  );
});

it("shows startup registration failures fetched on mount and clears them on the cleared event", async () => {
  bridge.getFailures.mockResolvedValue([
    {
      action: "toggleFloatPanel",
      error: "RegisterHotKey failed for id=1",
      fallback: "disabled",
      restoredShortcuts: [],
    },
  ]);
  await open("system");

  expect(target.querySelector(".settings-feedback")?.textContent).toBe(
    "「唤起或隐藏悬浮窗口」注册失败：该快捷键可能已被其他应用占用，已停用该绑定",
  );

  emit("hotkey-registration-cleared", null);
  await settle();
  expect(target.querySelector(".settings-feedback")).toBeNull();
});

it("keeps a failure event received during the startup fetch over the stale response", async () => {
  let resolveFailures!: (value: unknown[]) => void;
  bridge.getFailures.mockReturnValue(
    new Promise((resolve) => {
      resolveFailures = resolve;
    }),
  );
  await open("system");
  emit("hotkey-registration-failed", {
    action: "toggleWindow",
    error: "RegisterHotKey failed for id=1",
    fallback: "previous",
    restoredShortcuts: ["Alt+C"],
  });
  await settle();
  resolveFailures([
    {
      action: "toggleWindow",
      error: "RegisterHotKey failed for id=1",
      fallback: "disabled",
      restoredShortcuts: [],
    },
  ]);
  await settle();

  expect(target.querySelector(".settings-feedback")?.textContent).toContain(
    "已恢复为上一可用绑定：Alt+C",
  );
});
