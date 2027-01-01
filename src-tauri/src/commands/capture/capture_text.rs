//! Text-capture preparation: rich-only fallbacks, truncation flags and the
//! metadata blob written alongside text/link rows.
//!
//! `platform::clipboard_snapshot` bounds plain text at the configured
//! `max_text_capture_bytes` and reports the original length when it had to
//! truncate. This module turns the snapshot fields into the stored record:
//!
//! - a truncated plain-text capture drops HTML/RTF so every paste form
//!   matches the stored prefix;
//! - a capture carrying only rich HTML/RTF (no plain text representation)
//!   still stores the rich payload plus a readable plain-text fallback;
//! - the truncation marker and original size are merged into the same
//!   versioned `metadata_json` object as web-source attribution.

/// Prepared text-capture payload before the worker classifies and saves it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PreparedCaptureText {
    pub text: String,
    pub html: Option<String>,
    pub rtf: Option<String>,
    /// UTF-8 byte length before the plain text was cut to the capture limit.
    pub truncated_original_bytes: Option<usize>,
}

pub(super) fn prepare_capture_text(
    text: Option<String>,
    text_truncated_bytes: Option<usize>,
    html: Option<String>,
    rtf: Option<String>,
) -> Option<PreparedCaptureText> {
    if let Some(text) = text.filter(|value| !value.is_empty()) {
        let truncated = text_truncated_bytes.is_some();
        return Some(PreparedCaptureText {
            text,
            // Rich fragments describe the untruncated source; keeping them
            // would let formatted paste emit bytes beyond the saved prefix.
            html: if truncated { None } else { html },
            rtf: if truncated { None } else { rtf },
            truncated_original_bytes: text_truncated_bytes,
        });
    }

    let fallback = html
        .as_deref()
        .and_then(html_to_plain_text)
        .or_else(|| rtf.as_deref().and_then(rtf_to_plain_text))?;
    Some(PreparedCaptureText {
        text: fallback,
        html,
        rtf,
        truncated_original_bytes: None,
    })
}

/// Classifies a raw text snapshot into the stored `(kind name, content hash)`
/// identity. Mirrors the capture worker's text classification so the
/// clipboard-clearing matcher and the capture pipeline agree on what the
/// current clipboard text would be stored as. Rich-only snapshots derive
/// their plain fallback first, exactly like capture.
pub(crate) fn text_capture_identity(
    text: Option<String>,
    text_truncated_bytes: Option<usize>,
    html: Option<String>,
    rtf: Option<String>,
) -> Option<(&'static str, String)> {
    let prepared = prepare_capture_text(text, text_truncated_bytes, html, rtf)?;
    let kind = if crate::content::detector::is_standalone_link(prepared.text.trim()) {
        "link"
    } else {
        "text"
    };
    let content_hash = crate::content::hash::compute_content_hash(kind, &prepared.text, None);
    Some((kind, content_hash))
}

/// Builds the text/link `metadata_json` blob, merging the truncation marker
/// into web-source metadata when both are present.
pub(super) fn text_capture_metadata(
    web_metadata: Option<String>,
    truncated_original_bytes: Option<usize>,
) -> Option<String> {
    let Some(original_bytes) = truncated_original_bytes else {
        return web_metadata;
    };
    let mut object = web_metadata
        .as_deref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    object.insert("truncated".to_owned(), serde_json::Value::Bool(true));
    object.insert(
        "originalSizeBytes".to_owned(),
        serde_json::Value::from(original_bytes as u64),
    );
    Some(serde_json::Value::Object(object).to_string())
}

