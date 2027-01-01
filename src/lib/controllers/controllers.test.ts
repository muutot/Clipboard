import { mount, unmount, flushSync } from "svelte";
import { beforeEach, afterEach, expect, it, vi } from "vitest";
import Probe, { type ProbeState } from "./controllers.probe.svelte";
import { createListenerScope } from "./window-lifecycle";
import * as service from "#lib/services/clipboard.ts";
import { showToast } from "#lib/services/toast.ts";
import { currentConfirm, settleConfirm } from "#lib/services/ui/confirm.svelte.ts";
import {
  appendItems,
  applyItemPatches,
  removeItems,
  setDetailItem,
} from "#lib/utils/store/item-store.ts";
import { applyItemsChangedEvent } from "#lib/utils/store/item-changes.ts";
import type { ClipboardItem } from "#lib/types/clipboard.ts";
vi.mock("#lib/services/runtime.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/runtime.ts")>()),
  isTauriRuntime: () => true,
}));
vi.mock("#lib/services/clipboard.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/clipboard.ts")>()),
  loadClipboardHistory: vi.fn(),
  loadDeletedClipboardHistory: vi.fn(async () => []),
  searchClipboardHistory: vi.fn(),
  persistBatchFavorite: vi.fn(),
  persistBatchAddTags: vi.fn(),
  persistBatchDelete: vi.fn(),
  persistBatchPermanentDelete: vi.fn(),
  persistBatchRestore: vi.fn(),
  pasteClipboardItem: vi.fn(async () => "pasted" as const),
  pasteBulkPayload: vi.fn(async () => "pasted" as const),
  persistLastUsed: vi.fn(async () => true),
  beginPasteBatch: vi.fn(async () => "batch"),
  endPasteBatch: vi.fn(async () => {}),
}));
vi.mock("#lib/services/toast.ts", () => ({ showToast: vi.fn() }));
const item = (id: string): ClipboardItem => ({
  id,
  kind: "text",
  title: id,
  preview: id,
  textContent: id,
  sourceApp: "test",
  sourceTone: "neutral",
  sizeLabel: "1 B",
  createdAt: 1,
  lastUsedAtMs: 1,
  favorite: false,
});
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}
let out: ProbeState;
let target: HTMLDivElement;
let app: ReturnType<typeof mount> | undefined;
async function settle(ms = 0) {
  flushSync();
  await vi.advanceTimersByTimeAsync(ms);
  for (let i = 0; i < 8; i++) {
    await Promise.resolve();
    flushSync();
  }
}
beforeEach(() => {
  vi.mocked(service.loadClipboardHistory).mockReset();
  vi.mocked(service.loadDeletedClipboardHistory).mockReset().mockResolvedValue([]);
  vi.useFakeTimers();
  out = {};
  target = document.createElement("div");
  document.body.append(target);
  app = mount(Probe, { target, props: { out, initial: [item("initial")] } });
  flushSync();
});
afterEach(async () => {
  if (app) await unmount(app);
  target.remove();
  vi.useRealTimers();
  vi.clearAllMocks();
});
it("rejects stale history pages after invalidation and after unmount", async () => {
  const old = deferred<ClipboardItem[]>(),
    next = deferred<ClipboardItem[]>();
  vi.mocked(service.loadClipboardHistory)
    .mockReturnValueOnce(old.promise)
    .mockReturnValueOnce(next.promise);
  void out.history!.loadActiveHistoryPage();
  out.history!.invalidateActiveHistoryPagination();
  next.resolve([item("current")]);
  await settle();
  old.resolve([item("stale")]);
  await settle();
  expect(out.store!.current.historyIds).toEqual(["current"]);
  const late = deferred<ClipboardItem[]>();
  vi.mocked(service.loadClipboardHistory).mockReturnValueOnce(late.promise);
  out.history!.invalidateActiveHistoryPagination();
  await unmount(app!);
  app = undefined;
  late.resolve([item("late")]);
  await settle();
  expect(out.store!.current.historyIds).toEqual(["current"]);
});
it("does not issue reads or change records when history callbacks run after unmount", async () => {
  vi.mocked(service.loadClipboardHistory)
    .mockReset()
    .mockResolvedValue([item("late")]);
  vi.mocked(service.loadDeletedClipboardHistory)
    .mockReset()
    .mockResolvedValue([{ ...item("late-bin"), deleted: true }]);
  const before = out.store!.current;
  await unmount(app!);
  app = undefined;
  out.history!.invalidateActiveHistoryPagination();
  out.history!.invalidateDeletedHistoryPagination();
  await out.history!.loadActiveHistoryPage();
  await out.history!.loadDeletedHistoryPage();
  await settle();
  expect(service.loadClipboardHistory).not.toHaveBeenCalled();
  expect(service.loadDeletedClipboardHistory).not.toHaveBeenCalled();
  expect(out.store!.current).toBe(before);
});
it("keeps only the latest debounced query and ignores responses after disposal", async () => {
  const old = deferred<Awaited<ReturnType<typeof service.searchClipboardHistory>>>(),
    next = deferred<Awaited<ReturnType<typeof service.searchClipboardHistory>>>();
  vi.mocked(service.searchClipboardHistory)
    .mockReturnValueOnce(old.promise)
    .mockReturnValueOnce(next.promise);
  out.setQuery!("old");
  await settle(301);
  out.setQuery!("new");
  await settle(301);
  next.resolve({ items: [item("new")], totalCount: 1, truncated: false });
  await settle();
  old.resolve({ items: [item("old")], totalCount: 1, truncated: false });
  await settle();
  expect(out.store!.current.indexedIds).toEqual(["new"]);
  const late = deferred<Awaited<ReturnType<typeof service.searchClipboardHistory>>>();
  vi.mocked(service.searchClipboardHistory).mockReturnValueOnce(late.promise);
  out.setQuery!("late");
  await settle(301);
  await unmount(app!);
  app = undefined;
  late.resolve({ items: [item("late")], totalCount: 1, truncated: false });
  await settle();
  expect(out.store!.current.indexedIds).toEqual(["new"]);
});
it("manual mode (debounce 0) searches only on explicit commit", async () => {
  vi.mocked(service.searchClipboardHistory).mockResolvedValue({
    items: [item("result")],
    totalCount: 1,
    truncated: false,
  });
  out.setDebounce!(0);
  out.setQuery!("manual");
  await settle(400);
  expect(service.searchClipboardHistory).not.toHaveBeenCalled();
  expect(out.store!.current.indexedIds).toBeNull();
  out.search!.commitSearch();
  await settle();
  expect(service.searchClipboardHistory).toHaveBeenCalledTimes(1);
  expect(out.store!.current.indexedIds).toEqual(["result"]);
});
it("rolls back a failed bulk favorite without losing a concurrent capture", async () => {
  const result = deferred<boolean>();
  vi.mocked(service.persistBatchFavorite).mockReturnValueOnce(result.promise);
  out.bulk!.selectedIds = new Set(["initial"]);
  out.bulk!.bulkFavorite();
  expect(out.store!.current.byId.get("initial")!.favorite).toBe(true);
  out.store!.current = appendItems(out.store!.current, [item("arrived")], "history");
  result.resolve(false);
  await settle();
  expect(out.store!.current.byId.get("initial")!.favorite).toBe(false);
  expect(out.store!.current.byId.has("arrived")).toBe(true);
});

