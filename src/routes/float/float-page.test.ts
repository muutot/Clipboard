import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  ClipboardItem,
  ClipboardItemsChangedPayload,
  PersistedClipboardItem,
} from "#lib/types/clipboard.ts";
import { generalSettings } from "#lib/services/settings.ts";
import { onToast, type ToastEntry } from "#lib/services/toast.ts";
import { t } from "#lib/i18n/index.ts";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import FloatPage from "./+page.svelte";

const bridge = vi.hoisted(() => ({
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
  listen: vi.fn(),
  load: vi.fn(),
  search: vi.fn(),
  favorite: vi.fn(),
  softDelete: vi.fn(),
  hardDelete: vi.fn(),
  copy: vi.fn(),
  paste: vi.fn(),
  emit: vi.fn(),
  showMain: vi.fn(),
  invoke: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<object>()),
  invoke: bridge.invoke,
}));
vi.mock("@tauri-apps/api/event", () => ({
  emitTo: bridge.emit,
  listen: bridge.listen,
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  WebviewWindow: {
    getByLabel: vi.fn(async () => null),
  },
}));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => null }));
vi.mock("#lib/services/window-control.ts", () => ({
  showMainWindow: bridge.showMain,
  hideMainWindow: vi.fn(),
}));
vi.mock("#lib/services/runtime.ts", async (original) => ({
  ...(await original<object>()),
  isTauriRuntime: () => true,
}));
vi.mock("#lib/services/settings-bootstrap.ts", () => ({
  applyGeneralSettingsToDocument: () => {},
}));
vi.mock("#lib/services/settings.ts", async () => {
  const { writable } = await import("svelte/store");
  return {
    generalSettings: writable({
      colorIcons: false,
      showToastNotifications: false,
      pinCopiedToTop: true,
      floatPanelLeftClick: "favorite",
      floatPanelRightClick: "none",
      floatPanelMiddleClick: "none",
      searchDebounceMs: 0,
      searchPageSizeLimit: 500,
      searchSortRules: [],
    }),
  };
});
vi.mock("#lib/services/clipboard.ts", async (original) => ({
  ...(await original<object>()),
  loadClipboardHistory: bridge.load,
  searchClipboardHistory: bridge.search,
  persistFavorite: bridge.favorite,
  persistDelete: bridge.softDelete,
  persistHardDelete: bridge.hardDelete,
  copyClipboardItem: bridge.copy,
  pasteClipboardItem: bridge.paste,
}));

function item(id: string, favorite = false): ClipboardItem {
  return {
    id,
    kind: "text",
    title: id,
    preview: id,
    sourceApp: "test",
    sourceTone: "neutral",
    sizeLabel: "1 B",
    createdAt: 0,
    favorite,
  };
}

function imageItem(id: string): ClipboardItem {
  return {
    ...item(id),
    kind: "image",
    preview: "Image record",
    previewPath: "config/previews/thumb.png",
    resourcePath: "config/images/full.png",
    imageMeta: { width: 100, height: 100 },
  };
}

const cleanups: (() => Promise<void>)[] = [];
beforeEach(() => {
  Object.defineProperty(window, "__TAURI_INTERNALS__", {
    configurable: true,
    value: {
      convertFileSrc: (path: string) => `asset://${path.replace(/\\/g, "/")}`,
    },
  });
  generalSettings.update((settings) => ({ ...settings, floatPanelLeftClick: "favorite" }));
  bridge.listeners.clear();
  bridge.listen.mockReset().mockImplementation(async (name, callback) => {
    bridge.listeners.set(name, callback);
    return () => bridge.listeners.delete(name);
  });
  bridge.load.mockReset().mockResolvedValue([item("a", true)]);
  bridge.search.mockReset().mockResolvedValue({ items: [], totalCount: 0, truncated: false });
  bridge.favorite.mockReset().mockResolvedValue(true);
  bridge.softDelete.mockReset().mockResolvedValue(true);
  bridge.hardDelete.mockReset().mockResolvedValue(true);
  bridge.copy.mockReset();
  bridge.paste.mockReset().mockResolvedValue("pasted");
  bridge.emit.mockReset().mockResolvedValue(undefined);
  bridge.showMain.mockReset().mockResolvedValue(undefined);
  bridge.invoke.mockReset().mockResolvedValue(undefined);
  vi.mocked(WebviewWindow.getByLabel).mockReset().mockResolvedValue(null);
});
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
});

