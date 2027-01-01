use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Local, LocalResult, NaiveDate, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;
use std::sync::LazyLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextTransform {
    pub input: String,
    pub operation: TransformOperation,
    pub result: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransformError {
    InvalidJson,
    InvalidBase64,
    InvalidBase64Utf8,
    InvalidUrlEncoding,
    InvalidTimestamp,
}

impl fmt::Display for TransformError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            TransformError::InvalidJson => "input is not valid JSON",
            TransformError::InvalidBase64 => "input is not valid Base64",
            TransformError::InvalidBase64Utf8 => "Base64 output is not valid UTF-8 text",
            TransformError::InvalidUrlEncoding => "input contains invalid URL percent encoding",
            TransformError::InvalidTimestamp => {
                "input is neither a Unix timestamp nor a supported date"
            }
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for TransformError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransformOperation {
    StripWhitespace,
    StripNewlines,
    ToUpperCase,
    ToLowerCase,
    JsonFormat,
    JsonCompact,
    Base64Encode,
    Base64Decode,
    UrlEncode,
    UrlDecode,
    Md5,
    Sha256,
    Sha512,
    TrimWhitespace,
    CollapseWhitespace,
    StripUrlTrackingParams,
    CleanPaste,
    StripHtml,
    StripMarkdown,
    RemoveBlankLines,
    SortLines,
    DedupeLines,
    Timestamp,
}

impl TransformOperation {
    pub fn apply(&self, input: &str) -> Result<String, TransformError> {
        match self {
            TransformOperation::StripWhitespace => Ok(strip_whitespace(input)),
            TransformOperation::StripNewlines => Ok(strip_newlines(input)),
            TransformOperation::ToUpperCase => Ok(input.to_uppercase()),
            TransformOperation::ToLowerCase => Ok(input.to_lowercase()),
            TransformOperation::JsonFormat => reformat_json(input, true),
            TransformOperation::JsonCompact => reformat_json(input, false),
            TransformOperation::Base64Encode => Ok(STANDARD.encode(input.as_bytes())),
            TransformOperation::Base64Decode => base64_decode(input),
            TransformOperation::UrlEncode => Ok(urlencoding::encode(input).into_owned()),
            TransformOperation::UrlDecode => urlencoding_decode(input),
            TransformOperation::Md5 => Ok(md5_hash(input)),
            TransformOperation::Sha256 => Ok(sha256_hash(input)),
            TransformOperation::Sha512 => Ok(sha512_hash(input)),
            TransformOperation::TrimWhitespace => Ok(trim_whitespace(input)),
            TransformOperation::CollapseWhitespace => Ok(collapse_whitespace(input)),
            TransformOperation::StripUrlTrackingParams => Ok(strip_url_tracking_params(input)),
            TransformOperation::CleanPaste => Ok(clean_paste(input)),
            TransformOperation::StripHtml => Ok(strip_html(input)),
            TransformOperation::StripMarkdown => Ok(strip_markdown(input)),
            TransformOperation::RemoveBlankLines => Ok(remove_blank_lines(input)),
            TransformOperation::SortLines => Ok(sort_lines(input)),
            TransformOperation::DedupeLines => Ok(dedupe_lines(input)),
            TransformOperation::Timestamp => convert_timestamp(input),
        }
    }
}

fn strip_whitespace(input: &str) -> String {
    input.chars().filter(|c| !c.is_whitespace()).collect()
}

fn strip_newlines(input: &str) -> String {
    input.replace('\r', "").replace('\n', " ")
}

fn trim_whitespace(input: &str) -> String {
    input.trim().to_owned()
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

static RE_URL_IN_TEXT: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"https?://[^\s<>{}|\^`\[\]]+").unwrap());

/// URL query keys that are advertising/analytics trackers rather than content.
fn is_tracking_key(key: &str) -> bool {
    const TRACKING_KEYS: &[&str] = &[
        "fbclid", "gclid", "msclkid", "twclid", "igshid", "dclid", "yclid", "scid", "wbraid",
        "gbraid", "mc_cid", "mc_eid", "_hsenc", "_hsmi", "__hssc", "__hstc", "__hsfp", "spm",
        "ref", "ref_src", "ref_url",
    ];
    key.starts_with("utm_") || TRACKING_KEYS.contains(&key)
}

