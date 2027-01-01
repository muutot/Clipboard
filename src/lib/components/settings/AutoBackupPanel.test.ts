import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { locale } from "#lib/i18n/index.ts";
import type {
  AutoBackupConfigInfo,
  ExportConfigInfo,
  ExportConfigUpdate,
} from "#lib/services/storage.ts";
import Panel from "./AutoBackupPanel.svelte";

const bridge = vi.hoisted(() => ({
  getExportConfig: vi.fn(),
  setExportConfig: vi.fn(),
  runAutoBackupNow: vi.fn(),
  open: vi.fn(),
  listen: vi.fn(),
  feedback: vi.fn(),
}));

vi.mock("@tauri-apps/api/event", () => ({ listen: bridge.listen }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: bridge.open }));
vi.mock("#lib/services/runtime.ts", () => ({
  isTauriRuntime: () => true,
  invokeTauri: vi.fn(async (_command: string, _args?: unknown, fallback?: unknown) => fallback),
}));
vi.mock("#lib/services/storage.ts", () => ({
  getExportConfig: bridge.getExportConfig,
  setExportConfig: bridge.setExportConfig,
  runAutoBackupNow: bridge.runAutoBackupNow,
}));

const baseConfig: AutoBackupConfigInfo = {
  enabled: false,
  intervalHours: 24,
  directory: null,
  keepCount: 3,
  hasPassword: false,
  lastRunMs: null,
  lastStatus: null,
  lastPath: null,
  lastError: null,
  nextRunMs: null,
};

let target: HTMLDivElement;
let component: ReturnType<typeof mount> | null = null;
let server: AutoBackupConfigInfo;
let eventHandler: (() => void) | undefined;
let unlisten: ReturnType<typeof vi.fn<() => void>>;
let errorSpy: ReturnType<typeof vi.spyOn>;
let warnSpy: ReturnType<typeof vi.spyOn>;

function setServer(partial: Partial<AutoBackupConfigInfo> = {}) {
  server = { ...baseConfig, ...partial };
  bridge.getExportConfig.mockImplementation(async () => ({ autoBackup: { ...server } }));
  bridge.setExportConfig.mockImplementation(async (update: ExportConfigUpdate) => {
    server = {
      ...server,
      enabled: update.enabled,
      intervalHours: update.intervalHours,
      directory: update.directory,
      keepCount: update.keepCount,
      hasPassword: server.hasPassword || Boolean(update.password),
      nextRunMs: update.enabled ? (server.nextRunMs ?? 1_800_000_000_000) : null,
    };
    return { autoBackup: { ...server } };
  });
}

function mountPanel() {
  component = mount(Panel, { target, props: { onfeedback: bridge.feedback } });
  flushSync();
}

async function settle() {
  for (let index = 0; index < 20; index++) {
    await Promise.resolve();
    flushSync();
  }
}

function button(label: string) {
  return [...target.querySelectorAll<HTMLButtonElement>("button")].find(
    (entry) => entry.textContent?.trim() === label,
  );
}

function toggle() {
  return target.querySelector<HTMLButtonElement>('[role="switch"]')!;
}

function input(id: string) {
  return target.querySelector<HTMLInputElement>(`#${id}`)!;
}

function setInput(element: HTMLInputElement, value: string) {
  element.value = value;
  element.dispatchEvent(new Event("input", { bubbles: true }));
  flushSync();
}

function blurInput(element: HTMLInputElement) {
  element.dispatchEvent(new FocusEvent("blur"));
  flushSync();
}

async function selectOption(ariaLabel: string, label: string) {
  target.querySelector<HTMLButtonElement>(`button[aria-label="${ariaLabel}"]`)!.click();
  flushSync();
  const option = [...target.querySelectorAll<HTMLButtonElement>('[role="option"]')].find(
    (entry) => entry.textContent?.trim() === label,
  );
  expect(option).toBeTruthy();
  option!.click();
  await settle();
}

beforeEach(() => {
  vi.clearAllMocks();
  locale.set("en");
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
  warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
  target = document.createElement("div");
  document.body.append(target);
  eventHandler = undefined;
  unlisten = vi.fn<() => void>();
  bridge.listen.mockImplementation(async (event: string, handler: () => void) => {
    if (event === "export-config-changed") eventHandler = handler;
    return unlisten;
  });
  bridge.open.mockResolvedValue("/picked/backups");
  bridge.runAutoBackupNow.mockResolvedValue({
    path: "/backups/clipboard-auto-20270102-120000.clipbackup",
    byteCount: 2048,
    rotatedCount: 1,
    ranAtMs: 1_800_000_000_000,
  });
  setServer();
});