async function settle() {
  for (let i = 0; i < 10; i++) {
    await Promise.resolve();
    flushSync();
  }
}

async function render() {
  const target = document.createElement("div");
  document.body.append(target);
  const app = mount(FloatPage, { target });
  let destroyed = false;
  const destroy = async () => {
    if (destroyed) return;
    destroyed = true;
    await unmount(app);
    target.remove();
  };
  cleanups.push(destroy);
  flushSync();
  await settle();
  return {
    target,
    destroy,
    rows: () => [...target.querySelectorAll<HTMLButtonElement>(".float-row")],
    favorites: async () => {
      target.querySelectorAll<HTMLButtonElement>('[role="tab"]')[1].click();
      await settle();
    },
  };
}

function changed(payload: Partial<ClipboardItemsChangedPayload>) {
  bridge.listeners.get("clipboard-items-changed")?.({ payload });
}

describe("float history reconciliation", () => {
  it.each([
    ["clipboard-item-added", [item("a"), item("captured")], {}],
    ["clipboard-items-changed", [], { deletedIds: ["a"] }],
    ["clipboard-history-invalidated", [item("imported")], { deletedIds: [] }],
  ])("refreshes changes missed before %s registration completes", async (name, next, payload) => {
    let register!: () => void;
    const ready = new Promise<void>((resolve) => (register = resolve));
    bridge.listen.mockImplementation(async (eventName, callback) => {
      if (eventName === name) await ready;
      bridge.listeners.set(eventName, callback);
      return () => bridge.listeners.delete(eventName);
    });
    let records = [item("a")];
    bridge.load.mockImplementation(async () => [...records]);
    const page = await render();
    // The database changes before this native listener is active, so no
    // notification is delivered. Startup must still obtain the new snapshot.
    records = next;
    bridge.listeners.get(name)?.({ payload });
    register();
    await vi.waitFor(() => {
      flushSync();
      expect(page.rows().map((row) => row.title)).toEqual(next.map((record) => record.title));
    });
  });

  it("still refreshes when a native history listener registration fails", async () => {
    const error = new Error("synthetic listener failure");
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    cleanups.push(async () => log.mockRestore());
    bridge.listen.mockRejectedValueOnce(error);
    bridge.load.mockResolvedValueOnce([item("a")]).mockResolvedValue([item("latest")]);
    const page = await render();
    expect(page.rows().map((row) => row.title)).toEqual(["latest"]);
    expect(log).toHaveBeenCalledWith("Unable to listen for float history changes", error);
  });

  it("discards a first-load snapshot completed after the registration refresh", async () => {
    let finish!: (records: ClipboardItem[]) => void;
    bridge.load
      .mockReturnValueOnce(new Promise<ClipboardItem[]>((resolve) => (finish = resolve)))
      .mockResolvedValue([item("latest")]);
    const page = await render();
    expect(page.rows().map((row) => row.title)).toEqual(["latest"]);
    finish([item("a")]);
    await settle();
    expect(page.rows().map((row) => row.title)).toEqual(["latest"]);
  });

  it("releases late listeners without reading after unmount", async () => {
    let register!: () => void;
    const ready = new Promise<void>((resolve) => (register = resolve));
    const unlisten = vi.fn();
    bridge.listen.mockImplementation(async () => {
      await ready;
      return unlisten;
    });
    const page = await render();
    await page.destroy();
    const readsAtUnmount = bridge.load.mock.calls.length;
    register();
    await settle();
    expect(unlisten).toHaveBeenCalledTimes(3);
    expect(bridge.load).toHaveBeenCalledTimes(readsAtUnmount);
  });

  it("reports a rejected favorite request and retains the row for retry", async () => {
    bridge.load.mockResolvedValue([item("a", false)]);
    bridge.favorite.mockRejectedValueOnce(new Error("synthetic persistence failure"));
    const toasts: ToastEntry[] = [];
    const stop = onToast((toast) => toasts.push(toast));
    cleanups.push(async () => stop());
    const page = await render();
    page.rows()[0].click();
    await settle();
    expect(toasts).toContainEqual(
      expect.objectContaining({ type: "error", message: t("app.favoriteFailed") }),
    );
    expect(page.rows()).toHaveLength(1);
    expect(page.rows()[0].querySelectorAll("svg")).toHaveLength(1);
    page.rows()[0].click();
    await settle();
    expect(bridge.favorite).toHaveBeenCalledTimes(2);
    expect(page.rows()[0].querySelectorAll("svg")).toHaveLength(2);
  });

  it("keeps a later favorite event when an earlier favorite reply arrives", async () => {
    bridge.load.mockResolvedValue([item("a", false)]);
    let finish!: (ok: boolean) => void;
    bridge.favorite.mockReturnValueOnce(new Promise<boolean>((resolve) => (finish = resolve)));
    const page = await render();
    page.rows()[0].click();
    await settle();
    expect(bridge.favorite).toHaveBeenCalledWith("a", true);
    // The first favorite has committed and emitted. Another window then
    // unfavorites the row before the first command's IPC reply is delivered.
    bridge.load.mockReturnValue(new Promise(() => {}));
    const record: PersistedClipboardItem = {
      id: "a",
      kind: "text",
      title: "a",
      textContent: "a",
      htmlContent: null,
      rtfContent: null,
      resourcePath: null,
      previewPath: null,
      contentHash: "a",
      sourceApp: "test",
      iconPath: null,
      metadataJson: null,
      sizeBytes: 1,
      createdAtMs: 0,
      lastUsedAtMs: null,
      isFavorite: true,
    };
    changed({ items: [record] });
    await settle();
    expect(page.rows()[0].querySelectorAll("svg")).toHaveLength(2);
    changed({ items: [{ ...record, isFavorite: false }] });
    await settle();
    finish(true);
    await settle();
    expect(page.rows()[0].querySelectorAll("svg")).toHaveLength(1);
  });

  it("keeps a restored row when an earlier soft-delete reply arrives", async () => {
    generalSettings.update((settings) => ({
      ...settings,
      useRecycleBin: true,
      floatPanelLeftClick: "delete",
    }));
    bridge.load.mockResolvedValue([item("a")]);
    let finish!: (ok: boolean) => void;
    bridge.softDelete.mockReturnValueOnce(new Promise<boolean>((resolve) => (finish = resolve)));
    const page = await render();
    page.rows()[0].click();
    await settle();
    expect(bridge.softDelete).toHaveBeenCalledWith("a");
    bridge.load.mockReturnValue(new Promise(() => {}));
    changed({ deletedIds: ["a"] });
    await settle();
    expect(page.rows()).toHaveLength(0);
    bridge.load.mockResolvedValue([item("a")]);
    changed({ restoredIds: ["a"] });
    await settle();
    expect(page.rows()).toHaveLength(1);
    finish(true);
    await settle();
    expect(page.rows().map((row) => row.title)).toEqual(["a"]);
  });

  it.each([true, false])("honors useRecycleBin=%s when deleting", async (useRecycleBin) => {
    generalSettings.update((settings) => ({
      ...settings,
      useRecycleBin,
      floatPanelLeftClick: "delete",
    }));
    bridge.load.mockResolvedValue([item("a")]);
    const page = await render();
    page.rows()[0].click();
    await settle();
    expect(useRecycleBin ? bridge.softDelete : bridge.hardDelete).toHaveBeenCalledWith("a");
    expect(useRecycleBin ? bridge.hardDelete : bridge.softDelete).not.toHaveBeenCalled();
    expect(page.rows()).toHaveLength(0);
  });

  it("retains the row when permanent deletion fails", async () => {
    generalSettings.update((settings) => ({
      ...settings,
      useRecycleBin: false,
      floatPanelLeftClick: "delete",
    }));
    bridge.load.mockResolvedValue([item("a")]);
    bridge.hardDelete.mockResolvedValue(false);
    const page = await render();
    page.rows()[0].click();
    await settle();
    expect(page.rows()).toHaveLength(1);
  });

  it("opens details in the main window without copying the record", async () => {
    generalSettings.update((settings) => ({ ...settings, floatPanelLeftClick: "detail" }));
    const page = await render();
    page.rows()[0].click();
    await settle();
    expect(bridge.copy).not.toHaveBeenCalled();
    expect(bridge.emit).toHaveBeenCalledWith(
      "main",
      "clipboard-open-detail",
      expect.objectContaining({ id: "a" }),
    );
    expect(bridge.showMain).toHaveBeenCalledOnce();
  });

  it("hides the panel after a successful copy-and-paste click", async () => {
    generalSettings.update((settings) => ({ ...settings, floatPanelLeftClick: "copyPaste" }));
    bridge.load.mockResolvedValue([item("a")]);
    const hide = vi.fn(async () => {});
    const page = await render();
    // Only the hide path needs a window handle; startup reveal already ran
    // against the null lookup above.
    vi.mocked(WebviewWindow.getByLabel).mockResolvedValue({
      outerPosition: vi.fn(async () => ({ x: 120, y: 80 })),
      outerSize: vi.fn(async () => ({ width: 320, height: 480 })),
      hide,
    } as never);
    page.rows()[0].click();
    await settle();
    expect(bridge.paste).toHaveBeenCalledWith(expect.objectContaining({ id: "a" }), "auto");
    expect(bridge.invoke).toHaveBeenCalledWith("save_float_panel_bounds", {
      x: 120,
      y: 80,
      width: 320,
      height: 480,
    });
    await vi.waitFor(() => expect(hide).toHaveBeenCalledOnce());
  });

  it("persists the panel bounds before closing", async () => {
    const close = vi.fn(async () => {});
    const page = await render();
    vi.mocked(WebviewWindow.getByLabel).mockResolvedValue({
      outerPosition: vi.fn(async () => ({ x: 120, y: 80 })),
      outerSize: vi.fn(async () => ({ width: 320, height: 480 })),
      close,
    } as never);
    page.target.querySelector<HTMLButtonElement>(".float-close")!.click();
    await vi.waitFor(() => expect(close).toHaveBeenCalledOnce());
    expect(bridge.invoke).toHaveBeenCalledWith("save_float_panel_bounds", {
      x: 120,
      y: 80,
      width: 320,
      height: 480,
    });
    expect(bridge.invoke.mock.invocationCallOrder[0]).toBeLessThan(
      close.mock.invocationCallOrder[0],
    );
  });

  it("persists the dragged bounds after a header drag", async () => {
    const page = await render();
    const setPosition = vi.fn(async () => {});
    vi.mocked(WebviewWindow.getByLabel).mockResolvedValue({
      outerPosition: vi.fn(async () => ({ x: 100, y: 100 })),
      outerSize: vi.fn(async () => ({ width: 320, height: 480 })),
      scaleFactor: vi.fn(async () => 1),
      setPosition,
    } as never);
    const header = page.target.querySelector(".float-header")!;
    header.dispatchEvent(
      new MouseEvent("pointerdown", { bubbles: true, button: 0, screenX: 10, screenY: 20 }),
    );
    await settle();
    window.dispatchEvent(new MouseEvent("pointermove", { screenX: 60, screenY: 50 }));
    window.dispatchEvent(new MouseEvent("pointerup", { screenX: 60, screenY: 50 }));
    await settle();
    expect(setPosition).toHaveBeenCalled();
    expect(bridge.invoke).toHaveBeenCalledWith("save_float_panel_bounds", {
      x: 150,
      y: 130,
      width: 320,
      height: 480,
    });
  });

  it("keeps the panel open when copy-and-paste fails so the user can retry", async () => {
    generalSettings.update((settings) => ({ ...settings, floatPanelLeftClick: "copyPaste" }));
    bridge.load.mockResolvedValue([item("a")]);
    bridge.paste.mockResolvedValueOnce("failed").mockResolvedValueOnce("pasted");
    const hide = vi.fn(async () => {});
    const page = await render();
    vi.mocked(WebviewWindow.getByLabel).mockResolvedValue({ hide } as never);
    page.rows()[0].click();
    await settle();
    expect(hide).not.toHaveBeenCalled();
    // The failed row is usable again and a successful retry hides the panel.
    page.rows()[0].click();
    await settle();
    expect(bridge.paste).toHaveBeenCalledTimes(2);
    expect(hide).toHaveBeenCalledOnce();
  });

  it("keeps each copying row disabled until its own operation completes", async () => {
    generalSettings.update((settings) => ({ ...settings, floatPanelLeftClick: "copy" }));
    bridge.load.mockResolvedValue([item("a"), item("b")]);
    let finishA!: () => void;
    let finishB!: () => void;
    bridge.copy
      .mockReturnValueOnce(
        new Promise<void>((resolve) => {
          finishA = resolve;
        }),
      )
      .mockReturnValueOnce(
        new Promise<void>((resolve) => {
          finishB = resolve;
        }),
      );
    const page = await render();
    page.rows()[0].click();
    await settle();
    page.rows()[1].click();
    await settle();
    expect(page.rows().map((row) => row.disabled)).toEqual([true, true]);
    finishB();
    await settle();
    expect(page.rows().map((row) => row.disabled)).toEqual([true, false]);
    page.rows()[0].click();
    expect(bridge.copy).toHaveBeenCalledTimes(2);
    finishA();
    await settle();
    expect(page.rows().map((row) => row.disabled)).toEqual([false, false]);
  });

  it("hides a soft-deleted row immediately while its replacement page is pending", async () => {
    const page = await render();
    expect(page.rows()).toHaveLength(1);
    bridge.load.mockReturnValue(new Promise(() => {}));
    changed({ deletedIds: ["a"] });
    await settle();
    expect(page.rows()).toHaveLength(0);
  });

  it("removes a row when it is unfavorited in the favorites tab", async () => {
    const page = await render();
    await page.favorites();
    page.rows()[0].click();
    await settle();
    expect(bridge.favorite).toHaveBeenCalledWith("a", false);
    expect(page.rows()).toHaveLength(0);
  });

  it("loads a restored row that was never present in this window", async () => {
    bridge.load.mockResolvedValue([]);
    const page = await render();
    bridge.load.mockResolvedValue([item("restored")]);
    changed({ restoredIds: ["restored"] });
    await settle();
    expect(page.rows().map((row) => row.title)).toEqual(["restored"]);
  });

  it("refreshes after imports and sync invalidate history", async () => {
    const page = await render();
    bridge.load.mockResolvedValue([item("imported")]);
    bridge.listeners.get("clipboard-history-invalidated")?.({ payload: { deletedIds: [] } });
    await settle();
    expect(page.rows().map((row) => row.title)).toEqual(["imported"]);
  });

  it("discards a pending page when a newer deletion reload has completed", async () => {
    const page = await render();
    let completeOldPage!: (items: ClipboardItem[]) => void;
    bridge.load.mockReturnValueOnce(
      new Promise<ClipboardItem[]>((resolve) => {
        completeOldPage = resolve;
      }),
    );
    bridge.listeners.get("clipboard-item-added")?.({ payload: {} });
    bridge.load.mockResolvedValue([]);
    changed({ deletedIds: ["a"] });
    await settle();
    completeOldPage([item("a")]);
    await settle();
    expect(page.rows()).toHaveLength(0);
  });
});