/// Removes known tracking parameters from a single URL, preserving parameter
/// order and any fragment.
fn strip_url_tracking_params_from_url(url: &str) -> String {
    // A '?' after '#' belongs to the fragment (often an SPA route), not to
    // the URL query. Preserve that fragment byte-for-byte.
    let (before_fragment, fragment) = match url.find('#') {
        Some(index) => (&url[..index], &url[index..]),
        None => (url, ""),
    };
    let Some(question_index) = before_fragment.find('?') else {
        return url.to_owned();
    };

    let (scheme_and_path, query) = before_fragment.split_at(question_index);
    let query = &query[1..];

    let kept = query
        .split('&')
        .filter(|parameter| {
            let key = parameter.split('=').next().unwrap_or("");
            let decoded = urlencoding::decode(key)
                .map(|value| value.into_owned())
                .unwrap_or_else(|_| key.to_owned());
            !is_tracking_key(&decoded.to_ascii_lowercase())
        })
        .collect::<Vec<_>>();

    if kept.is_empty() {
        return format!("{scheme_and_path}{fragment}");
    }

    format!("{scheme_and_path}?{}{fragment}", kept.join("&"))
}

fn strip_url_tracking_params(input: &str) -> String {
    RE_URL_IN_TEXT
        .replace_all(input, |captures: &regex_lite::Captures<'_>| {
            let url = captures.get(0).map(|m| m.as_str()).unwrap_or("");
            let cleaned = strip_url_tracking_params_from_url(url);
            if cleaned == url {
                url.to_owned()
            } else {
                cleaned
            }
        })
        .into_owned()
}

/// Paste cleaning pipeline: trim surrounding whitespace, collapse internal
/// whitespace runs to a single space, then remove URL tracking parameters.
pub fn clean_paste(input: &str) -> String {
    let trimmed = trim_whitespace(input);
    let collapsed = collapse_whitespace(&trimmed);
    strip_url_tracking_params(&collapsed)
}

/// Validates JSON and then re-typesets the original bytes without decoding into
/// a map/value. This preserves object key order, duplicate keys, and number
/// literals (`1.10` stays `1.10`) while removing or normalizing whitespace.
fn reformat_json(input: &str, pretty: bool) -> Result<String, TransformError> {
    serde_json::from_str::<serde_json::Value>(input).map_err(|_| TransformError::InvalidJson)?;
    Ok(format_validated_json(input.as_bytes(), pretty))
}

fn format_validated_json(bytes: &[u8], pretty: bool) -> String {
    let mut output = Vec::with_capacity(if pretty { bytes.len() * 2 } else { bytes.len() });
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut index = 0usize;

    while index < bytes.len() {
        let byte = bytes[index];
        index += 1;
        if in_string {
            output.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }

        match byte {
            b'"' => {
                in_string = true;
                output.push(byte);
            }
            b'{' | b'[' => {
                output.push(byte);
                let mut next = index;
                while next < bytes.len() && is_json_whitespace(bytes[next]) {
                    next += 1;
                }
                let closing = if byte == b'{' { b'}' } else { b']' };
                if next < bytes.len() && bytes[next] == closing {
                    output.push(bytes[next]);
                    index = next + 1;
                } else {
                    depth += 1;
                    push_newline_indent(&mut output, depth, pretty);
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                push_newline_indent(&mut output, depth, pretty);
                output.push(byte);
            }
            b',' => {
                output.push(byte);
                push_newline_indent(&mut output, depth, pretty);
            }
            b':' => {
                output.push(byte);
                if pretty {
                    output.push(b' ');
                }
            }
            _ if is_json_whitespace(byte) => {}
            _ => output.push(byte),
        }
    }

    String::from_utf8(output).expect("reformatting a UTF-8 JSON string preserves UTF-8")
}

fn push_newline_indent(output: &mut Vec<u8>, depth: usize, pretty: bool) {
    if !pretty {
        return;
    }
    output.push(b'\n');
    for _ in 0..depth * 2 {
        output.push(b' ');
    }
}

fn is_json_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

fn base64_decode(input: &str) -> Result<String, TransformError> {
    let mut normalized = Vec::with_capacity(input.len() + 4);
    for character in input.chars() {
        if character.is_whitespace() {
            continue;
        }
        if !character.is_ascii() {
            return Err(TransformError::InvalidBase64);
        }
        let byte = match character {
            '-' => b'+',
            '_' => b'/',
            other => other as u8,
        };
        normalized.push(byte);
    }
    if normalized.is_empty() || normalized.len() % 4 == 1 {
        return Err(TransformError::InvalidBase64);
    }
    let padding = (4 - normalized.len() % 4) % 4;
    normalized.extend(std::iter::repeat_n(b'=', padding));
    let bytes = STANDARD
        .decode(&normalized)
        .map_err(|_| TransformError::InvalidBase64)?;
    String::from_utf8(bytes).map_err(|_| TransformError::InvalidBase64Utf8)
}

fn urlencoding_decode(input: &str) -> Result<String, TransformError> {
    urlencoding::decode(input)
        .map(|value| value.into_owned())
        .map_err(|_| TransformError::InvalidUrlEncoding)
}

static RE_HTML_BREAK: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"(?i)<br\s*/?>").unwrap());
static RE_HTML_BLOCK_END: LazyLock<regex_lite::Regex> = LazyLock::new(|| {
    regex_lite::Regex::new(r"(?i)</(?:p|div|li|h[1-6]|tr|section|article)>").unwrap()
});
static RE_HTML_TAG: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"<[^>]+>").unwrap());