it("bulk add tags merges existing tags, dedupes input and clears only applied ids", async () => {
  const gate = deferred<boolean>();
  vi.mocked(service.persistBatchAddTags).mockReturnValueOnce(gate.promise);
  out.store!.current = applyItemPatches(
    out.store!.current,
    new Map([["initial", { tags: ["existing"] }]]),
  );
  out.bulk!.selectedIds = new Set(["initial"]);
  const run = out.bulk!.bulkAddTags([" urgent ", "existing", "urgent", "  "]);
  expect(out.store!.current.byId.get("initial")!.tags).toEqual(["existing", "urgent"]);
  out.store!.current = appendItems(out.store!.current, [item("arrived")], "history");
  out.bulk!.selectedIds = new Set(["initial", "arrived"]);
  await settle();
  expect(service.persistBatchAddTags).toHaveBeenCalledWith(["initial"], ["urgent", "existing"]);
  gate.resolve(true);
  expect(await run).toBe(true);
  await settle();
  expect(out.store!.current.byId.get("initial")!.tags).toEqual(["existing", "urgent"]);
  expect([...out.bulk!.selectedIds]).toEqual(["arrived"]);
  expect(showToast).toHaveBeenCalledWith("toast.bulkTagSuccess", "success");
});

it("rolls back a failed bulk tag and keeps the selection for retry", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(service.persistBatchAddTags).mockResolvedValueOnce(false);
  out.store!.current = applyItemPatches(
    out.store!.current,
    new Map([["initial", { tags: ["existing"] }]]),
  );
  out.bulk!.selectedIds = new Set(["initial"]);
  expect(await out.bulk!.bulkAddTags(["urgent"])).toBe(false);
  await settle();
  expect(out.store!.current.byId.get("initial")!.tags).toEqual(["existing"]);
  expect([...out.bulk!.selectedIds]).toEqual(["initial"]);
  expect(showToast).toHaveBeenCalledWith("toast.bulkTagFailed", "error");
});

