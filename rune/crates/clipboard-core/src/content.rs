//! M5 content classification for the Rune preview (rune_adaptor.md §7/§8).
//!
//! The released app stores four storage kinds (`text`, `link`, `image`, `file`). The UI presents
//! ten content types by *detecting* richer shapes inside text (URL, code, Markdown, color, etc.).
//! This module is pure: it classifies a text payload into the presentation type the detail pane
//! should use. Rendering rich previews (image decode, syntax highlighting) is the app crate's job
//! and is wired into the M5 detail pane; classification stays testable here without a GPU.

/// The ten presentation types the released detail pane distinguishes
/// (`rune_adaptor.md:606`: 文本/链接/HTML/RTF/图片/多文件/文件夹/颜色/代码/Markdown).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentType {
    PlainText,
    Link,
    Html,
    Rtf,
    Image,
    MultiFile,
    Folder,
    Color,
    Code,
    Markdown,
}

/// Signals from one stored row used to pick among the ten types. Keeping this as a plain struct
/// makes classification testable without a database or GPU.
#[derive(Debug, Clone, Copy, Default)]
pub struct ContentSignals {
    pub storage_kind: &'static str,
    pub has_html: bool,
    pub has_rtf: bool,
    pub file_count: usize,
    pub is_folder: bool,
}

impl ContentType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PlainText => "text",
            Self::Link => "link",
            Self::Html => "html",
            Self::Rtf => "rtf",
            Self::Image => "image",
            Self::MultiFile => "multi-file",
            Self::Folder => "folder",
            Self::Color => "color",
            Self::Code => "code",
            Self::Markdown => "markdown",
        }
    }

    /// Classifies using stored metadata signals first, then text-shape detection.
    pub fn from_signals(signals: ContentSignals, text: &str) -> Self {
        if signals.is_folder {
            return Self::Folder;
        }
        match signals.storage_kind {
            "image" => return Self::Image,
            "file" => {
                return if signals.file_count > 1 {
                    Self::MultiFile
                } else {
                    Self::PlainText
                };
            }
            _ => {}
        }
        if signals.has_html {
            return Self::Html;
        }
        if signals.has_rtf {
            return Self::Rtf;
        }
        Self::detect_text(text)
    }

    /// Classifies by storage kind first. `image`/`file` never have a usable text body for these
    /// detectors, so they go straight to the resource path.
    pub fn detect(storage_kind: &str, text: &str) -> Self {
        match storage_kind {
            "image" => return Self::Image,
            "file" => return Self::MultiFile,
            "link" => return Self::Link,
            _ => {}
        }
        Self::detect_text(text)
    }

    fn detect_text(text: &str) -> Self {
        let trimmed = text.trim();
        if is_color(trimmed) {
            return Self::Color;
        }
        if is_single_url(trimmed) {
            return Self::Link;
        }
        if looks_like_markdown(trimmed) {
            return Self::Markdown;
        }
        if looks_like_code(trimmed) {
            return Self::Code;
        }
        Self::PlainText
    }
}

/// Contact/network shapes recognised by the released content extractor
/// (`src/lib/utils/content/patterns.ts:3,5` and `src-tauri/src/content/detector.rs:61-69`).
/// This is a *separate* classifier: it does not extend the ten `ContentType` variants, so no
/// downstream `match` on those variants is affected. Callers can layer a quick-action (mailto:,
/// tel:, copy-IP) on top without touching the presentation-type enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactKind {
    Email,
    Phone,
    Ipv4,
    Ipv6,
}

impl ContactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Phone => "phone",
            Self::Ipv4 => "ipv4",
            Self::Ipv6 => "ipv6",
        }
    }
}