fn strip_html(input: &str) -> String {
    let with_breaks = RE_HTML_BREAK.replace_all(input, "\n");
    let with_blocks = RE_HTML_BLOCK_END.replace_all(&with_breaks, "\n");
    let without_tags = RE_HTML_TAG.replace_all(&with_blocks, "");
    decode_html_entities_once(&without_tags).trim().to_owned()
}

/// Decodes known named and numeric HTML entities in one forward pass. An
/// encoded entity such as `&amp;lt;` becomes literal `&lt;` instead of being
/// decoded a second time.
fn decode_html_entities_once(input: &str) -> String {
    const NAMED: &[(&str, char)] = &[
        ("&nbsp;", ' '),
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&#39;", '\''),
        ("&apos;", '\''),
        ("&mdash;", '—'),
        ("&ndash;", '–'),
    ];

    let mut result = String::with_capacity(input.len());
    let mut index = 0usize;
    while index < input.len() {
        let rest = &input[index..];
        let Some(character) = rest.chars().next() else {
            break;
        };
        if character != '&' {
            result.push(character);
            index += character.len_utf8();
            continue;
        }

        let window_end = (index + 16).min(input.len());
        let entity_len = input.as_bytes()[index..window_end]
            .iter()
            .position(|byte| *byte == b';')
            .map(|offset| offset + 1);
        if let Some(length) = entity_len {
            let entity = &input[index..index + length];
            let replacement = NAMED
                .iter()
                .find(|(name, _)| *name == entity)
                .map(|(_, replacement)| *replacement)
                .or_else(|| decode_numeric_entity(entity));
            if let Some(replacement) = replacement {
                result.push(replacement);
                index += length;
                continue;
            }
        }

        result.push('&');
        index += 1;
    }
    result
}

fn decode_numeric_entity(entity: &str) -> Option<char> {
    let body = entity.strip_prefix("&#")?.strip_suffix(';')?;
    if let Some(hex) = body.strip_prefix('x').or_else(|| body.strip_prefix('X')) {
        if hex.is_empty() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        return char::from_u32(u32::from_str_radix(hex, 16).ok()?);
    }
    if body.is_empty() || !body.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    char::from_u32(body.parse::<u32>().ok()?)
}