/// Extracts readable plain text from an HTML fragment (CF_HTML fragment or
/// `text/html` payload). Script/style bodies are dropped, block tags become
/// line breaks, and common named/numeric entities are decoded.
fn html_to_plain_text(html: &str) -> Option<String> {
    let bytes = html.as_bytes();
    let mut output = String::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(tag) = parse_html_tag(html, i) {
                if !tag.name.is_empty() {
                    if matches!(tag.name.as_str(), "script" | "style") && !tag.closing {
                        let closing = format!("</{}", tag.name);
                        if let Some(close_start) =
                            find_ascii_case_insensitive(html, tag.end, &closing)
                        {
                            if let Some(gt) = html[close_start..].find('>') {
                                i = close_start + gt + 1;
                            } else {
                                i = html.len();
                            }
                        } else {
                            i = html.len();
                        }
                        continue;
                    }
                    if is_block_html_tag(&tag.name) {
                        push_html_newline(&mut output);
                    } else if matches!(tag.name.as_str(), "td" | "th") {
                        push_html_space(&mut output);
                    }
                }
                i = tag.end;
                continue;
            }
        }
        if bytes[i] == b'&' {
            if let Some((decoded, consumed)) = decode_html_entity(&html[i..]) {
                for ch in decoded.chars() {
                    push_html_char(&mut output, ch);
                }
                i += consumed;
                continue;
            }
        }
        let ch = html[i..].chars().next()?;
        push_html_char(&mut output, ch);
        i += ch.len_utf8();
    }
    normalize_captured_text(&output)
}

struct HtmlTag {
    name: String,
    closing: bool,
    end: usize,
}

fn parse_html_tag(html: &str, start: usize) -> Option<HtmlTag> {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut cursor = start + 1;
    if cursor >= len {
        return None;
    }
    if bytes[cursor] == b'!' {
        // Comment or doctype: skip as a tag without text semantics.
        let end = if html[cursor..].starts_with("!--") {
            html[cursor + 3..]
                .find("-->")
                .map(|pos| cursor + 3 + pos + 3)
                .unwrap_or(len)
        } else {
            html[cursor..]
                .find('>')
                .map(|pos| cursor + pos + 1)
                .unwrap_or(len)
        };
        return Some(HtmlTag {
            name: String::new(),
            closing: false,
            end,
        });
    }
    if bytes[cursor] == b'?' {
        let end = html[cursor..]
            .find('>')
            .map(|pos| cursor + pos + 1)
            .unwrap_or(len);
        return Some(HtmlTag {
            name: String::new(),
            closing: false,
            end,
        });
    }
    let closing = bytes[cursor] == b'/';
    if closing {
        cursor += 1;
    }
    while cursor < len && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    let name_start = cursor;
    while cursor < len && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'-') {
        cursor += 1;
    }
    if cursor == name_start {
        return None;
    }
    let name = html[name_start..cursor].to_ascii_lowercase();
    let mut quote: Option<u8> = None;
    while cursor < len {
        let byte = bytes[cursor];
        match quote {
            Some(active) if byte == active => quote = None,
            Some(_) => {}
            None if byte == b'\'' || byte == b'"' => quote = Some(byte),
            None if byte == b'>' => {
                return Some(HtmlTag {
                    name,
                    closing,
                    end: cursor + 1,
                });
            }
            None => {}
        }
        cursor += 1;
    }
    None
}

fn find_ascii_case_insensitive(haystack: &str, start: usize, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || hay.len() < needle.len() || start > hay.len() - needle.len() {
        return None;
    }
    (start..=hay.len() - needle.len())
        .find(|&index| hay[index..index + needle.len()].eq_ignore_ascii_case(needle))
}

fn is_block_html_tag(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "br"
            | "caption"
            | "dd"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "table"
            | "tbody"
            | "tfoot"
            | "thead"
            | "tr"
            | "ul"
    )
}

fn push_html_char(output: &mut String, ch: char) {
    if ch.is_whitespace() {
        push_html_space(output);
    } else {
        output.push(ch);
    }
}

fn push_html_space(output: &mut String) {
    if !output.is_empty() && !output.ends_with(|ch: char| ch == ' ' || ch == '\n') {
        output.push(' ');
    }
}

fn push_html_newline(output: &mut String) {
    while output.ends_with(' ') {
        output.pop();
    }
    if !output.is_empty() && !output.ends_with('\n') {
        output.push('\n');
    }
}

