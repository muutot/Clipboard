import type { ClipboardItem, HistoryFilterArgs } from "#lib/types/clipboard.ts";
import { extractDateQuery } from "./date-query.ts";
import { buildSearchableText } from "./history-filter.ts";

/**
 * Client-side search over the browser-preview demo records (the desktop path
 * queries SQLite through `search_clipboard_items`). Mirrors the backend's
 * substring semantics closely enough for preview: case-insensitive match over
 * the searchable text fields, combined with the same history filter args the
 * backend would receive.
 */
export function filterDemoSearchResults(
  items: ClipboardItem[],
  query: string,
  filter: HistoryFilterArgs,
): ClipboardItem[] {
  const dateQuery = extractDateQuery(query);
  const needle = (dateQuery?.remaining ?? query).trim().toLowerCase();
  const dateFrom =
    filter.dateFromMs != null && dateQuery
      ? Math.max(filter.dateFromMs, dateQuery.range.from)
      : (filter.dateFromMs ?? dateQuery?.range.from);
  const dateTo =
    filter.dateToMs != null && dateQuery
      ? Math.min(filter.dateToMs, dateQuery.range.to)
      : (filter.dateToMs ?? dateQuery?.range.to);
  return items.filter((item) => {
    if (filter.kind && item.kind !== filter.kind) return false;
    if (filter.favorite && !item.favorite) return false;
    if (filter.tag && !(item.tags ?? []).includes(filter.tag)) return false;
    if (filter.sourceApp && item.sourceApp !== filter.sourceApp) return false;
    if (dateFrom != null && item.createdAt < dateFrom) return false;
    if (dateTo != null && item.createdAt > dateTo) return false;
    if (!needle) return true;
    return [
      item.title,
      item.preview,
      buildSearchableText(item),
      item.textContent,
      item.ocrText,
    ].some((field) => typeof field === "string" && field.toLowerCase().includes(needle));
  });
}