/// Detects a single, standalone contact/network value.
///
/// The whole (trimmed) input must be one value -- ordinary prose that merely contains an email
/// or phone number returns `None`, matching `ContentType::detect_text`'s conservative stance
/// (compare `is_single_url`). Patterns mirror the released extractors:
/// - email: `patterns.ts:3` (`EMAIL_RE`, with a TLD of at least two letters);
/// - phone: `patterns.ts:5` (`PHONE_RE`, digit groups separated by `-`, `.` or space, with an
///   optional `+` country prefix and optional parentheses around the area code);
/// - IPv4/IPv6: `src-tauri/src/content/detector.rs:61-69` (four 0-255 octets, or eight
///   colon-separated 1-4 digit hex groups).
///
/// Parsing is hand-rolled and uses only `core`/`std`; no new dependency or regex engine is added.
pub fn detect_contact_kind(text: &str) -> Option<ContactKind> {
    let value = text.trim();
    if value.is_empty() {
        return None;
    }
    if is_email(value) {
        return Some(ContactKind::Email);
    }
    if is_ipv4(value) {
        return Some(ContactKind::Ipv4);
    }
    if is_ipv6(value) {
        return Some(ContactKind::Ipv6);
    }
    if is_phone(value) {
        return Some(ContactKind::Phone);
    }
    None
}

