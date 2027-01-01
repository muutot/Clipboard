import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { locale, t } from "#lib/i18n/index.ts";
import { generalSettings } from "#lib/services/settings.ts";
import { confirmDialog, currentConfirm, settleConfirm } from "#lib/services/ui/confirm.svelte.ts";
import Panel from "./StorageLimitsPanel.svelte";
import ConfirmHost from "../common/ConfirmDialog.svelte";

const bridge = vi.hoisted(() => ({ invoke: vi.fn(), feedback: vi.fn() }));
const events = vi.hoisted(() => ({ handlers: new Map<string, () => void>() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: bridge.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, handler: () => void) => {
    events.handlers.set(name, handler);
    return () => {};
  }),
}));
vi.mock("#lib/services/settings.ts", async () => {
  const { writable } = await import("svelte/store");
  return { generalSettings: writable({ colorIcons: false }) };
});

const stats = { itemCount: 3, sizeBytes: 100 };
const result = {
  deletedCount: 3,
  deletedSizeBytes: 100,
  removedFiles: 0,
  searchSync: null,
  warnings: [],
};
function response(command: string) {
  if (command === "get_history_config")
    return { maxItems: 10000, retentionDays: 90, recycleBinDays: 30 };
  if (command === "get_storage_kind_stats") return stats;
  if (command === "permanently_delete_storage_kind") return result;
  throw new Error(`Unexpected fixture command: ${command}`);
}
function statsBatch() {
  return {
    text: deferred<typeof stats>(),
    link: deferred<typeof stats>(),
    image: deferred<typeof stats>(),
    file: deferred<typeof stats>(),
  };
}
function resolveStatsBatch(
  batch: ReturnType<typeof statsBatch>,
  itemCount: number,
  sizeBytes: number,
) {
  for (const pending of Object.values(batch)) pending.resolve({ itemCount, sizeBytes });
}
function waitForRefresh() {
  return new Promise((resolve) => setTimeout(resolve, 280));
}
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}
let target: HTMLDivElement;
let hostTarget: HTMLDivElement;
let panel: ReturnType<typeof mount> | undefined;
let host: ReturnType<typeof mount>;
async function settle() {
  for (let i = 0; i < 20; i++) {
    await Promise.resolve();
    flushSync();
  }
}
async function closePanel() {
  await unmount(panel!);
  panel = undefined;
}
const statsReads = () =>
  bridge.invoke.mock.calls.filter(([cmd]) => cmd === "get_storage_kind_stats");
const deletes = () =>
  bridge.invoke.mock.calls.filter(([cmd]) => cmd === "permanently_delete_storage_kind");
