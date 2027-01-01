import { flushSync, mount, unmount } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import StorageSettingsDialog from "./StorageSettingsDialog.svelte";
import { t } from "#lib/i18n/index.ts";
import { SETTINGS_NAVIGATE_EVENT } from "#lib/settings-navigation.ts";

const bridge = vi.hoisted(() => ({
  desktop: false,
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ label: "main" }),
}));
vi.mock("@tauri-apps/api/app", () => ({
  getVersion: vi.fn(async () => "1.9.0"),
}));
vi.mock("#lib/services/runtime.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/runtime.ts")>()),
  isTauriRuntime: () => bridge.desktop,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, callback: (event: { payload: unknown }) => void) => {
    bridge.listeners.set(name, callback);
    return () => bridge.listeners.delete(name);
  }),
  emit: vi.fn(async () => {}),
}));

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
  bridge.desktop = false;
  bridge.listeners.clear();
  window.history.replaceState({}, "", "/");
  vi.unstubAllGlobals();
});

async function settle(rounds = 24) {
  for (let i = 0; i < rounds; i++) {
    await Promise.resolve();
    flushSync();
    // Lazy panel chunks resolve on a macrotask in the test environment.
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
}

// The lazy panel chunk resolves on real macrotasks, so wait on the clock instead
// of a fixed tick count: the old 40-tick budget is barely 0.2 s and expires
// before the chunk arrives on a loaded CI runner.
async function waitFor<T>(find: () => T | null, timeoutMs = 2000): Promise<T> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const found = find();
    if (found) return found;
    if (Date.now() >= deadline) throw new Error("element did not appear");
    await settle(1);
  }
}

describe("StorageSettingsDialog standalone window", () => {
  it("makes the content header a deep drag region only in the standalone window", async () => {
    const mountDialog = (standalone: boolean) => {
      const target = document.createElement("div");
      document.body.append(target);
      const app = mount(StorageSettingsDialog, {
        target,
        props: { open: true, onclose: () => {}, standalone },
      });
      cleanups.push(async () => {
        await unmount(app);
        target.remove();
      });
      return target;
    };

    const standaloneTarget = mountDialog(true);
    await settle();
    expect(
      standaloneTarget
        .querySelector(".settings-section-header")
        ?.getAttribute("data-tauri-drag-region"),
    ).toBe("deep");

    const modalTarget = mountDialog(false);
    await settle();
    expect(
      modalTarget.querySelector(".settings-section-header")?.hasAttribute("data-tauri-drag-region"),
    ).toBe(false);
  });
});

describe("StorageSettingsDialog escape handling", () => {
  async function mountDialog() {
    const target = document.createElement("div");
    document.body.append(target);
    const onclose = vi.fn();
    const app = mount(StorageSettingsDialog, {
      target,
      props: { open: true, onclose },
    });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    await settle();
    return { target, onclose };
  }

  it("closes the window for Escape outside nested editors", async () => {
    const { target, onclose } = await mountDialog();
    const navButton = await waitFor(() =>
      target.querySelector<HTMLButtonElement>(".settings-primary-nav button"),
    );
    navButton.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    expect(onclose).toHaveBeenCalledTimes(1);
  });

  it("leaves Escape inside inputs and open dialogs to the nested layer", async () => {
    const { target, onclose } = await mountDialog();
    const input = await waitFor(() =>
      target.querySelector<HTMLInputElement>("#settings-search-input"),
    );
    input.focus();
    input.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    expect(onclose).not.toHaveBeenCalled();

    const dialog = document.createElement("dialog");
    dialog.setAttribute("open", "");
    const button = document.createElement("button");
    dialog.append(button);
    target.append(dialog);
    button.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
    );
    expect(onclose).not.toHaveBeenCalled();
  });
});

