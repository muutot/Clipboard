import { afterEach, describe, expect, it, vi } from "vitest";
import {
  endOfDay,
  extractDateQuery,
  parseDateQuery,
  shiftCalendarDays,
  startOfDay,
  startOfWeek,
} from "./date-query";

const DAY = 24 * 60 * 60 * 1000;

function ts(year: number, month: number, day: number, hours = 12): number {
  return new Date(year, month - 1, day, hours, 0, 0, 0).getTime();
}

afterEach(() => {
  vi.useRealTimers();
});

describe("day boundaries", () => {
  it("startOfDay and endOfDay bound the same local day", () => {
    const now = ts(2026, 8, 25, 15);
    const from = startOfDay(now);
    const to = endOfDay(now);
    expect(from).toBe(ts(2026, 8, 25, 0));
    expect(to).toBe(ts(2026, 8, 25, 23) + 59 * 60_000 + 59_999);
    expect(from <= now && now <= to).toBe(true);
  });
});

describe("startOfWeek", () => {
  it("returns Monday for a mid-week date", () => {
    // 2026-08-25 is a Tuesday.
    const monday = startOfWeek(ts(2026, 8, 25));
    expect(new Date(monday).getDay()).toBe(1);
    expect(monday).toBe(ts(2026, 8, 24, 0));
  });

  it("maps Sunday to the previous Monday", () => {
    // 2026-08-30 is a Sunday.
    const monday = startOfWeek(ts(2026, 8, 30));
    expect(new Date(monday).getDay()).toBe(1);
    expect(monday).toBe(ts(2026, 8, 24, 0));
  });

  it("already returns the same day for a Monday", () => {
    expect(startOfWeek(ts(2026, 8, 24))).toBe(ts(2026, 8, 24, 0));
  });
});

describe("parseDateQuery", () => {
  it("returns null for empty or unrecognized queries", () => {
    expect(parseDateQuery("")).toBeNull();
    expect(parseDateQuery("   ")).toBeNull();
    expect(parseDateQuery("hello world")).toBeNull();
  });

  it("parses today in English and Chinese case-insensitively", () => {
    vi.setSystemTime(ts(2026, 8, 25, 15));
    const expected = { from: startOfDay(Date.now()), to: endOfDay(Date.now()) };
    expect(parseDateQuery("today")).toEqual(expected);
    expect(parseDateQuery("TODAY")).toEqual(expected);
    expect(parseDateQuery("今天")).toEqual(expected);
    expect(parseDateQuery("今日")).toEqual(expected);
    expect(parseDateQuery(" 今天 ")).toEqual(expected);
  });

  it("parses yesterday relative to now", () => {
    vi.setSystemTime(ts(2026, 8, 25, 15));
    const expected = { from: startOfDay(Date.now() - DAY), to: endOfDay(Date.now() - DAY) };
    expect(parseDateQuery("yesterday")).toEqual(expected);
    expect(parseDateQuery("昨天")).toEqual(expected);
    expect(parseDateQuery("昨日")).toEqual(expected);
  });

  it("parses this week as the full Monday..Sunday calendar week", () => {
    vi.setSystemTime(ts(2026, 8, 25, 15)); // Tuesday
    const range = parseDateQuery("this week")!;
    expect(range.from).toBe(ts(2026, 8, 24, 0));
    expect(range.to).toBe(endOfDay(ts(2026, 8, 30, 12)));
    expect(parseDateQuery("本周")).toEqual(range);
    expect(parseDateQuery("本週")).toEqual(range);
    expect(parseDateQuery("这周")).toEqual(range);
    expect(parseDateQuery("這週")).toEqual(range);
    expect(parseDateQuery("THIS WEEK")).toEqual(range);
  });

  it("parses last week as the full previous Monday..Sunday window", () => {
    vi.setSystemTime(ts(2026, 8, 25, 15)); // Tuesday
    const range = parseDateQuery("last week")!;
    expect(range.from).toBe(ts(2026, 8, 17, 0));
    expect(range.to).toBe(endOfDay(ts(2026, 8, 23, 12)));
    expect(parseDateQuery("上周")).toEqual(range);
    expect(parseDateQuery("上週")).toEqual(range);
  });

  it("parses last week across a year boundary", () => {
    vi.setSystemTime(ts(2026, 1, 1, 12)); // Thursday
    const range = parseDateQuery("last week")!;
    expect(range.from).toBe(ts(2025, 12, 22, 0));
    expect(range.to).toBe(endOfDay(ts(2025, 12, 28, 12)));
  });

  it("parses this month as the full calendar month", () => {
    vi.setSystemTime(ts(2026, 8, 25, 15));
    const range = parseDateQuery("this month")!;
    expect(range.from).toBe(ts(2026, 8, 1, 0));
    expect(range.to).toBe(endOfDay(ts(2026, 8, 31, 12)));
    expect(parseDateQuery("本月")).toEqual(range);
    expect(parseDateQuery("这个月")).toEqual(range);
    expect(parseDateQuery("這個月")).toEqual(range);
    expect(parseDateQuery("THIS MONTH")).toEqual(range);
  });

  it("parses last month across its exact boundaries including shorter months", () => {
    vi.setSystemTime(ts(2026, 3, 15, 9)); // March: previous month is February
    const range = parseDateQuery("last month")!;
    expect(range.from).toBe(ts(2026, 2, 1, 0));
    expect(range.to).toBe(endOfDay(ts(2026, 2, 28, 12)));
    expect(parseDateQuery("上个月")).toEqual(range);
    expect(parseDateQuery("上個月")).toEqual(range);

    // A month after a 31-day month resolves the boundary via Date rollover.
    vi.setSystemTime(ts(2026, 4, 2, 9));
    const marchRange = parseDateQuery("上月")!;
    expect(marchRange.from).toBe(ts(2026, 3, 1, 0));
    expect(marchRange.to).toBe(endOfDay(ts(2026, 3, 31, 12)));
  });

  it("parses last month without rolling over on month-end days", () => {
    // March 31 must resolve to February, not roll over back into March.
    vi.setSystemTime(ts(2026, 3, 31, 9));
    const range = parseDateQuery("last month")!;
    expect(range.from).toBe(ts(2026, 2, 1, 0));
    expect(range.to).toBe(endOfDay(ts(2026, 2, 28, 12)));

    // October 31 must resolve to September.
    vi.setSystemTime(ts(2026, 10, 31, 9));
    const septemberRange = parseDateQuery("上月")!;
    expect(septemberRange.from).toBe(ts(2026, 9, 1, 0));
    expect(septemberRange.to).toBe(endOfDay(ts(2026, 9, 30, 12)));
  });
});