it("refuses bulk tagging when a selected row is deleted or not loaded", async () => {
  out.bulk!.selectedIds = new Set(["missing"]);
  expect(await out.bulk!.bulkAddTags(["urgent"])).toBe(false);
  expect(service.persistBatchAddTags).not.toHaveBeenCalled();

  out.store!.current = applyItemPatches(
    out.store!.current,
    new Map([["initial", { deleted: true }]]),
  );
  out.bulk!.selectedIds = new Set(["initial"]);
  expect(await out.bulk!.bulkAddTags(["urgent"])).toBe(false);
  expect(service.persistBatchAddTags).not.toHaveBeenCalled();
});
it("bulk delete only unselects the rows it touched, not unrelated selections", async () => {
  const result = deferred<boolean>();
  vi.mocked(service.persistBatchDelete).mockReturnValueOnce(result.promise);
  // A favorite is excluded from the delete plan (planBulkDelete), so it must
  // stay selected while only the touched non-favorite row is unselected.
  out.store!.current = appendItems(
    out.store!.current,
    [{ ...item("bystander"), favorite: true }],
    "history",
  );
  out.bulk!.selectedIds = new Set(["initial", "bystander"]);
  out.bulk!.bulkDelete();
  expect([...out.bulk!.selectedIds]).toEqual(["bystander"]);
  result.resolve(true);
  await settle();
  expect([...out.bulk!.selectedIds]).toEqual(["bystander"]);
});

it("keeps a later successful edit when an earlier bulk favorite fails", async () => {
  const result = deferred<boolean>();
  vi.mocked(service.persistBatchFavorite).mockReturnValueOnce(result.promise);
  out.bulk!.selectedIds = new Set(["initial"]);
  out.bulk!.bulkFavorite();
  // The same item-store patch used by saveEdit after its persistence succeeds.
  out.store!.current = applyItemPatches(
    out.store!.current,
    new Map([
      [
        "initial",
        {
          title: "saved title",
          textContent: "saved body",
          preview: "saved preview",
          tags: ["later"],
          metadataJson: '{"customTitle":true}',
          lastUsedAtMs: 42,
        },
      ],
    ]),
  );
  result.resolve(false);
  await settle();
  expect(out.store!.current.byId.get("initial")).toMatchObject({
    favorite: false,
    title: "saved title",
    textContent: "saved body",
    preview: "saved preview",
    tags: ["later"],
    metadataJson: '{"customTitle":true}',
    lastUsedAtMs: 42,
  });
});

it("does not resurrect a row deleted while a favorite request was pending", async () => {
  const result = deferred<boolean>();
  vi.mocked(service.persistBatchFavorite).mockReturnValueOnce(result.promise);
  out.bulk!.selectedIds = new Set(["initial"]);
  out.bulk!.bulkFavorite();
  out.store!.current = removeItems(out.store!.current, new Set(["initial"]));
  result.reject(new Error("save failed"));
  await settle();
  expect(out.store!.current.byId.has("initial")).toBe(false);
  expect(out.store!.current.historyIds).toEqual([]);
});

it("pastes the whole multi-selection as one merged payload", async () => {
  out.store!.current = appendItems(
    out.store!.current,
    [item("a"), item("b"), item("c")],
    "history",
  );
  out.bulk!.selectedIds = new Set(["a", "b", "c"]);
  await out.bulk!.bulkPasteAll();
  // One delivery for the whole selection: order is preserved in the merged
  // text and no per-item write can race the target's clipboard read.
  expect(vi.mocked(service.pasteBulkPayload).mock.calls.map((c) => c[0])).toEqual([
    { text: "a\nb\nc" },
  ]);
  expect(vi.mocked(service.persistLastUsed).mock.calls.map((c) => c[0])).toEqual(["a", "b", "c"]);
  expect([...out.bulk!.selectedIds]).toEqual([]);
});

