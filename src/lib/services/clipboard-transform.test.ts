import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { transformClipboardItemText, transformClipboardItemTextAndPaste } from "./clipboard";
import { t } from "#lib/i18n/index.ts";
import type { ClipboardItem, PersistedClipboardItem } from "#lib/types/clipboard.ts";

const bridge = vi.hoisted(() => ({
  invoke: vi.fn(),
  toast: vi.fn(),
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
      run({ pinCopiedToTop: false, pasteCleaningEnabled: false });
      return () => {};
    },
  },
}));

const summary = {
  id: "record",
  kind: "text",
  title: "fallback title",
  textContent: null,
  contentLoaded: false,
} as ClipboardItem;

const persisted = {
  id: "record",
  kind: "text",
  title: "fallback title",
  textContent: ' {"b":2,"a":1} ',
  contentHash: "hash",
  sourceApp: "test",
  sizeBytes: 15,
  createdAtMs: 1,
  lastUsedAtMs: 1,
  isFavorite: false,
  contentLoaded: true,
} as PersistedClipboardItem;

beforeEach(() => {
  bridge.invoke.mockReset().mockResolvedValue(undefined);
  bridge.toast.mockReset();
  Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
  vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("transformClipboardItemText", () => {
  it("hydrates a summary, transforms its body, and writes the result", async () => {
    bridge.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "get_clipboard_item") return persisted;
      if (command === "transform_text") {
        return {
          input: args?.input,
          operation: args?.operation,
          result: '{\n  "a": 1,\n  "b": 2\n}',
        };
      }
      return undefined;
    });

    expect(await transformClipboardItemText(summary, "jsonFormat")).toBe(true);
    expect(bridge.invoke).toHaveBeenCalledWith("get_clipboard_item", { id: "record" });
    expect(bridge.invoke).toHaveBeenCalledWith("transform_text", {
      operation: "jsonFormat",
      input: persisted.textContent,
    });
    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_text", {
      text: '{\n  "a": 1,\n  "b": 2\n}',
    });
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.transformSuccess"), "success");
  });

  it("uses the title when the loaded text body is empty", async () => {
    const link = {
      ...summary,
      id: "link",
      kind: "link",
      title: "https://example.com/?utm_source=mail&id=7",
      textContent: "",
      contentLoaded: true,
    } as ClipboardItem;
    bridge.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "transform_text") {
        return {
          input: args?.input,
          operation: args?.operation,
          result: "https://example.com/?id=7",
        };
      }
      return undefined;
    });

    expect(await transformClipboardItemText(link, "stripUrlTrackingParams")).toBe(true);
    expect(bridge.invoke).toHaveBeenCalledWith("transform_text", {
      operation: "stripUrlTrackingParams",
      input: link.title,
    });
    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_text", {
      text: "https://example.com/?id=7",
    });
  });

  it("writes an intentionally empty transform result", async () => {
    const item = { ...summary, contentLoaded: true, textContent: "   " } as ClipboardItem;
    bridge.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "transform_text") {
        return { input: args?.input, operation: args?.operation, result: "" };
      }
      return undefined;
    });

    expect(await transformClipboardItemText(item, "trimWhitespace")).toBe(true);
    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_text", { text: "" });
  });

  it("reports a transform rejection without touching the clipboard", async () => {
    const item = { ...summary, contentLoaded: true, textContent: "abc" } as ClipboardItem;
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "transform_text") throw new Error("synthetic transform failure");
      return undefined;
    });

    expect(await transformClipboardItemText(item, "base64Decode")).toBe(false);
    expect(bridge.invoke).not.toHaveBeenCalledWith("write_clipboard_text", expect.anything());
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.transformFailed"), "error");
  });

  it("reports a clipboard write rejection", async () => {
    const item = { ...summary, contentLoaded: true, textContent: "abc" } as ClipboardItem;
    bridge.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "transform_text") {
        return { input: args?.input, operation: args?.operation, result: "YWJj" };
      }
      if (command === "write_clipboard_text") throw new Error("synthetic clipboard failure");
      return undefined;
    });

    expect(await transformClipboardItemText(item, "base64Encode")).toBe(false);
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.transformFailed"), "error");
  });

  it("does not transform when a summary record no longer exists", async () => {
    bridge.invoke.mockImplementation(async (command: string) =>
      command === "get_clipboard_item" ? null : undefined,
    );

    expect(await transformClipboardItemText(summary, "toUpperCase")).toBe(false);
    expect(bridge.invoke).not.toHaveBeenCalledWith("transform_text", expect.anything());
    expect(bridge.invoke).not.toHaveBeenCalledWith("write_clipboard_text", expect.anything());
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.transformFailed"), "error");
  });

  it("fails explicitly in browser preview instead of copying unchanged text", async () => {
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    const item = { ...summary, contentLoaded: true, textContent: "abc" } as ClipboardItem;

    expect(await transformClipboardItemText(item, "toLowerCase")).toBe(false);
    expect(bridge.invoke).not.toHaveBeenCalled();
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.transformFailed"), "error");
  });
});

describe("transformClipboardItemTextAndPaste", () => {
  it("transforms and delivers through the shared paste pipeline", async () => {
    const item = { ...summary, contentLoaded: true, textContent: "hello" } as ClipboardItem;
    bridge.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "transform_text") {
        return { input: args?.input, operation: args?.operation, result: "HELLO" };
      }
      if (command === "paste_to_previous_application") return true;
      return undefined;
    });
    const moveToTop = vi.fn();

    expect(await transformClipboardItemTextAndPaste(item, "toUpperCase", { moveToTop })).toBe(
      "pasted",
    );
    expect(bridge.invoke).toHaveBeenCalledWith("transform_text", {
      operation: "toUpperCase",
      input: "hello",
    });
    expect(bridge.invoke).toHaveBeenCalledWith("write_clipboard_text", { text: "HELLO" });
    expect(bridge.invoke).toHaveBeenCalledWith("paste_to_previous_application", undefined);
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.transformPasteSuccess"), "success");
  });

  it("does not write the clipboard or paste when the transform fails", async () => {
    const item = { ...summary, contentLoaded: true, textContent: "{bad json" } as ClipboardItem;
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "transform_text") throw new Error("input is not valid JSON");
      return true;
    });

    expect(await transformClipboardItemTextAndPaste(item, "jsonCompact")).toBe("failed");
    expect(bridge.invoke).not.toHaveBeenCalledWith("write_clipboard_text", expect.anything());
    expect(bridge.invoke).not.toHaveBeenCalledWith(
      "paste_to_previous_application",
      expect.anything(),
    );
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.transformFailed"), "error");
  });

  it("stops before native paste when staging the transformed text fails", async () => {
    const item = { ...summary, contentLoaded: true, textContent: "abc" } as ClipboardItem;
    bridge.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "transform_text") {
        return { input: args?.input, operation: args?.operation, result: "ABC" };
      }
      if (command === "write_clipboard_text") throw new Error("synthetic clipboard failure");
      return true;
    });

    expect(await transformClipboardItemTextAndPaste(item, "toUpperCase")).toBe("failed");
    expect(bridge.invoke).not.toHaveBeenCalledWith(
      "paste_to_previous_application",
      expect.anything(),
    );
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.transformFailed"), "error");
  });
});