/// Mirrors `patterns.ts:3`: local part `[a-zA-Z0-9._%+-]+`, `@`, domain `[a-zA-Z0-9.-]+`,
/// `.` and an alphabetic TLD of at least two chars. We additionally reject an empty domain
/// label and a leading/trailing dot in the domain so `a@b..com` or `a@.com` are not accepted.
fn is_email(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    if local.is_empty()
        || !local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-'))
    {
        return false;
    }
    let Some((name, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && tld.len() >= 2
        && tld.bytes().all(|b| b.is_ascii_alphabetic())
}

/// Mirrors `detector.rs:63`: four decimal octets in `0..=255`, no leading `+`.
fn is_ipv4(value: &str) -> bool {
    let mut count = 0;
    for part in value.split('.') {
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let octet: u16 = part.parse().expect("digits and <=3 chars");
        if octet > 255 {
            return false;
        }
        count += 1;
    }
    count == 4
}

/// Mirrors `detector.rs:68`: eight groups of 1-4 hex digits separated by `:`. Only the full
/// (non-`::`-compressed) form is accepted -- deliberately conservative so ordinary colon
/// text is not mistaken for an address.
fn is_ipv6(value: &str) -> bool {
    let groups: Vec<&str> = value.split(':').collect();
    groups.len() == 8
        && groups.iter().all(|group| {
            !group.is_empty() && group.len() <= 4 && group.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

/// Conservative phone check over the *entire* input, shaped after `patterns.ts:5`:
/// optional `+` country code, optional parenthesised area code, then digit groups split by
/// `-`, `.` or single spaces, with a final group of at least four digits. Guards keep plain
/// numbers, short IDs and dotted IPv4 fragments (`192.168.1`) from matching: 7-15 digits total
/// (8-15 with a leading `+`) and a trailing group of >=4 digits.
fn is_phone(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut i = 0;
    let mut has_plus = false;
    if bytes.first() == Some(&b'+') {
        has_plus = true;
        i = 1;
    }
    let mut total_digits = 0usize;
    let mut groups = 0usize;
    let mut group_len = 0usize;
    let mut last_was_separator = false;

    if bytes.get(i) == Some(&b'(') {
        i += 1;
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let area = i - start;
        if !((2..=4).contains(&area)) || bytes.get(i) != Some(&b')') {
            return false;
        }
        i += 1; // closing paren
        total_digits += area;
        groups += 1;
        group_len = 0;
        last_was_separator = false; // a separator may follow the closing paren
    }

    while i < bytes.len() {
        let byte = bytes[i];
        if byte.is_ascii_digit() {
            group_len += 1;
            total_digits += 1;
            last_was_separator = false;
        } else if matches!(byte, b'-' | b'.' | b' ') {
            if group_len > 0 {
                groups += 1;
                group_len = 0;
                last_was_separator = true;
            } else if last_was_separator || groups == 0 {
                return false; // adjacent separators, or separator before any group
            } else {
                last_was_separator = true; // separator directly after `(...)`
            }
        } else {
            return false; // unexpected character -> not a phone
        }
        i += 1;
    }
    if group_len < 4 {
        return false; // need a trailing group of at least four digits
    }
    groups += 1;

    let min_digits = if has_plus { 8 } else { 7 };
    (min_digits..=15).contains(&total_digits) && (groups >= 2 || total_digits >= 10)
}

/// Date/currency shapes recognised by the released content extractor
/// (`src-tauri/src/content/detector.rs:160-185` currency regex and
/// `src/lib/utils/content/patterns.ts:36-113` date parsing). Like `ContactKind`, this is a
/// *separate* classifier: it does not extend the ten `ContentType` variants, so no downstream
/// `match` on those variants is affected. The view layer can layer a quick-action (e.g. "view
/// date" / "copy amount") on top; this core crate only provides recognition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    Date,
    Currency,
}

impl ValueKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Date => "date",
            Self::Currency => "currency",
        }
    }
}

/// Detects a single, standalone date or currency value.
///
/// The whole (trimmed) input must be one value -- ordinary prose that merely mentions a date or
/// a price returns `None`, matching `detect_contact_kind`'s conservative stance. Parsing is
/// hand-rolled and uses only `core`/`std`; no new dependency or regex engine is added.
///
/// Date formats mirror `patterns.ts:67-81` / `detector.rs:70-75`:
/// - ISO `YYYY-MM-DD` or `YYYY/MM/DD` (year first, unambiguous);
/// - Chinese `YYYY年M月D日` (year first, unambiguous);
/// - trailing-year `M-D-YYYY` / `M/D/YYYY` with a day/month ambiguity guard: when both readings
///   are valid and different (e.g. `03/04/2024`) the candidate is skipped, matching the released
///   conservative policy (`patterns.ts:73-81`, `detector.rs:266-277`).
///
/// All dates are calendar-validated, including leap years (`detector.rs:280-297`).
///
/// Currency mirrors `detector.rs:160-185`: prefix symbols (`¥ $ € £ USD CNY EUR GBP JPY`) or
/// suffix labels (`元 美元 欧元 英镑 日元 円`) around an amount of the form `\d+(?:[,.]\d+)*`.
pub fn detect_date_or_currency(text: &str) -> Option<ValueKind> {
    let value = text.trim();
    if value.is_empty() {
        return None;
    }
    if parse_iso_or_cn_date(value).is_some() {
        return Some(ValueKind::Date);
    }
    if parse_trailing_year_date(value).is_some() {
        return Some(ValueKind::Date);
    }
    if is_currency(value) {
        return Some(ValueKind::Currency);
    }
    None
}

/// Parses `YYYY-MM-DD`, `YYYY/MM/DD` and `YYYY年M月D日` into a normalised `YYYY-MM-DD` string.
/// Returns `None` for malformed or calendar-invalid values (compare `patterns.ts:36-59,67-72`).
fn parse_iso_or_cn_date(value: &str) -> Option<String> {
    // `get(..4)` (not `split_at(4)`) keeps this panic-free on values whose first bytes are
    // multi-byte, e.g. a CJK-led currency label such as `日元100`.
    let year_part = value.get(..4)?;
    let rest = &value[4..];
    if !year_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: u32 = year_part.parse().ok()?;
    if year == 0 {
        return None;
    }

    let (month_part, day_part) =
        if rest.as_bytes().first() == Some(&b'-') || rest.as_bytes().first() == Some(&b'/') {
            let sep = rest.as_bytes()[0];
            rest[1..].split_once(sep as char)?
        } else if rest.starts_with('年') {
            let without_year = &rest['年'.len_utf8()..];
            let (month, tail) = without_year.split_once('月')?;
            (month, tail.strip_suffix('日')?)
        } else {
            return None;
        };

    if month_part.is_empty()
        || month_part.len() > 2
        || !month_part.bytes().all(|b| b.is_ascii_digit())
        || day_part.is_empty()
        || day_part.len() > 2
        || !day_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let month: u32 = month_part.parse().ok()?;
    let day: u32 = day_part.parse().ok()?;
    if !is_valid_date(year, month, day) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

/// Parses a trailing-year date `M-D-YYYY` or `M/D/YYYY` (both separator chars may differ, as in
/// `patterns.ts:67`/`detector.rs:71`). When both the day-first and month-first readings are valid
/// and different (`03/04/2024`), the released code skips the ambiguous candidate; we return
/// `None` to mirror that conservative policy (`patterns.ts:73-81`, `detector.rs:266-277`).
fn parse_trailing_year_date(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let first_sep = bytes.iter().position(|b| matches!(b, b'-' | b'/'))?;
    let first = &value[..first_sep];
    let after_first = &value[first_sep + 1..];
    let second_sep = after_first.bytes().position(|b| matches!(b, b'-' | b'/'))?;
    let second = &after_first[..second_sep];
    let year_part = &after_first[second_sep + 1..];

    if first.is_empty()
        || first.len() > 2
        || !first.bytes().all(|b| b.is_ascii_digit())
        || second.is_empty()
        || second.len() > 2
        || !second.bytes().all(|b| b.is_ascii_digit())
        || year_part.len() != 4
        || !year_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let a: u32 = first.parse().ok()?;
    let b: u32 = second.parse().ok()?;
    let year: u32 = year_part.parse().ok()?;
    if year == 0 {
        return None;
    }
    let day_first = is_valid_date(year, b, a);
    let month_first = is_valid_date(year, a, b);
    match (day_first, month_first) {
        (true, false) => Some(format!("{year:04}-{b:02}-{a:02}")),
        (false, true) => Some(format!("{year:04}-{a:02}-{b:02}")),
        (true, true) if a == b => Some(format!("{year:04}-{a:02}-{b:02}")),
        // Both readings valid but different -> day/month ambiguous -> skip (released policy).
        (true, true) | (false, false) => None,
    }
}

/// Calendar validation with leap years, mirroring `detector.rs:280-297`.
fn is_valid_date(year: u32, month: u32, day: u32) -> bool {
    if year == 0 || day == 0 {
        return false;
    }
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => return false,
    };
    day <= days_in_month
}

fn is_leap_year(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

/// Recognises the whole input as one currency amount, mirroring `detector.rs:160-185`:
/// a prefix symbol/label or a suffix label adjacent to an amount `\d+(?:[,.]\d+)*`.
fn is_currency(value: &str) -> bool {
    const PREFIX_SYMBOLS: &[&str] = &["¥", "$", "€", "£", "USD", "CNY", "EUR", "GBP", "JPY"];
    const SUFFIX_LABELS: &[&str] = &["元", "美元", "欧元", "英镑", "日元", "円"];

    for symbol in PREFIX_SYMBOLS {
        if let Some(rest) = value.strip_prefix(symbol)
            && is_amount(rest.trim_start())
        {
            return true;
        }
    }
    for label in SUFFIX_LABELS {
        if let Some(head) = value.strip_suffix(label)
            && is_amount(head.trim_end())
        {
            return true;
        }
    }
    false
}

/// Mirrors the released amount token `\d+(?:[,.]\d+)*`: digits with optional `.`/`,` digit groups.
/// Kept deliberately loose on grouping conventions, matching `detector.rs:163-165`.
fn is_amount(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() {
        return false;
    }
    let mut i = 0;
    let mut expect_digit = false;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte.is_ascii_digit() {
            expect_digit = false;
        } else if matches!(byte, b'.' | b',') && !expect_digit {
            expect_digit = true; // a separator must be followed by more digits
        } else {
            return false;
        }
        i += 1;
    }
    !expect_digit // no trailing separator
}

fn is_color(text: &str) -> bool {
    let value = text.trim();
    let hex = value
        .strip_prefix('#')
        .filter(|rest| matches!(rest.len(), 3 | 4 | 6 | 8))
        .is_some_and(|rest| rest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    hex || value.starts_with("rgb(") || value.starts_with("hsl(")
}

fn is_single_url(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let trimmed = text.trim();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && !trimmed.chars().any(char::is_whitespace)
}

fn looks_like_markdown(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("# ")
            || line.starts_with("## ")
            || line.starts_with("- ")
            || line.starts_with("> ")
            || line.starts_with("```")
    })
}

