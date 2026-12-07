//! Zero-dependency HTML / RTF → plain-text cleaning for the Rune preview build.
//!
//! This is a deliberately small, honest subset of "rich text → plain text":
//! tag stripping, common entity decoding and whitespace folding for HTML, and
//! control-word / destination-group stripping for RTF. It does **not** render
//! rich text and does **not** write OS clipboard formats — formatted paste stays
//! outside Rune (F04/F30). The functions here are pure and dependency-free so
//! they can be unit-tested and reused once a fuller payload store exists.
//!
//! Release-build reference for the cleaning *conventions*:
//! - `src/lib/utils/content/code-tokenize.ts:95-102` decodes `&amp; &lt; &gt;
//!   &quot; &#39;` (it does not handle `&nbsp;`; this module does, plus generic
//!   numeric entities).
//! - `src/lib/utils/store/bulk-actions.ts:109-123` keeps `htmlContent` as a raw
//!   CF_HTML fragment and uses a separate plain-text channel — the release has
//!   no general HTML→text sanitizer, so this module is a new minimal one rather
//!   than a port of a stricter released algorithm that needs dependencies.
//!
//! Known minimal-parser limits (documented, not silently claimed): `>` inside
//! an attribute value terminates a tag early, and RTF `\'hh` is decoded as
//! Latin-1 rather than via an ANSI code page.

/// Strips HTML markup and returns readable plain text.
///
/// - removes comments, `<script>` and `<style>` blocks including their content;
/// - turns block-level opens (`p`, `div`, `br`, `li`, `tr`, headings, …) into
///   line breaks so adjacent blocks do not run together;
/// - decodes `&amp; &lt; &gt; &quot; &#39; &nbsp; &apos;` and generic numeric
///   entities (`&#39;`, `&#x27;`, `&#160;`);
/// - folds whitespace runs to one space and keeps at most one newline between
///   non-empty lines, trimming leading/trailing blank space.
pub fn html_to_plain_text(html: &str) -> String {
    const BLOCK_TAGS: &[&str] = &[
        "p",
        "div",
        "br",
        "li",
        "ul",
        "ol",
        "tr",
        "table",
        "blockquote",
        "pre",
        "hr",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "section",
        "article",
        "header",
        "footer",
        "figure",
        "figcaption",
        "dl",
        "dt",
        "dd",
        "form",
    ];

    let mut raw = String::with_capacity(html.len());
    let bytes = html.as_bytes();
    let mut i = 0;
    // Nesting depth of skipped script/style groups (script inside style is
    // unusual, but a counter never underflows and handles it harmlessly).
    let mut skip_depth = 0usize;

    while i < bytes.len() {
        // While inside script/style, drop everything except the closing tag.
        if skip_depth > 0 && bytes[i] != b'<' {
            let ch = html[i..].chars().next().unwrap();
            i += ch.len_utf8();
            continue;
        }

        match bytes[i] {
            b'<' => {
                let Some(relative_end) = html[i..].find('>') else {
                    // A stray '<' with no matching '>' is literal text.
                    raw.push('<');
                    i += 1;
                    continue;
                };
                let end = i + relative_end;
                let inner = &html[i + 1..end];
                let lower = inner.trim().to_ascii_lowercase();
                let is_comment = lower.starts_with("!--");
                let is_closing = lower.starts_with('/');
                let name = lower
                    .trim_start_matches('/')
                    .trim()
                    .split(|c: char| c.is_ascii_whitespace() || c == '/')
                    .next()
                    .unwrap_or("");

                if is_comment {
                    // comments contribute no text
                } else if name == "script" || name == "style" {
                    if is_closing {
                        skip_depth = skip_depth.saturating_sub(1);
                    } else if !lower.trim_end().ends_with('/') {
                        skip_depth += 1;
                    }
                } else if skip_depth == 0 && !is_closing && BLOCK_TAGS.contains(&name) {
                    // Only opening block tags emit a break; emitting on both
                    // sides would double every paragraph boundary.
                    raw.push('\n');
                }
                i = end + 1;
            }
            b'&' => {
                if let Some((decoded, consumed)) = decode_entity(&html[i..]) {
                    raw.push_str(&decoded);
                    i += consumed;
                } else {
                    raw.push('&');
                    i += 1;
                }
            }
            _ => {
                let ch = html[i..].chars().next().unwrap();
                raw.push(ch);
                i += ch.len_utf8();
            }
        }
    }

    fold_whitespace(&raw)
}