describe("StorageSettingsDialog tags section", () => {
  it("keeps the tag filter available while the tags group has secondary tabs", async () => {
    const target = document.createElement("div");
    document.body.append(target);
    const app = mount(StorageSettingsDialog, {
      target,
      props: { open: true, onclose: () => {} },
    });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    await settle();

    const tagsNav = await waitFor(
      () =>
        [...target.querySelectorAll<HTMLButtonElement>(".settings-primary-nav button")].find(
          (button) => button.textContent?.trim() === t("storage.tagsTab"),
        ) ?? null,
    );
    tagsNav.click();
    await settle();

    const tabs = [...target.querySelectorAll<HTMLButtonElement>(".settings-subnav button")];
    expect(tabs.map((tab) => tab.textContent?.trim())).toEqual([
      t("storage.tagsManageTab"),
      t("tags.autoTagTitle"),
    ]);
    const search = target.querySelector<HTMLInputElement>(".settings-tag-search input");
    expect(search).not.toBeNull();
    search!.value = "alpha";
    search!.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    expect(search!.value).toBe("alpha");

    const rulesTab = tabs.find((tab) => tab.textContent?.trim() === t("tags.autoTagTitle"))!;
    rulesTab.click();
    await settle();
    expect(target.querySelector(".settings-tag-search")).toBeNull();
  });
});

describe("StorageSettingsDialog section navigation", () => {
  function mountStandalone(standalone: boolean) {
    const target = document.createElement("div");
    document.body.append(target);
    const app = mount(StorageSettingsDialog, {
      target,
      props: { open: true, onclose: () => {}, standalone },
    });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    return target;
  }

  it("starts on the section named by the settings route query", async () => {
    window.history.replaceState({}, "", "/settings?section=ocr");
    const target = mountStandalone(false);
    await settle();
    expect(target.querySelector("#settings-title")?.textContent?.trim()).toBe("OCR");
  });

  it("switches sections when the main window requests settings navigation", async () => {
    bridge.desktop = true;
    const target = mountStandalone(true);
    flushSync();
    await vi.waitFor(() => expect(bridge.listeners.has(SETTINGS_NAVIGATE_EVENT)).toBe(true));
    expect(target.querySelector("#settings-title")?.textContent?.trim()).not.toBe("OCR");

    bridge.listeners.get(SETTINGS_NAVIGATE_EVENT)?.({ payload: { section: "ocr" } });
    flushSync();
    expect(target.querySelector("#settings-title")?.textContent?.trim()).toBe("OCR");

    bridge.listeners.get(SETTINGS_NAVIGATE_EVENT)?.({ payload: { section: "unknown" } });
    flushSync();
    expect(target.querySelector("#settings-title")?.textContent?.trim()).toBe("OCR");
  });
});

describe("StorageSettingsDialog settings search", () => {
  it("opens the card font sub-tab for a title-font search result", async () => {
    vi.stubGlobal("scrollIntoView", () => {});
    Element.prototype.scrollIntoView = () => {};
    const target = document.createElement("div");
    document.body.append(target);
    const app = mount(StorageSettingsDialog, {
      target,
      props: { open: true, onclose: () => {} },
    });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    await settle();

    const input = await waitFor(() =>
      target.querySelector<HTMLInputElement>("#settings-search-input"),
    );
    input.value = t("general.fontSizeCardTitleLabel");
    input.dispatchEvent(new Event("input", { bubbles: true }));

    const result = await waitFor(() =>
      target.querySelector<HTMLButtonElement>(
        '.settings-search-results [data-settings-search-id="font.card-title"]',
      ),
    );
    result.click();

    // The card sub-tab is active and its slider (which carries the search id)
    // is the one now rendered, not the interface sliders.
    const activeTab = await waitFor(() =>
      target.querySelector<HTMLButtonElement>(".font-subnav button.active"),
    );
    expect(activeTab.textContent?.trim()).toBe(t("general.fontSizeCardTab"));
    expect(target.querySelector('[data-settings-search-id="font.card-title"]')).not.toBeNull();
    expect(target.querySelector('[data-settings-search-id="font.base"]')).toBeNull();

    // A second jump while already on the font section must also move the
    // sub-tab, which exercises the dialog-owned prop update.
    input.value = t("general.fontSizeBaseLabel");
    input.dispatchEvent(new Event("input", { bubbles: true }));
    const baseResult = await waitFor(() =>
      target.querySelector<HTMLButtonElement>(
        '.settings-search-results [data-settings-search-id="font.base"]',
      ),
    );
    baseResult.click();
    const interfaceTab = await waitFor(() => {
      const button = target.querySelector<HTMLButtonElement>(".font-subnav button.active");
      return button?.textContent?.trim() === t("general.fontSizeInterfaceTab") ? button : null;
    });
    expect(interfaceTab.textContent?.trim()).toBe(t("general.fontSizeInterfaceTab"));
    expect(target.querySelector('[data-settings-search-id="font.base"]')).not.toBeNull();
  });
});