it("does nothing when there is nothing to paste", async () => {
  out.bulk!.selectedIds = new Set();
  await out.bulk!.bulkPasteAll();
  expect(service.pasteBulkPayload).not.toHaveBeenCalled();
});
it("keeps every row selected and reports the failure when the merged paste fails", async () => {
  out.store!.current = appendItems(
    out.store!.current,
    [item("a"), item("b"), item("c")],
    "history",
  );
  out.bulk!.selectedIds = new Set(["a", "b", "c"]);
  vi.mocked(service.pasteBulkPayload).mockImplementationOnce(async () => {
    throw new Error("paste denied");
  });
  await out.bulk!.bulkPasteAll();
  expect(vi.mocked(service.pasteBulkPayload).mock.calls).toHaveLength(1);
  expect([...out.bulk!.selectedIds]).toEqual(["a", "b", "c"]);
  expect(showToast).toHaveBeenCalledWith(expect.anything(), "error");
});
it("ignores a bulk paste request while another run is still in flight", async () => {
  out.store!.current = appendItems(out.store!.current, [item("a"), item("b")], "history");
  out.bulk!.selectedIds = new Set(["a", "b"]);
  const gate = deferred<service.PasteOutcome>();
  vi.mocked(service.pasteBulkPayload).mockImplementationOnce(() => gate.promise);
  const first = out.bulk!.bulkPasteAll();
  const second = out.bulk!.bulkPasteAll();
  gate.resolve("pasted");
  await Promise.all([first, second]);
  await settle();
  expect(vi.mocked(service.pasteBulkPayload).mock.calls).toHaveLength(1);
});
it.each(["pasted", "copied", "failed"] as const)(
  "retains selections added during a pending bulk paste (%s)",
  async (outcome) => {
    const gate = deferred<service.PasteOutcome>();
    vi.mocked(service.pasteBulkPayload).mockImplementationOnce(() => gate.promise);
    out.bulk!.selectedIds = new Set(["initial"]);
    const run = out.bulk!.bulkPasteAll();
    out.store!.current = appendItems(out.store!.current, [item("arrived")], "history");
    out.bulk!.selectedIds = new Set(["initial", "arrived"]);
    gate.resolve(outcome);
    await run;
    expect([...out.bulk!.selectedIds]).toEqual(
      outcome === "failed" ? ["initial", "arrived"] : ["arrived"],
    );
  },
);
it("retains selections added while a bulk favorite is saving", async () => {
  const gate = deferred<boolean>();
  vi.mocked(service.persistBatchFavorite).mockImplementationOnce(() => gate.promise);
  out.bulk!.selectedIds = new Set(["initial"]);
  out.bulk!.bulkFavorite();
  out.store!.current = appendItems(out.store!.current, [item("arrived")], "history");
  out.bulk!.selectedIds = new Set(["initial", "arrived"]);
  gate.resolve(true);
  await settle();
  expect([...out.bulk!.selectedIds]).toEqual(["arrived"]);
  expect(service.persistBatchFavorite).toHaveBeenLastCalledWith(["initial"], true);
});

it("returns to the confirmed favorite after successive bulk saves fail", async () => {
  const first = deferred<boolean>();
  const second = deferred<boolean>();
  vi.mocked(service.persistBatchFavorite)
    .mockReturnValueOnce(first.promise)
    .mockReturnValueOnce(second.promise);
  out.bulk!.selectedIds = new Set(["initial"]);
  out.bulk!.bulkFavorite();
  await settle();
  out.bulk!.bulkFavorite();
  expect(out.store!.current.byId.get("initial")!.favorite).toBe(false);
  await settle();
  expect(service.persistBatchFavorite).toHaveBeenCalledTimes(1);
  first.reject(new Error("first failed"));
  await settle();
  expect(service.persistBatchFavorite).toHaveBeenCalledTimes(2);
  second.resolve(false);
  await settle();
  expect(out.store!.current.byId.get("initial")!.favorite).toBe(false);
});

