// Contract for the backend `sync-run-finished` event. Manual and automatic
// runs emit one payload after the run outcome is recorded, so a mounted sync
// panel can refresh its last-run status and surface automatic completions and
// failures. Counters mirror `SyncRunResult`; `error` is diagnostic text only
// and never carries clipboard content or secrets.

import type { SyncRunResult } from "#lib/services/storage.ts";

export const SYNC_RUN_FINISHED_EVENT = "sync-run-finished";

export const SYNC_RUN_SOURCES = ["manual", "auto"] as const;
export type SyncRunSource = (typeof SYNC_RUN_SOURCES)[number];

export const SYNC_RUN_STATUSES = ["success", "partial", "cancelled", "failed"] as const;
export type SyncRunStatus = (typeof SYNC_RUN_STATUSES)[number];

export interface SyncRunFinishedPayload extends SyncRunResult {
  status: SyncRunStatus;
  source: SyncRunSource;
  timestampMs: number;
  error: string | null;
}

const SOURCE_SET: ReadonlySet<string> = new Set(SYNC_RUN_SOURCES);
const STATUS_SET: ReadonlySet<string> = new Set(SYNC_RUN_STATUSES);

const COUNT_FIELDS = [
  "uploadedEntries",
  "downloadedEntries",
  "appliedEntries",
  "failedPeers",
  "uploadedResources",
  "downloadedResources",
  "deletedRemoteObjects",
  "bytesUploaded",
  "bytesDownloaded",
  "skippedResources",
  "pendingEntries",
] as const;

function isCount(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

/** Validates an untrusted event payload; malformed payloads are ignored. */
export function parseSyncRunFinished(payload: unknown): SyncRunFinishedPayload | null {
  if (!payload || typeof payload !== "object") return null;
  const value = payload as Record<string, unknown>;
  if (!STATUS_SET.has(value.status as string) || !SOURCE_SET.has(value.source as string)) {
    return null;
  }
  if (typeof value.timestampMs !== "number" || !Number.isFinite(value.timestampMs)) return null;
  if (!COUNT_FIELDS.every((field) => isCount(value[field]))) return null;
  if (value.error !== undefined && value.error !== null && typeof value.error !== "string") {
    return null;
  }
  const result = {} as Record<(typeof COUNT_FIELDS)[number], number>;
  for (const field of COUNT_FIELDS) result[field] = value[field] as number;
  return {
    status: value.status as SyncRunStatus,
    source: value.source as SyncRunSource,
    timestampMs: value.timestampMs,
    error: typeof value.error === "string" ? value.error : null,
    ...result,
  };
}
