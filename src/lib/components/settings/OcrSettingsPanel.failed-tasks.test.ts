import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { locale, t } from "#lib/i18n/index.ts";
import Panel from "./OcrSettingsPanel.svelte";

const bridge = vi.hoisted(() => ({ invoke: vi.fn(), feedback: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: bridge.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: bridge.listen }));

const baseStatus = {
  totalTasks: 5,
  pendingTasks: 1,
  completedTasks: 2,
  failedTasks: 2,
  engine: "ppocr",
  engineAvailable: true,
  hasEngine: true,
  ppocrModelVariant: "small",
  installedVariants: ["small"],
};
const config = {
  engine: "ppocr",
  ppocrModelVariant: "small",
  detScoreThreshold: 0.3,
  detBoxThreshold: 0.6,
  detUnclipRatio: 1.5,
  idleReleaseSecs: 600,
};
const failedTasks = [
  { itemId: "new", title: "new.png", errorMessage: "decoder unavailable" },
  { itemId: "old", title: "old.png", errorMessage: null },
];

let currentStatus: typeof baseStatus;
let currentTasks: typeof failedTasks;
let listFailure: Error | null;
let retryFailure: Error | null;
let listImplementation: (() => Promise<unknown>) | null;
let retryImplementation: ((args: unknown) => Promise<unknown>) | null;
let target: HTMLDivElement;
let panel: ReturnType<typeof mount> | undefined;

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

async function settle() {
  for (let index = 0; index < 20; index++) {
    await Promise.resolve();
    flushSync();
  }
}

async function render() {
  panel = mount(Panel, { target, props: { onfeedback: bridge.feedback } });
  flushSync();
  await vi.waitFor(async () => {
    await settle();
    expect(target.querySelector('[data-settings-search-id="ocr.engine"]')).not.toBeNull();
  });
}

async function waitForFailedCard() {
  await vi.waitFor(async () => {
    await settle();
    expect(target.querySelector('[data-settings-search-id="ocr.failed-tasks"]')).not.toBeNull();
  });
}

async function waitForFailedRows() {
  await vi.waitFor(async () => {
    await settle();
    expect(target.querySelectorAll(".ocr-failed-item")).toHaveLength(currentTasks.length);
  });
}

async function teardown() {
  await unmount(panel!);
  panel = undefined;
}

const calls = (command: string) => bridge.invoke.mock.calls.filter(([name]) => name === command);

beforeEach(() => {
  currentStatus = { ...baseStatus };
  currentTasks = failedTasks.map((task) => ({ ...task }));
  listFailure = null;
  retryFailure = null;
  listImplementation = null;
  retryImplementation = null;
  bridge.invoke.mockReset().mockImplementation(async (command, args) => {
    if (command === "get_ocr_status") return { ...currentStatus };
    if (command === "get_ocr_config") return { ...config };
    if (command === "list_failed_ocr") {
      if (listImplementation) return listImplementation();
      if (listFailure) throw listFailure;
      return currentTasks.map((task) => ({ ...task }));
    }
    if (command === "retry_failed_ocr") {
      if (retryImplementation) return retryImplementation(args);
      if (retryFailure) throw retryFailure;
      const ids = (args as { ids: string[] | null }).ids;
      const retried =
        ids === null
          ? currentTasks.length
          : currentTasks.filter((task) => ids.includes(task.itemId)).length;
      currentTasks = ids === null ? [] : currentTasks.filter((task) => !ids.includes(task.itemId));
      currentStatus = {
        ...currentStatus,
        failedTasks: Math.max(0, currentStatus.failedTasks - retried),
        pendingTasks: currentStatus.pendingTasks + retried,
      };
      return retried;
    }
    return undefined;
  });
  bridge.feedback.mockReset();
  bridge.listen.mockReset().mockResolvedValue(() => {});
  locale.set("en");
  target = document.createElement("div");
  document.body.append(target);
});

afterEach(async () => {
  if (panel) await teardown();
  target.remove();
});

