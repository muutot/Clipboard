use chrono::{DateTime, Datelike, Days, Local, NaiveDate, TimeZone};

/// Relative-date periods understood from a free-text search query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DatePeriod {
    Today,
    Yesterday,
    ThisWeek,
    LastWeek,
    ThisMonth,
    LastMonth,
}

/// The supported Chinese and English phrases mapped to their [`DatePeriod`].
///
/// Chinese aliases are matched as substrings (Simplified and Traditional
/// forms are accepted alongside the canonical form). ASCII phrases are matched
/// case-insensitively on ASCII word boundaries so `today's` or `last weekend`
/// are left untouched. Phrases in the same period are listed together; the
/// period table order also decides which range wins when a query contains
/// several different periods (the last matching period wins).
const RULES: &[(&str, DatePeriod)] = &[
    ("今天", DatePeriod::Today),
    ("今日", DatePeriod::Today),
    ("today", DatePeriod::Today),
    ("昨天", DatePeriod::Yesterday),
    ("昨日", DatePeriod::Yesterday),
    ("yesterday", DatePeriod::Yesterday),
    ("本周", DatePeriod::ThisWeek),
    ("本週", DatePeriod::ThisWeek),
    ("这周", DatePeriod::ThisWeek),
    ("這週", DatePeriod::ThisWeek),
    ("this week", DatePeriod::ThisWeek),
    ("上周", DatePeriod::LastWeek),
    ("上週", DatePeriod::LastWeek),
    ("last week", DatePeriod::LastWeek),
    ("本月", DatePeriod::ThisMonth),
    ("这个月", DatePeriod::ThisMonth),
    ("這個月", DatePeriod::ThisMonth),
    ("this month", DatePeriod::ThisMonth),
    ("上月", DatePeriod::LastMonth),
    ("上个月", DatePeriod::LastMonth),
    ("上個月", DatePeriod::LastMonth),
    ("last month", DatePeriod::LastMonth),
];

fn is_ascii_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'\''
}

/// Replaces every whole-word, case-insensitive occurrence of an ASCII phrase
/// with a space, returning `None` when the phrase is absent.
fn replace_ascii_phrase(input: &str, phrase: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let phrase_bytes = phrase.as_bytes();
    let mut replaced = false;
    let mut output = String::with_capacity(input.len());
    let mut index = 0;

    while index < bytes.len() {
        let end = index + phrase_bytes.len();
        if end <= bytes.len()
            && bytes[index..end].eq_ignore_ascii_case(phrase_bytes)
            && (index == 0 || !is_ascii_word_byte(bytes[index - 1]))
            && (end == bytes.len() || !is_ascii_word_byte(bytes[end]))
        {
            output.push(' ');
            index = end;
            replaced = true;
            continue;
        }

        let ch = input[index..]
            .chars()
            .next()
            .expect("index always points at a char boundary");
        output.push(ch);
        index += ch.len_utf8();
    }

    replaced.then_some(output)
}

fn replace_phrase(input: &str, phrase: &str) -> Option<String> {
    if phrase.is_ascii() {
        return replace_ascii_phrase(input, phrase);
    }
    if input.contains(phrase) {
        Some(input.replace(phrase, " "))
    } else {
        None
    }
}

/// Extracts relative-date phrases from `input`.
///
/// Returns the matching `[start_ms, end_ms)` epoch-millisecond range expressed
/// in the user's local timezone, plus the remaining query text with every
/// matched phrase removed and whitespace collapsed. When no phrase is present
/// the range is `None` and the original text is returned unchanged.
pub fn extract_date_range(input: &str) -> (Option<(i64, i64)>, String) {
    let mut remaining = input.to_owned();
    let mut range: Option<(i64, i64)> = None;

    // Apply every matching rule so multiple phrases are all stripped; the last
    // one wins for the returned range (an unusual input such as `本周 本月`).
    for (phrase, period) in RULES {
        if let Some(next) = replace_phrase(&remaining, phrase) {
            range = Some(period_range(*period));
            remaining = next;
        }
    }

    let remaining = remaining.split_whitespace().collect::<Vec<_>>().join(" ");
    (range, remaining)
}

/// Local midnight (00:00:00.000) of `date` as epoch milliseconds.
///
/// On DST-transition days local midnight may be ambiguous (clock repeated) or
/// nonexistent (clock skipped). Both cases fall back to the current fixed
/// offset instead of panicking inside a search command; the resulting range
/// boundary can be off by at most one hour on those rare days.
fn local_midnight(date: NaiveDate) -> i64 {
    let naive = date
        .and_hms_opt(0, 0, 0)
        .expect("midnight is always a valid time");
    match naive.and_local_timezone(Local) {
        chrono::LocalResult::Single(midnight) => midnight.timestamp_millis(),
        chrono::LocalResult::Ambiguous(_, _) | chrono::LocalResult::None => {
            let offset = *Local::now().offset();
            chrono::DateTime::<Local>::from_naive_utc_and_offset(naive - offset, offset)
                .timestamp_millis()
        }
    }
}