static RE_MD_FENCE: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"(?m)^[ \t]*(?:```|~~~).*$").unwrap());
static RE_MD_IMAGE: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"!\[([^\]]*)\]\([^)]*\)").unwrap());
static RE_MD_LINK: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"\[([^\]]*)\]\([^)]*\)").unwrap());
static RE_MD_INLINE_CODE: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"`([^`]*)`").unwrap());
static RE_MD_HR: LazyLock<regex_lite::Regex> = LazyLock::new(|| {
    regex_lite::Regex::new(
        r"(?m)^[ \t]*(?:-[ \t]*){3,}$|^[ \t]*(?:\*[ \t]*){3,}$|^[ \t]*(?:_[ \t]*){3,}$",
    )
    .unwrap()
});
static RE_MD_HEADING: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"(?m)^[ \t]{0,3}#{1,6}[ \t]*").unwrap());
static RE_MD_QUOTE: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"(?m)^[ \t]{0,3}>[ \t]?").unwrap());
static RE_MD_TASK: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"(?m)^[ \t]*[-*+][ \t]+\[[ xX]\][ \t]*").unwrap());
static RE_MD_UNORDERED: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"(?m)^[ \t]*[-*+][ \t]+").unwrap());
static RE_MD_ORDERED: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"(?m)^[ \t]*\d+\.[ \t]+").unwrap());
static RE_MD_BOLD_ITALIC: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"\*\*\*(.+?)\*\*\*").unwrap());
static RE_MD_BOLD: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"\*\*(.+?)\*\*").unwrap());
static RE_MD_ITALIC: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"\*(.+?)\*").unwrap());
static RE_MD_BOLD_UNDERSCORE: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"__([^_]+)__").unwrap());
static RE_MD_STRIKE: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"~~(.+?)~~").unwrap());
static RE_MD_BLANK_RUN: LazyLock<regex_lite::Regex> =
    LazyLock::new(|| regex_lite::Regex::new(r"\n{3,}").unwrap());

fn strip_markdown(input: &str) -> String {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut result = normalized;

    result = RE_MD_FENCE.replace_all(&result, "").into_owned();
    result = RE_MD_IMAGE.replace_all(&result, "$1").into_owned();
    result = RE_MD_LINK.replace_all(&result, "$1").into_owned();
    result = RE_MD_INLINE_CODE.replace_all(&result, "$1").into_owned();
    result = RE_MD_HR.replace_all(&result, "").into_owned();
    result = RE_MD_HEADING.replace_all(&result, "").into_owned();
    result = RE_MD_QUOTE.replace_all(&result, "").into_owned();
    result = RE_MD_TASK.replace_all(&result, "").into_owned();
    result = RE_MD_UNORDERED.replace_all(&result, "").into_owned();
    result = RE_MD_ORDERED.replace_all(&result, "").into_owned();
    result = RE_MD_BOLD_ITALIC.replace_all(&result, "$1").into_owned();
    result = RE_MD_BOLD.replace_all(&result, "$1").into_owned();
    result = RE_MD_ITALIC.replace_all(&result, "$1").into_owned();
    result = RE_MD_BOLD_UNDERSCORE
        .replace_all(&result, "$1")
        .into_owned();
    result = strip_underscore_emphasis(&result);
    result = RE_MD_STRIKE.replace_all(&result, "$1").into_owned();
    result = RE_MD_BLANK_RUN.replace_all(&result, "\n\n").into_owned();
    result.trim().to_owned()
}

/// Removes `_italic_` markers while leaving identifiers such as `snake_case`
/// untouched. `regex-lite` has no lookaround, so boundaries are checked on
/// characters directly.
fn strip_underscore_emphasis(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut result = String::with_capacity(input.len());
    let mut index = 0usize;
    while index < chars.len() {
        let current = chars[index];
        if current == '_' && index + 1 < chars.len() {
            let next = chars[index + 1];
            let previous_is_word =
                index > 0 && (chars[index - 1].is_alphanumeric() || chars[index - 1] == '_');
            if !next.is_whitespace() && next != '_' && !previous_is_word {
                let mut closing = None;
                let mut cursor = index + 1;
                while cursor < chars.len() && chars[cursor] != '\n' {
                    if chars[cursor] == '_' {
                        let after_is_word = chars
                            .get(cursor + 1)
                            .is_some_and(|value| value.is_alphanumeric() || *value == '_');
                        if !after_is_word {
                            closing = Some(cursor);
                            break;
                        }
                    }
                    cursor += 1;
                }
                if let Some(closing) = closing {
                    for character in &chars[index + 1..closing] {
                        result.push(*character);
                    }
                    index = closing + 1;
                    continue;
                }
            }
        }
        result.push(current);
        index += 1;
    }
    result
}

