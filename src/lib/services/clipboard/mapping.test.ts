import { describe, expect, it } from "vitest";
import { toClipboardItem } from "./mapping.ts";
import type { PersistedClipboardItem } from "#lib/types/clipboard.ts";

function record(metadataJson: string | null): PersistedClipboardItem {
  return {
    id: "record",
    kind: "text",
    title: "Body",
    textContent: "Body",
    htmlContent: null,
    rtfContent: null,
    resourcePath: null,
    previewPath: null,
    contentHash: "hash",
    sourceApp: "test",
    iconPath: null,
    metadataJson,
    sizeBytes: 4,
    createdAtMs: 1,
    lastUsedAtMs: 1,
    isFavorite: false,
  };
}

describe("toClipboardItem truncation metadata", () => {
  it("parses the truncation flag and original size", () => {
    const item = toClipboardItem(
      record(JSON.stringify({ truncated: true, originalSizeBytes: 900_000 })),
    );
    expect(item.truncated).toBe(true);
    expect(item.originalSizeBytes).toBe(900_000);
  });

  it("leaves complete records unmarked", () => {
    const item = toClipboardItem(record(JSON.stringify({ tags: ["work"] })));
    expect(item.truncated).toBe(false);
    expect(item.originalSizeBytes).toBeUndefined();
    expect(item.searchMatch).toBeUndefined();
  });

  it("keeps the search hit excerpt on search results", () => {
    const searchMatch = {
      field: "ocr" as const,
      excerpt: "发票号码 20260101",
      terms: ["发票号码"],
    };
    const item = toClipboardItem({ ...record(null), searchMatch });
    expect(item.searchMatch).toEqual(searchMatch);
  });
});