afterEach(async () => {
  if (component) {
    await unmount(component);
    component = null;
  }
  target.remove();
  errorSpy.mockRestore();
  warnSpy.mockRestore();
});

it("gates controls until the stored schedule hydrates and shows last/next runs", async () => {
  let resolveLoad!: (value: ExportConfigInfo) => void;
  bridge.getExportConfig.mockImplementationOnce(
    () =>
      new Promise<ExportConfigInfo>((resolve) => {
        resolveLoad = resolve;
      }),
  );
  mountPanel();
  expect(target.textContent).toContain("Reading local configuration...");
  expect(target.querySelector('[role="switch"]')).toBeNull();

  resolveLoad({
    autoBackup: {
      ...baseConfig,
      enabled: true,
      intervalHours: 6,
      directory: "/backups",
      keepCount: 2,
      hasPassword: true,
      lastRunMs: Date.UTC(2027, 0, 1, 12, 0, 0),
      lastStatus: "success",
      lastPath: "/backups/clipboard-auto-20270101-120000.clipbackup",
      nextRunMs: Date.UTC(2027, 0, 1, 18, 0, 0),
    },
  });
  await settle();

  expect(toggle().getAttribute("aria-checked")).toBe("true");
  expect(input("auto-backup-directory").value).toBe("/backups");
  expect(input("auto-backup-password").value).toBe("");
  expect(input("auto-backup-password").placeholder).toContain("Password stored");
  expect(target.textContent).toContain("Last backup:");
  expect(target.textContent).toContain("Succeeded");
  expect(target.textContent).toContain("Next backup:");
});

it("keeps the gate closed after a load failure and retries on demand", async () => {
  bridge.getExportConfig.mockRejectedValueOnce(new Error("disk unreadable"));
  mountPanel();
  await settle();
  expect(target.textContent).toContain("Could not load configuration");
  expect(target.querySelector('[role="switch"]')).toBeNull();

  setServer({ directory: "/saved" });
  button("Retry")!.click();
  await settle();
  expect(toggle()).toBeTruthy();
  expect(input("auto-backup-directory").value).toBe("/saved");
});

it("validates enable prerequisites and saves directory and password with the toggle", async () => {
  mountPanel();
  await settle();

  toggle().click();
  await settle();
  expect(bridge.feedback).toHaveBeenLastCalledWith("Choose a backup folder first.", false);
  expect(bridge.setExportConfig).not.toHaveBeenCalled();

  setInput(input("auto-backup-directory"), "/backups");
  blurInput(input("auto-backup-directory"));
  await settle();
  expect(bridge.setExportConfig).toHaveBeenLastCalledWith({
    enabled: false,
    intervalHours: 24,
    directory: "/backups",
    keepCount: 3,
    password: null,
  });

  toggle().click();
  await settle();
  expect(bridge.feedback).toHaveBeenLastCalledWith("Enter a backup password first.", false);

  setInput(input("auto-backup-password"), "scheduled pass");
  toggle().click();
  await settle();
  expect(bridge.setExportConfig).toHaveBeenLastCalledWith({
    enabled: true,
    intervalHours: 24,
    directory: "/backups",
    keepCount: 3,
    password: "scheduled pass",
  });
  expect(toggle().getAttribute("aria-checked")).toBe("true");
  expect(input("auto-backup-password").value).toBe("");
  expect(input("auto-backup-password").placeholder).toContain("Password stored");
});

it("saves interval and keep-count changes and picks a folder through the dialog", async () => {
  setServer({
    enabled: true,
    directory: "/saved",
    hasPassword: true,
    nextRunMs: 1_800_000_000_000,
  });
  mountPanel();
  await settle();

  await selectOption("Backup interval", "Every 6 hours");
  expect(bridge.setExportConfig).toHaveBeenLastCalledWith({
    enabled: true,
    intervalHours: 6,
    directory: "/saved",
    keepCount: 3,
    password: null,
  });

  await selectOption("Backups to keep", "5");
  expect(bridge.setExportConfig).toHaveBeenLastCalledWith({
    enabled: true,
    intervalHours: 6,
    directory: "/saved",
    keepCount: 5,
    password: null,
  });

  button("Choose folder")!.click();
  await vi.waitFor(async () => {
    await settle();
    expect(bridge.setExportConfig).toHaveBeenLastCalledWith({
      enabled: true,
      intervalHours: 6,
      directory: "/picked/backups",
      keepCount: 5,
      password: null,
    });
  });
  expect(bridge.open).toHaveBeenCalledWith({ multiple: false, directory: true });
  expect(input("auto-backup-directory").value).toBe("/picked/backups");
});