fn normalized_lines(input: &str) -> (String, bool) {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let trailing_newline = normalized.ends_with('\n');
    (normalized, trailing_newline)
}

fn remove_blank_lines(input: &str) -> String {
    let (normalized, _) = normalized_lines(input);
    normalized
        .split('\n')
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn sort_lines(input: &str) -> String {
    let (normalized, trailing_newline) = normalized_lines(input);
    let mut lines: Vec<&str> = normalized.split('\n').collect();
    if trailing_newline {
        lines.pop();
    }
    lines.sort_by(|left, right| compare_natural_casefold(left, right));
    let mut output = lines.join("\n");
    if trailing_newline {
        output.push('\n');
    }
    output
}

fn dedupe_lines(input: &str) -> String {
    let (normalized, trailing_newline) = normalized_lines(input);
    let mut lines: Vec<&str> = normalized.split('\n').collect();
    if trailing_newline {
        lines.pop();
    }
    let mut seen = std::collections::HashSet::new();
    let unique = lines
        .into_iter()
        .filter(|line| seen.insert(*line))
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = unique;
    if trailing_newline {
        output.push('\n');
    }
    output
}

/// Case-insensitive natural ordering used for line sorting. It mirrors the
/// numeric-aware intent of localized standard sorting without adding an ICU
/// dependency: ASCII digit runs compare by numeric value, other characters by
/// lowercase code point, and stable sorting preserves ties.
fn compare_natural_casefold(left: &str, right: &str) -> Ordering {
    let left: Vec<char> = left.chars().flat_map(char::to_lowercase).collect();
    let right: Vec<char> = right.chars().flat_map(char::to_lowercase).collect();
    let mut left_index = 0usize;
    let mut right_index = 0usize;
    while left_index < left.len() && right_index < right.len() {
        if left[left_index].is_ascii_digit() && right[right_index].is_ascii_digit() {
            let left_start = left_index;
            while left_index < left.len() && left[left_index].is_ascii_digit() {
                left_index += 1;
            }
            let right_start = right_index;
            while right_index < right.len() && right[right_index].is_ascii_digit() {
                right_index += 1;
            }
            let left_digits: String = left[left_start..left_index].iter().collect();
            let right_digits: String = right[right_start..right_index].iter().collect();
            let left_trimmed = left_digits.trim_start_matches('0');
            let right_trimmed = right_digits.trim_start_matches('0');
            let ordering = left_trimmed
                .len()
                .cmp(&right_trimmed.len())
                .then_with(|| left_trimmed.cmp(right_trimmed));
            if ordering != Ordering::Equal {
                return ordering;
            }
            continue;
        }
        let ordering = left[left_index].cmp(&right[right_index]);
        if ordering != Ordering::Equal {
            return ordering;
        }
        left_index += 1;
        right_index += 1;
    }
    left.len().cmp(&right.len())
}

fn convert_timestamp(input: &str) -> Result<String, TransformError> {
    let text = input.trim();
    if text.is_empty() {
        return Err(TransformError::InvalidTimestamp);
    }

    let digits = text.strip_prefix('-').unwrap_or(text);
    if !digits.is_empty() && digits.len() <= 16 && digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        let value: i64 = text.parse().map_err(|_| TransformError::InvalidTimestamp)?;
        let is_milliseconds = digits.len() >= 12;
        let date = if is_milliseconds {
            Local.timestamp_millis_opt(value).single()
        } else {
            Local.timestamp_opt(value, 0).single()
        }
        .ok_or(TransformError::InvalidTimestamp)?;
        if is_milliseconds {
            return Ok(format!(
                "{}.{:03}",
                date.format("%Y-%m-%d %H:%M:%S"),
                date.timestamp_subsec_millis()
            ));
        }
        return Ok(date.format("%Y-%m-%d %H:%M:%S").to_string());
    }

    let parsed = parse_date(text).ok_or(TransformError::InvalidTimestamp)?;
    Ok(parsed.timestamp().to_string())
}