fn looks_like_code(text: &str) -> bool {
    let markers = [
        "fn ",
        "let ",
        "pub ",
        "import ",
        "def ",
        "class ",
        "const ",
        "#include",
        "SELECT ",
        "function ",
    ];
    let matched = text
        .lines()
        .filter(|line| {
            markers
                .iter()
                .any(|marker| line.trim_start().starts_with(marker))
        })
        .count();
    // One marker in a multi-line snippet is likely prose; two or more are likely code.
    matched >= 2 || (matched >= 1 && text.contains('{') && text.contains('}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_kinds_map_to_their_presentation_types() {
        assert_eq!(
            ContentType::detect("image", "https://example.com/x.png"),
            ContentType::Image
        );
        assert_eq!(
            ContentType::detect("file", "# heading"),
            ContentType::MultiFile
        );
        assert_eq!(ContentType::detect("link", "plain text"), ContentType::Link);
    }

    #[test]
    fn signals_distinguish_html_rtf_multifile_and_folder() {
        let signals = ContentSignals {
            storage_kind: "text",
            has_html: true,
            ..Default::default()
        };
        assert_eq!(
            ContentType::from_signals(signals, "plain"),
            ContentType::Html
        );
        let signals = ContentSignals {
            storage_kind: "text",
            has_rtf: true,
            ..Default::default()
        };
        assert_eq!(
            ContentType::from_signals(signals, "plain"),
            ContentType::Rtf
        );
        let signals = ContentSignals {
            storage_kind: "file",
            file_count: 3,
            ..Default::default()
        };
        assert_eq!(
            ContentType::from_signals(signals, ""),
            ContentType::MultiFile
        );
        let signals = ContentSignals {
            storage_kind: "file",
            is_folder: true,
            ..Default::default()
        };
        assert_eq!(ContentType::from_signals(signals, ""), ContentType::Folder);
    }

    #[test]
    fn detects_colors_urls_markdown_and_code() {
        assert_eq!(ContentType::detect("text", "#2576f8"), ContentType::Color);
        assert_eq!(
            ContentType::detect("text", "rgb(30, 40, 50)"),
            ContentType::Color
        );
        assert_eq!(
            ContentType::detect("text", "#fff"),
            ContentType::Color,
            "short hex"
        );
        assert_eq!(
            ContentType::detect("text", "#abcd"),
            ContentType::Color,
            "short hex + alpha"
        );
        assert_ne!(
            ContentType::detect("text", "#zzzzzz"),
            ContentType::Color,
            "invalid hex"
        );
        assert_eq!(
            ContentType::detect("text", "https://example.com/path"),
            ContentType::Link
        );
        assert_eq!(
            ContentType::detect("text", "# Heading\n- item"),
            ContentType::Markdown
        );
        assert_eq!(
            ContentType::detect("text", "fn main() {\n    let x = 1;\n}"),
            ContentType::Code
        );
    }

    #[test]
    fn ordinary_text_stays_plain() {
        assert_eq!(
            ContentType::detect("text", "Meeting notes for tomorrow"),
            ContentType::PlainText
        );
        assert_eq!(
            ContentType::detect("text", "a url inside: https://example.com"),
            ContentType::PlainText
        );
    }

    #[test]
    fn the_ten_types_have_stable_names() {
        let names: Vec<_> = [
            ContentType::PlainText,
            ContentType::Link,
            ContentType::Html,
            ContentType::Rtf,
            ContentType::Image,
            ContentType::MultiFile,
            ContentType::Folder,
            ContentType::Color,
            ContentType::Code,
            ContentType::Markdown,
        ]
        .into_iter()
        .map(ContentType::as_str)
        .collect();
        assert_eq!(
            names,
            vec![
                "text",
                "link",
                "html",
                "rtf",
                "image",
                "multi-file",
                "folder",
                "color",
                "code",
                "markdown"
            ]
        );
    }

    // --- detect_contact_kind ---------------------------------------------------------------

    #[test]
    fn detects_single_email() {
        assert_eq!(
            detect_contact_kind("user@example.com"),
            Some(ContactKind::Email)
        );
        assert_eq!(
            detect_contact_kind("first.last+tag@example.co.uk"),
            Some(ContactKind::Email)
        );
        assert_eq!(ContactKind::Email.as_str(), "email");
    }

    #[test]
    fn detects_single_phone() {
        assert_eq!(detect_contact_kind("13812345678"), Some(ContactKind::Phone));
        assert_eq!(
            detect_contact_kind("+86 10 12345678"),
            Some(ContactKind::Phone)
        );
        assert_eq!(
            detect_contact_kind("(021) 1234 5678"),
            Some(ContactKind::Phone)
        );
        assert_eq!(
            detect_contact_kind("+86 10 1234 5678"),
            Some(ContactKind::Phone)
        );
        assert_eq!(
            detect_contact_kind("010-1234-5678"),
            Some(ContactKind::Phone)
        );
        assert_eq!(ContactKind::Phone.as_str(), "phone");
    }

    #[test]
    fn detects_ipv4_and_ipv6() {
        assert_eq!(detect_contact_kind("192.168.1.1"), Some(ContactKind::Ipv4));
        assert_eq!(
            detect_contact_kind("255.255.255.255"),
            Some(ContactKind::Ipv4)
        );
        assert_eq!(
            detect_contact_kind("2001:0db8:0000:0000:0000:0000:0000:0001"),
            Some(ContactKind::Ipv6)
        );
        assert_eq!(ContactKind::Ipv4.as_str(), "ipv4");
        assert_eq!(ContactKind::Ipv6.as_str(), "ipv6");
    }

    #[test]
    fn contact_kind_does_not_change_content_type() {
        // A bare email/phone/IP is not one of the ten presentation types: it stays plain text,
        // proving the new classifier is additive and does not affect downstream matches.
        assert_eq!(
            ContentType::detect("text", "user@example.com"),
            ContentType::PlainText
        );
        assert_eq!(
            ContentType::detect("text", "192.168.1.1"),
            ContentType::PlainText
        );
    }

    #[test]
    fn ordinary_text_with_an_embedded_contact_is_not_a_contact() {
        assert_eq!(
            detect_contact_kind("Email me at user@example.com please"),
            None
        );
        assert_eq!(detect_contact_kind("call 13812345678 tomorrow"), None);
        assert_eq!(detect_contact_kind("server at 192.168.1.1 is ready"), None);
        assert_eq!(detect_contact_kind("Meeting notes for tomorrow"), None);
        assert_eq!(detect_contact_kind(""), None);
    }

    #[test]
    fn contact_boundaries_reject_malformed_or_ambiguous_values() {
        // Email: TLD must be >=2 letters, no empty/leading-dot domain labels.
        assert_eq!(detect_contact_kind("user@example"), None);
        assert_eq!(detect_contact_kind("user@example.c"), None);
        assert_eq!(detect_contact_kind("user@.com"), None);
        assert_eq!(detect_contact_kind("user@example..com"), None);
        // IPv4: four octets only, each 0..=255.
        assert_eq!(detect_contact_kind("256.1.1.1"), None);
        assert_eq!(detect_contact_kind("192.168.1"), None);
        assert_eq!(detect_contact_kind("192.168.1.1.5"), None);
        // IPv6: exactly eight 1-4 digit hex groups; compressed `::` is intentionally not matched.
        assert_eq!(detect_contact_kind("2001:db8::1"), None);
        assert_eq!(
            detect_contact_kind("2001:0db8:0000:0000:0000:0000:0000:0001"),
            Some(ContactKind::Ipv6)
        );
        assert_eq!(
            detect_contact_kind("2001:0db8:0000:0000:0000:0000:xyz1"),
            None
        );
        // Phone: a bare 4-digit ID, a too-short `+` number and a 16-digit string are not phones.
        assert_eq!(detect_contact_kind("1234"), None);
        assert_eq!(detect_contact_kind("+1 2 34"), None);
        assert_eq!(detect_contact_kind("1234567890123456"), None);
    }

    // --- detect_date_or_currency ------------------------------------------------------------

    #[test]
    fn detects_iso_and_chinese_dates() {
        assert_eq!(detect_date_or_currency("2024-01-15"), Some(ValueKind::Date));
        assert_eq!(detect_date_or_currency("2024/1/5"), Some(ValueKind::Date));
        assert_eq!(
            detect_date_or_currency("2024年01月05日"),
            Some(ValueKind::Date)
        );
        assert_eq!(ValueKind::Date.as_str(), "date");
    }

    #[test]
    fn detects_unambiguous_trailing_year_dates() {
        // 31 cannot be a month -> day-first is the only valid reading.
        assert_eq!(detect_date_or_currency("31/01/2024"), Some(ValueKind::Date));
        assert_eq!(detect_date_or_currency("01/31/2024"), Some(ValueKind::Date));
        assert_eq!(
            detect_date_or_currency("5/5/2024"),
            Some(ValueKind::Date),
            "both readings valid and identical"
        );
    }

    #[test]
    fn rejects_ambiguous_trailing_year_date() {
        // 03/04/2024 reads as both 3 Apr and 4 Mar; released policy skips it (patterns.ts:73-81).
        assert_eq!(detect_date_or_currency("03/04/2024"), None);
        assert_eq!(detect_date_or_currency("03-04-2024"), None);
        assert_eq!(detect_date_or_currency("1-5-2024"), None);
    }

    #[test]
    fn detects_currency_prefix_and_suffix() {
        for value in [
            "¥100",
            "$99.99",
            "€1,234.56",
            "£50",
            "USD 12.5",
            "CNY100",
            "99.99美元",
            "100元",
            "100円",
        ] {
            assert_eq!(
                detect_date_or_currency(value),
                Some(ValueKind::Currency),
                "currency: {value}"
            );
        }
        assert_eq!(ValueKind::Currency.as_str(), "currency");
    }

    #[test]
    fn ordinary_text_and_empty_input_do_not_match() {
        assert_eq!(detect_date_or_currency("Meeting notes for tomorrow"), None);
        assert_eq!(detect_date_or_currency("the price is $99.99 today"), None);
        assert_eq!(detect_date_or_currency("deadline is 2024-01-15 soon"), None);
        assert_eq!(detect_date_or_currency(""), None);
        assert_eq!(detect_date_or_currency("   "), None);
    }

    #[test]
    fn value_kind_does_not_change_content_type() {
        // Bare dates/currency are not among the ten presentation types: they stay plain text,
        // proving the new classifier is additive and leaves downstream matches untouched.
        assert_eq!(
            ContentType::detect("text", "2024-01-15"),
            ContentType::PlainText
        );
        assert_eq!(
            ContentType::detect("text", "$99.99"),
            ContentType::PlainText
        );
    }

    #[test]
    fn date_and_currency_boundaries_reject_malformed_values() {
        // Invalid calendars.
        assert_eq!(detect_date_or_currency("2023-02-29"), None);
        assert_eq!(detect_date_or_currency("2024-04-31"), None);
        assert_eq!(detect_date_or_currency("2024-13-01"), None);
        assert_eq!(detect_date_or_currency("2024-00-10"), None);
        assert_eq!(detect_date_or_currency("0000-01-01"), None);
        // Leap years are validated.
        assert_eq!(detect_date_or_currency("2024-02-29"), Some(ValueKind::Date));
        assert_eq!(detect_date_or_currency("2023-02-29"), None);
        // Trailing garbage / wrong shapes.
        assert_eq!(detect_date_or_currency("2024-1"), None);
        assert_eq!(detect_date_or_currency("2024-01-15T00:00"), None);
        assert_eq!(detect_date_or_currency("31/31/2024"), None);
        // Currency: a symbol with no amount, or an amount with no label.
        assert_eq!(detect_date_or_currency("$"), None);
        assert_eq!(detect_date_or_currency("123.45"), None);
        assert_eq!(detect_date_or_currency("12..34元"), None);
        assert_eq!(detect_date_or_currency("100.元"), None);
    }
}