/// Strips RTF control words, groups and metadata destinations into plain text.
///
/// - skips group content for metadata destinations (`fonttbl`, `colortbl`,
///   `stylesheet`, `info`, `pict`, `header`, `footer`, …), including the `\*`
///   ignorable-destination marker;
/// - drops formatting toggles (`\b`, `\i`, `\ul`, `\f0`, `\fs20`, …);
/// - maps `\par`, `\line`, `\sect` to newlines and `\tab` to a space;
/// - keeps escaped literals (`\{`, `\}`, `\\`) and decodes `\'hh` as Latin-1;
/// - folds whitespace with the same rules as [`html_to_plain_text`].
pub fn rtf_to_plain_text(rtf: &str) -> String {
    const SKIP_DESTINATIONS: &[&str] = &[
        "fonttbl",
        "colortbl",
        "stylesheet",
        "info",
        "pict",
        "header",
        "footer",
        "listtable",
        "listoverridetable",
        "rsidtbl",
        "generator",
        "xmlnstbl",
        "datastore",
        "themedata",
        "colorschememapping",
        "latentstyles",
        "revtbl",
    ];

    let mut raw = String::with_capacity(rtf.len());
    let bytes = rtf.as_bytes();
    let mut i = 0;
    // One skip flag per open brace group, inherited by children.
    let mut skip_stack: Vec<bool> = Vec::new();
    let skipping = |stack: &Vec<bool>| stack.last().copied().unwrap_or(false);

    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                // Look ahead for {\*\dest or {\dest to identify a destination
                // group whose entire content must be discarded.
                let mut j = i + 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'\\') {
                    j += 1;
                    // `\*` marks an ignorable destination: consumers that do
                    // not understand it must discard the whole group, so treat
                    // any such group as skippable regardless of its name.
                    let ignorable = bytes.get(j) == Some(&b'*');
                    if ignorable {
                        j += 1;
                    }
                    let start = j;
                    while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                        j += 1;
                    }
                    let word = &rtf[start..j];
                    skip_stack.push(
                        skipping(&skip_stack) || ignorable || SKIP_DESTINATIONS.contains(&word),
                    );
                } else {
                    skip_stack.push(skipping(&skip_stack));
                }
                i += 1;
            }
            b'}' => {
                skip_stack.pop();
                i += 1;
            }
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    break;
                }
                let ch = rtf[i..].chars().next().unwrap();
                if ch.is_ascii_alphabetic() {
                    let start = i;
                    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = &rtf[start..i];
                    // Optional signed numeric parameter: \f0, \fs20, \b0.
                    if i < bytes.len() && (bytes[i] == b'-' || bytes[i].is_ascii_digit()) {
                        if bytes[i] == b'-' {
                            i += 1;
                        }
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                    // A single space after a control word is a delimiter, not text.
                    if i < bytes.len() && bytes[i] == b' ' {
                        i += 1;
                    }
                    if !skipping(&skip_stack) {
                        match word {
                            "par" | "line" | "sect" => raw.push('\n'),
                            "tab" => raw.push(' '),
                            _ => {}
                        }
                    }
                } else if ch == '\'' {
                    // RTF hex escape: 'hh'.
                    i += 1;
                    if i + 1 < bytes.len()
                        && let (Some(hi), Some(lo)) = (hex_value(bytes[i]), hex_value(bytes[i + 1]))
                    {
                        if !skipping(&skip_stack) {
                            raw.push(char::from((hi << 4) | lo));
                        }
                        i += 2;
                    }
                } else {
                    // Escaped literal (\{, \}, \\, \~ …).
                    if !skipping(&skip_stack) {
                        raw.push(ch);
                    }
                    i += ch.len_utf8();
                }
            }
            _ => {
                let ch = rtf[i..].chars().next().unwrap();
                if !skipping(&skip_stack) {
                    raw.push(ch);
                }
                i += ch.len_utf8();
            }
        }
    }

    fold_whitespace(&raw)
}

