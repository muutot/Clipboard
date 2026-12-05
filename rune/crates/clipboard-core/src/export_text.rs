//! Pure plain-text export renderer for the Rune preview build.
//!
//! Mirrors the released app's plain-text export framing so a Rune preview export
//! looks like a release export:
//!
//! - `src-tauri/src/export/mod.rs:18` defines the generated-file header
//!   `\clipboard-plain-text-v1`;
//! - `src-tauri/src/export/stream.rs:94-106` writes that header lazily, before the
//!   first non-empty text record, and writes `\n---\n` before every later record;
//! - `src-tauri/src/export/stream.rs:29-47` escapes content lines that are exactly
//!   `---` (with an optional trailing `\r`) or that start with `\`, so they cannot
//!   be mistaken for a separator or an escape;
//! - `src-tauri/src/export/import.rs:184-208` reverses that escaping on import.
//!
//! Rune carries an explicit `(title, body)` pair per entry, so each record also
//! gets a human-readable title line ahead of its body. The title goes through the
//! same escaping, so it cannot forge a separator either.
//!
//! This module is deliberately I/O-free: it only renders a `String`. Wiring it to
//! a file/command and registering it in `lib.rs` are the caller's responsibility.

/// Separator written before every record after the first: a blank line, a `---`
/// line, then a newline. Matches `src-tauri/src/export/stream.rs:97`.
const RECORD_SEPARATOR: &str = "\n---\n";

/// Renders clipboard entries as a human-readable plain-text export document.
///
/// Entries with an empty body are skipped (the release exporter ignores items
/// with no `text_content`). The version header is emitted only when at least one
/// entry survives, matching the release writer's lazy header.
pub fn render_plain_text(entries: &[(String, String)]) -> String {
    let mut output = String::new();
    let mut has_record = false;

    for (title, body) in entries {
        if body.is_empty() {
            continue;
        }

        if has_record {
            output.push_str(RECORD_SEPARATOR);
        } else {
            output.push_str("\\clipboard-plain-text-v1");
            output.push('\n');
            has_record = true;
        }

        if !title.is_empty() {
            escape_plain_text(&mut output, title);
            if !title.ends_with('\n') {
                output.push('\n');
            }
        }
        escape_plain_text(&mut output, body);
    }

    output
}

/// Direct port of the release writer's `write_escaped_plain_text` to a `String`.
fn escape_plain_text(output: &mut String, text: &str) {
    for line in text.split_inclusive('\n') {
        let (content, ending) = if let Some(content) = line.strip_suffix("\r\n") {
            (content, "\r\n")
        } else if let Some(content) = line.strip_suffix('\n') {
            (content, "\n")
        } else {
            (line, "")
        };
        // A final bare CR could pair with the separator's LF, so protect that
        // delimiter-looking line too.
        if content.strip_suffix('\r').unwrap_or(content) == "---" || content.starts_with('\\') {
            output.push('\\');
        }
        output.push_str(content);
        output.push_str(ending);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_entries_render_an_empty_document() {
        assert_eq!(render_plain_text(&[]), "");
    }

    #[test]
    fn a_single_entry_gets_the_lazy_header_title_and_body() {
        let entries = vec![("My title".to_owned(), "hello world".to_owned())];
        assert_eq!(
            render_plain_text(&entries),
            "\\clipboard-plain-text-v1\nMy title\nhello world"
        );
    }

    #[test]
    fn multiple_entries_use_the_release_separator_and_escape_special_lines() {
        let entries = vec![
            (
                "first".to_owned(),
                "alpha\n---\n\\path\ncomma, \"quote\" 中文".to_owned(),
            ),
            (
                "second\r\nline".to_owned(),
                "beta\r\n---\r\n\\---\r\n".to_owned(),
            ),
        ];
        let expected = concat!(
            "\\clipboard-plain-text-v1\n",
            "first\n",
            "alpha\n\\---\n\\\\path\ncomma, \"quote\" 中文",
            "\n---\n",
            "second\r\nline\n",
            "beta\r\n\\---\r\n\\\\---\r\n",
        );
        let rendered = render_plain_text(&entries);
        assert_eq!(rendered, expected);
        // The header appears once and the release delimiter boundary is present.
        assert_eq!(rendered.matches("\\clipboard-plain-text-v1").count(), 1);
        assert!(rendered.contains("\n---\n"));
        // Multi-byte content survives untouched.
        assert!(rendered.contains("中文"));
    }

    #[test]
    fn empty_bodies_are_skipped_and_the_header_stays_lazy() {
        assert_eq!(
            render_plain_text(&[("skip".to_owned(), "".to_owned())]),
            ""
        );
        let entries = vec![
            ("skip".to_owned(), "".to_owned()),
            ("keep".to_owned(), "body".to_owned()),
        ];
        assert_eq!(
            render_plain_text(&entries),
            "\\clipboard-plain-text-v1\nkeep\nbody"
        );
    }
}
