// Startup recovery and failure status shared by the root layout and its
// recovery/failure surfaces. The backend only sends stable reason codes and
// backend-owned paths; raw SQLite/filesystem diagnostics stay in the log.

import { writable } from "svelte/store";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { invokeTauri, invokeTauriRequired, isTauriRuntime } from "#lib/services/runtime.ts";

export type StartupState = "ok" | "recovered" | "schema-reset" | "failed";
export type StartupRecoveryCause = "database-corrupt" | "database-missing" | "schema-reset";
export type StartupBackupGeneration = "latest" | "previous";
export type StartupFailureReason =
  | "recovery-unavailable"
  | "recovery-failed"
  | "unsupported-schema"
  | "migration-failed"
  | "integrity-check-failed"
  | "database-open-failed"
  | "storage-preparation-failed"
  | "unknown";
export type StartupDirectory = "data" | "quarantine" | "logs";
export type StartupRestartResult = "restarted" | "blocked" | "failed";

export interface StartupRecovery {
  cause: StartupRecoveryCause;
  restoredFrom: string | null;
  backupGeneration: StartupBackupGeneration | null;
  oldDatabasePath: string | null;
  quarantinedSearchIndex: string | null;
}

export interface StartupFailure {
  reason: StartupFailureReason;
}

export interface StartupPaths {
  databasePath: string | null;
  dataDirectory: string | null;
  quarantineDirectory: string | null;
  logsDirectory: string | null;
}

export interface StartupStatus {
  state: StartupState;
  dismissed: boolean;
  recovery: StartupRecovery | null;
  failure: StartupFailure | null;
  paths: StartupPaths;
}

/** Last startup status read for this window; `null` outside the desktop runtime. */
export const startupStatus = writable<StartupStatus | null>(null);

export async function initializeStartupStatus(): Promise<StartupStatus | null> {
  if (!isTauriRuntime()) return null;
  try {
    const status = await invokeTauri<StartupStatus>("get_startup_status");
    startupStatus.set(status);
    return status;
  } catch (error) {
    // A status read failure must not block the rest of the app from loading.
    console.warn("Unable to read startup status", error);
    startupStatus.set(null);
    return null;
  }
}

export async function dismissStartupRecoveryNotice(): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    const updated = await invokeTauri<StartupStatus>("dismiss_startup_recovery_notice");
    if (updated) startupStatus.set(updated);
  } catch (error) {
    console.warn("Unable to dismiss the startup recovery notice", error);
  }
}

/** Opens a backend-owned startup directory. Returns false instead of exposing raw errors. */
export async function openStartupDirectory(target: StartupDirectory): Promise<boolean> {
  try {
    await invokeTauriRequired<void>(
      "open_startup_directory",
      { target },
      "Desktop runtime required to open startup folders",
    );
    return true;
  } catch (error) {
    console.warn("Unable to open startup directory", target, error);
    return false;
  }
}

export async function restartApplication(): Promise<StartupRestartResult> {
  if (!isTauriRuntime()) return "failed";
  try {
    await invokeTauriRequired<void>("restart_app", undefined, "Desktop runtime required");
    return "restarted";
  } catch (error) {
    // Debug builds refuse self-restart so they do not orphan the dev server.
    if (String(error).includes("restart_blocked_in_dev")) return "blocked";
    console.warn("Unable to restart the application", error);
    return "failed";
  }
}

export async function closeStartupWindow(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  try {
    await getCurrentWindow().close();
    return true;
  } catch (error) {
    console.warn("Unable to close the application window", error);
    return false;
  }
}

export function startupRecoveryCauseKey(cause: StartupRecoveryCause): string {
  switch (cause) {
    case "database-corrupt":
      return "startup.causeDatabaseCorrupt";
    case "database-missing":
      return "startup.causeDatabaseMissing";
    case "schema-reset":
      return "startup.causeSchemaReset";
  }
}

export function startupFailureReasonKey(reason: StartupFailureReason): string {
  switch (reason) {
    case "recovery-unavailable":
      return "startup.failureReasonRecoveryUnavailable";
    case "recovery-failed":
      return "startup.failureReasonRecoveryFailed";
    case "unsupported-schema":
      return "startup.failureReasonUnsupportedSchema";
    case "migration-failed":
      return "startup.failureReasonMigrationFailed";
    case "integrity-check-failed":
      return "startup.failureReasonIntegrityCheckFailed";
    case "database-open-failed":
      return "startup.failureReasonDatabaseOpenFailed";
    case "storage-preparation-failed":
      return "startup.failureReasonStoragePreparationFailed";
    default:
      return "startup.failureReasonUnknown";
  }
}

export function startupBackupGenerationKey(
  generation: StartupBackupGeneration | null,
): string | null {
  switch (generation) {
    case "latest":
      return "startup.backupLatest";
    case "previous":
      return "startup.backupPrevious";
    default:
      return null;
  }
}
