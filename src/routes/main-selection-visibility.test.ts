import { flushSync, mount, unmount } from "svelte";
import { get } from "svelte/store";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import MainPage from "./+page.svelte";
import { generalSettings } from "#lib/services/settings.ts";
import { currentConfirm, settleConfirm } from "#lib/services/ui/confirm.svelte.ts";
import { t } from "#lib/i18n/index.ts";
import type { GeneralSettings, PersistedClipboardItem } from "#lib/types/clipboard.ts";

vi.mock("#lib/data/demo-items.ts", () => ({ demoClipboardItems: [] }));

const bridge = vi.hoisted(() => ({
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
  invoke: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: bridge.invoke,
  convertFileSrc: (path: string) => path,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name, callback) => {
    bridge.listeners.set(name, callback);
    return () => bridge.listeners.delete(name);
  }),
}));

let target: HTMLDivElement;
let app: ReturnType<typeof mount>;
let savedSettings: GeneralSettings;
const persisted = new Map<string, PersistedClipboardItem>();
const deletedIds = new Set<string>();

beforeAll(() => {
  // jsdom cannot open real modal dialogs.
  HTMLDialogElement.prototype.showModal = function showModal() {
    this.setAttribute("open", "");
  };
});

beforeEach(() => {
  savedSettings = get(generalSettings);
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  persisted.clear();
  deletedIds.clear();
  target = document.createElement("div");
  document.body.append(target);
});

afterEach(async () => {
  settleConfirm(false);
  if (app) await unmount(app);
  target?.remove();
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  generalSettings.set(savedSettings);
  bridge.listeners.clear();
  bridge.invoke.mockReset();
  vi.unstubAllGlobals();
});

async function settle(rounds = 16) {
  for (let i = 0; i < rounds; i++) {
    await Promise.resolve();
    flushSync();
  }
}

async function mountPage() {
  app = mount(MainPage, { target });
  flushSync();
  await settle();
}

function record(id: string): PersistedClipboardItem {
  return {
    id,
    kind: "text",
    title: `title ${id}`,
    textContent: `title ${id}`,
    contentHash: `hash-${id}`,
    sourceApp: "test",
    sizeBytes: 10,
    createdAtMs: 1,
    lastUsedAtMs: 1,
    isFavorite: false,
  } as PersistedClipboardItem;
}

function seed(id: string, options: { deleted?: boolean } = {}) {
  const item = record(id);
  persisted.set(id, item);
  bridge.listeners.get("clipboard-item-added")?.({ payload: item });
  flushSync();
  if (options.deleted) {
    deletedIds.add(id);
    bridge.listeners.get("clipboard-items-changed")?.({ payload: { deletedIds: [id] } });
    flushSync();
  }
}

function useBackend(options: { emptyRecycleBin?: () => Promise<number> } = {}) {
  Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    const ids = (args as { ids?: string[] } | undefined)?.ids ?? [];
    if (name === "list_clipboard_items") {
      return [...persisted.values()].filter((item) => !deletedIds.has(item.id));
    }
    if (name === "list_deleted_clipboard_items") {
      return [...persisted.values()].filter((item) => deletedIds.has(item.id));
    }
    if (name === "batch_restore_clipboard_items") {
      for (const id of ids) deletedIds.delete(id);
      return true;
    }
    if (name === "batch_permanently_delete_clipboard_items") {
      for (const id of ids) {
        deletedIds.delete(id);
        persisted.delete(id);
      }
      return true;
    }
    if (name === "empty_recycle_bin") {
      if (options.emptyRecycleBin) return options.emptyRecycleBin();
      const count = deletedIds.size;
      for (const id of [...deletedIds]) persisted.delete(id);
      deletedIds.clear();
      return count;
    }
    return true;
  });
}

function selectFilter(key: string) {
  const tab = [...target.querySelectorAll<HTMLButtonElement>('.filters [role="tab"]')].find(
    (button) => button.textContent?.trim() === t(key),
  );
  if (!tab) throw new Error(`filter tab not found: ${key}`);
  tab.click();
  flushSync();
}

function clickCardSelect(id: string, init: MouseEventInit = {}) {
  target
    .querySelector<HTMLElement>(`[data-id="${id}"] .card-select`)!
    .dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ...init }));
  flushSync();
}

function selectAllInput(): HTMLInputElement {
  return target.querySelector<HTMLInputElement>(".select-all-label input[type='checkbox']")!;
}

function cardCheckbox(id: string): HTMLInputElement {
  return target.querySelector<HTMLInputElement>(`[data-id="${id}"] .card-checkbox input`)!;
}

