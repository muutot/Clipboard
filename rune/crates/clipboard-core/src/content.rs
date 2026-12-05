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
    let mut parts = value.split('.');
    let mut count = 0;
    loop {
        let Some(part) = parts.next() else { break };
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
            !group.is_empty()
                && group.len() <= 4
                && group.bytes().all(|b| b.is_ascii_hexdigit())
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
        assert_eq!(detect_contact_kind("255.255.255.255"), Some(ContactKind::Ipv4));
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
        assert_eq!(
            detect_contact_kind("server at 192.168.1.1 is ready"),
            None
        );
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
        assert_eq!(detect_contact_kind("2001:0db8:0000:0000:0000:0000:xyz1"), None);
        // Phone: a bare 4-digit ID, a too-short `+` number and a 16-digit string are not phones.
        assert_eq!(detect_contact_kind("1234"), None);
        assert_eq!(detect_contact_kind("+1 2 34"), None);
        assert_eq!(detect_contact_kind("1234567890123456"), None);
    }
}