it.each(["bulkPermanentDelete", "bulkDelete"] as const)(
  "%s does not resurrect a canonically removed row on delayed failure",
  async (action) => {
    const gate = deferred<boolean>();
    vi.mocked(service.persistBatchPermanentDelete).mockReturnValueOnce(gate.promise);
    out.store!.current = applyItemPatches(
      out.store!.current,
      new Map([["initial", { deleted: true }]]),
    );
    out.store!.current = setDetailItem(out.store!.current, out.store!.current.byId.get("initial")!);
    out.bulk!.selectedIds = new Set(["initial"]);
    out.bulk![action]();
    settleConfirm(true);
    await settle();
    expect(out.store!.current.byId.has("initial")).toBe(false);
    out.removeCanonical!(new Set(["initial"]));
    out.store!.current = appendItems(out.store!.current, [item("captured")], "history");
    out.bulk!.selectedIds = new Set(["captured"]);
    gate.resolve(false);
    await settle();
    expect(out.store!.current.historyIds).toEqual(["captured"]);
    expect(out.store!.current.detailId).toBeNull();
    expect(out.history!.deletedHistorySuppressedIds.has("initial")).toBe(true);
    expect([...out.bulk!.selectedIds]).toEqual(["captured"]);
  },
);

it.each(["delete", "restore"] as const)(
  "keeps a later same-valued bulk %s confirmation after failure",
  async (action) => {
    const gate = deferred<boolean>();
    if (action === "restore") {
      out.store!.current = applyItemPatches(
        out.store!.current,
        new Map([["initial", { deleted: true }]]),
      );
      vi.mocked(service.persistBatchRestore).mockReturnValueOnce(gate.promise);
    } else vi.mocked(service.persistBatchDelete).mockReturnValueOnce(gate.promise);
    out.bulk!.selectedIds = new Set(["initial"]);
    if (action === "restore") out.bulk!.bulkRestore();
    else out.bulk!.bulkDelete();
    await settle();
    out.changeMembership!(
      action === "delete" ? ["initial"] : [],
      action === "restore" ? ["initial"] : [],
    );
    gate.resolve(false);
    await settle();
    expect(Boolean(out.store!.current.byId.get("initial")!.deleted)).toBe(action === "delete");
    if (action === "restore")
      expect(out.history!.deletedHistorySuppressedIds.has("initial")).toBe(true);
  },
);

it("restores confirmed membership after consecutive bulk delete and restore failures", async () => {
  const deleteGate = deferred<boolean>();
  const restoreGate = deferred<boolean>();
  vi.mocked(service.persistBatchDelete).mockReturnValueOnce(deleteGate.promise);
  vi.mocked(service.persistBatchRestore).mockReturnValueOnce(restoreGate.promise);
  out.bulk!.selectedIds = new Set(["initial"]);
  out.bulk!.bulkDelete();
  await settle();
  out.bulk!.selectedIds = new Set(["initial"]);
  out.bulk!.bulkRestore();
  await settle();
  expect(service.persistBatchRestore).not.toHaveBeenCalled();
  deleteGate.resolve(false);
  await settle();
  expect(service.persistBatchRestore).toHaveBeenCalledWith(["initial"]);
  restoreGate.resolve(false);
  await settle();
  expect(Boolean(out.store!.current.byId.get("initial")!.deleted)).toBe(false);
});

it.each(["history", "search"] as const)(
  "keeps active membership confirmed by an accepted %s page after a failed restore",
  async (source) => {
    const gate = deferred<boolean>();
    vi.mocked(service.persistBatchRestore).mockReturnValueOnce(gate.promise);
    out.store!.current = applyItemPatches(
      out.store!.current,
      new Map([["initial", { deleted: true }]]),
    );
    out.bulk!.selectedIds = new Set(["initial"]);
    out.bulk!.bulkRestore();
    await settle();
    if (source === "history") {
      vi.mocked(service.loadClipboardHistory).mockResolvedValueOnce([item("initial")]);
      await out.history!.loadActiveHistoryPage();
    } else {
      vi.mocked(service.searchClipboardHistory).mockResolvedValueOnce({
        items: [item("initial")],
        totalCount: 1,
        truncated: false,
      });
      out.setQuery!("body");
      await settle(350);
    }
    gate.resolve(false);
    await settle();
    expect(Boolean(out.store!.current.byId.get("initial")!.deleted)).toBe(false);
    expect(out.history!.deletedHistorySuppressedIds.has("initial")).toBe(true);
  },
);

