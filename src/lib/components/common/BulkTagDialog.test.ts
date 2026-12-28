import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { locale } from "#lib/i18n/index.ts";
import { listAllTags } from "#lib/services/clipboard.ts";
import BulkTagDialog from "./BulkTagDialog.svelte";

vi.mock("#lib/services/clipboard.ts", () => ({ listAllTags: vi.fn() }));

let host: HTMLDivElement;
let app: ReturnType<typeof mount> | null;
let onapply: ReturnType<typeof vi.fn<(tags: string[]) => Promise<boolean>>>;
let onclose: ReturnType<typeof vi.fn<() => void>>;
const showModalDescriptor = Object.getOwnPropertyDescriptor(
  HTMLDialogElement.prototype,
  "showModal",
);

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}
async function settle() {
  for (let i = 0; i < 20; i++) {
    await Promise.resolve();
    flushSync();
  }
}
function input() {
  return host.querySelector<HTMLInputElement>("input")!;
}
function type(value: string) {
  input().value = value;
  input().dispatchEvent(new Event("input", { bubbles: true }));
  flushSync();
}
function dialogButton(text: string) {
  return [...host.querySelectorAll<HTMLButtonElement>("footer button")].find(
    (candidate) => candidate.textContent?.trim() === text,
  )!;
}
function addButton() {
  return host.querySelector<HTMLButtonElement>(".entry button")!;
}
function chips() {
  return [...host.querySelectorAll<HTMLElement>(".draft-tags .tag-chip")];
}
async function destroy() {
  if (app) await unmount(app);
  app = null;
}

beforeEach(async () => {
  vi.resetAllMocks();
  locale.set("en");
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", {
    configurable: true,
    value: vi.fn(),
  });
  vi.mocked(listAllTags).mockResolvedValue([
    { name: "work", count: 5, color: "" },
    { name: "later", count: 2, color: "" },
    { name: "alpha", count: 5, color: "" },
  ]);
  onapply = vi.fn<(tags: string[]) => Promise<boolean>>(async () => true);
  onclose = vi.fn<() => void>();
  host = document.createElement("div");
  document.body.append(host);
  app = mount(BulkTagDialog, {
    target: host,
    props: {
      selectedCount: 3,
      tagColors: { work: "#e5484d" },
      onapply,
      onclose,
    },
  });
  flushSync();
  await settle();
});
afterEach(async () => {
  await destroy();
  host.remove();
  vi.restoreAllMocks();
  if (showModalDescriptor)
    Object.defineProperty(HTMLDialogElement.prototype, "showModal", showModalDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
});

it("sorts existing tags, filters suggestions, adds draft tags and applies them", async () => {
  expect(host.textContent).toContain("Add tags to 3 items");
  expect(
    [...host.querySelectorAll<HTMLButtonElement>(".suggestion")].map((b) => b.textContent?.trim()),
  ).toEqual(["alpha", "work", "later"]);

  type("w");
  expect(
    [...host.querySelectorAll<HTMLButtonElement>(".suggestion")].map((b) => b.textContent?.trim()),
  ).toEqual(["work"]);
  host.querySelector<HTMLButtonElement>(".suggestion")!.click();
  flushSync();
  expect(input().value).toBe("");
  expect(chips().map((chip) => chip.textContent?.trim())).toEqual(["work"]);

  type("new-one");
  addButton().click();
  flushSync();
  expect(chips().map((chip) => chip.textContent?.trim())).toEqual(["work", "new-one"]);
  expect(input().value).toBe("");

  dialogButton("Add tags").click();
  await settle();
  expect(onapply).toHaveBeenCalledExactlyOnceWith(["work", "new-one"]);
  expect(onclose).toHaveBeenCalledTimes(1);
});

it("applies a pending input value and lets a draft chip be removed", async () => {
  type("draft-only");
  dialogButton("Add tags").click();
  await settle();
  expect(onapply).toHaveBeenCalledExactlyOnceWith(["draft-only"]);

  onapply.mockClear();
  onclose.mockClear();
  type("remove-me");
  addButton().click();
  flushSync();
  expect(chips().map((chip) => chip.textContent?.trim())).toEqual(["remove-me"]);
  host.querySelector<HTMLButtonElement>(".tag-chip-remove")!.click();
  flushSync();
  expect(chips()).toEqual([]);
  expect(dialogButton("Add tags").disabled).toBe(true);

  type("keep");
  dialogButton("Add tags").click();
  await settle();
  expect(onapply).toHaveBeenCalledExactlyOnceWith(["keep"]);
});

it("keeps the dialog open and retryable when applying fails", async () => {
  onapply.mockResolvedValueOnce(false);
  type("urgent");
  dialogButton("Add tags").click();
  await settle();
  expect(onapply).toHaveBeenCalledWith(["urgent"]);
  expect(onclose).not.toHaveBeenCalled();
  expect(dialogButton("Add tags").disabled).toBe(false);

  onapply.mockRejectedValueOnce(new Error("backend unavailable"));
  dialogButton("Add tags").click();
  await settle();
  expect(onclose).not.toHaveBeenCalled();

  dialogButton("Add tags").click();
  await settle();
  expect(onapply).toHaveBeenCalledTimes(3);
  expect(onclose).toHaveBeenCalledTimes(1);
});

it("blocks closing while applying and ignores a late result after unmount", async () => {
  const gate = deferred<boolean>();
  onapply.mockReturnValueOnce(gate.promise);
  type("slow");
  dialogButton("Add tags").click();
  flushSync();
  expect(dialogButton("Adding…").disabled).toBe(true);

  const dialog = host.querySelector<HTMLDialogElement>("dialog")!;
  dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  dialog.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  flushSync();
  expect(onclose).not.toHaveBeenCalled();

  await destroy();
  gate.resolve(true);
  await settle();
  expect(onclose).not.toHaveBeenCalled();
});

it("closes on Escape and backdrop clicks when idle", async () => {
  const dialog = host.querySelector<HTMLDialogElement>("dialog")!;
  dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  flushSync();
  expect(onclose).toHaveBeenCalledTimes(1);

  dialog.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  flushSync();
  expect(onclose).toHaveBeenCalledTimes(2);
});
