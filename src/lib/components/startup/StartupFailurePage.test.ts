import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLocale, t } from "#lib/i18n/index.ts";
import type { StartupRestartResult, StartupStatus } from "#lib/services/startup-status.ts";
import StartupFailurePage from "./StartupFailurePage.svelte";

const mounted: (() => void)[] = [];
afterEach(() => {
  while (mounted.length) mounted.pop()?.();
});

function failedStatus(overrides: Partial<StartupStatus> = {}): StartupStatus {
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
    ...overrides,
  };
}

function render(
  status: StartupStatus,
  actions: {
    onopen?: (target: "data" | "quarantine" | "logs") => Promise<boolean>;
    onretry?: () => Promise<StartupRestartResult>;
    onexit?: () => Promise<boolean>;
  } = {},
) {
  const onopen = vi.fn(actions.onopen ?? (async () => true));
  const onretry = vi.fn(actions.onretry ?? (async () => "restarted" as const));
  const onexit = vi.fn(actions.onexit ?? (async () => true));
  const target = document.createElement("div");
  document.body.append(target);
  const app = mount(StartupFailurePage, {
    target,
    props: { status, onopen, onretry, onexit },
  });
  mounted.push(() => {
    unmount(app);
    target.remove();
  });
  flushSync();
  const button = (label: string) =>
    [...target.querySelectorAll<HTMLButtonElement>("button")].find(
      (candidate) => candidate.textContent?.trim() === label,
    );
  return { target, onopen, onretry, onexit, button };
}

async function click(button: HTMLButtonElement) {
  button.click();
  await Promise.resolve();
  await Promise.resolve();
  flushSync();
}

beforeEach(() => {
  setLocale("en");
});

describe("StartupFailurePage", () => {
  it("renders the failure reason, backend-owned paths, and actions", () => {
    const status = failedStatus();
    const { target, button } = render(status);

    expect(target.querySelector("#startup-failure-title")?.textContent?.trim()).toBe(
      t("startup.failureTitle"),
    );
    expect(target.querySelector(".startup-failure-reason")?.textContent?.trim()).toBe(
      t("startup.failureReasonRecoveryUnavailable"),
    );
    expect(target.textContent).toContain(status.paths.databasePath!);
    expect(target.textContent).toContain(status.paths.dataDirectory!);
    expect(target.textContent).toContain(status.paths.logsDirectory!);
    expect(target.querySelector(".startup-failure-hint")?.textContent?.trim()).toBe(
      t("startup.failureLogHint"),
    );
    expect(button(t("startup.retry"))).toBeDefined();
    expect(button(t("startup.exit"))).toBeDefined();
    expect(button(t("startup.openDataFolder"))).toBeDefined();
    expect(button(t("startup.openQuarantineFolder"))).toBeDefined();
    expect(button(t("startup.openLogsFolder"))).toBeDefined();
  });

  it("opens the data, quarantine, and logs folders", async () => {
    const { button, onopen } = render(failedStatus());

    await click(button(t("startup.openDataFolder"))!);
    await click(button(t("startup.openQuarantineFolder"))!);
    await click(button(t("startup.openLogsFolder"))!);

    expect(onopen.mock.calls).toEqual([["data"], ["quarantine"], ["logs"]]);
  });

  it("shows localized guidance when restart is blocked in dev mode", async () => {
    const { button, onretry, target } = render(failedStatus(), {
      onretry: async () => "blocked",
    });

    await click(button(t("startup.retry"))!);

    expect(onretry).toHaveBeenCalledTimes(1);
    expect(target.querySelector(".startup-failure-feedback")?.textContent?.trim()).toBe(
      t("app.restartBlockedInDev"),
    );
  });

  it("reports restart, folder-open, and exit failures without raw backend text", async () => {
    const { button, target } = render(failedStatus(), {
      onopen: async () => false,
      onretry: async () => "failed",
      onexit: async () => false,
    });

    await click(button(t("startup.openLogsFolder"))!);
    expect(target.querySelector(".startup-failure-feedback")?.textContent?.trim()).toBe(
      t("startup.folderOpenFailed"),
    );

    await click(button(t("startup.retry"))!);
    expect(target.querySelector(".startup-failure-feedback")?.textContent?.trim()).toBe(
      t("startup.actionFailed"),
    );

    await click(button(t("startup.exit"))!);
    expect(target.querySelector(".startup-failure-feedback")?.textContent?.trim()).toBe(
      t("startup.actionFailed"),
    );
  });

  it("exits through the provided callback", async () => {
    const { button, onexit } = render(failedStatus());

    await click(button(t("startup.exit"))!);

    expect(onexit).toHaveBeenCalledTimes(1);
  });

  it("disables folder actions when a backend path is unavailable", () => {
    const status = failedStatus({
      failure: { reason: "unsupported-schema" },
      paths: {
        databasePath: null,
        dataDirectory: null,
        quarantineDirectory: null,
        logsDirectory: null,
      },
    });
    const { target, button } = render(status);

    expect(target.querySelector(".startup-failure-reason")?.textContent?.trim()).toBe(
      t("startup.failureReasonUnsupportedSchema"),
    );
    expect(button(t("startup.openDataFolder"))!.disabled).toBe(true);
    expect(button(t("startup.openQuarantineFolder"))!.disabled).toBe(true);
    expect(button(t("startup.openLogsFolder"))!.disabled).toBe(true);
    expect(button(t("startup.retry"))!.disabled).toBe(false);
    expect(button(t("startup.exit"))!.disabled).toBe(false);
  });
});