it("keeps bin membership confirmed by an accepted deleted page after a failed delete", async () => {
  const gate = deferred<boolean>();
  vi.mocked(service.persistBatchDelete).mockReturnValueOnce(gate.promise);
  out.bulk!.selectedIds = new Set(["initial"]);
  out.bulk!.bulkDelete();
  await settle();
  vi.mocked(service.loadDeletedClipboardHistory).mockResolvedValueOnce([
    { ...item("initial"), deleted: true },
  ]);
  await out.history!.loadDeletedHistoryPage();
  gate.resolve(false);
  await settle();
  expect(out.store!.current.byId.get("initial")!.deleted).toBe(true);
});

it.each(["history", "search"] as const)(
  "accepts same-valued canonical metadata from a %s page before an old save fails",
  async (source) => {
    const gate = deferred<boolean>();
    vi.mocked(service.persistBatchFavorite).mockReturnValueOnce(gate.promise);
    out.bulk!.selectedIds = new Set(["initial"]);
    out.bulk!.bulkFavorite();
    await settle();
    const confirmed = { ...item("initial"), favorite: true };
    if (source === "history") {
      vi.mocked(service.loadClipboardHistory).mockResolvedValueOnce([confirmed]);
      await out.history!.loadActiveHistoryPage();
    } else {
      vi.mocked(service.searchClipboardHistory).mockResolvedValueOnce({
        items: [confirmed],
        totalCount: 1,
        truncated: false,
      });
      out.setQuery!("body");
      await settle(350);
    }
    gate.resolve(false);
    await settle();
    expect(out.store!.current.byId.get("initial")!.favorite).toBe(true);
  },
);

it("keeps a later restore and its paging suppression when an earlier bulk delete succeeds", async () => {
  const gate = deferred<boolean>();
  vi.mocked(service.persistBatchDelete).mockReturnValueOnce(gate.promise);
  vi.mocked(service.loadClipboardHistory).mockReturnValue(new Promise(() => {}));
  vi.mocked(service.loadDeletedClipboardHistory).mockReturnValue(new Promise(() => {}));
  out.bulk!.selectedIds = new Set(["initial"]);
  out.bulk!.bulkDelete();
  expect(out.store!.current.byId.get("initial")!.deleted).toBe(true);
  await settle();
  expect(service.persistBatchDelete).toHaveBeenCalledWith(["initial"]);
  // Delete has committed but its IPC reply is pending. Another window restores
  // the row; a local restore also keeps stale recycle-bin pages suppressed.
  out.history!.addSuppressedId("initial");
  out.store!.current = applyItemsChangedEvent(out.store!.current, {
    restoredIds: ["initial"],
  });
  gate.resolve(true);
  await settle();
  expect(out.store!.current.byId.get("initial")!.deleted).toBe(false);
  expect(out.history!.deletedHistorySuppressedIds.has("initial")).toBe(true);
});

it("rolls back only failed rows of a partial bulk delete while preserving later restores", async () => {
  const soft = deferred<boolean>();
  const permanent = deferred<boolean>();
  vi.mocked(service.persistBatchDelete).mockReturnValueOnce(soft.promise);
  vi.mocked(service.persistBatchPermanentDelete).mockReturnValueOnce(permanent.promise);
  vi.mocked(service.loadClipboardHistory).mockReturnValue(new Promise(() => {}));
  vi.mocked(service.loadDeletedClipboardHistory).mockReturnValue(new Promise(() => {}));
  out.store!.current = appendItems(
    out.store!.current,
    [{ ...item("bin"), deleted: true }],
    "history",
  );
  out.store!.current = setDetailItem(out.store!.current, out.store!.current.byId.get("initial")!);
  out.bulk!.selectedIds = new Set(["initial", "bin"]);
  out.bulk!.bulkDelete();
  settleConfirm(true);
  await settle();
  expect(service.persistBatchDelete).toHaveBeenCalledWith(["initial"]);
  expect(service.persistBatchPermanentDelete).toHaveBeenCalledWith(["bin"]);
  expect(out.store!.current.byId.has("bin")).toBe(false);
  out.store!.current = applyItemsChangedEvent(out.store!.current, { restoredIds: ["initial"] });
  out.store!.current = appendItems(out.store!.current, [item("arrived")], "history");
  out.store!.current = setDetailItem(out.store!.current, null);
  out.bulk!.selectedIds = new Set(["arrived"]);
  soft.resolve(true);
  permanent.resolve(false);
  await settle();
  expect(out.store!.current.byId.get("initial")!.deleted).toBe(false);
  expect(out.store!.current.byId.get("bin")!.deleted).toBe(true);
  expect(out.store!.current.byId.has("arrived")).toBe(true);
  expect(out.store!.current.detailId).toBeNull();
  expect([...out.bulk!.selectedIds]).toEqual(["arrived"]);
  expect(showToast).toHaveBeenCalledWith("app.deleteFailed", "error");
});

