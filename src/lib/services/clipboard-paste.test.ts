import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { pasteClipboardItem } from "./clipboard";
import { t } from "#lib/i18n/index.ts";
import type { ClipboardItem } from "#lib/types/clipboard.ts";

const bridge = vi.hoisted(() => ({
  invoke: vi.fn(),
  writeText: vi.fn(),
  write: vi.fn(),
  toast: vi.fn(),
  cleaning: true,
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: bridge.invoke,
  convertFileSrc: (x: string) => x,
}));
vi.mock("#lib/services/toast.ts", () => ({ showToast: bridge.toast }));
vi.mock("#lib/services/log.ts", () => ({ logFrontendError: vi.fn(), logFrontendMessage: vi.fn() }));
vi.mock("#lib/services/settings.ts", () => ({
  generalSettings: {
    subscribe(run: (value: unknown) => void) {
      run({ pinCopiedToTop: false, pasteCleaningEnabled: bridge.cleaning });
      return () => {};
    },
  },
}));

const item = {
  id: "record",
  kind: "text",
  title: "hello",
  textContent: "  hello   world?utm=1 ",
  htmlContent: "<b>hello world</b>",
} as ClipboardItem;

beforeEach(() => {
  bridge.cleaning = true;
  bridge.invoke.mockReset().mockResolvedValue(true);
  bridge.writeText.mockReset().mockResolvedValue(undefined);
  bridge.write.mockReset().mockResolvedValue(undefined);
  bridge.toast.mockReset();
  Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
  vi.stubGlobal("navigator", { clipboard: { writeText: bridge.writeText, write: bridge.write } });
  vi.stubGlobal(
    "ClipboardItem",
    class {
      constructor(public readonly data: unknown) {}
    },
  );
  vi.spyOn(console, "error").mockImplementation(() => {});
});
afterEach(() => {
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function invokeMap(transformResult: string | null) {
  return async (command: string) => {
    if (command === "transform_text") {
      return { input: item.textContent, operation: "cleanPaste", result: transformResult };
    }
    if (command === "get_runtime_info") {
      return { capabilities: { quickPaste: true } };
    }
    return true;
  };
}

describe("format paste with cleaning", () => {
  it("reports the cleaned plain-text downgrade instead of claiming the format", async () => {
    bridge.invoke.mockImplementation(invokeMap("hello world"));
    expect(await pasteClipboardItem(item, "format")).toBe("pasted");
    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_text", { text: "hello world" });
    expect(bridge.writeText).not.toHaveBeenCalled();
    expect(bridge.write).not.toHaveBeenCalled();
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.formatPasteCleanedSuccess"), "success");
  });

  it("keeps rich HTML when cleaning does not change the text", async () => {
    bridge.invoke.mockImplementation(invokeMap(item.textContent ?? null));
    expect(await pasteClipboardItem(item, "format")).toBe("pasted");
    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_html", {
      html: "<b>hello world</b>",
      plainText: item.textContent,
      rtf: null,
    });
    expect(bridge.write).not.toHaveBeenCalled();
    expect(bridge.writeText).not.toHaveBeenCalled();
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.formatPasteSuccess"), "success");
  });

  it("writes rich HTML when cleaning is disabled", async () => {
    bridge.cleaning = false;
    bridge.invoke.mockImplementation(invokeMap("hello world"));
    expect(await pasteClipboardItem(item, "format")).toBe("pasted");
    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_html", {
      html: "<b>hello world</b>",
      plainText: item.textContent,
      rtf: null,
    });
    expect(bridge.write).not.toHaveBeenCalled();
    expect(bridge.writeText).not.toHaveBeenCalled();
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.formatPasteSuccess"), "success");
  });
});

