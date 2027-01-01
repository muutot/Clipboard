import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLocale, t } from "#lib/i18n/index.ts";
import type { StartupStatus } from "#lib/services/startup-status.ts";
import StartupRecoveryNotice from "./StartupRecoveryNotice.svelte";

const mounted: (() => void)[] = [];
afterEach(() => {
  while (mounted.length) mounted.pop()?.();
});

function recoveredStatus(overrides: Partial<StartupStatus> = {}): StartupStatus {
  return {
    state: "recovered",
    dismissed: false,
    recovery: {
      cause: "database-corrupt",
      restoredFrom: "C:/data/clipboard.sqlite3.backup",
      backupGeneration: "latest",
      oldDatabasePath: "C:/data/clipboard.sqlite3.corrupt-1",
      quarantinedSearchIndex: "C:/data/search-index.pre-recovery-1",
    },
    failure: null,
    paths: {
      databasePath: "C:/data/clipboard.sqlite3",
      dataDirectory: "C:/data",
      quarantineDirectory: "C:/data",
      logsDirectory: "C:/data/logs",
    },
    ...overrides,
  };
}

function render(status: StartupStatus, onopen = vi.fn(async () => true)) {
  const ondismiss = vi.fn();
  const target = document.createElement("div");
  document.body.append(target);
  const app = mount(StartupRecoveryNotice, {
    target,
    props: { status, ondismiss, onopen },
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
  return { target, ondismiss, onopen, button };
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

describe("StartupRecoveryNotice", () => {
  it("explains a corrupt-database recovery with source, old database, and impact", () => {
    const status = recoveredStatus();
    const { target, button } = render(status);

    expect(target.querySelector("#startup-recovery-title")?.textContent?.trim()).toBe(
      t("startup.recoveryTitle"),
    );
    expect(target.querySelector(".startup-recovery-cause")?.textContent?.trim()).toBe(
      t("startup.causeDatabaseCorrupt"),
    );
    expect(target.textContent).toContain(status.recovery!.restoredFrom!);
    expect(target.textContent).toContain(t("startup.backupLatest"));
    expect(target.textContent).toContain(status.recovery!.oldDatabasePath!);
    expect(target.textContent).toContain(status.recovery!.quarantinedSearchIndex!);
    expect(target.querySelector(".startup-impact")?.textContent?.trim()).toBe(
      t("startup.impactRecovered"),
    );
    expect(button(t("startup.openDataFolder"))).toBeDefined();
    expect(button(t("startup.openQuarantineFolder"))).toBeDefined();
    expect(button(t("startup.dismiss"))).toBeDefined();
  });

  it("opens data and quarantine folders through the provided callback", async () => {
    const onopen = vi.fn(async () => true);
    const { button } = render(recoveredStatus(), onopen);

    await click(button(t("startup.openDataFolder"))!);
    await click(button(t("startup.openQuarantineFolder"))!);

    expect(onopen).toHaveBeenNthCalledWith(1, "data");
    expect(onopen).toHaveBeenNthCalledWith(2, "quarantine");
  });

  it("reports a folder-open failure without exposing backend errors", async () => {
    const onopen = vi.fn(async () => false);
    const { target, button } = render(recoveredStatus(), onopen);

    await click(button(t("startup.openDataFolder"))!);

    expect(target.querySelector(".startup-feedback")?.textContent?.trim()).toBe(
      t("startup.folderOpenFailed"),
    );
  });

  it("dismisses from the button and Escape", () => {
    const { target, ondismiss, button } = render(recoveredStatus());

    button(t("startup.dismiss"))!.click();
    expect(ondismiss).toHaveBeenCalledTimes(1);

    const event = new KeyboardEvent("keydown", {
      key: "Escape",
      bubbles: true,
      cancelable: true,
    });
    target.querySelector<HTMLElement>(".startup-recovery-panel")!.dispatchEvent(event);
    expect(ondismiss).toHaveBeenCalledTimes(2);
    expect(event.defaultPrevented).toBe(true);
  });

  it("explains a missing database without offering a quarantine copy", () => {
    const status = recoveredStatus({
      recovery: {
        cause: "database-missing",
        restoredFrom: "C:/data/clipboard.sqlite3.backup.prev",
        backupGeneration: "previous",
        oldDatabasePath: null,
        quarantinedSearchIndex: null,
      },
    });
    const { target, button } = render(status);

    expect(target.querySelector(".startup-recovery-cause")?.textContent?.trim()).toBe(
      t("startup.causeDatabaseMissing"),
    );
    expect(target.textContent).toContain(t("startup.oldDatabaseMissing"));
    expect(target.textContent).toContain(t("startup.backupPrevious"));
    expect(button(t("startup.openQuarantineFolder"))).toBeUndefined();
  });

  it("explains an in-place schema reset and shows the rebuilt database path", () => {
    const status: StartupStatus = {
      state: "schema-reset",
      dismissed: false,
      recovery: {
        cause: "schema-reset",
        restoredFrom: null,
        backupGeneration: null,
        oldDatabasePath: null,
        quarantinedSearchIndex: null,
      },
      failure: null,
      paths: {
        databasePath: "C:/data/clipboard.sqlite3",
        dataDirectory: "C:/data",
        quarantineDirectory: "C:/data/storage/database",
        logsDirectory: "C:/data/logs",
      },
    };
    const { target, button } = render(status);

    expect(target.querySelector("#startup-recovery-title")?.textContent?.trim()).toBe(
      t("startup.schemaResetTitle"),
    );
    expect(target.querySelector(".startup-recovery-cause")?.textContent?.trim()).toBe(
      t("startup.causeSchemaReset"),
    );
    expect(target.textContent).toContain(status.paths.databasePath!);
    expect(target.querySelector(".startup-impact")?.textContent?.trim()).toBe(
      t("startup.impactSchemaReset"),
    );
    expect(button(t("startup.openQuarantineFolder"))).toBeUndefined();
    expect(button(t("startup.openDataFolder"))).toBeDefined();
  });
});