fn decode_html_entity(text: &str) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'&') {
        return None;
    }
    let search_end = bytes.len().min(16);
    let semicolon = bytes[1..search_end].iter().position(|&b| b == b';')? + 1;
    let body = &text[1..semicolon];
    let consumed = semicolon + 1;
    if let Some(rest) = body.strip_prefix('#') {
        let value = if let Some(hex) = rest.strip_prefix('x').or_else(|| rest.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            rest.parse::<u32>().ok()?
        };
        let ch = char::from_u32(value)
            .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))?;
        return Some((ch.to_string(), consumed));
    }
    let decoded = match body.to_ascii_lowercase().as_str() {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "ensp" | "emsp" | "thinsp" => " ",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "bull" => "•",
        "middot" => "·",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "laquo" => "«",
        "raquo" => "»",
        "times" => "×",
        "divide" => "÷",
        "deg" => "°",
        "plusmn" => "±",
        "euro" => "€",
        "pound" => "£",
        "yen" => "¥",
        "cent" => "¢",
        "sect" => "§",
        "para" => "¶",
        "larr" => "←",
        "rarr" => "→",
        "uarr" => "↑",
        "darr" => "↓",
        "harr" => "↔",
        _ => return None,
    };
    Some((decoded.to_owned(), consumed))
}