it.each([true, false])(
  "preserves the actual bulk-delete outcome without later edits (%s)",
  async (ok) => {
    vi.mocked(service.persistBatchDelete).mockResolvedValueOnce(ok);
    vi.mocked(service.persistBatchPermanentDelete).mockResolvedValueOnce(ok);
    vi.mocked(service.loadClipboardHistory).mockReturnValue(new Promise(() => {}));
    vi.mocked(service.loadDeletedClipboardHistory).mockReturnValue(new Promise(() => {}));
    out.store!.current = appendItems(
      out.store!.current,
      [{ ...item("bin"), deleted: true }],
      "history",
    );
    out.bulk!.selectedIds = new Set(["initial", "bin"]);
    out.bulk!.bulkDelete();
    settleConfirm(true);
    await settle();
    expect(Boolean(out.store!.current.byId.get("initial")!.deleted)).toBe(ok);
    expect(out.store!.current.byId.has("bin")).toBe(!ok);
    expect(showToast).toHaveBeenCalledWith(
      ok ? "toast.bulkDeleteSuccess" : "app.deleteFailed",
      ok ? "success" : "error",
    );
  },
);

it.each(["bulkDelete", "bulkPermanentDelete"] as const)(
  "%s asks before permanently deleting recycled rows and keeps them on cancel",
  async (action) => {
    out.store!.current = appendItems(
      out.store!.current,
      [{ ...item("bin"), deleted: true }],
      "history",
    );
    out.bulk!.selectedIds = new Set(["bin"]);
    out.bulk![action]();
    expect(currentConfirm()?.message).toBe("confirm.permanentDeleteMessage");
    expect(currentConfirm()?.confirmLabel).toBe("confirm.permanentDelete");
    expect(currentConfirm()?.danger).toBe(true);
    settleConfirm(false);
    await settle();
    expect(service.persistBatchPermanentDelete).not.toHaveBeenCalled();
    expect(out.store!.current.byId.get("bin")).toBeDefined();
    expect([...out.bulk!.selectedIds]).toEqual(["bin"]);
  },
);

it("uses the bulk wording when a permanent-delete confirmation covers several rows", async () => {
  vi.mocked(service.persistBatchPermanentDelete).mockResolvedValueOnce(true);
  out.store!.current = appendItems(
    out.store!.current,
    [
      { ...item("bin-1"), deleted: true },
      { ...item("bin-2"), deleted: true },
    ],
    "history",
  );
  out.bulk!.selectedIds = new Set(["bin-1", "bin-2"]);
  out.bulk!.bulkPermanentDelete();
  expect(currentConfirm()?.message).toBe("confirm.permanentDeleteBulkMessage");
  settleConfirm(true);
  await settle();
  expect(service.persistBatchPermanentDelete).toHaveBeenCalledWith(["bin-1", "bin-2"]);
});

it("reports a bulk restore failure with the restore copy", async () => {
  out.store!.current = applyItemPatches(
    out.store!.current,
    new Map([["initial", { deleted: true }]]),
  );
  out.bulk!.selectedIds = new Set(["initial"]);
  vi.mocked(service.persistBatchRestore).mockRejectedValueOnce(new Error("restore failed"));
  out.bulk!.bulkRestore();
  await settle();
  expect(showToast).toHaveBeenCalledWith("app.restoreFailed", "error");
  expect(showToast).not.toHaveBeenCalledWith("app.deleteFailed", "error");
});

it("disposes late native listener registrations exactly once", async () => {
  const scope = createListenerScope(),
    late = deferred<() => void>(),
    early = vi.fn(),
    unlisten = vi.fn();
  scope.add(Promise.resolve(early));
  scope.add(late.promise);
  await settle();
  scope.dispose();
  scope.dispose();
  late.resolve(unlisten);
  await settle();
  expect(early).toHaveBeenCalledTimes(1);
  expect(unlisten).toHaveBeenCalledTimes(1);
});