/// `[start_ms, end_ms)` epoch-millisecond range for `period` in local time.
fn period_range(period: DatePeriod) -> (i64, i64) {
    period_range_at(period, Local::now())
}

/// Same as [`period_range`] but with an explicit "now", so the boundary math can
/// be unit-tested deterministically (month-end, leap years, DST).
fn period_range_at(period: DatePeriod, now: DateTime<Local>) -> (i64, i64) {
    let today = now.date_naive();
    match period {
        DatePeriod::Today => {
            // Calendar-day arithmetic, not `now + 24h`: on a DST fall-back day
            // the local day is 25 hours long, so an absolute 24h would end the
            // range before the day is over and could collapse it to empty.
            let end = local_midnight(today.succ_opt().unwrap_or(today));
            (local_midnight(today), end)
        }
        DatePeriod::Yesterday => {
            let start = local_midnight(today.pred_opt().unwrap_or(today));
            (start, local_midnight(today))
        }
        DatePeriod::ThisWeek => {
            // Weeks start on Monday (ISO 8601), matching Chinese convention.
            let monday = week_start_date(now);
            let end = monday
                .checked_add_days(Days::new(7))
                .map(local_midnight)
                .unwrap_or_else(|| local_midnight(monday));
            (local_midnight(monday), end)
        }
        DatePeriod::LastWeek => {
            let monday = week_start_date(now);
            let previous_monday = monday.checked_sub_days(Days::new(7)).unwrap_or(monday);
            (local_midnight(previous_monday), local_midnight(monday))
        }
        DatePeriod::ThisMonth => {
            let first = today.with_day(1).unwrap_or(today);
            let start = local_midnight(first);
            // Anchor on the 1st, then jump past the current month and normalize
            // back to day 1. Adding 31 days from the 1st always lands in the
            // next month (every month has at most 31 days), so the exclusive
            // end is the first instant of the following month regardless of the
            // current day-of-month.
            let first_of_next_month = first
                .checked_add_days(Days::new(31))
                .and_then(|date| date.with_day(1))
                .unwrap_or(first);
            (start, local_midnight(first_of_next_month))
        }
        DatePeriod::LastMonth => {
            let first = today.with_day(1).unwrap_or(today);
            let previous_first = first
                .checked_sub_days(Days::new(1))
                .and_then(|date| date.with_day(1))
                .unwrap_or(first);
            (local_midnight(previous_first), local_midnight(first))
        }
    }
}

