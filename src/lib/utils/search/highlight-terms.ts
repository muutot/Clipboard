export interface HighlightSegment {
  text: string;
  match: boolean;
}

/**
 * Splits text into highlighted and plain segments for the parsed search terms.
 * Matching is literal (regex metacharacters are escaped) and case-insensitive;
 * longer terms win so a short term cannot fragment a longer query word.
 */
export function splitHighlightSegments(
  text: string,
  terms: readonly string[] | null | undefined,
): HighlightSegment[] {
  if (!text) return [];
  const cleaned = [...new Set((terms ?? []).map((term) => term.trim()).filter(Boolean))].sort(
    (a, b) => b.length - a.length,
  );
  if (cleaned.length === 0) return [{ text, match: false }];

  const pattern = new RegExp(cleaned.map(escapeRegExp).join("|"), "giu");
  const segments: HighlightSegment[] = [];
  let cursor = 0;
  for (const match of text.matchAll(pattern)) {
    if (!match[0] || match.index === undefined) continue;
    const start = match.index;
    if (start > cursor) segments.push({ text: text.slice(cursor, start), match: false });
    segments.push({ text: match[0], match: true });
    cursor = start + match[0].length;
  }
  if (cursor < text.length) segments.push({ text: text.slice(cursor), match: false });
  return segments.length > 0 ? segments : [{ text, match: false }];
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}
