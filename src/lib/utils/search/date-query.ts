export interface DateRange {
  from: number;
  to: number;
}

export interface ExtractedDateQuery {
  range: DateRange;
  /** Query text with every matched date phrase removed and whitespace collapsed. */
  remaining: string;
}

/**
 * Shifts a timestamp by whole calendar days. Calendar arithmetic (unlike
 * subtracting `24h` epochs) is DST-safe: on the day after a spring-forward
 * transition the local day is only 23 hours, so `now - 24h` lands on the
 * wrong calendar day while this helper moves exactly one wall-clock day.
 */
export function shiftCalendarDays(ts: number, days: number): number {
  const d = new Date(ts);
  d.setDate(d.getDate() + days);
  return d.getTime();
}

export function startOfDay(ts: number): number {
  const d = new Date(ts);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

export function endOfDay(ts: number): number {
  const d = new Date(ts);
  d.setHours(23, 59, 59, 999);
  return d.getTime();
}

export function startOfWeek(ts: number): number {
  const d = new Date(ts);
  const day = d.getDay();
  const diff = d.getDate() - day + (day === 0 ? -6 : 1);
  d.setDate(diff);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

function startOfMonth(ts: number): number {
  const d = new Date(ts);
  return new Date(d.getFullYear(), d.getMonth(), 1).getTime();
}

function endOfMonth(ts: number): number {
  const d = new Date(ts);
  return endOfDay(new Date(d.getFullYear(), d.getMonth() + 1, 0).getTime());
}

interface DateRule {
  phrases: string[];
  resolve(now: number): DateRange;
}

// Period order mirrors `src-tauri/src/search/date_parser.rs`: phrases and
// calendar ranges must stay identical on both sides, and when several periods
// appear in one query the last matching period wins.
const rules: DateRule[] = [
  {
    phrases: ["今天", "今日", "today"],
    resolve: (now) => ({ from: startOfDay(now), to: endOfDay(now) }),
  },
  {
    phrases: ["昨天", "昨日", "yesterday"],
    resolve: (now) => {
      const yesterday = shiftCalendarDays(now, -1);
      return { from: startOfDay(yesterday), to: endOfDay(yesterday) };
    },
  },
  {
    phrases: ["本周", "本週", "这周", "這週", "this week"],
    resolve: (now) => {
      const weekStart = startOfWeek(now);
      return { from: weekStart, to: endOfDay(shiftCalendarDays(weekStart, 6)) };
    },
  },
  {
    phrases: ["上周", "上週", "last week"],
    resolve: (now) => {
      const lastWeekStart = shiftCalendarDays(startOfWeek(now), -7);
      return { from: lastWeekStart, to: endOfDay(shiftCalendarDays(lastWeekStart, 6)) };
    },
  },
  {
    phrases: ["本月", "这个月", "這個月", "this month"],
    resolve: (now) => ({ from: startOfMonth(now), to: endOfMonth(now) }),
  },
  {
    phrases: ["上月", "上个月", "上個月", "last month"],
    resolve: (now) => {
      const previousMonthDay = shiftCalendarDays(startOfMonth(now), -1);
      return { from: startOfMonth(previousMonthDay), to: endOfDay(previousMonthDay) };
    },
  },
];

function isAsciiWordCode(code: number): boolean {
  return (
    (code >= 48 && code <= 57) ||
    (code >= 65 && code <= 90) ||
    (code >= 97 && code <= 122) ||
    code === 95 ||
    code === 39
  );
}

function asciiLower(code: number): number {
  return code >= 65 && code <= 90 ? code + 32 : code;
}

function replaceAsciiPhrase(input: string, phrase: string): string | null {
  const needle = Array.from({ length: phrase.length }, (_, index) =>
    asciiLower(phrase.charCodeAt(index)),
  );
  let result = "";
  let matched = false;
  let index = 0;

  while (index < input.length) {
    if (index + phrase.length <= input.length) {
      let same = true;
      for (let offset = 0; offset < phrase.length; offset += 1) {
        if (asciiLower(input.charCodeAt(index + offset)) !== needle[offset]) {
          same = false;
          break;
        }
      }
      const before = index > 0 ? input.charCodeAt(index - 1) : -1;
      const after =
        index + phrase.length < input.length ? input.charCodeAt(index + phrase.length) : -1;
      if (
        same &&
        (before === -1 || !isAsciiWordCode(before)) &&
        (after === -1 || !isAsciiWordCode(after))
      ) {
        result += " ";
        index += phrase.length;
        matched = true;
        continue;
      }
    }
    result += input[index];
    index += 1;
  }

  return matched ? result : null;
}

function replacePhrase(input: string, phrase: string): string | null {
  if (phrase.charCodeAt(0) < 128) return replaceAsciiPhrase(input, phrase);
  return input.includes(phrase) ? input.split(phrase).join(" ") : null;
}

/**
 * Extracts every relative-date phrase from `query` and returns the resulting
 * inclusive date range plus the remaining keywords. Mirrors the backend parser:
 * Chinese phrases match as substrings, English phrases match case-insensitively
 * on word boundaries, all matches are stripped, and the last matching period
 * decides the range.
 */
export function extractDateQuery(query: string): ExtractedDateQuery | null {
  let remaining = query;
  let range: DateRange | null = null;
  const now = Date.now();

  for (const rule of rules) {
    for (const phrase of rule.phrases) {
      const replaced = replacePhrase(remaining, phrase);
      if (replaced === null) continue;
      remaining = replaced;
      range = rule.resolve(now);
    }
  }

  if (!range) return null;
  return {
    range,
    remaining: remaining.trim().split(/\s+/).filter(Boolean).join(" "),
  };
}

/**
 * Returns the date range when the whole trimmed query is one or more
 * natural-language date phrases and no keywords remain; `null` otherwise.
 */
export function parseDateQuery(query: string): DateRange | null {
  const extracted = extractDateQuery(query);
  return extracted && extracted.remaining === "" ? extracted.range : null;
}