it("maps save failures to localized feedback and rolls back the submitted draft", async () => {
  setServer({ directory: "/saved" });
  mountPanel();
  await settle();

  bridge.setExportConfig.mockRejectedValueOnce(
    new Error("scheduled backup folder must be an absolute path"),
  );
  setInput(input("auto-backup-directory"), "relative/folder");
  blurInput(input("auto-backup-directory"));
  await settle();
  expect(bridge.feedback).toHaveBeenLastCalledWith(
    "Backup folder must be an absolute path.",
    false,
  );
  expect(input("auto-backup-directory").value).toBe("/saved");
});

it("saves pending edits before backing up now and reports the created file", async () => {
  setServer({
    enabled: true,
    directory: "/backups",
    hasPassword: true,
    nextRunMs: 1_800_000_000_000,
  });
  bridge.runAutoBackupNow.mockImplementation(async () => {
    server = {
      ...server,
      lastRunMs: 1_800_000_000_000,
      lastStatus: "success",
      lastPath: "/backups/clipboard-auto-20270102-120000.clipbackup",
      nextRunMs: 1_800_000_000_000 + 24 * 3_600_000,
    };
    return {
      path: "/backups/clipboard-auto-20270102-120000.clipbackup",
      byteCount: 2048,
      rotatedCount: 1,
      ranAtMs: 1_800_000_000_000,
    };
  });
  mountPanel();
  await settle();

  setInput(input("auto-backup-directory"), "/backups/new");
  button("Back up now")!.click();
  await settle();

  expect(bridge.setExportConfig).toHaveBeenLastCalledWith({
    enabled: true,
    intervalHours: 24,
    directory: "/backups/new",
    keepCount: 3,
    password: null,
  });
  expect(bridge.setExportConfig.mock.invocationCallOrder[0]).toBeLessThan(
    bridge.runAutoBackupNow.mock.invocationCallOrder[0],
  );
  expect(bridge.feedback).toHaveBeenLastCalledWith(
    "Backup created (2.0 KB): /backups/clipboard-auto-20270102-120000.clipbackup",
    true,
  );
  expect(target.textContent).toContain("Last backup:");
  expect(target.textContent).toContain("Succeeded");
});

it("maps busy and cancelled run failures without clearing the saved status", async () => {
  setServer({
    enabled: true,
    directory: "/backups",
    hasPassword: true,
    lastRunMs: 1_700_000_000_000,
    lastStatus: "success",
    nextRunMs: 1_800_000_000_000,
  });
  mountPanel();
  await settle();

  bridge.runAutoBackupNow.mockRejectedValueOnce(new Error("operation already in progress"));
  button("Back up now")!.click();
  await settle();
  expect(bridge.feedback).toHaveBeenLastCalledWith(
    "Another backup is already running. Try again when it finishes.",
    false,
  );

  bridge.runAutoBackupNow.mockRejectedValueOnce(new Error("operation cancelled"));
  button("Back up now")!.click();
  await settle();
  expect(bridge.feedback).toHaveBeenLastCalledWith("Task cancelled", false);
  expect(target.textContent).toContain("Succeeded");
});

it("refreshes run status from the config event without discarding unsaved drafts", async () => {
  setServer({ directory: "/saved" });
  mountPanel();
  await settle();
  expect(target.textContent).toContain("No backup has run yet.");

  setInput(input("auto-backup-directory"), "/draft");
  server = {
    ...server,
    lastRunMs: 1_800_000_000_000,
    lastStatus: "failed",
    lastError: "scheduled backup folder is missing",
  };
  eventHandler?.();
  await settle();

  expect(input("auto-backup-directory").value).toBe("/draft");
  expect(target.textContent).toContain("Last backup:");
  expect(target.textContent).toContain("Failed");
  expect(target.textContent).toContain("Choose a backup folder first.");
});

it("releases a late listener and ignores late load results after teardown", async () => {
  let resolveListen!: (stop: () => void) => void;
  bridge.listen.mockImplementationOnce(
    () =>
      new Promise<() => void>((resolve) => {
        resolveListen = resolve;
      }),
  );
  let resolveLoad!: (value: ExportConfigInfo) => void;
  bridge.getExportConfig.mockImplementationOnce(
    () =>
      new Promise<ExportConfigInfo>((resolve) => {
        resolveLoad = resolve;
      }),
  );
  mountPanel();
  await settle();
  await unmount(component!);
  component = null;

  resolveListen(unlisten);
  await settle();
  expect(unlisten).toHaveBeenCalledTimes(1);

  resolveLoad({ autoBackup: { ...baseConfig, directory: "/late" } });
  await settle();
  expect(target.querySelector('[role="switch"]')).toBeNull();
  expect(bridge.feedback).not.toHaveBeenCalled();
});