/// Decodes one entity at the start of `rest`, returning its text and byte length.
fn decode_entity(rest: &str) -> Option<(String, usize)> {
    const NAMED: &[(&str, &str)] = &[
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&nbsp;", " "),
    ];
    for (entity, value) in NAMED {
        if rest.starts_with(entity) {
            return Some(((*value).to_owned(), entity.len()));
        }
    }

    let digits = rest.strip_prefix("&#")?;
    let (hex, numbers) = match digits
        .strip_prefix('x')
        .or_else(|| digits.strip_prefix('X'))
    {
        Some(value) => (true, value),
        None => (false, digits),
    };
    let count = numbers
        .bytes()
        .take_while(|byte| {
            if hex {
                byte.is_ascii_hexdigit()
            } else {
                byte.is_ascii_digit()
            }
        })
        .count();
    if count == 0 || !numbers[count..].starts_with(';') {
        return None;
    }
    let code = u32::from_str_radix(&numbers[..count], if hex { 16 } else { 10 }).ok()?;
    let ch = char::from_u32(code)?;
    // "&#" + optional x/X + digits + ';'
    Some((ch.to_string(), 2 + usize::from(hex) + count + 1))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Collapses whitespace runs to a single space and preserves at most one
/// newline between non-empty lines. Leading and trailing blank space is dropped.
fn fold_whitespace(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    let mut pending_newline = false;
    for ch in raw.chars() {
        if ch == '\n' {
            if !out.is_empty() {
                pending_newline = true;
            }
            pending_space = false;
        } else if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_newline {
                out.push('\n');
                pending_newline = false;
                pending_space = false;
            } else if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{html_to_plain_text, rtf_to_plain_text};

    #[test]
    fn html_strips_tags_decodes_entities_and_keeps_nested_text() {
        let html = "<div class='x'><p>Hello <b>bold &amp; <i nested>italic</i></b></p></div>";
        assert_eq!(html_to_plain_text(html), "Hello bold & italic");
    }

    #[test]
    fn html_decodes_all_common_entities_and_numeric_forms() {
        assert_eq!(
            html_to_plain_text("&amp;&lt;&gt;&quot;&#39;&nbsp;tail"),
            "&<>\"' tail"
        );
        assert_eq!(html_to_plain_text("A&#x27;B&#160;C"), "A'B C");
        // Unknown entity is left alone rather than silently dropped.
        assert_eq!(html_to_plain_text("a &bogus; b"), "a &bogus; b");
    }

    #[test]
    fn html_block_tags_and_line_breaks_survive_folding() {
        assert_eq!(html_to_plain_text("<p>one</p><p>two</p>"), "one\ntwo");
        assert_eq!(html_to_plain_text("a<br>b<br/>c"), "a\nb\nc");
        assert_eq!(
            html_to_plain_text("<ul><li>first</li><li>second</li></ul>"),
            "first\nsecond"
        );
    }

    #[test]
    fn html_drops_comments_scripts_and_styles() {
        let html = "before<!-- hidden --> <script>var x = '<b>';</script> \
                    <style>.a { color: red; }</style> after";
        assert_eq!(html_to_plain_text(html), "before after");
    }

    #[test]
    fn html_folds_whitespace_and_trims_edges() {
        // `fold_whitespace` preserves at most one newline between non-empty lines,
        // so a literal newline stays a line break while spaces/tabs fold to one space.
        assert_eq!(html_to_plain_text("  a \t\n  b   c  "), "a\nb c");
        assert_eq!(html_to_plain_text("<p>\n a \n\n b \n</p>"), "a\nb");
    }

    #[test]
    fn rtf_strips_control_words_and_metadata_destinations() {
        // RTF consumes the single space after a control word as its delimiter, so a
        // visible space between words needs two spaces after the numeric parameter.
        let rtf = r"{\rtf1\ansi\deff0{\fonttbl{\f0 Arial;}{\f1 Times;}}{\colortbl;\red255\green0\blue0;}\b Bold\b0  and \i italic\i0.}";
        assert_eq!(rtf_to_plain_text(rtf), "Bold and italic.");
    }

    #[test]
    fn rtf_paragraphs_and_tabs_become_whitespace() {
        let rtf = r"{\rtf1 first line\par second\tab column\line third}";
        assert_eq!(rtf_to_plain_text(rtf), "first line\nsecond column\nthird");
    }

    #[test]
    fn rtf_keeps_escaped_literals_and_decodes_hex() {
        let rtf = r"{\rtf1 a \{brace\} and caf\'e9}";
        assert_eq!(rtf_to_plain_text(rtf), "a {brace} and café");
    }

    #[test]
    fn rtf_ignorable_destination_is_skipped() {
        // Word writes picture fallback text inside {\*\shppict …}; it must not
        // leak into the cleaned output.
        let rtf = r"{\rtf1 keep{\*\shppict{\pict hidden-bytes}} visible}";
        assert_eq!(rtf_to_plain_text(rtf), "keep visible");
    }
}
