import { createRawSnippet, flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Layout from "./+layout.svelte";
import { t } from "#lib/i18n/index.ts";
import { DEFAULT_GENERAL_SETTINGS, generalSettings } from "#lib/services/settings.ts";
import { startupStatus, type StartupStatus } from "#lib/services/startup-status.ts";

const bridge = vi.hoisted(() => ({
  desktop: false,
  label: "main",
  invokeCore: vi.fn(
    async (_command: string, _args?: Record<string, unknown>): Promise<unknown> => undefined,
  ),
  close: vi.fn(async () => undefined),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: bridge.invokeCore }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    label: bridge.label,
    close: bridge.close,
    setBackgroundColor: vi.fn(async () => {}),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ setBackgroundColor: vi.fn(async () => {}) }),
}));
vi.mock("#lib/services/runtime.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/runtime.ts")>()),
  isTauriRuntime: () => bridge.desktop,
  invokeTauri: async (
    command: string,
    args?: Record<string, unknown>,
    fallback: unknown = null,
  ) => {
    if (!bridge.desktop) return fallback;
    return bridge.invokeCore(command, args);
  },
  invokeTauriRequired: async (command: string, args?: Record<string, unknown>) => {
    if (!bridge.desktop) throw new Error("Desktop runtime required");
    return bridge.invokeCore(command, args);
  },
}));

let target: HTMLDivElement;
let component: ReturnType<typeof mount> | undefined;
let media: EventTarget & { matches: boolean };

function failedStatus(): StartupStatus {
  return {
    state: "failed",
    dismissed: false,
    recovery: null,
    failure: { reason: "recovery-unavailable" },
    paths: {
      databasePath: "C:/data/storage/database/clipboard.sqlite3",
      dataDirectory: "C:/data",
      quarantineDirectory: "C:/data/storage/database",
      logsDirectory: "C:/data/logs",
    },
  };
}

function recoveredStatus(): StartupStatus {
  return {
    state: "recovered",
    dismissed: false,
    recovery: {
      cause: "database-corrupt",
      restoredFrom: "C:/data/storage/database/clipboard.sqlite3.backup",
      backupGeneration: "latest",
      oldDatabasePath: "C:/data/storage/database/clipboard.sqlite3.corrupt-1",
      quarantinedSearchIndex: null,
    },
    failure: null,
    paths: {
      databasePath: "C:/data/storage/database/clipboard.sqlite3",
      dataDirectory: "C:/data",
      quarantineDirectory: "C:/data/storage/database",
      logsDirectory: "C:/data/logs",
    },
  };
}

function render(status: StartupStatus) {
  startupStatus.set(status);
  component = mount(Layout, {
    target,
    props: { children: createRawSnippet(() => ({ render: () => "<span>Main fixture</span>" })) },
  });
  flushSync();
  const button = (label: string) =>
    [...target.querySelectorAll<HTMLButtonElement>("button")].find(
      (candidate) => candidate.textContent?.trim() === label,
    );
  return { button };
}

async function settle() {
  await new Promise((resolve) => setTimeout(resolve, 0));
  flushSync();
}

beforeEach(() => {
  bridge.desktop = false;
  bridge.label = "main";
  bridge.invokeCore.mockReset().mockResolvedValue(undefined);
  bridge.close.mockReset().mockResolvedValue(undefined);
  media = Object.assign(new EventTarget(), { matches: false });
  vi.stubGlobal(
    "matchMedia",
    vi.fn(() => media),
  );
  generalSettings.merge({ ...DEFAULT_GENERAL_SETTINGS });
  startupStatus.set(null);
  target = document.createElement("div");
  document.body.append(target);
});

afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target.remove();
  startupStatus.set(null);
  vi.unstubAllGlobals();
});

describe("root layout startup status", () => {
  it("replaces the main UI with an actionable failure page and wires its actions", async () => {
    bridge.desktop = true;
    const { button } = render(failedStatus());

    expect(target.textContent).toContain(t("startup.failureTitle"));
    expect(target.textContent).not.toContain("Main fixture");
    expect(bridge.invokeCore).toHaveBeenCalledWith("show_main_window_command");

    bridge.invokeCore.mockClear();
    button(t("startup.openLogsFolder"))!.click();
    await settle();
    expect(bridge.invokeCore).toHaveBeenCalledWith("open_startup_directory", { target: "logs" });

    button(t("startup.retry"))!.click();
    await settle();
    expect(bridge.invokeCore).toHaveBeenCalledWith("restart_app", undefined);

    button(t("startup.exit"))!.click();
    await settle();
    expect(bridge.close).toHaveBeenCalledTimes(1);
  });

  it("shows the recovery notice over the main UI and hides it after dismissal", async () => {
    bridge.desktop = true;
    const status = recoveredStatus();
    bridge.invokeCore.mockImplementation(async (command: string) =>
      command === "dismiss_startup_recovery_notice" ? { ...status, dismissed: true } : undefined,
    );
    const { button } = render(status);

    expect(target.textContent).toContain("Main fixture");
    expect(target.querySelector("#startup-recovery-title")?.textContent?.trim()).toBe(
      t("startup.recoveryTitle"),
    );

    button(t("startup.dismiss"))!.click();
    await settle();

    expect(bridge.invokeCore).toHaveBeenCalledWith("dismiss_startup_recovery_notice", undefined);
    expect(target.querySelector("#startup-recovery-title")).toBeNull();
    expect(target.textContent).toContain("Main fixture");
  });

  it("keeps the recovery notice out of non-main windows", () => {
    bridge.desktop = true;
    bridge.label = "settings";
    render(recoveredStatus());

    expect(target.textContent).toContain("Main fixture");
    expect(target.querySelector("#startup-recovery-title")).toBeNull();
    expect(bridge.invokeCore).not.toHaveBeenCalledWith("show_main_window_command");
  });
});