describe("extractDateQuery", () => {
  it("returns null when no phrase is present", () => {
    expect(extractDateQuery("")).toBeNull();
    expect(extractDateQuery("hello world")).toBeNull();
    expect(extractDateQuery("todays report")).toBeNull();
    expect(extractDateQuery("today's report")).toBeNull();
    expect(extractDateQuery("last weekend")).toBeNull();
    expect(extractDateQuery("this monthly")).toBeNull();
  });

  it("strips mixed English and Chinese phrases and keeps remaining keywords", () => {
    vi.setSystemTime(ts(2026, 8, 25, 15));
    const extracted = extractDateQuery("  Report TODAY notes ");
    expect(extracted?.remaining).toBe("Report notes");
    expect(extracted?.range).toEqual({
      from: startOfDay(Date.now()),
      to: endOfDay(Date.now()),
    });

    const chinese = extractDateQuery("昨天 发票 内容");
    expect(chinese?.remaining).toBe("发票 内容");
    const yesterday = shiftCalendarDays(Date.now(), -1);
    expect(chinese?.range).toEqual({
      from: startOfDay(yesterday),
      to: endOfDay(yesterday),
    });
  });

  it("strips every phrase and lets the last matching period win", () => {
    vi.setSystemTime(ts(2026, 8, 25, 15));
    const extracted = extractDateQuery("last week 发票 last month");
    expect(extracted?.remaining).toBe("发票");
    expect(extracted?.range).toEqual(parseDateQuery("last month"));
  });

  it("matches English phrases case-insensitively on word boundaries", () => {
    vi.setSystemTime(ts(2026, 8, 25, 15));
    expect(extractDateQuery("LAST WEEK invoice")?.range).toEqual(parseDateQuery("last week"));
    expect(extractDateQuery("Today, invoice")?.range).toEqual(parseDateQuery("today"));
  });

  it("treats parseDateQuery as pure date queries only", () => {
    vi.setSystemTime(ts(2026, 8, 25, 15));
    expect(parseDateQuery("last week invoice")).toBeNull();
    expect(parseDateQuery("今天 发票")).toBeNull();
    expect(extractDateQuery("last week invoice")?.remaining).toBe("invoice");
  });
});
