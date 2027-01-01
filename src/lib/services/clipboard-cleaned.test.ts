import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ClipboardItemCleanedError,
  copyClipboardItem,
  hydrateClipboardItem,
  isClipboardItemCleaned,
  pasteClipboardItem,
  wasClipboardItemCleaned,
} from "./clipboard";
import { t } from "#lib/i18n/index.ts";
import type { ClipboardItem, PersistedClipboardItem } from "#lib/types/clipboard.ts";

const bridge = vi.hoisted(() => ({ invoke: vi.fn(), toast: vi.fn() }));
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

const item = {
  id: "record",
  kind: "text",
  title: "hello",
  textContent: "hello",
} as ClipboardItem;

function persisted(overrides: Partial<PersistedClipboardItem> = {}): PersistedClipboardItem {
  return {
    id: "record",
    kind: "text",
    title: "hello",
    textContent: "hello",
    htmlContent: null,
    rtfContent: null,
    resourcePath: null,
    previewPath: null,
    contentHash: "hash",
    sourceApp: null,
    iconPath: null,
    metadataJson: null,
    sizeBytes: 5,
    createdAtMs: 1,
    lastUsedAtMs: null,
    isFavorite: false,
    ...overrides,
  };
}

beforeEach(() => {
  bridge.invoke.mockReset().mockResolvedValue(true);
  bridge.toast.mockReset();
  Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
  vi.spyOn(console, "error").mockImplementation(() => {});
});
afterEach(() => {
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  vi.restoreAllMocks();
});

describe("cleaned item detection", () => {
  it("recognises the tagged backend rejection and the local error class", () => {
    expect(isClipboardItemCleaned({ kind: "cleaned", message: "item not found: record" })).toBe(
      true,
    );
    expect(isClipboardItemCleaned(new ClipboardItemCleanedError("record"))).toBe(true);
  });

  it("treats every other rejection as a normal failure", () => {
    expect(isClipboardItemCleaned({ kind: "not-found", message: "item not found: record" })).toBe(
      false,
    );
    expect(isClipboardItemCleaned({ kind: "failed", message: "busy" })).toBe(false);
    expect(isClipboardItemCleaned("item not found: record")).toBe(false);
    expect(isClipboardItemCleaned(undefined)).toBe(false);
    expect(isClipboardItemCleaned(null)).toBe(false);
  });

  it("asks the backend whether cleanup removed the id", async () => {
    bridge.invoke.mockResolvedValue(true);
    await expect(wasClipboardItemCleaned("record")).resolves.toBe(true);
    expect(bridge.invoke).toHaveBeenCalledWith("was_clipboard_item_cleaned", { id: "record" });

    bridge.invoke.mockRejectedValue(new Error("unavailable"));
    await expect(wasClipboardItemCleaned("record")).resolves.toBe(false);

    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    await expect(wasClipboardItemCleaned("record")).resolves.toBe(false);
  });
});

describe("stale record after automatic cleanup", () => {
  it("hydrates a missing record as cleaned only when the backend remembers it", async () => {
    bridge.invoke.mockImplementation(async (command: string) =>
      command === "get_clipboard_item" ? null : true,
    );
    await expect(hydrateClipboardItem({ ...item, contentLoaded: false })).rejects.toBeInstanceOf(
      ClipboardItemCleanedError,
    );

    bridge.invoke.mockImplementation(async (command: string) =>
      command === "get_clipboard_item" ? null : false,
    );
    await expect(hydrateClipboardItem({ ...item, contentLoaded: false })).rejects.toThrow(
      "no longer exists",
    );
  });

  it("shows the cleanup hint when copy rejects with the cleaned tag", async () => {
    bridge.invoke.mockRejectedValue({ kind: "cleaned", message: "item not found: record" });
    await copyClipboardItem(item);
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.itemCleaned"), "error");
  });

  it("shows the cleanup hint when media materialization loses a cleaned record", async () => {
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "materialize_clipboard_item") throw new Error("gone");
      if (command === "was_clipboard_item_cleaned") return true;
      return true;
    });
    await copyClipboardItem({
      ...item,
      id: "image-record",
      kind: "image",
      resourcePath: "C:\\storage\\shot.png",
    });
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.itemCleaned"), "error");
    expect(bridge.invoke).not.toHaveBeenCalledWith("copy_clipboard_item", expect.anything());
  });

  it("shows the cleanup hint and skips the clipboard when paste hydration is cleaned", async () => {
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "get_clipboard_item") return null;
      if (command === "was_clipboard_item_cleaned") return true;
      return true;
    });
    await expect(pasteClipboardItem({ ...item, contentLoaded: false }, "plain")).resolves.toBe(
      "failed",
    );
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.itemCleaned"), "error");
    expect(bridge.invoke).not.toHaveBeenCalledWith("write_clipboard_text", expect.anything());
  });

  it("shows the cleanup hint when file paste loses its cleaned record", async () => {
    const fileItem = {
      id: "file-record",
      kind: "file",
      title: "report.pdf",
      resourcePath: "C:\\storage\\report.pdf",
    } as ClipboardItem;
    bridge.invoke.mockImplementation(async (command: string) => {
      if (command === "materialize_clipboard_item") {
        return persisted({
          id: "file-record",
          kind: "file",
          title: "report.pdf",
          textContent: null,
          resourcePath: "C:\\storage\\report.pdf",
        });
      }
      if (command === "copy_clipboard_item_files") {
        throw { kind: "cleaned", message: "clipboard item was removed by automatic cleanup" };
      }
      return true;
    });
    await expect(pasteClipboardItem(fileItem, "auto")).resolves.toBe("failed");
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.itemCleaned"), "error");
  });
});
