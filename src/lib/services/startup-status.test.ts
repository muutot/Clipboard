import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import {
  closeStartupWindow,
  dismissStartupRecoveryNotice,
  initializeStartupStatus,
  openStartupDirectory,
  restartApplication,
  startupBackupGenerationKey,
  startupFailureReasonKey,
  startupRecoveryCauseKey,
  startupStatus,
  type StartupStatus,
} from "./startup-status.ts";

const bridge = vi.hoisted(() => ({
  desktop: true,
  invoke: vi.fn(),
  close: vi.fn(),
}));

vi.mock("#lib/services/runtime.ts", () => ({
  isTauriRuntime: () => bridge.desktop,
  invokeTauri: async (
    command: string,
    args?: Record<string, unknown>,
    fallback: unknown = null,
  ) => {
    if (!bridge.desktop) return fallback;
    return bridge.invoke(command, args);
  },
  invokeTauriRequired: async (command: string, args?: Record<string, unknown>) => {
    if (!bridge.desktop) throw new Error("desktop runtime required");
    return bridge.invoke(command, args);
  },
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ close: bridge.close }),
}));

function status(overrides: Partial<StartupStatus> = {}): StartupStatus {
  return {
    state: "ok",
    dismissed: false,
    recovery: null,
    failure: null,
    paths: {
      databasePath: "C:/data/clipboard.sqlite3",
      dataDirectory: "C:/data",
      quarantineDirectory: "C:/data/storage/database",
      logsDirectory: "C:/data/logs",
    },
    ...overrides,
  };
}

beforeEach(() => {
  bridge.desktop = true;
  bridge.invoke.mockReset();
  bridge.close.mockReset();
  startupStatus.set(null);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("startup-status service", () => {
  it("loads and stores the backend startup status", async () => {
    const recovered = status({
      state: "recovered",
      recovery: {
        cause: "database-corrupt",
        restoredFrom: "C:/data/clipboard.sqlite3.backup",
        backupGeneration: "latest",
        oldDatabasePath: "C:/data/clipboard.sqlite3.corrupt-1",
        quarantinedSearchIndex: null,
      },
    });
    bridge.invoke.mockResolvedValueOnce(recovered);

    await expect(initializeStartupStatus()).resolves.toEqual(recovered);
    expect(bridge.invoke).toHaveBeenCalledWith("get_startup_status", undefined);
    expect(get(startupStatus)).toEqual(recovered);
  });

  it("does not block loading when the status command fails", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    bridge.invoke.mockRejectedValueOnce(new Error("status unavailable"));

    await expect(initializeStartupStatus()).resolves.toBeNull();
    expect(get(startupStatus)).toBeNull();
    expect(warn).toHaveBeenCalled();
  });

  it("skips backend calls outside the desktop runtime", async () => {
    bridge.desktop = false;

    await expect(initializeStartupStatus()).resolves.toBeNull();
    await dismissStartupRecoveryNotice();
    expect(bridge.invoke).not.toHaveBeenCalled();
    expect(await closeStartupWindow()).toBe(false);
  });

  it("stores the dismissed snapshot returned by the backend", async () => {
    const dismissed = status({ state: "recovered", dismissed: true });
    startupStatus.set(status({ state: "recovered" }));
    bridge.invoke.mockResolvedValueOnce(dismissed);

    await dismissStartupRecoveryNotice();

    expect(bridge.invoke).toHaveBeenCalledWith("dismiss_startup_recovery_notice", undefined);
    expect(get(startupStatus)).toEqual(dismissed);
  });

  it("opens only backend-owned directory targets and reports failures", async () => {
    bridge.invoke.mockResolvedValueOnce(undefined);
    await expect(openStartupDirectory("logs")).resolves.toBe(true);
    expect(bridge.invoke).toHaveBeenCalledWith("open_startup_directory", { target: "logs" });

    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    bridge.invoke.mockRejectedValueOnce("startup_directory_unavailable");
    await expect(openStartupDirectory("quarantine")).resolves.toBe(false);
    expect(warn).toHaveBeenCalled();
  });

  it("distinguishes successful, blocked-in-dev, and failed restarts", async () => {
    bridge.invoke.mockResolvedValueOnce(undefined);
    await expect(restartApplication()).resolves.toBe("restarted");

    bridge.invoke.mockRejectedValueOnce("restart_blocked_in_dev");
    await expect(restartApplication()).resolves.toBe("blocked");

    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    bridge.invoke.mockRejectedValueOnce("restart failed");
    await expect(restartApplication()).resolves.toBe("failed");
    expect(warn).toHaveBeenCalled();
  });

  it("closes the window and reports close failures", async () => {
    bridge.close.mockResolvedValueOnce(undefined);
    await expect(closeStartupWindow()).resolves.toBe(true);

    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    bridge.close.mockRejectedValueOnce(new Error("close failed"));
    await expect(closeStartupWindow()).resolves.toBe(false);
    expect(warn).toHaveBeenCalled();
  });

  it("maps recovery causes, backup generations, and failure reasons to locale keys", () => {
    expect(startupRecoveryCauseKey("database-corrupt")).toBe("startup.causeDatabaseCorrupt");
    expect(startupRecoveryCauseKey("database-missing")).toBe("startup.causeDatabaseMissing");
    expect(startupRecoveryCauseKey("schema-reset")).toBe("startup.causeSchemaReset");
    expect(startupBackupGenerationKey("latest")).toBe("startup.backupLatest");
    expect(startupBackupGenerationKey("previous")).toBe("startup.backupPrevious");
    expect(startupBackupGenerationKey(null)).toBeNull();
    expect(startupFailureReasonKey("recovery-unavailable")).toBe(
      "startup.failureReasonRecoveryUnavailable",
    );
    expect(startupFailureReasonKey("unknown")).toBe("startup.failureReasonUnknown");
  });
});
