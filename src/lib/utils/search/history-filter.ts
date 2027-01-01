// History filtering extracted from the main route so the group/date/source/
// keyword rules (and their indexed-result bypass) can be tested in isolation.
// The route only supplies state; this module never touches stores or IPC.

import {
  extractDateQuery,
  shiftCalendarDays,
  startOfDay,
  endOfDay,
  startOfWeek,
} from "#lib/utils/search/date-query.ts";
import type { ClipboardFilter, ClipboardItem, HistoryFilterArgs } from "#lib/types/clipboard.ts";

export type HistoryDateFilter = "all" | "today" | "yesterday" | "week" | "month";

export interface DateRange {
  from: number;
  to: number;
}

/**
 * Case-folded haystack for local keyword filtering, derived on demand from the
 * live record. It was previously stored on every ClipboardItem, but textContent
 * can be 2048 chars and duplicating it per loaded record was the largest
 * per-item memory cost. Deriving it here keeps hydration (full text) and title
 * edits reflected without an explicit field sync.
 */
export function buildSearchableText(item: ClipboardItem): string {
  return [item.title, item.preview, item.textContent, item.sourceApp]
    .filter(Boolean)
    .join(" ")
    .toLocaleLowerCase();
}

export function resolveDateRange(
  filter: HistoryDateFilter | string,
  now = Date.now(),
): DateRange | null {
  switch (filter) {
    case "today":
      return { from: startOfDay(now), to: endOfDay(now) };
    case "yesterday": {
      const yesterday = shiftCalendarDays(now, -1);
      return { from: startOfDay(yesterday), to: endOfDay(yesterday) };
    }
    case "week":
      return { from: startOfWeek(now), to: endOfDay(now) };
    case "month": {
      const first = new Date(now);
      first.setDate(1);
      first.setHours(0, 0, 0, 0);
      return { from: first.getTime(), to: endOfDay(now) };
    }
    default:
      return null;
  }
}

export interface HistoryFilterState {
  query: string;
  activeFilter: ClipboardFilter;
  /** Selected registry tag, or null when no tag filter is active. */
  tagFilter: string | null;
  sourceAppFilter: string;
  dateFilter: HistoryDateFilter | string;
}

interface FilterCandidates {
  items: ClipboardItem[];
  /** Backend search results for `indexedQuery`, or null when unavailable. */
  indexedItems: ClipboardItem[] | null;
  indexedQuery: string;
}

/**
 * Maps the toolbar filter state onto the backend `list_clipboard_items`
 * payload. The recycle bin ignores every other axis, so it returns an empty
 * filter; date ids resolve to an absolute millisecond window.
 */
export function buildHistoryFilterArgs(
  state: Pick<HistoryFilterState, "activeFilter" | "tagFilter" | "sourceAppFilter" | "dateFilter">,
): HistoryFilterArgs {
  if (state.activeFilter === "deleted") return {};
  const dateRange = resolveDateRange(state.dateFilter);
  return {
    kind:
      state.activeFilter === "all" || state.activeFilter === "favorite" ? null : state.activeFilter,
    favorite: state.activeFilter === "favorite",
    tag: state.tagFilter,
    sourceApp: state.sourceAppFilter || null,
    dateFromMs: dateRange?.from ?? null,
    dateToMs: dateRange?.to ?? null,
  };
}

function matchesGroup(item: ClipboardItem, activeFilter: ClipboardFilter): boolean {
  const isDeleted = !!item.deleted;
  if (activeFilter === "all") return !isDeleted;
  if (activeFilter === "deleted") return isDeleted;
  if (activeFilter === "favorite") return !isDeleted && item.favorite;
  return !isDeleted && item.kind === activeFilter;
}

/**
 * Applies the main-window history filters. When backend search results are
 * available for the exact current query they replace the local candidate list
 * and keyword re-checking is skipped — Tantivy already ranked them.
 */
export function filterHistoryItems(
  candidates: Pick<FilterCandidates, "items"> &
    Partial<Pick<FilterCandidates, "indexedItems" | "indexedQuery">>,
  state: HistoryFilterState,
): ClipboardItem[] {
  const normalizedQuery = state.query.trim();
  const usesIndexedResults =
    state.activeFilter !== "deleted" &&
    candidates.indexedItems !== null &&
    candidates.indexedQuery === normalizedQuery;
  const items = usesIndexedResults ? (candidates.indexedItems ?? []) : candidates.items;

  const dateRange = resolveDateRange(state.dateFilter);
  const dateQuery = extractDateQuery(normalizedQuery);
  const naturalDateRange = dateQuery?.range ?? null;
  // The backend intersects the toolbar date filter with the parsed
  // natural-language range and strips the date phrase before keyword matching.
  const effectiveDateRange =
    dateRange && naturalDateRange
      ? {
          from: Math.max(dateRange.from, naturalDateRange.from),
          to: Math.min(dateRange.to, naturalDateRange.to),
        }
      : (dateRange ?? naturalDateRange);
  const keywords = (dateQuery?.remaining ?? normalizedQuery)
    .toLocaleLowerCase()
    .split(/\s+/)
    .filter(Boolean);

  return items.filter((item) => {
    if (!matchesGroup(item, state.activeFilter)) return false;

    if (state.tagFilter && !(item.tags ?? []).includes(state.tagFilter)) return false;

    if (
      state.sourceAppFilter &&
      !item.sourceApp.toLowerCase().includes(state.sourceAppFilter.toLowerCase())
    ) {
      return false;
    }

    if (effectiveDateRange) {
      if (item.createdAt < effectiveDateRange.from || item.createdAt > effectiveDateRange.to) {
        return false;
      }
    }

    if (keywords.length === 0 || usesIndexedResults) {
      return true;
    }

    const haystack = buildSearchableText(item);
    return keywords.every((keyword) => haystack.includes(keyword));
  });
}