function setCheckbox(input: HTMLInputElement, checked: boolean) {
  input.checked = checked;
  input.dispatchEvent(new Event("change", { bubbles: true }));
  flushSync();
}

function selectedCountText() {
  return target.querySelector(".selected-count")?.textContent?.trim();
}

function bulkCountText() {
  return target.querySelector(".bulk-count")?.textContent?.trim();
}

function renderedIds() {
  return [...target.querySelectorAll<HTMLElement>(".clip-card[data-id]")].map(
    (card) => card.dataset.id!,
  );
}

function clickBulkAction(label: string) {
  const button = [...target.querySelectorAll<HTMLButtonElement>(".bulk-actions button")].find(
    (candidate) => candidate.textContent?.trim() === label,
  );
  if (!button) throw new Error(`bulk action not found: ${label}`);
  button.click();
  flushSync();
}

describe("main window multi-select visibility", () => {
  it("surfaces select-all, the selected count and card checkboxes in selection mode", async () => {
    generalSettings.set({ ...savedSettings, useRecycleBin: true });
    await mountPage();
    seed("vis-a");
    seed("vis-b");
    await settle();

    expect(target.querySelector(".select-all-label")?.textContent?.trim()).toBe(
      t("bulk.selectAll"),
    );
    expect(selectedCountText()).toBe(t("bulk.selectedN", { count: 0 }));
    expect(selectAllInput().checked).toBe(false);
    expect(selectAllInput().indeterminate).toBe(false);
    expect(target.querySelector(".card-checkbox")).toBeNull();
    expect(target.querySelector(".bulk-bar")).toBeNull();

    clickCardSelect("vis-a", { ctrlKey: true });
    await settle();
    expect(target.querySelectorAll(".card-checkbox").length).toBe(2);
    expect(cardCheckbox("vis-a").checked).toBe(true);
    expect(cardCheckbox("vis-b").checked).toBe(false);
    expect(selectAllInput().checked).toBe(false);
    expect(selectAllInput().indeterminate).toBe(true);
    expect(selectedCountText()).toBe(t("bulk.selectedN", { count: 1 }));
    expect(bulkCountText()).toBe(t("bulk.selectedN", { count: 1 }));

    setCheckbox(cardCheckbox("vis-b"), true);
    await settle();
    expect(cardCheckbox("vis-a").checked).toBe(true);
    expect(cardCheckbox("vis-b").checked).toBe(true);
    expect(selectAllInput().checked).toBe(true);
    expect(selectAllInput().indeterminate).toBe(false);
    expect(selectedCountText()).toBe(t("bulk.selectedN", { count: 2 }));
    expect(bulkCountText()).toBe(t("bulk.selectedN", { count: 2 }));

    setCheckbox(selectAllInput(), false);
    await settle();
    expect(selectedCountText()).toBe(t("bulk.selectedN", { count: 0 }));
    expect(target.querySelector(".card-checkbox")).toBeNull();
    expect(target.querySelector(".bulk-bar")).toBeNull();
    expect(selectAllInput().checked).toBe(false);

    setCheckbox(selectAllInput(), true);
    await settle();
    expect(cardCheckbox("vis-a").checked).toBe(true);
    expect(cardCheckbox("vis-b").checked).toBe(true);
    expect(selectedCountText()).toBe(t("bulk.selectedN", { count: 2 }));
    expect(bulkCountText()).toBe(t("bulk.selectedN", { count: 2 }));
  });

  it("restores selected recycle-bin rows from the bulk bar", async () => {
    generalSettings.set({ ...savedSettings, useRecycleBin: true });
    await mountPage();
    seed("bin-a", { deleted: true });
    seed("bin-b", { deleted: true });
    await settle();
    selectFilter("filter.deleted");
    await settle();
    const ids = renderedIds();
    expect(ids).toHaveLength(2);

    useBackend();
    setCheckbox(selectAllInput(), true);
    await settle();
    expect(bulkCountText()).toBe(t("bulk.selectedN", { count: 2 }));
    clickBulkAction(t("bulk.restore"));
    await settle();

    expect(bridge.invoke).toHaveBeenCalledWith("batch_restore_clipboard_items", { ids });
    expect(target.querySelector(".bulk-bar")).toBeNull();
    expect(selectedCountText()).toBe(t("bulk.selectedN", { count: 0 }));
    expect(target.querySelector(".empty-recycle-btn")).toBeNull();
    expect(target.querySelector('[data-id="bin-a"]')).not.toBeNull();
    expect(target.querySelector('[data-id="bin-b"]')).not.toBeNull();
    expect(target.querySelector(".toast-success")?.textContent).toContain(
      t("toast.restoreSuccess", { count: 2 }),
    );
  });

  it("permanently deletes selected recycle-bin rows only after confirmation", async () => {
    generalSettings.set({ ...savedSettings, useRecycleBin: true });
    await mountPage();
    seed("del-a", { deleted: true });
    seed("del-b", { deleted: true });
    await settle();
    selectFilter("filter.deleted");
    await settle();
    const ids = renderedIds();

    useBackend();
    setCheckbox(selectAllInput(), true);
    await settle();
    clickBulkAction(t("bulk.permanentDelete"));
    await settle();
    expect(currentConfirm()?.message).toBe(t("confirm.permanentDeleteBulkMessage", { count: 2 }));
    expect(currentConfirm()?.confirmLabel).toBe(t("confirm.permanentDelete"));
    expect(currentConfirm()?.danger).toBe(true);
    settleConfirm(false);
    await settle();
    expect(bridge.invoke).not.toHaveBeenCalledWith("batch_permanently_delete_clipboard_items", {
      ids,
    });
    expect(target.querySelector('[data-id="del-a"]')).not.toBeNull();

    clickBulkAction(t("bulk.permanentDelete"));
    await settle();
    settleConfirm(true);
    await settle();
    expect(bridge.invoke).toHaveBeenCalledWith("batch_permanently_delete_clipboard_items", {
      ids,
    });
    expect(target.querySelector('[data-id="del-a"]')).toBeNull();
    expect(target.querySelector('[data-id="del-b"]')).toBeNull();
    expect(target.querySelector(".bulk-bar")).toBeNull();
    expect(target.querySelector(".empty-recycle-btn")).toBeNull();
    expect(target.querySelector(".toast-success")?.textContent).toContain(
      t("toast.bulkDeleteSuccess", { count: 2 }),
    );
  });

  it("empties the recycle bin from the header after confirmation", async () => {
    generalSettings.set({ ...savedSettings, useRecycleBin: true });
    await mountPage();
    seed("keep-active");
    seed("empty-a", { deleted: true });
    seed("empty-b", { deleted: true });
    await settle();
    expect(target.querySelector(".empty-recycle-btn")).toBeNull();

    selectFilter("filter.deleted");
    await settle();
    expect(target.querySelector(".empty-recycle-btn")?.textContent?.trim()).toBe(
      t("storage.emptyRecycleBinAction"),
    );
    setCheckbox(selectAllInput(), true);
    await settle();

    let resolveEmpty!: (count: number) => void;
    const pending = new Promise<number>((resolve) => (resolveEmpty = resolve));
    useBackend({ emptyRecycleBin: () => pending });

    target.querySelector<HTMLButtonElement>(".empty-recycle-btn")!.click();
    flushSync();
    await settle();
    expect(currentConfirm()?.message).toBe(t("storage.emptyRecycleBinConfirm"));
    expect(currentConfirm()?.confirmLabel).toBe(t("confirm.permanentDelete"));
    expect(currentConfirm()?.danger).toBe(true);
    settleConfirm(false);
    await settle();
    expect(bridge.invoke).not.toHaveBeenCalledWith("empty_recycle_bin");
    expect(target.querySelector('[data-id="empty-a"]')).not.toBeNull();

    target.querySelector<HTMLButtonElement>(".empty-recycle-btn")!.click();
    flushSync();
    await settle();
    settleConfirm(true);
    await settle();
    expect(bridge.invoke).toHaveBeenCalledWith("empty_recycle_bin");
    const emptyButton = target.querySelector<HTMLButtonElement>(".empty-recycle-btn")!;
    expect(emptyButton.disabled).toBe(true);
    expect(emptyButton.textContent?.trim()).toBe(t("storage.emptyRecycleBinEmptying"));

    resolveEmpty(2);
    await settle();
    expect(target.querySelector('[data-id="empty-a"]')).toBeNull();
    expect(target.querySelector('[data-id="empty-b"]')).toBeNull();
    expect(target.querySelector('[data-id="keep-active"]')).not.toBeNull();
    expect(target.querySelector(".bulk-bar")).toBeNull();
    expect(target.querySelector(".empty-recycle-btn")).toBeNull();
    expect(target.querySelector(".toast-success")?.textContent).toContain(
      t("storage.emptyRecycleBinSuccess", { count: 2 }),
    );
  });
});