const historySaves = () => bridge.invoke.mock.calls.filter(([cmd]) => cmd === "set_history_config");
function deleteText() {
  target.querySelector<HTMLButtonElement>(".danger-action")!.click();
}
function setSettings(value: Record<string, unknown>) {
  (generalSettings as unknown as { set: (next: unknown) => void }).set(value);
}
function cleanupButtons() {
  return [
    ...target.querySelectorAll<HTMLButtonElement>(
      '[data-settings-search-id="storage.clear-history"] .danger-action',
    ),
  ];
}
function acceptConfirm() {
  hostTarget.querySelector<HTMLButtonElement>(".confirm-accept")!.click();
}
beforeAll(() => {
  // jsdom has no native modal API; keep the production confirmation state and host.
  HTMLDialogElement.prototype.showModal = function () {
    this.setAttribute("open", "");
  };
});
beforeEach(async () => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  bridge.invoke.mockReset().mockImplementation(async (command) => response(command));
  bridge.feedback.mockReset();
  setSettings({ colorIcons: false });
  events.handlers.clear();
  settleConfirm(false);
  locale.set("en");
  target = document.createElement("div");
  hostTarget = document.createElement("div");
  document.body.append(target, hostTarget);
  host = mount(ConfirmHost, { target: hostTarget });
  panel = mount(Panel, { target, props: { onfeedback: bridge.feedback } });
  flushSync();
  await settle();
  expect(target.querySelector<HTMLButtonElement>(".danger-action")!.disabled).toBe(false);
});
afterEach(async () => {
  settleConfirm(false);
  await settle();
  if (panel) await closePanel();
  await unmount(host);
  target.remove();
  hostTarget.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("serializes history saves and persists the latest snapshot", async () => {
  const requests = [deferred<unknown>(), deferred<unknown>()];
  let requestIndex = 0;
  bridge.invoke.mockImplementation((command) => {
    if (command === "set_history_config") return requests[requestIndex++].promise;
    return Promise.resolve(response(command));
  });
  const inputs = target.querySelectorAll<HTMLInputElement>('input[type="number"]');

  inputs[0].value = "120";
  inputs[0].dispatchEvent(new Event("input", { bubbles: true }));
  inputs[0].dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
  inputs[1].value = "20000";
  inputs[1].dispatchEvent(new Event("input", { bubbles: true }));
  inputs[1].dispatchEvent(new Event("change", { bubbles: true }));
  await settle();

  expect(historySaves()).toEqual([
    ["set_history_config", { maxItems: 10000, retentionDays: 120, recycleBinDays: 30 }],
  ]);

  requests[0].resolve({});
  await settle();
  expect(historySaves()).toEqual([
    ["set_history_config", { maxItems: 10000, retentionDays: 120, recycleBinDays: 30 }],
    ["set_history_config", { maxItems: 20000, retentionDays: 120, recycleBinDays: 30 }],
  ]);
  requests[1].resolve({});
  await settle();
});
it("does not publish a failed history save after panel teardown", async () => {
  const pending = deferred<unknown>();
  bridge.invoke.mockImplementation((command) =>
    command === "set_history_config" ? pending.promise : Promise.resolve(response(command)),
  );
  const retention = target.querySelectorAll<HTMLInputElement>('input[type="number"]')[0];
  retention.value = "120";
  retention.dispatchEvent(new Event("input", { bubbles: true }));
  retention.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
  expect(historySaves()).toEqual([
    ["set_history_config", { maxItems: 10000, retentionDays: 120, recycleBinDays: 30 }],
  ]);

  await closePanel();
  pending.reject(new Error("late history save failure"));
  await settle();
  expect(bridge.feedback).not.toHaveBeenCalled();
});
it("keeps the newest per-kind statistics when refreshes finish out of order", async () => {
  const older = statsBatch();
  const newer = statsBatch();
  let refreshRead = 0;
  bridge.invoke.mockImplementation((command, args) => {
    if (command !== "get_storage_kind_stats") return Promise.resolve(response(command));
    const kind = (args as { kind: keyof typeof older }).kind;
    const batch = refreshRead++ < 4 ? older : newer;
    return batch[kind].promise;
  });

  events.handlers.get("clipboard-item-added")!();
  await waitForRefresh();
  expect(statsReads()).toHaveLength(8);

  events.handlers.get("clipboard-item-added")!();
  await waitForRefresh();
  expect(statsReads()).toHaveLength(12);

  resolveStatsBatch(newer, 9, 900);
  await settle();
  const textStats = target.querySelector(".storage-kind-delete-row")!;
  expect(textStats.textContent).toContain("9 items");

  resolveStatsBatch(older, 3, 100);
  await settle();
  expect(textStats.textContent).toContain("9 items");
});
it("keeps a delete-time snapshot when an older refresh finishes later", async () => {
  const older = statsBatch();
  const fresh = deferred<typeof stats>();
  let refreshRead = 0;
  bridge.invoke.mockImplementation((command, args) => {
    if (command !== "get_storage_kind_stats") return Promise.resolve(response(command));
    const kind = (args as { kind: keyof typeof older }).kind;
    return refreshRead++ < 4 ? older[kind].promise : fresh.promise;
  });

  events.handlers.get("clipboard-item-added")!();
  await waitForRefresh();
  expect(statsReads()).toHaveLength(8);

  deleteText();
  await settle();
  expect(statsReads()).toHaveLength(9);
  expect(currentConfirm()).toBeNull();

  fresh.resolve({ itemCount: 5, sizeBytes: 500 });
  await settle();
  expect(currentConfirm()?.message).toContain("5 items");

  resolveStatsBatch(older, 3, 100);
  await settle();
  const textStats = target.querySelector(".storage-kind-delete-row")!;
  expect(textStats.textContent).toContain("5 items");
  settleConfirm(false);
});
it("does not replace a newer confirmation when old statistics arrive after panel teardown", async () => {
  const pending = deferred<typeof stats>();
  bridge.invoke.mockImplementation((command) =>
    command === "get_storage_kind_stats" ? pending.promise : Promise.resolve(response(command)),
  );
  deleteText();
  await settle();
  expect(statsReads()).toHaveLength(5);
  expect(currentConfirm()).toBeNull();
  await closePanel();
  let outcome: boolean | undefined;
  const newer = confirmDialog({ title: "Newer request", message: "Keep this current" });
  void newer.then((answer) => {
    outcome = answer;
  });
  pending.resolve(stats);
  await settle();
  expect(hostTarget.querySelector(".confirm-title")!.textContent).toBe("Newer request");
  expect(outcome).toBeUndefined();
  expect(deletes()).toHaveLength(0);
  settleConfirm(false);
  await expect(newer).resolves.toBe(false);
});

it("cancels its pending confirmation when the panel is torn down", async () => {
  deleteText();
  await settle();
  expect(currentConfirm()?.danger).toBe(true);
  await closePanel();
  await settle();
  expect(currentConfirm()).toBeNull();
  expect(hostTarget.querySelector(".confirm-dialog")).toBeNull();
  expect(deletes()).toHaveLength(0);
});

it("retains another caller's newer confirmation when the panel is torn down", async () => {
  deleteText();
  await settle();
  expect(currentConfirm()?.danger).toBe(true);
  const newer = confirmDialog({ title: "Newer request", message: "Keep this current" });
  await closePanel();
  await settle();
  expect(hostTarget.querySelector(".confirm-title")!.textContent).toBe("Newer request");
  expect(deletes()).toHaveLength(0);
  settleConfirm(false);
  await expect(newer).resolves.toBe(false);
});

it("does not submit deletion when teardown precedes the confirmation continuation", async () => {
  deleteText();
  await settle();
  hostTarget.querySelector<HTMLButtonElement>(".confirm-accept")!.click();
  await closePanel();
  await settle();
  expect(deletes()).toHaveLength(0);
  expect(bridge.feedback).not.toHaveBeenCalled();
});

it("does not refetch or publish a late statistics error after panel teardown", async () => {
  const pending = deferred<typeof stats>();
  bridge.invoke.mockImplementation((command) =>
    command === "get_storage_kind_stats" ? pending.promise : Promise.resolve(response(command)),
  );
  deleteText();
  await settle();
  await closePanel();
  pending.reject(new Error("late fixture statistics failure"));
  await settle();
  expect(statsReads()).toHaveLength(5);
  expect(bridge.feedback).not.toHaveBeenCalled();
  expect(currentConfirm()).toBeNull();
});

it.each(["succeeded", "failed"])(
  "does not refetch or publish an already submitted delete that %s after teardown",
  async (outcome) => {
    const pending = deferred<typeof result>();
    bridge.invoke.mockImplementation((command) =>
      command === "permanently_delete_storage_kind"
        ? pending.promise
        : Promise.resolve(response(command)),
    );
    deleteText();
    await settle();
    hostTarget.querySelector<HTMLButtonElement>(".confirm-accept")!.click();
    await settle();
    expect(deletes()).toEqual([
      ["permanently_delete_storage_kind", { kind: "text", expected: stats }],
    ]);
    await closePanel();
    if (outcome === "succeeded") pending.resolve(result);
    else pending.reject(new Error("late fixture deletion failure"));
    await settle();
    expect(statsReads()).toHaveLength(5);
    expect(bridge.feedback).not.toHaveBeenCalled();
  },
);

it("keeps cancellation retryable and submits the confirmed count only while mounted", async () => {
  deleteText();
  await settle();
  hostTarget.querySelector<HTMLButtonElement>(".confirm-cancel")!.click();
  await settle();
  expect(deletes()).toHaveLength(0);
  deleteText();
  await settle();
  hostTarget.querySelector<HTMLButtonElement>(".confirm-accept")!.click();
  await settle();
  expect(deletes()).toEqual([
    ["permanently_delete_storage_kind", { kind: "text", expected: stats }],
  ]);
  expect(bridge.feedback).toHaveBeenCalledWith(expect.any(String), true);
  expect(currentConfirm()).toBeNull();
  expect(target.querySelector<HTMLButtonElement>(".danger-action")!.disabled).toBe(false);
});

it("reports a mounted deletion failure and keeps the action available for retry", async () => {
  bridge.invoke.mockImplementation(async (command) => {
    if (command === "permanently_delete_storage_kind") throw new Error("fixture deletion failure");
    return response(command);
  });
  deleteText();
  await settle();
  hostTarget.querySelector<HTMLButtonElement>(".confirm-accept")!.click();
  await settle();
  expect(bridge.feedback).toHaveBeenCalledWith(
    expect.stringContaining("fixture deletion failure"),
    false,
  );
  expect(target.querySelector<HTMLButtonElement>(".danger-action")!.disabled).toBe(false);
  expect(currentConfirm()).toBeNull();
  expect(target.textContent).toContain(t("storage.deleteByKindTitle"));
});

it("clears active history after confirmation, reports the count, and refreshes statistics", async () => {
  bridge.invoke.mockImplementation(async (command) => {
    if (command === "clear_all_non_favorite_items") return 4;
    return response(command);
  });
  cleanupButtons()[0].click();
  await settle();
  expect(currentConfirm()?.message).toBe(t("storage.clearHistoryConfirmPermanent"));
  expect(currentConfirm()?.confirmLabel).toBe(t("confirm.permanentDelete"));

  acceptConfirm();
  await settle();

  expect(bridge.invoke).toHaveBeenCalledWith("clear_all_non_favorite_items");
  expect(bridge.feedback).toHaveBeenCalledWith(
    t("storage.clearHistorySuccess", { count: 4 }),
    true,
  );
  expect(statsReads()).toHaveLength(8);
  expect(cleanupButtons().every((button) => !button.disabled)).toBe(true);
});

it("uses recycle-bin wording and cancellation when the recycle bin is enabled", async () => {
  setSettings({ colorIcons: false, useRecycleBin: true });
  await settle();
  expect(target.textContent).toContain(t("storage.clearHistoryRecycleNote"));

  cleanupButtons()[0].click();
  await settle();
  expect(currentConfirm()?.message).toBe(t("storage.clearHistoryConfirmRecycleBin"));
  expect(currentConfirm()?.confirmLabel).toBe(t("confirm.delete"));

  hostTarget.querySelector<HTMLButtonElement>(".confirm-cancel")!.click();
  await settle();
  expect(bridge.invoke).not.toHaveBeenCalledWith("clear_all_non_favorite_items");
  expect(bridge.feedback).not.toHaveBeenCalled();
});

it("reports an already empty history without refreshing statistics", async () => {
  bridge.invoke.mockImplementation(async (command) => {
    if (command === "clear_all_non_favorite_items") return 0;
    return response(command);
  });
  cleanupButtons()[0].click();
  await settle();
  acceptConfirm();
  await settle();

  expect(bridge.feedback).toHaveBeenCalledWith(t("storage.clearHistoryNothing"), true);
  expect(statsReads()).toHaveLength(4);
});

it("empties the recycle bin after a permanent confirmation and reports the count", async () => {
  bridge.invoke.mockImplementation(async (command) => {
    if (command === "empty_recycle_bin") return 2;
    return response(command);
  });
  cleanupButtons()[1].click();
  await settle();
  expect(currentConfirm()?.message).toBe(t("storage.emptyRecycleBinConfirm"));
  expect(currentConfirm()?.danger).toBe(true);

  acceptConfirm();
  await settle();

  expect(bridge.invoke).toHaveBeenCalledWith("empty_recycle_bin");
  expect(bridge.feedback).toHaveBeenCalledWith(
    t("storage.emptyRecycleBinSuccess", { count: 2 }),
    true,
  );
  expect(statsReads()).toHaveLength(8);
});

it("disables both cleanup actions while a request is in flight and reports failures", async () => {
  const pending = deferred<number>();
  bridge.invoke.mockImplementation((command) => {
    if (command === "empty_recycle_bin") return pending.promise;
    return Promise.resolve(response(command));
  });
  cleanupButtons()[1].click();
  await settle();
  acceptConfirm();
  await settle();
  const busy = cleanupButtons();
  expect(busy.every((button) => button.disabled)).toBe(true);
  expect(busy[1].textContent).toBe(t("storage.emptyRecycleBinEmptying"));

  pending.reject(new Error("fixture recycle failure"));
  await settle();
  expect(bridge.feedback).toHaveBeenCalledWith(
    expect.stringContaining("fixture recycle failure"),
    false,
  );
  expect(cleanupButtons().every((button) => !button.disabled)).toBe(true);
});

it("cancels a pending history cleanup confirmation when the panel is torn down", async () => {
  cleanupButtons()[0].click();
  await settle();
  expect(currentConfirm()?.danger).toBe(true);
  await closePanel();
  await settle();
  expect(currentConfirm()).toBeNull();
  expect(bridge.invoke).not.toHaveBeenCalledWith("clear_all_non_favorite_items");
  expect(bridge.feedback).not.toHaveBeenCalled();
});