/// Extracts readable plain text from an RTF payload when a capture provides
/// RTF without a plain-text representation. Handles grouping, destination
/// skipping (font/color tables, pictures, fields), common control words and
/// `\uN` Unicode escapes with their fallback characters.
fn rtf_to_plain_text(rtf: &str) -> Option<String> {
    let trimmed = rtf.trim_start();
    if !trimmed.starts_with("{\\rtf") {
        return None;
    }

    let bytes = trimmed.as_bytes();
    let mut groups = vec![RtfGroup { skip: false, uc: 1 }];
    let mut output = String::new();
    let mut pending_skip = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let byte = bytes[i];
        match byte {
            b'{' => {
                let parent = groups
                    .last()
                    .cloned()
                    .unwrap_or(RtfGroup { skip: false, uc: 1 });
                groups.push(parent);
                i += 1;
            }
            b'}' => {
                if groups.len() > 1 {
                    groups.pop();
                }
                i += 1;
            }
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    break;
                }
                let next = bytes[i];
                if next == b'\'' {
                    // Hex escape \'hh is one fallback character.
                    if pending_skip > 0 {
                        pending_skip -= 1;
                        i += 1;
                        let mut consumed = 0;
                        while consumed < 2 && i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                            i += 1;
                            consumed += 1;
                        }
                        continue;
                    }
                    if i + 2 < bytes.len()
                        && bytes[i + 1].is_ascii_hexdigit()
                        && bytes[i + 2].is_ascii_hexdigit()
                    {
                        if let Ok(value) = u8::from_str_radix(&trimmed[i + 1..i + 3], 16) {
                            if !current_group_skips(&groups) {
                                output.push(cp1252_char(value));
                            }
                        }
                        i += 3;
                    } else {
                        i += 1;
                    }
                    continue;
                }
                if matches!(next, b'\\' | b'{' | b'}') {
                    if pending_skip > 0 {
                        pending_skip -= 1;
                    } else if !current_group_skips(&groups) {
                        output.push(next as char);
                    }
                    i += 1;
                    continue;
                }
                if !next.is_ascii_alphabetic() {
                    if pending_skip > 0 {
                        pending_skip -= 1;
                    } else if !current_group_skips(&groups) {
                        match next {
                            b'~' => output.push(' '),
                            b'_' => output.push('-'),
                            b'*' => {
                                if let Some(group) = groups.last_mut() {
                                    group.skip = true;
                                }
                            }
                            _ => {}
                        }
                    }
                    i += 1;
                    continue;
                }

                let word_start = i;
                while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let word = trimmed[word_start..i].to_ascii_lowercase();
                let param_start = i;
                if i < bytes.len() && (bytes[i] == b'-' || bytes[i].is_ascii_digit()) {
                    if bytes[i] == b'-' {
                        i += 1;
                    }
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let param: Option<i32> = if i > param_start {
                    trimmed[param_start..i].parse().ok()
                } else {
                    None
                };
                if i < bytes.len() && bytes[i] == b' ' {
                    i += 1;
                }

                if pending_skip > 0 {
                    pending_skip -= 1;
                    continue;
                }
                let skip = current_group_skips(&groups);
                match word.as_str() {
                    "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "object"
                    | "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl"
                    | "footerr" | "footerf" | "footnote" | "annotation" | "listtable"
                    | "listoverridetable" | "rsidtbl" | "generator" | "xmlnstbl" | "themedata"
                    | "colorschememapping" | "latentstyles" | "datastore" | "fldinst" => {
                        if let Some(group) = groups.last_mut() {
                            group.skip = true;
                        }
                    }
                    "uc" => {
                        if let Some(group) = groups.last_mut() {
                            group.uc = param.unwrap_or(1).max(0) as usize;
                        }
                    }
                    "u" => {
                        if !skip {
                            if let Some(value) = param {
                                let code = if value < 0 {
                                    (value + 65536) as u32
                                } else {
                                    value as u32
                                };
                                if let Some(ch) = char::from_u32(code) {
                                    output.push(ch);
                                }
                            }
                        }
                        pending_skip = groups.last().map(|group| group.uc).unwrap_or(1);
                    }
                    "par" | "line" | "sect" => {
                        if !skip {
                            output.push('\n');
                        }
                    }
                    "tab" => {
                        if !skip {
                            output.push('\t');
                        }
                    }
                    "emdash" => {
                        if !skip {
                            output.push('—');
                        }
                    }
                    "endash" => {
                        if !skip {
                            output.push('–');
                        }
                    }
                    "lquote" => {
                        if !skip {
                            output.push('‘');
                        }
                    }
                    "rquote" => {
                        if !skip {
                            output.push('’');
                        }
                    }
                    "ldblquote" => {
                        if !skip {
                            output.push('“');
                        }
                    }
                    "rdblquote" => {
                        if !skip {
                            output.push('”');
                        }
                    }
                    "bullet" => {
                        if !skip {
                            output.push('•');
                        }
                    }
                    "bin" => {
                        if let Some(count) = param.filter(|count| *count > 0) {
                            i = (i + count as usize).min(bytes.len());
                        }
                    }
                    _ => {}
                }
            }
            b'\r' | b'\n' => {
                i += 1;
            }
            _ => {
                let ch = trimmed[i..].chars().next()?;
                if pending_skip > 0 {
                    pending_skip -= 1;
                } else if !current_group_skips(&groups) {
                    output.push(ch);
                }
                i += ch.len_utf8();
            }
        }
    }

    normalize_captured_text(&output)
}

#[derive(Clone)]
struct RtfGroup {
    skip: bool,
    uc: usize,
}

fn current_group_skips(groups: &[RtfGroup]) -> bool {
    groups.last().is_some_and(|group| group.skip)
}

fn cp1252_char(byte: u8) -> char {
    match byte {
        0x80 => '€',
        0x82 => '‚',
        0x83 => 'ƒ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => 'ˆ',
        0x89 => '‰',
        0x8a => 'Š',
        0x8b => '‹',
        0x8c => 'Œ',
        0x8e => 'Ž',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => '˜',
        0x99 => '™',
        0x9a => 'š',
        0x9b => '›',
        0x9c => 'œ',
        0x9e => 'ž',
        0x9f => 'Ÿ',
        other => other as char,
    }
}