async function flushSearch() {
  await new Promise((resolve) => setTimeout(resolve, 5));
  await settle();
}

async function typeIntoSearch(input: HTMLInputElement, value: string) {
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

describe("float search and keyboard navigation", () => {
  it("searches with the backend after debounce and replaces history rows", async () => {
    bridge.search.mockResolvedValue({
      items: [item("found")],
      totalCount: 1,
      truncated: false,
    });
    const page = await render();
    const input = page.target.querySelector<HTMLInputElement>(".float-search input")!;
    await typeIntoSearch(input, "alpha");
    await flushSearch();
    expect(bridge.search).toHaveBeenCalledWith("alpha", 100, 0, [], {});
    expect(page.rows().map((row) => row.title)).toEqual(["found"]);
  });

  it("shows the matched OCR field and highlighted excerpt in search rows", async () => {
    const receipt = item("receipt");
    receipt.kind = "image";
    receipt.title = "Receipt screenshot";
    receipt.searchMatch = {
      field: "ocr",
      excerpt: "发票号码 20260101",
      terms: ["发票号码"],
    };
    bridge.search.mockResolvedValue({
      items: [receipt],
      totalCount: 1,
      truncated: false,
    });
    const page = await render();
    const input = page.target.querySelector<HTMLInputElement>(".float-search input")!;
    await typeIntoSearch(input, "发票号码");
    await flushSearch();
    const row = page.rows()[0];
    expect(row.querySelector(".float-row-match-field")?.textContent).toBe("OCR");
    expect(row.querySelector(".float-row-match-text")?.textContent).toBe("发票号码 20260101");
    expect(row.querySelector(".float-row-match-text mark")?.textContent).toBe("发票号码");
  });

  it("holds IME composition text out of search until compositionend", async () => {
    bridge.search.mockResolvedValue({
      items: [item("中文")],
      totalCount: 1,
      truncated: false,
    });
    const page = await render();
    const input = page.target.querySelector<HTMLInputElement>(".float-search input")!;
    input.dispatchEvent(new Event("compositionstart", { bubbles: true }));
    await typeIntoSearch(input, "zhong");
    await flushSearch();
    expect(bridge.search).not.toHaveBeenCalled();
    input.value = "中文";
    input.dispatchEvent(new Event("compositionend", { bubbles: true }));
    await flushSearch();
    expect(bridge.search).toHaveBeenCalledWith("中文", 100, 0, [], {});
    expect(page.rows().map((row) => row.title)).toEqual(["中文"]);
  });

  it("navigates results with arrows, Home, End, Enter, and 1-9 quick paste", async () => {
    bridge.load.mockResolvedValue([item("a"), item("b"), item("c")]);
    const hide = vi.fn(async () => {});
    const page = await render();
    vi.mocked(WebviewWindow.getByLabel).mockResolvedValue({ hide } as never);
    expect(page.rows()[0].querySelector("kbd")?.textContent?.trim()).toBe("1");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    flushSync();
    expect(page.rows()[1].classList.contains("selected")).toBe(true);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(bridge.paste).toHaveBeenLastCalledWith(expect.objectContaining({ id: "b" }), "auto");
    expect(hide).toHaveBeenCalledTimes(1);

    window.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(bridge.paste).toHaveBeenLastCalledWith(expect.objectContaining({ id: "c" }), "auto");

    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Home", bubbles: true }));
    flushSync();
    expect(page.rows()[0].classList.contains("selected")).toBe(true);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "2", bubbles: true }));
    await settle();
    expect(bridge.paste).toHaveBeenLastCalledWith(expect.objectContaining({ id: "b" }), "auto");
  });

  it("loads the next search page and appends its rows", async () => {
    bridge.search
      .mockResolvedValueOnce({
        items: [item("a"), item("b")],
        totalCount: 3,
        truncated: false,
      })
      .mockResolvedValueOnce({
        items: [item("c")],
        totalCount: 3,
        truncated: false,
      });
    const page = await render();
    const input = page.target.querySelector<HTMLInputElement>(".float-search input")!;
    await typeIntoSearch(input, "x");
    await flushSearch();
    expect(page.rows().map((row) => row.title)).toEqual(["a", "b"]);
    const more = page.target.querySelector<HTMLButtonElement>(".float-load-more")!;
    expect(more).not.toBeNull();
    more.click();
    await flushSearch();
    expect(bridge.search).toHaveBeenLastCalledWith("x", 100, 2, [], {});
    expect(page.rows().map((row) => row.title)).toEqual(["a", "b", "c"]);
    expect(page.target.querySelector(".float-load-more")).toBeNull();
  });

  it("loads the next history page with the active filter", async () => {
    const firstPage = Array.from({ length: 100 }, (_, index) => item(`row-${index}`, true));
    bridge.load.mockReset().mockResolvedValue(firstPage);
    const page = await render();
    await page.favorites();
    expect(page.rows()).toHaveLength(100);
    bridge.load.mockResolvedValueOnce([item("next", true)]);
    const more = page.target.querySelector<HTMLButtonElement>(".float-load-more")!;
    expect(more).not.toBeNull();
    more.click();
    await flushSearch();
    expect(bridge.load).toHaveBeenLastCalledWith(100, 100, { favorite: true });
    expect(page.rows()).toHaveLength(101);
  });

  it("renders image thumbnails in rows and falls back when loading fails", async () => {
    bridge.load.mockResolvedValue([imageItem("img"), item("txt")]);
    const page = await render();
    const imageRow = page.rows()[0];
    const thumb = imageRow.querySelector<HTMLImageElement>("img.float-row-thumb")!;
    expect(thumb.getAttribute("src")).toBe("asset://config/previews/thumb.png");
    expect(thumb.getAttribute("loading")).toBe("lazy");
    expect(page.rows()[1].querySelector("img.float-row-thumb")).toBeNull();

    thumb.dispatchEvent(new Event("error"));
    flushSync();
    expect(imageRow.querySelector("img.float-row-thumb")).toBeNull();
    expect(imageRow.querySelector("svg")).not.toBeNull();
  });

  it("toggles a lightweight Space preview for the selected item", async () => {
    const text = { ...item("txt"), textContent: "full body\nsecond line" };
    bridge.load.mockResolvedValue([imageItem("img"), text]);
    const page = await render();
    const hide = vi.fn(async () => {});
    vi.mocked(WebviewWindow.getByLabel).mockResolvedValue({ hide } as never);

    window.dispatchEvent(new KeyboardEvent("keydown", { key: " ", bubbles: true }));
    flushSync();
    let preview = page.target.querySelector<HTMLElement>(".float-preview")!;
    expect(preview.querySelector(".float-preview-title")?.textContent?.trim()).toBe("img");
    expect(
      preview.querySelector<HTMLImageElement>(".float-preview-image")?.getAttribute("src"),
    ).toBe("asset://config/previews/thumb.png");
    expect(bridge.copy).not.toHaveBeenCalled();
    expect(bridge.paste).not.toHaveBeenCalled();

    // Arrow keys keep the preview open and follow the selected row.
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    flushSync();
    preview = page.target.querySelector<HTMLElement>(".float-preview")!;
    expect(preview.querySelector(".float-preview-title")?.textContent?.trim()).toBe("txt");
    expect(preview.querySelector(".float-preview-text")?.textContent).toBe(
      "full body\nsecond line",
    );

    window.dispatchEvent(new KeyboardEvent("keydown", { key: " ", bubbles: true }));
    flushSync();
    expect(page.target.querySelector(".float-preview")).toBeNull();
    expect(hide).not.toHaveBeenCalled();

    window.dispatchEvent(new KeyboardEvent("keydown", { key: " ", bubbles: true }));
    flushSync();
    expect(page.target.querySelector(".float-preview")).not.toBeNull();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await settle();
    expect(page.target.querySelector(".float-preview")).toBeNull();
    expect(hide).not.toHaveBeenCalled();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await settle();
    expect(hide).toHaveBeenCalledOnce();
  });

  it("keeps Space native in the search input and closes the preview from its backdrop", async () => {
    bridge.load.mockResolvedValue([item("a")]);
    const page = await render();
    const input = page.target.querySelector<HTMLInputElement>(".float-search input")!;
    input.dispatchEvent(new KeyboardEvent("keydown", { key: " ", bubbles: true }));
    flushSync();
    expect(page.target.querySelector(".float-preview")).toBeNull();

    window.dispatchEvent(new KeyboardEvent("keydown", { key: " ", bubbles: true }));
    flushSync();
    expect(page.target.querySelector(".float-preview")).not.toBeNull();
    page.target
      .querySelector<HTMLElement>(".float-preview-backdrop")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    flushSync();
    expect(page.target.querySelector(".float-preview")).toBeNull();
  });
});

describe("float image file previews", () => {
  it("renders thumbnails and the Space preview for image file entries", async () => {
    const fileItem: ClipboardItem = {
      ...item("file-img"),
      kind: "file",
      title: "photo.png",
      preview: "photo.png",
      mimeType: "image/png",
      previewPath: "config/previews/file-thumb.jpg",
      resourcePath: "config/files/photo.png",
      fileMeta: [{ name: "photo.png", size: 10, sizeBytes: 10, mimeType: "image/png" }],
    };
    bridge.load.mockResolvedValue([fileItem, item("txt")]);
    const page = await render();
    const thumb = page.rows()[0].querySelector<HTMLImageElement>("img.float-row-thumb");
    expect(thumb?.getAttribute("src")).toBe("asset://config/previews/file-thumb.jpg");

    window.dispatchEvent(new KeyboardEvent("keydown", { key: " ", bubbles: true }));
    flushSync();
    const preview = page.target.querySelector<HTMLElement>(".float-preview")!;
    expect(
      preview.querySelector<HTMLImageElement>(".float-preview-image")?.getAttribute("src"),
    ).toBe("asset://config/previews/file-thumb.jpg");
    expect(preview.querySelector(".float-preview-text")).toBeNull();
  });
});
