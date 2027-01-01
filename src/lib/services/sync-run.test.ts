import { describe, expect, it } from "vitest";
import { parseSyncRunFinished, SYNC_RUN_FINISHED_EVENT } from "./sync-run.ts";

const payload = {
  status: "partial",
  source: "auto",
  timestampMs: 1_700_000_000_000,
  uploadedEntries: 2,
  downloadedEntries: 3,
  appliedEntries: 1,
  failedPeers: 1,
  uploadedResources: 4,
  downloadedResources: 5,
  deletedRemoteObjects: 6,
  bytesUploaded: 7,
  bytesDownloaded: 8,
  skippedResources: 9,
  pendingEntries: 10,
  error: null,
};

describe("sync-run event contract", () => {
  it("keeps the backend event name", () => {
    expect(SYNC_RUN_FINISHED_EVENT).toBe("sync-run-finished");
  });

  it("parses a complete payload and keeps optional diagnostics", () => {
    expect(parseSyncRunFinished(payload)).toEqual(payload);
    expect(parseSyncRunFinished({ ...payload, status: "failed", error: "network down" })).toEqual({
      ...payload,
      status: "failed",
      error: "network down",
    });
    expect(parseSyncRunFinished({ ...payload, error: undefined })).toEqual(payload);
  });

  it("ignores malformed payloads", () => {
    expect(parseSyncRunFinished(null)).toBeNull();
    expect(parseSyncRunFinished("sync")).toBeNull();
    expect(parseSyncRunFinished({ ...payload, status: "unknown" })).toBeNull();
    expect(parseSyncRunFinished({ ...payload, source: "tray" })).toBeNull();
    expect(parseSyncRunFinished({ ...payload, timestampMs: Number.NaN })).toBeNull();
    expect(parseSyncRunFinished({ ...payload, skippedResources: -1 })).toBeNull();
    expect(parseSyncRunFinished({ ...payload, pendingEntries: "2" })).toBeNull();
    expect(parseSyncRunFinished({ ...payload, error: 7 })).toBeNull();
  });
});
