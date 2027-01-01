import { describe, expect, it } from "vitest";
import { splitHighlightSegments } from "./highlight-terms";

describe("splitHighlightSegments", () => {
  it("highlights all occurrences case-insensitively", () => {
    expect(splitHighlightSegments("Tauri and tauri again", ["TAURI"])).toEqual([
      { text: "Tauri", match: true },
      { text: " and ", match: false },
      { text: "tauri", match: true },
      { text: " again", match: false },
    ]);
  });

  it("highlights CJK terms without changing surrounding text", () => {
    expect(splitHighlightSegments("发票号码 20260101 发票", ["发票"])).toEqual([
      { text: "发票", match: true },
      { text: "号码 20260101 ", match: false },
      { text: "发票", match: true },
    ]);
  });

  it("prefers longer terms and escapes regex metacharacters", () => {
    expect(splitHighlightSegments("a.b + ab", ["a.b", "ab"])).toEqual([
      { text: "a.b", match: true },
      { text: " + ", match: false },
      { text: "ab", match: true },
    ]);
  });

  it("returns one plain segment when there are no usable terms", () => {
    expect(splitHighlightSegments("plain text", [])).toEqual([
      { text: "plain text", match: false },
    ]);
    expect(splitHighlightSegments("plain text", ["   "])).toEqual([
      { text: "plain text", match: false },
    ]);
  });
});