fn parse_date(input: &str) -> Option<DateTime<Local>> {
    if let Ok(date) = DateTime::parse_from_rfc3339(input) {
        return Some(date.with_timezone(&Local));
    }

    const DATETIME_FORMATS: &[&str] = &[
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
        "%Y/%m/%d %H:%M:%S%.f",
        "%Y/%m/%d %H:%M:%S",
        "%Y/%m/%d %H:%M",
    ];
    for format in DATETIME_FORMATS {
        if let Ok(naive) = NaiveDateTime::parse_from_str(input, format) {
            if let Some(local) = local_from_naive(naive) {
                return Some(local);
            }
        }
    }

    const DATE_FORMATS: &[&str] = &["%Y-%m-%d", "%Y/%m/%d"];
    for format in DATE_FORMATS {
        if let Ok(date) = NaiveDate::parse_from_str(input, format) {
            let naive = date.and_hms_opt(0, 0, 0)?;
            if let Some(local) = local_from_naive(naive) {
                return Some(local);
            }
        }
    }
    None
}

fn local_from_naive(naive: NaiveDateTime) -> Option<DateTime<Local>> {
    match Local.from_local_datetime(&naive) {
        LocalResult::Single(date) => Some(date),
        LocalResult::Ambiguous(earliest, _) => Some(earliest),
        LocalResult::None => None,
    }
}