describe("paste outcomes", () => {
  it.each(["plain", "clean", "format", "auto"] as const)(
    "propagates a copied-only result through %s mode",
    async (mode) => {
      bridge.cleaning = false;
      bridge.invoke.mockImplementation(async (command: string) =>
        command === "paste_to_previous_application" ? false : true,
      );
      expect(await pasteClipboardItem(item, mode)).toBe("copied");
    },
  );
  it.each(["plain", "clean", "format", "auto"] as const)(
    "returns failure after a write rejection in %s mode",
    async (mode) => {
      bridge.cleaning = false;
      bridge.invoke.mockImplementation(async (command: string) => {
        if (command === "write_clipboard_text" || command === "write_clipboard_html")
          throw new Error("fixture busy clipboard");
        return true;
      });
      bridge.write.mockRejectedValue(new Error("fixture busy clipboard"));
      expect(await pasteClipboardItem(item, mode)).toBe("failed");
      expect(bridge.invoke).not.toHaveBeenCalledWith("paste_to_previous_application", undefined);
    },
  );
  it("retains the outcome when format falls back to plain text", async () => {
    bridge.cleaning = false;
    bridge.invoke.mockImplementation(async (command: string) =>
      command === "paste_to_previous_application" ? false : true,
    );
    expect(await pasteClipboardItem({ ...item, htmlContent: null }, "format")).toBe("copied");
  });
  it.each(["plain", "clean", "format", "auto"] as const)(
    "falls back to copied when restoring the previous application fails in %s mode",
    async (mode) => {
      bridge.cleaning = false;
      bridge.invoke.mockImplementation(async (command: string) => {
        if (command === "paste_to_previous_application") throw new Error("fixture denied focus");
        return true;
      });
      expect(await pasteClipboardItem(item, mode)).toBe("copied");
      expect(bridge.toast).toHaveBeenCalledWith(t("toast.pasteRestoreFailedCopied"), "info");
    },
  );
  it.each([
    [
      "Accessibility permission is required for quick paste",
      "toast.pasteAccessibilityPermissionCopied",
    ],
    ["Wayland quick paste requires Sway or Hyprland and wtype", "toast.pasteUnsupportedCopied"],
    ["quick paste is only implemented on Windows", "toast.pasteUnsupportedCopied"],
  ])("explains known platform paste blockers (%s)", async (message, key) => {
    bridge.cleaning = false;
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "paste_to_previous_application") throw new Error(message);
      return true;
    });
    expect(await pasteClipboardItem(item, "plain")).toBe("copied");
    expect(bridge.toast).toHaveBeenCalledWith(t(key), "info");
  });
  it.each([
    [
      { kind: "elevated-target", message: "UIPI blocked SendInput" },
      "toast.pasteElevatedTargetCopied",
    ],
    [
      { kind: "focus-lost", message: "failed to restore the previous foreground window" },
      "toast.pasteFocusLostCopied",
    ],
    [
      { kind: "modifier-held", message: "release keys before pasting" },
      "toast.pasteModifierHeldCopied",
    ],
  ])("explains typed paste delivery rejection (%j)", async (failure, key) => {
    bridge.cleaning = false;
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "paste_to_previous_application") throw failure;
      return true;
    });
    expect(await pasteClipboardItem(item, "plain")).toBe("copied");
    expect(bridge.toast).toHaveBeenCalledWith(t(key), "info");
  });
  it("keeps target application details out of paste failure toasts", async () => {
    bridge.cleaning = false;
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "paste_to_previous_application") {
        throw {
          kind: "elevated-target",
          message: "target application SecretTarget.exe is elevated",
        };
      }
      return true;
    });
    expect(await pasteClipboardItem(item, "plain")).toBe("copied");
    const shown = bridge.toast.mock.calls[0]?.[0] as string;
    expect(shown).toBe(t("toast.pasteElevatedTargetCopied"));
    expect(shown).not.toContain("SecretTarget");
  });
  it.each([
    [
      "foreground activation failed: failed to restore the previous foreground window",
      "toast.pasteFocusLostCopied",
    ],
    ["failed to send Ctrl+V input (Windows error 5)", "toast.pasteElevatedTargetCopied"],
    ["release modifier keys before pasting", "toast.pasteModifierHeldCopied"],
  ])("classifies legacy paste failure strings (%s)", async (message, key) => {
    bridge.cleaning = false;
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "paste_to_previous_application") throw new Error(message);
      return true;
    });
    expect(await pasteClipboardItem(item, "plain")).toBe("copied");
    expect(bridge.toast).toHaveBeenCalledWith(t(key), "info");
  });
  it("reports unsupported quick paste when the backend has no target on that platform", async () => {
    bridge.cleaning = false;
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "get_runtime_info") return { capabilities: { quickPaste: false } };
      if (command === "paste_to_previous_application") return false;
      return true;
    });
    expect(await pasteClipboardItem(item, "plain")).toBe("copied");
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.pasteUnsupportedCopied"), "info");
  });
  it("keeps the mode copy toast when no target exists on a supported platform", async () => {
    bridge.cleaning = false;
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "get_runtime_info") return { capabilities: { quickPaste: true } };
      if (command === "paste_to_previous_application") return false;
      return true;
    });
    expect(await pasteClipboardItem(item, "plain")).toBe("copied");
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.plainCopySuccess"), "info");
  });
  it("reports hydration failure as an explicit outcome", async () => {
    bridge.invoke.mockResolvedValue(null);
    expect(await pasteClipboardItem({ ...item, contentLoaded: false })).toBe("failed");
    expect(bridge.writeText).not.toHaveBeenCalled();
    expect(bridge.write).not.toHaveBeenCalled();
  });
});
