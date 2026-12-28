import { mount, unmount, flushSync } from "svelte";
import { beforeEach, afterEach, expect, it, vi } from "vitest";
import { locale } from "#lib/i18n/index.ts";
import * as storage from "#lib/services/storage.ts";
import Panel from "./BackupPanel.svelte";
vi.mock("#lib/services/runtime.ts", () => ({ isTauriRuntime: () => true }));
vi.mock("#lib/services/storage.ts", () => ({
  inspectResourceBackup: vi.fn(),
  createResourceBackup: vi.fn(),
  previewResourceBackup: vi.fn(),
  restoreResourceBackup: vi.fn(),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(async () => "test.clipbackup"),
  save: vi.fn(async () => "test.clipbackup"),
}));
let target: HTMLDivElement;
let component: ReturnType<typeof mount>;
const feedback = vi.fn();
const button = (name: string) =>
  [...target.querySelectorAll("button")].find((b) => b.textContent?.trim() === name);
const input = (id: string) => target.querySelector<HTMLInputElement>(`#${id}`);
function setInput(element: HTMLInputElement, value: string) {
  element.value = value;
  element.dispatchEvent(new Event("input", { bubbles: true }));
  flushSync();
}
async function selectMode(label: string) {
  target.querySelector<HTMLButtonElement>('button[aria-label="Backup format"]')!.click();
  flushSync();
  const option = [...target.querySelectorAll<HTMLButtonElement>('[role="option"]')].find(
    (entry) => entry.textContent?.trim() === label,
  );
  expect(option).toBeTruthy();
  option!.click();
  await settle();
}
async function settle() {
  for (let i = 0; i < 20; i++) {
    await Promise.resolve();
    flushSync();
  }
}
beforeEach(() => {
  locale.set("en");
  target = document.createElement("div");
  document.body.append(target);
  vi.mocked(storage.inspectResourceBackup).mockResolvedValue("zip");
  vi.mocked(storage.createResourceBackup).mockResolvedValue({
    path: "test.clipbackup",
    format: "clipbackup",
    byteCount: 64,
  });
  vi.mocked(storage.previewResourceBackup).mockResolvedValue({
    fingerprint: "sha256",
    itemCount: 3,
    duplicateCount: 1,
    resourceCount: 2,
    resourceBytes: 100,
  });
  vi.mocked(storage.restoreResourceBackup).mockResolvedValue({
    importedCount: 2,
    skippedCount: 1,
    errors: [],
    pendingTruncation: 2,
    maxItems: 100,
  });
  component = mount(Panel, { target, props: { onfeedback: feedback, onadjustlimit: vi.fn() } });
  flushSync();
});
afterEach(async () => {
  await unmount(component);
  target.remove();
  vi.clearAllMocks();
});
it("requires a validated preview and sends its fingerprint on restore", async () => {
  expect(button("Restore validated backup")).toBeUndefined();
  button("Select and validate backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(target.textContent).toContain("3 records (1 already present)");
  });
  expect(storage.inspectResourceBackup).toHaveBeenCalledWith("test.clipbackup");
  expect(storage.previewResourceBackup).toHaveBeenCalledWith("test.clipbackup");
  button("Restore validated backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(storage.restoreResourceBackup).toHaveBeenCalledWith("test.clipbackup", "sha256");
  });
  expect(button("Restore validated backup")).toBeUndefined();
  expect(target.textContent).toContain("2 restored records");
});
it("does not expose restore after validation failure", async () => {
  vi.mocked(storage.previewResourceBackup).mockRejectedValueOnce(new Error("checksum mismatch"));
  button("Select and validate backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(feedback).toHaveBeenCalledWith("checksum mismatch", false);
  });
  expect(button("Restore validated backup")).toBeUndefined();
  expect(storage.restoreResourceBackup).not.toHaveBeenCalled();
});
it("requires a matching non-empty password for encrypted creation and clears it", async () => {
  expect(input("backup-create-password")).toBeTruthy();
  expect(target.textContent).toContain("Encrypted backup protects this backup file only");
  button("Create backup")!.click();
  await settle();
  expect(feedback).toHaveBeenLastCalledWith("Enter a non-empty backup password.", false);
  expect(storage.createResourceBackup).not.toHaveBeenCalled();
  setInput(input("backup-create-password")!, "secret phrase");
  setInput(input("backup-create-confirm")!, "different phrase");
  button("Create backup")!.click();
  await settle();
  expect(feedback).toHaveBeenLastCalledWith(
    "The backup password confirmation does not match.",
    false,
  );
  expect(storage.createResourceBackup).not.toHaveBeenCalled();
  setInput(input("backup-create-confirm")!, "secret phrase");
  button("Create backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(storage.createResourceBackup).toHaveBeenCalledWith("test.clipbackup", "secret phrase");
    expect(feedback).toHaveBeenLastCalledWith(expect.stringContaining("test.clipbackup"), true);
    expect(input("backup-create-password")!.value).toBe("");
  });
  expect(input("backup-create-confirm")!.value).toBe("");
});
it("keeps legacy ZIP creation unencrypted and omits the password argument", async () => {
  await selectMode("Legacy ZIP (unencrypted)");
  expect(target.textContent).toContain("Legacy ZIP backups are not encrypted");
  expect(input("backup-create-password")).toBeNull();
  expect(input("backup-create-confirm")).toBeNull();
  button("Create backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(storage.createResourceBackup).toHaveBeenCalledWith("test.clipbackup");
  });
});
it("prompts for a password after encrypted file detection and reuses it for restore", async () => {
  vi.mocked(storage.inspectResourceBackup).mockResolvedValueOnce("encrypted");
  button("Select and validate backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(button("Validate encrypted backup")).toBeTruthy();
  });
  expect(storage.previewResourceBackup).not.toHaveBeenCalled();
  expect(target.textContent).toContain("This backup is encrypted");
  button("Validate encrypted backup")!.click();
  await settle();
  expect(feedback).toHaveBeenLastCalledWith("Enter a non-empty backup password.", false);
  setInput(input("backup-restore-password")!, "secret phrase");
  button("Validate encrypted backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(storage.previewResourceBackup).toHaveBeenCalledWith("test.clipbackup", "secret phrase");
    expect(button("Restore validated backup")).toBeTruthy();
  });
  expect(target.textContent).toContain("3 records (1 already present)");
  button("Restore validated backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(storage.restoreResourceBackup).toHaveBeenCalledWith(
      "test.clipbackup",
      "sha256",
      "secret phrase",
    );
    expect(target.textContent).toContain("2 restored records");
  });
  expect(button("Restore validated backup")).toBeUndefined();
  expect(input("backup-restore-password")).toBeNull();
});
it("maps encrypted authentication failures to a content-free localized message", async () => {
  vi.mocked(storage.inspectResourceBackup).mockResolvedValueOnce("encrypted");
  button("Select and validate backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(button("Validate encrypted backup")).toBeTruthy();
  });
  setInput(input("backup-restore-password")!, "wrong phrase");
  vi.mocked(storage.previewResourceBackup).mockRejectedValueOnce(
    new Error("wrong password or damaged backup"),
  );
  button("Validate encrypted backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(feedback).toHaveBeenLastCalledWith("Wrong password or damaged backup", false);
  });
  expect(button("Restore validated backup")).toBeUndefined();
  expect(button("Validate encrypted backup")).toBeTruthy();
  expect(input("backup-restore-password")!.value).toBe("");
});
it("clears a validated encrypted preview when the password changes", async () => {
  vi.mocked(storage.inspectResourceBackup).mockResolvedValueOnce("encrypted");
  button("Select and validate backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(button("Validate encrypted backup")).toBeTruthy();
  });
  setInput(input("backup-restore-password")!, "secret phrase");
  button("Validate encrypted backup")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(button("Restore validated backup")).toBeTruthy();
  });
  setInput(input("backup-restore-password")!, "another phrase");
  await settle();
  expect(button("Restore validated backup")).toBeUndefined();
  expect(button("Validate encrypted backup")).toBeTruthy();
  expect(target.textContent).not.toContain("3 records (1 already present)");
});