fn md5_hash(input: &str) -> String {
    use md5::Digest;
    let mut hasher = md5::Md5::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

fn sha256_hash(input: &str) -> String {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

fn sha512_hash(input: &str) -> String {
    use sha2::Digest;
    let mut hasher = sha2::Sha512::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(operation: TransformOperation, input: &str) -> String {
        operation
            .apply(input)
            .unwrap_or_else(|error| panic!("{operation:?} rejected input: {error}"))
    }

    #[test]
    fn tracking_cleanup_preserves_question_marks_inside_fragments() {
        for (input, expected) in [
            (
                "https://example.com/#/page?utm_source=route&id=7",
                "https://example.com/#/page?utm_source=route&id=7",
            ),
            (
                "https://example.com/?utm_source=mail#/page?utm_source=route",
                "https://example.com/#/page?utm_source=route",
            ),
            (
                "https://example.com/?id=7&utm_source=mail#section?x=1",
                "https://example.com/?id=7#section?x=1",
            ),
        ] {
            assert_eq!(
                apply(TransformOperation::StripUrlTrackingParams, input),
                expected
            );
            assert_eq!(clean_paste(input), expected);
        }
    }

    #[test]
    fn strip_whitespace_removes_spaces_and_tabs() {
        assert_eq!(apply(TransformOperation::StripWhitespace, "a b\tc"), "abc");
    }

    #[test]
    fn strip_newlines_replaces_with_space() {
        assert_eq!(
            apply(TransformOperation::StripNewlines, "line1\r\nline2"),
            "line1 line2"
        );
    }

    #[test]
    fn to_upper_and_lower() {
        assert_eq!(apply(TransformOperation::ToUpperCase, "hello"), "HELLO");
        assert_eq!(apply(TransformOperation::ToLowerCase, "HELLO"), "hello");
    }

    #[test]
    fn json_format_pretty_prints_while_preserving_order_and_numbers() {
        let input = r#"{"b":1.10,"a":[1, 2,{}], "s":"x, {y}: \"z\"","e":[ ]}"#;
        let result = apply(TransformOperation::JsonFormat, input);
        assert_eq!(
            result,
            "{\n  \"b\": 1.10,\n  \"a\": [\n    1,\n    2,\n    {}\n  ],\n  \"s\": \"x, {y}: \\\"z\\\"\",\n  \"e\": []\n}"
        );
    }

    #[test]
    fn json_compact_removes_whitespace_outside_strings() {
        let input = "{\n  \"名字\" : \"张 三\",\r\n  \"n\" : [ 1 , 2 ]\n}";
        assert_eq!(
            apply(TransformOperation::JsonCompact, input),
            r#"{"名字":"张 三","n":[1,2]}"#
        );
    }

    #[test]
    fn json_operations_reject_invalid_json() {
        for operation in [
            TransformOperation::JsonFormat,
            TransformOperation::JsonCompact,
        ] {
            assert_eq!(
                operation.apply("{name: 1}"),
                Err(TransformError::InvalidJson)
            );
            assert_eq!(
                operation.apply("not json"),
                Err(TransformError::InvalidJson)
            );
        }
    }

    #[test]
    fn base64_encode_decode_roundtrip() {
        let original = "hello world";
        let encoded = apply(TransformOperation::Base64Encode, original);
        assert_eq!(apply(TransformOperation::Base64Decode, &encoded), original);
    }

    #[test]
    fn base64_decode_accepts_url_safe_unpadded_and_whitespace() {
        assert_eq!(
            apply(TransformOperation::Base64Decode, " Pz8-Pg== \n"),
            "??>>"
        );
        assert_eq!(apply(TransformOperation::Base64Decode, "Pz8-Pg"), "??>>");
        assert_eq!(
            TransformOperation::Base64Decode.apply(""),
            Err(TransformError::InvalidBase64)
        );
        assert_eq!(
            TransformOperation::Base64Decode.apply("不是 base64"),
            Err(TransformError::InvalidBase64)
        );
        assert_eq!(
            TransformOperation::Base64Decode.apply("/w=="),
            Err(TransformError::InvalidBase64Utf8)
        );
    }

    #[test]
    fn url_encode_decode_roundtrip() {
        let original = "hello world & more";
        let encoded = apply(TransformOperation::UrlEncode, original);
        assert_eq!(apply(TransformOperation::UrlDecode, &encoded), original);
    }

    #[test]
    fn url_decode_rejects_invalid_percent_encoding() {
        assert_eq!(
            TransformOperation::UrlDecode.apply("%E4%B8"),
            Err(TransformError::InvalidUrlEncoding)
        );
    }

    #[test]
    fn hash_operations_produce_hex() {
        let md5 = apply(TransformOperation::Md5, "hello");
        assert_eq!(md5.len(), 32);

        let sha256 = apply(TransformOperation::Sha256, "hello");
        assert_eq!(sha256.len(), 64);

        let sha512 = apply(TransformOperation::Sha512, "hello");
        assert_eq!(sha512.len(), 128);
    }

    #[test]
    fn trim_whitespace_removes_leading_and_trailing_whitespace() {
        assert_eq!(
            apply(TransformOperation::TrimWhitespace, "  hello world\r\n"),
            "hello world"
        );
        assert_eq!(apply(TransformOperation::TrimWhitespace, "  "), "");
    }

    #[test]
    fn collapse_whitespace_replaces_runs_with_single_space() {
        assert_eq!(
            apply(TransformOperation::CollapseWhitespace, "a  b\t\tc\r\nd"),
            "a b c d"
        );
        assert_eq!(
            apply(TransformOperation::CollapseWhitespace, "   spaced   "),
            "spaced"
        );
    }

    #[test]
    fn strip_url_tracking_params_removes_common_tracking_params() {
        let url = "https://example.com/page?a=1&utm_source=news&fbclid=abc&ref=nav&b=2";
        assert_eq!(
            apply(TransformOperation::StripUrlTrackingParams, url),
            "https://example.com/page?a=1&b=2"
        );
    }

    #[test]
    fn strip_url_tracking_params_keeps_urls_without_query() {
        let url = "https://example.com/page";
        assert_eq!(apply(TransformOperation::StripUrlTrackingParams, url), url);
    }

    #[test]
    fn strip_url_tracking_params_preserves_fragment_and_order() {
        let url = "https://example.com/?utm_medium=email&keep=1#section";
        assert_eq!(
            apply(TransformOperation::StripUrlTrackingParams, url),
            "https://example.com/?keep=1#section"
        );
    }

    #[test]
    fn clean_paste_trims_collapses_and_strips_tracking_params() {
        let input = "  https://example.com/page?utm_campaign=x&id=7   \r\n";
        assert_eq!(
            apply(TransformOperation::CleanPaste, input),
            "https://example.com/page?id=7"
        );
        assert_eq!(
            apply(TransformOperation::CleanPaste, "  plain  text  "),
            "plain text"
        );
    }

    #[test]
    fn strip_html_removes_tags_and_decodes_entities_once() {
        let input = "<p>Hello &amp;lt;world&amp;gt;<br><b>Bye</b></p>&#x4F60;&#22909;";
        assert_eq!(
            apply(TransformOperation::StripHtml, input),
            "Hello &lt;world&gt;\nBye\n你好"
        );
        assert_eq!(
            apply(
                TransformOperation::StripHtml,
                "<div>a &amp; b</div><div>c</div>"
            ),
            "a & b\nc"
        );
        assert_eq!(
            apply(TransformOperation::StripHtml, "a & 你好 &amp"),
            "a & 你好 &amp"
        );
    }

    #[test]
    fn strip_markdown_removes_common_markup() {
        let input = "# Title\n\n> quote\n- item\n1. one\n- [x] done\n\n---\n\n**bold** *italic* ~~strike~~ `code` [link](https://x) ![alt](img.png)\n\n_under_ and snake_case_name";
        assert_eq!(
            apply(TransformOperation::StripMarkdown, input),
            "Title\n\nquote\nitem\none\ndone\n\nbold italic strike code link alt\n\nunder and snake_case_name"
        );
    }

    #[test]
    fn remove_blank_lines_filters_whitespace_only_lines() {
        assert_eq!(
            apply(TransformOperation::RemoveBlankLines, "a\r\n  \n\nb\n"),
            "a\nb"
        );
    }

    #[test]
    fn sort_lines_is_case_insensitive_natural_and_keeps_trailing_newline() {
        assert_eq!(
            apply(TransformOperation::SortLines, "item10\r\nItem2\nitem1\n"),
            "item1\nItem2\nitem10\n"
        );
    }

    #[test]
    fn dedupe_lines_preserves_first_occurrence_and_trailing_newline() {
        assert_eq!(
            apply(TransformOperation::DedupeLines, "b\na\nb\n"),
            "b\na\n"
        );
    }

    #[test]
    fn timestamp_converts_seconds_and_milliseconds_to_local_dates() {
        let seconds = 1_793_000_000i64;
        let expected_seconds = Local
            .timestamp_opt(seconds, 0)
            .single()
            .unwrap()
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        assert_eq!(
            apply(TransformOperation::Timestamp, &seconds.to_string()),
            expected_seconds
        );

        let millis = 1_793_000_000_123i64;
        let expected_millis = format!(
            "{}.{:03}",
            Local
                .timestamp_millis_opt(millis)
                .single()
                .unwrap()
                .format("%Y-%m-%d %H:%M:%S"),
            123
        );
        assert_eq!(
            apply(TransformOperation::Timestamp, &millis.to_string()),
            expected_millis
        );
    }

    #[test]
    fn timestamp_converts_dates_to_unix_seconds() {
        assert_eq!(
            apply(TransformOperation::Timestamp, "2026-10-26T07:33:20Z"),
            "1793000000"
        );
        assert_eq!(
            apply(TransformOperation::Timestamp, "2026-10-26T15:33:20.5+08:00"),
            "1793000000"
        );
        let local_seconds = Local
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(2026, 10, 26)
                    .unwrap()
                    .and_hms_opt(15, 33, 20)
                    .unwrap(),
            )
            .earliest()
            .unwrap()
            .timestamp()
            .to_string();
        assert_eq!(
            apply(TransformOperation::Timestamp, "2026-10-26 15:33:20"),
            local_seconds
        );
        assert_eq!(
            apply(TransformOperation::Timestamp, "2026/10/26"),
            Local
                .from_local_datetime(
                    &NaiveDate::from_ymd_opt(2026, 10, 26)
                        .unwrap()
                        .and_hms_opt(0, 0, 0)
                        .unwrap(),
                )
                .earliest()
                .unwrap()
                .timestamp()
                .to_string()
        );
        assert_eq!(
            TransformOperation::Timestamp.apply("明天"),
            Err(TransformError::InvalidTimestamp)
        );
        assert_eq!(
            TransformOperation::Timestamp.apply("2026-13-40"),
            Err(TransformError::InvalidTimestamp)
        );
    }
}
