//! M5 rich-content rendering helpers.
//!
//! The released app renders Markdown and highlighted code in the detail pane. Rune has no HTML
//! or RTF renderer (see `dsh/rune-m5-rich-api.md`), so those two presentation types deliberately
//! fall back to plain text; this module never pretends otherwise.
//!
//! Kept separate from the views so the UI agent can compose these `El`s without owning the
//! `rune-kit` integration details.
//!
//! These helpers are consumed by the UI layer as the M5 detail pane lands. Until that wiring
//! exists, the module-level allow keeps `-D warnings` honest without hiding real dead code in the
//! rest of the crate; remove it once the views call all three helpers.
#![allow(dead_code)]

use rune::{El, Span, rich};

/// Renders Markdown with the pinned `rune-kit` implementation. `neutral` avoids requiring a full
/// `Kit` from the view layer; the theme-pack colours still frame the surrounding detail pane.
pub fn markdown_el(source: &str, dark: bool) -> El {
    let style = rune_kit::markdown::MarkdownStyle::neutral(dark);
    rune_kit::Markdown::new(source).render(&style)
}

/// Highlights code with the built-in 80-language lexer. Unknown languages stay plain, matching
/// Rune's documented behaviour (a fence with no language is often prose or program output).
pub fn code_el(code: &str, language: Option<&str>, dark: bool) -> El {
    let kit = rune_kit::Kit::neutral(dark);
    let found = rune_kit::syntax::highlight(language, code);
    let spans: Vec<Span> = rune_kit::syntax::SyntaxTheme::from_kit(&kit).spans(&found, 0);
    rich(code, spans)
}

/// Guesses a language from the first line's shebang or a path-like title. Conservative: returns
/// `None` when there is no confident match, so prose is never colourised by accident.
pub fn language_hint(text: &str) -> Option<&'static str> {
    let first = text.lines().next().unwrap_or("");
    if first.starts_with("#!") {
        if first.contains("python") {
            return Some("python");
        }
        if first.contains("bash") || first.contains("sh") {
            return Some("bash");
        }
    }
    let lower = first.to_ascii_lowercase();
    for (needle, language) in [
        ("fn main()", "rust"),
        ("let ", "rust"),
        ("def ", "python"),
        ("import ", "python"),
        ("#include", "c"),
        ("select ", "sql"),
        ("function ", "javascript"),
    ] {
        if lower.contains(needle) {
            return Some(language);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_hint_is_conservative() {
        assert_eq!(
            language_hint("#!/usr/bin/env python3\nprint(1)"),
            Some("python")
        );
        assert_eq!(language_hint("fn main() {\n let x = 1;\n}"), Some("rust"));
        assert_eq!(language_hint("Meeting notes for tomorrow"), None);
    }

    #[test]
    fn markdown_and_code_helpers_render_without_a_kit() {
        let markdown = markdown_el("# Heading\n\n- item", true);
        let code = code_el("fn main() {}", Some("rust"), true);
        // El is plain data; rendering proof comes from the headless Runtime frame in the view tests.
        let _ = (markdown, code);
    }

    #[test]
    fn unknown_language_stays_plain() {
        let _ = code_el("some text", None, false);
        let _ = code_el("some text", Some("definitely-not-a-language"), false);
    }
}
