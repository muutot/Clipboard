import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { t } from "#lib/i18n/index.ts";
import { SETTINGS_NAVIGATE_EVENT } from "#lib/settings-navigation.ts";
import { DEFAULT_GENERAL_SETTINGS, generalSettings } from "#lib/services/settings.ts";
import { openSettingsWindow } from "./settings-window.ts";

const bridge = vi.hoisted(() => {
  interface CreatedWindow {
    label: string;
    options: Record<string, unknown>;
    show: ReturnType<typeof vi.fn>;
    once: ReturnType<typeof vi.fn>;
  }
  return {
    desktop: true,
    existing: null as null | { setFocus: ReturnType<typeof vi.fn> },
    created: [] as CreatedWindow[],
    getByLabelError: false,
    emitTo: vi.fn(async () => {}),
    toast: vi.fn(),
  };
});

vi.mock("#lib/services/runtime.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/runtime.ts")>()),
  isTauriRuntime: () => bridge.desktop,
}));
vi.mock("#lib/services/toast.ts", () => ({ showToast: bridge.toast }));
vi.mock("@tauri-apps/api/event", () => ({ emitTo: bridge.emitTo }));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  WebviewWindow: class {
    static getByLabel = vi.fn(async () => {
      if (bridge.getByLabelError) throw new Error("window lookup failed");
      return bridge.existing;
    });
    show = vi.fn(async () => {});
    once = vi.fn();
    constructor(
      public label: string,
      public options: Record<string, unknown>,
    ) {
      bridge.created.push({
        label,
        options,
        show: this.show,
        once: this.once,
      });
    }
  },
}));

beforeEach(() => {
  vi.useFakeTimers();
  generalSettings.set({ ...DEFAULT_GENERAL_SETTINGS, language: "en" });
  bridge.desktop = true;
  bridge.existing = null;
  bridge.created = [];
  bridge.getByLabelError = false;
  bridge.emitTo.mockReset().mockResolvedValue(undefined);
  bridge.toast.mockReset();
});
afterEach(() => {
  vi.clearAllTimers();
  vi.useRealTimers();
});

describe("openSettingsWindow", () => {
  it("creates the settings window on its default section", async () => {
    await openSettingsWindow();

    expect(bridge.created).toHaveLength(1);
    expect(bridge.created[0].label).toBe("settings");
    expect(bridge.created[0].options.url).toBe("/settings");
    expect(bridge.created[0].options.width).toBe(760);
    expect(bridge.emitTo).not.toHaveBeenCalled();
  });

  it("creates the settings window on a requested section", async () => {
    await openSettingsWindow("ocr");

    expect(bridge.created).toHaveLength(1);
    expect(bridge.created[0].options.url).toBe("/settings?section=ocr");
  });

  it("navigates and focuses an already-open settings window", async () => {
    const setFocus = vi.fn(async () => {});
    bridge.existing = { setFocus };

    await openSettingsWindow("ocr");

    expect(bridge.created).toHaveLength(0);
    expect(bridge.emitTo).toHaveBeenCalledWith("settings", SETTINGS_NAVIGATE_EVENT, {
      section: "ocr",
    });
    expect(setFocus).toHaveBeenCalledTimes(1);
  });

  it("focuses an existing window without navigating when no section is requested", async () => {
    const setFocus = vi.fn(async () => {});
    bridge.existing = { setFocus };

    await openSettingsWindow();

    expect(bridge.emitTo).not.toHaveBeenCalled();
    expect(setFocus).toHaveBeenCalledTimes(1);
  });

  it("still focuses when cross-window navigation fails", async () => {
    const setFocus = vi.fn(async () => {});
    bridge.existing = { setFocus };
    bridge.emitTo.mockRejectedValueOnce(new Error("event failed"));
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});

    await openSettingsWindow("ocr");

    expect(setFocus).toHaveBeenCalledTimes(1);
    expect(bridge.toast).not.toHaveBeenCalled();
    consoleError.mockRestore();
  });

  it("shows the shared error toast when the settings window fails to open", async () => {
    bridge.getByLabelError = true;
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});

    await openSettingsWindow("ocr");

    expect(bridge.toast).toHaveBeenCalledWith(t("app.settingsOpenFailed"), "error");
    consoleError.mockRestore();
  });

  it("does nothing outside the desktop runtime", async () => {
    bridge.desktop = false;

    await openSettingsWindow("ocr");

    expect(bridge.created).toHaveLength(0);
    expect(bridge.emitTo).not.toHaveBeenCalled();
  });
});