it("lists failed OCR tasks and retries a selected task", async () => {
  await render();
  await waitForFailedCard();
  await waitForFailedRows();
  expect(calls("list_failed_ocr")).toEqual([["list_failed_ocr", { limit: 50 }]]);
  const rows = target.querySelectorAll(".ocr-failed-item");
  expect(rows[0].textContent).toContain("new.png");
  expect(rows[0].textContent).toContain("decoder unavailable");
  expect(rows[1].textContent).toContain("old.png");
  expect(rows[1].textContent).toContain(t("storage.ocrFailedUnknownError"));

  rows[0].querySelector<HTMLButtonElement>("button")!.click();
  await vi.waitFor(() =>
    expect(calls("retry_failed_ocr")).toEqual([["retry_failed_ocr", { ids: ["new"] }]]),
  );
  await settle();
  expect(target.querySelectorAll(".ocr-failed-item")).toHaveLength(1);
  expect(target.querySelector(".ocr-failed-item")!.textContent).toContain("old.png");
  expect(bridge.feedback).toHaveBeenCalledWith(t("storage.ocrRetryQueued", { count: 1 }), true);
});

it("retries all failed tasks and removes the failed list when none remain", async () => {
  await render();
  await waitForFailedCard();
  await waitForFailedRows();
  const retryAll = [...target.querySelectorAll<HTMLButtonElement>("button")].find(
    (button) => button.textContent?.trim() === t("storage.ocrRetryAll"),
  )!;
  retryAll.click();
  await vi.waitFor(() =>
    expect(calls("retry_failed_ocr")).toEqual([["retry_failed_ocr", { ids: null }]]),
  );
  await settle();
  expect(target.querySelector('[data-settings-search-id="ocr.failed-tasks"]')).toBeNull();
  expect(bridge.feedback).toHaveBeenCalledWith(t("storage.ocrRetryQueued", { count: 2 }), true);
});

it("shows a retryable load failure for the failed list", async () => {
  listFailure = new Error("fixture list failure");
  await render();
  await waitForFailedCard();
  await vi.waitFor(async () => {
    await settle();
    expect(target.textContent).toContain(t("storage.ocrFailedListLoadFailed"));
  });
  expect(target.querySelectorAll(".ocr-failed-item")).toHaveLength(0);

  listFailure = null;
  target.querySelector<HTMLButtonElement>(".settings-state button")!.click();
  await waitForFailedRows();
  expect(target.textContent).not.toContain(t("storage.ocrFailedListLoadFailed"));
});

it("keeps the failed list and reports a failed retry", async () => {
  retryFailure = new Error("fixture retry failure");
  await render();
  await waitForFailedCard();
  await waitForFailedRows();
  target.querySelector<HTMLButtonElement>(".ocr-failed-item button")!.click();
  await vi.waitFor(() =>
    expect(bridge.feedback).toHaveBeenCalledWith(
      t("storage.ocrRetryFailed", { error: "fixture retry failure" }),
      false,
    ),
  );
  await settle();
  expect(target.querySelectorAll(".ocr-failed-item")).toHaveLength(2);
  expect(calls("list_failed_ocr")).toHaveLength(1);
});

it("notes when the failed list is truncated but retry all still covers every task", async () => {
  currentStatus = { ...currentStatus, failedTasks: 3 };
  await render();
  await waitForFailedCard();
  await waitForFailedRows();
  expect(target.textContent).toContain(
    t("storage.ocrFailedTasksTruncated", { shown: 2, total: 3 }),
  );
});

it("ignores a retry result that resolves after teardown", async () => {
  const pending = deferred<number>();
  retryImplementation = () => pending.promise;
  await render();
  await waitForFailedCard();
  await waitForFailedRows();
  target.querySelector<HTMLButtonElement>(".ocr-failed-item button")!.click();
  await vi.waitFor(() => expect(calls("retry_failed_ocr")).toHaveLength(1));
  await teardown();
  pending.resolve(1);
  await settle();
  expect(bridge.feedback).not.toHaveBeenCalled();
});
