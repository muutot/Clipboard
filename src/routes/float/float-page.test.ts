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
  favorite: vi.fn(),
  softDelete: vi.fn(),
  hardDelete: vi.fn(),
  copy: vi.fn(),
  paste: vi.fn(),
  emit: vi.fn(),
  showMain: vi.fn(),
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
    }),
  };
});
vi.mock("#lib/services/clipboard.ts", async (original) => ({
  ...(await original<object>()),
  loadClipboardHistory: bridge.load,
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

const cleanups: (() => Promise<void>)[] = [];
beforeEach(() => {
  generalSettings.update((settings) => ({ ...settings, floatPanelLeftClick: "favorite" }));
  bridge.listeners.clear();
  bridge.listen.mockReset().mockImplementation(async (name, callback) => {
    bridge.listeners.set(name, callback);
    return () => bridge.listeners.delete(name);
  });
  bridge.load.mockReset().mockResolvedValue([item("a", true)]);
  bridge.favorite.mockReset().mockResolvedValue(true);
  bridge.softDelete.mockReset().mockResolvedValue(true);
  bridge.hardDelete.mockReset().mockResolvedValue(true);
  bridge.copy.mockReset();
  bridge.paste.mockReset().mockResolvedValue("pasted");
  bridge.emit.mockReset().mockResolvedValue(undefined);
  bridge.showMain.mockReset().mockResolvedValue(undefined);
  vi.mocked(WebviewWindow.getByLabel).mockReset().mockResolvedValue(null);
});
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
});

async function settle() {
  for (let i = 0; i < 5; i++) {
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
    vi.mocked(WebviewWindow.getByLabel).mockResolvedValue({ hide } as never);
    page.rows()[0].click();
    await settle();
    expect(bridge.paste).toHaveBeenCalledWith(expect.objectContaining({ id: "a" }), "auto");
    expect(hide).toHaveBeenCalledOnce();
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