fn week_start_date<Tz: TimeZone>(now: DateTime<Tz>) -> NaiveDate {
    // Absolute 24-hour subtraction can land on Tuesday after a fall-back
    // transition late on Sunday. Select the calendar date before subtracting.
    let today = now.date_naive();
    today
        .checked_sub_days(Days::new(u64::from(today.weekday().num_days_from_monday())))
        .unwrap_or(today)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn week_start_uses_calendar_days_across_dst_transitions() {
        let cases = [
            (
                chrono_tz::America::New_York,
                (2026, 11, 1, 23),
                (2026, 10, 26),
            ),
            (
                chrono_tz::Europe::Berlin,
                (2026, 10, 25, 23),
                (2026, 10, 19),
            ),
            (
                chrono_tz::Australia::Lord_Howe,
                (2026, 4, 5, 23),
                (2026, 3, 30),
            ),
            (chrono_tz::America::New_York, (2026, 3, 8, 12), (2026, 3, 2)),
        ];
        for (zone, (year, month, day, hour), (y, m, d)) in cases {
            let now = zone
                .with_ymd_and_hms(year, month, day, hour, 45, 0)
                .single()
                .unwrap();
            assert_eq!(
                week_start_date(now),
                NaiveDate::from_ymd_opt(y, m, d).unwrap(),
                "{zone} at {now}"
            );
        }
    }

    #[test]
    fn no_phrase_keeps_original_text_and_no_range() {
        let (range, rest) = extract_date_range("发票");
        assert!(range.is_none());
        assert_eq!(rest, "发票");
    }

    #[test]
    fn today_strips_phrase_and_keeps_content() {
        let (range, rest) = extract_date_range("今天发票");
        let (start, end) = range.expect("today should produce a range");
        assert!(start < end);
        assert_eq!(rest, "发票");
    }

    #[test]
    fn spaced_query_strips_phrase() {
        let (range, rest) = extract_date_range("昨天 发票 内容");
        assert!(range.is_some());
        assert_eq!(rest, "发票 内容");
    }

    #[test]
    fn yesterday_range_ends_at_today_midnight() {
        let (range, _) = extract_date_range("昨天");
        let (start, end) = range.unwrap();
        let (today_start, _) = period_range(DatePeriod::Today);
        assert_eq!(end, today_start);
        assert!(start < end);
    }

    #[test]
    fn today_ends_at_tomorrow_midnight() {
        let now = Local::now();
        let (start, end) = period_range_at(DatePeriod::Today, now);
        assert!(start < end);
        let expected_end = local_midnight(now.date_naive().succ_opt().unwrap());
        assert_eq!(end, expected_end);
    }

    #[test]
    fn this_week_starts_on_monday() {
        let (range, _) = extract_date_range("本周");
        let (start, _) = range.unwrap();
        let dt = Local.timestamp_millis_opt(start).single().unwrap();
        assert_eq!(dt.weekday().num_days_from_monday(), 0);
    }

    #[test]
    fn this_month_starts_on_first_day() {
        let (range, _) = extract_date_range("本月");
        let (start, _) = range.unwrap();
        let dt = Local.timestamp_millis_opt(start).single().unwrap();
        assert_eq!(dt.day(), 1);
    }

    #[test]
    fn aliases_are_recognized() {
        for phrase in [
            "今日",
            "昨日",
            "这周",
            "这个月",
            "本週",
            "這週",
            "這個月",
            "上周",
            "上週",
            "上月",
            "上个月",
            "上個月",
        ] {
            assert!(
                extract_date_range(phrase).0.is_some(),
                "{phrase} should be recognized"
            );
        }
    }

    #[test]
    fn english_phrases_are_case_insensitive_and_keep_keywords() {
        for (query, expected_rest) in [
            ("Today invoice", "invoice"),
            ("YESTERDAY invoice", "invoice"),
            ("this week invoice", "invoice"),
            ("LAST WEEK invoice", "invoice"),
            ("This Month invoice", "invoice"),
            ("last MONTH invoice", "invoice"),
        ] {
            let (range, rest) = extract_date_range(query);
            assert!(range.is_some(), "{query} should be recognized");
            assert_eq!(rest, expected_rest, "{query}");
        }
    }

    #[test]
    fn english_phrases_require_word_boundaries() {
        for phrase in [
            "todays invoice",
            "today's invoice",
            "last weekend",
            "this monthly",
        ] {
            let (range, rest) = extract_date_range(phrase);
            assert!(range.is_none(), "{phrase} should not match");
            assert_eq!(rest, phrase);
        }
    }

    #[test]
    fn mixed_english_phrase_and_chinese_keyword_is_split() {
        let (range, rest) = extract_date_range("last week 发票 内容");
        assert!(range.is_some());
        assert_eq!(rest, "发票 内容");
    }

    #[test]
    fn multiple_phrases_all_stripped_last_wins() {
        let (range, rest) = extract_date_range("本周 发票 本月");
        assert!(range.is_some());
        assert_eq!(rest, "发票");
    }

    fn local_dt(year: i32, month: u32, day: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(year, month, day, 12, 0, 0)
            .single()
            .expect("valid local date")
    }

    fn ymd(ms: i64) -> (i32, u32, u32) {
        let dt = Local.timestamp_millis_opt(ms).single().unwrap();
        (dt.year(), dt.month(), dt.day())
    }

    #[test]
    fn last_week_runs_from_previous_monday_to_this_monday() {
        let (start, end) = period_range_at(DatePeriod::LastWeek, local_dt(2026, 8, 25));
        assert_eq!(ymd(start), (2026, 8, 17));
        assert_eq!(ymd(end), (2026, 8, 24));

        // Year boundary: Thursday 2026-01-01 belongs to the week starting
        // Monday 2025-12-29, so last week is 2025-12-22..2025-12-29.
        let (start, end) = period_range_at(DatePeriod::LastWeek, local_dt(2026, 1, 1));
        assert_eq!(ymd(start), (2025, 12, 22));
        assert_eq!(ymd(end), (2025, 12, 29));
    }

    #[test]
    fn last_month_spans_previous_calendar_month() {
        let (start, end) = period_range_at(DatePeriod::LastMonth, local_dt(2026, 8, 31));
        assert_eq!(ymd(start), (2026, 7, 1));
        assert_eq!(ymd(end), (2026, 8, 1));

        // Year boundary.
        let (start, end) = period_range_at(DatePeriod::LastMonth, local_dt(2026, 1, 15));
        assert_eq!(ymd(start), (2025, 12, 1));
        assert_eq!(ymd(end), (2026, 1, 1));

        // Short month: March 31 still resolves to February.
        let (start, end) = period_range_at(DatePeriod::LastMonth, local_dt(2026, 3, 31));
        assert_eq!(ymd(start), (2026, 2, 1));
        assert_eq!(ymd(end), (2026, 3, 1));
    }

    #[test]
    fn this_month_ends_on_the_first_of_next_month() {
        let (start, end) = period_range_at(DatePeriod::ThisMonth, local_dt(2026, 9, 14));
        assert_eq!(ymd(start), (2026, 9, 1));
        assert_eq!(ymd(end), (2026, 10, 1));
    }

    #[test]
    fn this_month_handles_a_31_day_month() {
        let (start, end) = period_range_at(DatePeriod::ThisMonth, local_dt(2026, 1, 31));
        assert_eq!(ymd(start), (2026, 1, 1));
        assert_eq!(ymd(end), (2026, 2, 1));
        assert!(end > start);
    }

    #[test]
    fn this_month_december_rolls_into_the_next_year() {
        let (_, end) = period_range_at(DatePeriod::ThisMonth, local_dt(2026, 12, 15));
        assert_eq!(ymd(end), (2027, 1, 1));
    }
}