fn normalize_captured_text(raw: &str) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut pending_blank = false;
    for line in raw.split('\n') {
        let normalized = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if normalized.is_empty() {
            if !lines.is_empty() {
                pending_blank = true;
            }
            continue;
        }
        if pending_blank {
            lines.push(String::new());
            pending_blank = false;
        }
        lines.push(normalized);
    }
    let joined = lines.join("\n");
    (!joined.trim().is_empty()).then_some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_text_drops_rich_formats_and_keeps_the_original_size() {
        let prepared = prepare_capture_text(
            Some("abc".to_owned()),
            Some(900_000),
            Some("<b>abc</b>".to_owned()),
            Some("{\\rtf1 abc}".to_owned()),
        )
        .unwrap();
        assert_eq!(prepared.text, "abc");
        assert_eq!(prepared.html, None);
        assert_eq!(prepared.rtf, None);
        assert_eq!(prepared.truncated_original_bytes, Some(900_000));
    }

    #[test]
    fn rich_only_html_capture_derives_readable_plain_text() {
        let html = "<p>Hello &amp; <b>world</b></p><script>alert(\"<p>hidden</p>\")</script>\
                    <p>第二行&nbsp;ok</p>";
        let prepared = prepare_capture_text(None, None, Some(html.to_owned()), None).unwrap();
        assert_eq!(prepared.text, "Hello & world\n第二行 ok");
        assert_eq!(prepared.html.as_deref(), Some(html));
        assert_eq!(prepared.rtf, None);
        assert_eq!(prepared.truncated_original_bytes, None);
    }

    #[test]
    fn html_entities_and_line_breaks_are_decoded() {
        assert_eq!(
            html_to_plain_text("a&#20320;&#x4f60;b<br>c &lt;d&gt; &unknown;").as_deref(),
            Some("a你你b\nc <d> &unknown;")
        );
        assert_eq!(html_to_plain_text("<img src=\"x.png\">"), None);
    }

    #[test]
    fn rich_only_rtf_capture_derives_plain_text() {
        let rtf = "{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 Arial;}}\\f0 Hello \\b world\\b0\\par \
                   Second \\u20320?\\line caf\\'e9}";
        let prepared = prepare_capture_text(None, None, None, Some(rtf.to_owned())).unwrap();
        assert_eq!(prepared.text, "Hello world\nSecond 你\ncafé");
        assert_eq!(prepared.rtf.as_deref(), Some(rtf));
        assert_eq!(prepared.html, None);
    }

    #[test]
    fn rich_only_capture_falls_back_to_rtf_when_html_has_no_text() {
        let prepared = prepare_capture_text(
            None,
            None,
            Some("<img src=\"x.png\">".to_owned()),
            Some("{\\rtf1 only rtf}".to_owned()),
        )
        .unwrap();
        assert_eq!(prepared.text, "only rtf");
        assert_eq!(prepared.html.as_deref(), Some("<img src=\"x.png\">"));
    }

    #[test]
    fn empty_capture_is_still_skipped() {
        assert!(
            prepare_capture_text(None, None, Some("<img src=\"x.png\">".to_owned()), None)
                .is_none()
        );
        assert!(prepare_capture_text(Some(String::new()), None, None, None).is_none());
    }

    #[test]
    fn metadata_marks_truncation_and_preserves_web_source() {
        let web = Some(
            r#"{"schemaVersion":2,"web":{"title":"Page","url":"https://example.com","domain":"example.com"}}"#
                .to_owned(),
        );
        let metadata = text_capture_metadata(web.clone(), Some(1_048_576)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&metadata).unwrap();
        assert_eq!(value["truncated"], true);
        assert_eq!(value["originalSizeBytes"], 1_048_576);
        assert_eq!(value["web"]["title"], "Page");
        assert_eq!(value["schemaVersion"], 2);

        assert_eq!(text_capture_metadata(web.clone(), None), web);
        let plain = text_capture_metadata(None, Some(600_000)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&plain).unwrap();
        assert_eq!(value["truncated"], true);
        assert_eq!(value["originalSizeBytes"], 600_000);
        assert!(value.get("web").is_none());
    }
}
