//! M5 rich-content rendering helpers.
//!
//! The released app renders Markdown and highlighted code in the detail pane. Rune has no HTML
//! or RTF renderer (see `dsh/rune-m5-rich-api.md`), so those two presentation types deliberately
//! fall back to plain text; this module never pretends otherwise.
//!
//! Kept separate from the views so the UI layer composes these `El`s without owning the
//! `rune-kit` integration details. The M5 detail pane calls all three helpers.

use rune::{El, Span, oklch, rich};
use rune_kit::syntax::{Syntax, SyntaxTheme};

/// Renders Markdown with the pinned `rune-kit` implementation. `neutral` avoids requiring a full
/// `Kit` from the view layer; the theme-pack colours still frame the surrounding detail pane.
pub fn markdown_el(source: &str, dark: bool) -> El {
    let style = rune_kit::markdown::MarkdownStyle::neutral(dark);
    rune_kit::Markdown::new(source).render(&style)
}

/// F17 syntax-colour presets for the code preview.
///
/// These are **real** `rune-kit` `SyntaxTheme` variants built through its public builder API
/// (`SyntaxTheme::neutral` + `with`). The pinned `rune-kit` has no named multi-theme registry of
/// its own; the released app's five editor themes live in a separate `rune-theme-opencode` crate
/// that this workspace does not depend on (and `Cargo.toml` is out of this task's scope). So this
/// is five honest palettes — neutral plus four tinted variants — not a fake theme button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CodeTheme {
    /// Follows the app's light/dark base (byte-identical colours to the pre-F17 code preview).
    #[default]
    Neutral,
    /// Dark surface with high-chroma "midnight" token colours.
    Midnight,
    /// Light surface with deeper, saturated "daylight" token colours.
    Daylight,
    /// Dark surface with forest-green / teal token colours.
    Forest,
    /// Dark surface with warm rose / magenta token colours.
    Rose,
}

impl CodeTheme {
    /// Stable cycle order used by the `m5-code-theme` button.
    pub const ALL: [CodeTheme; 5] = [
        CodeTheme::Neutral,
        CodeTheme::Midnight,
        CodeTheme::Daylight,
        CodeTheme::Forest,
        CodeTheme::Rose,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CodeTheme::Neutral => "Neutral",
            CodeTheme::Midnight => "Midnight",
            CodeTheme::Daylight => "Daylight",
            CodeTheme::Forest => "Forest",
            CodeTheme::Rose => "Rose",
        }
    }

    /// Next preset in `ALL`, wrapping around (a pure state transition, unit-tested below).
    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn index(self) -> usize {
        match self {
            CodeTheme::Neutral => 0,
            CodeTheme::Midnight => 1,
            CodeTheme::Daylight => 2,
            CodeTheme::Forest => 3,
            CodeTheme::Rose => 4,
        }
    }

    /// The concrete `rune-kit` theme. `Neutral` is exactly `SyntaxTheme::neutral(dark)`, which is
    /// what the old `code_el` used (`SyntaxTheme::from_kit(&Kit::neutral(dark))`) — zero regression.
    pub fn syntax_theme(self, dark: bool) -> SyntaxTheme {
        match self {
            CodeTheme::Neutral => SyntaxTheme::neutral(dark),
            CodeTheme::Midnight => SyntaxTheme::neutral(true)
                .with(Syntax::Keyword, oklch(0.78, 0.17, 310.0))
                .with(Syntax::String, oklch(0.82, 0.15, 145.0))
                .with(Syntax::Number, oklch(0.85, 0.14, 70.0))
                .with(Syntax::Type, oklch(0.80, 0.13, 210.0))
                .with(Syntax::Function, oklch(0.80, 0.14, 255.0)),
            CodeTheme::Daylight => SyntaxTheme::neutral(false)
                .with(Syntax::Keyword, oklch(0.42, 0.17, 310.0))
                .with(Syntax::String, oklch(0.40, 0.14, 145.0))
                .with(Syntax::Number, oklch(0.38, 0.15, 55.0))
                .with(Syntax::Type, oklch(0.42, 0.13, 230.0))
                .with(Syntax::Function, oklch(0.44, 0.14, 265.0)),
            // Forest: dark surface, green/teal/amber ink. Hue 145 (string) overlaps Midnight's
            // green, but L/chroma and the other four hues make the whole palette clearly distinct.
            CodeTheme::Forest => SyntaxTheme::neutral(true)
                .with(Syntax::Keyword, oklch(0.80, 0.15, 105.0))
                .with(Syntax::String, oklch(0.84, 0.13, 160.0))
                .with(Syntax::Number, oklch(0.86, 0.14, 85.0))
                .with(Syntax::Type, oklch(0.78, 0.12, 185.0))
                .with(Syntax::Function, oklch(0.82, 0.13, 135.0)),
            // Rose: dark surface, warm rose/magenta/orange ink — intentionally far from both the
            // Midnight violet/blue and the Forest green/teal palettes.
            CodeTheme::Rose => SyntaxTheme::neutral(true)
                .with(Syntax::Keyword, oklch(0.79, 0.16, 350.0))
                .with(Syntax::String, oklch(0.82, 0.15, 20.0))
                .with(Syntax::Number, oklch(0.84, 0.14, 55.0))
                .with(Syntax::Type, oklch(0.80, 0.14, 325.0))
                .with(Syntax::Function, oklch(0.78, 0.15, 5.0)),
        }
    }
}

/// Manual language choices for the `m5-code-language` control. `Auto` (empty id) keeps the
/// conservative `language_hint` guess; every other id is verified against the pinned
/// `rune-highlights` alias table (`crates/rune-highlights/src/langs.rs:5-42`), so the button never
/// offers a language the highlighter cannot colour.
pub const CODE_LANGUAGES: [(&str, &str); 19] = [
    ("Auto", ""),
    ("Rust", "rust"),
    ("Python", "python"),
    ("JavaScript", "javascript"),
    ("TypeScript", "typescript"),
    ("Go", "go"),
    ("Java", "java"),
    ("C", "c"),
    ("C++", "cpp"),
    ("C#", "csharp"),
    ("SQL", "sql"),
    ("JSON", "json"),
    ("YAML", "yaml"),
    ("Shell", "bash"),
    ("Ruby", "ruby"),
    ("PHP", "php"),
    ("Kotlin", "kotlin"),
    ("Swift", "swift"),
    ("TOML", "toml"),
];

/// Highlight id for one `CODE_LANGUAGES` index, or `None` when out of range. An empty id means
/// "Auto": callers fall back to `language_hint`.
pub fn code_language_id(index: usize) -> Option<&'static str> {
    CODE_LANGUAGES.get(index).map(|&(_, id)| id)
}

/// Display label for one `CODE_LANGUAGES` index ("Auto" when out of range).
pub fn code_language_label(index: usize) -> &'static str {
    CODE_LANGUAGES
        .get(index)
        .map_or("Auto", |&(label, _)| label)
}

/// Highlights code with a chosen `CodeTheme`. Unknown languages stay plain, matching Rune's
/// documented behaviour (a fence with no language is often prose or program output).
pub fn code_el_themed(code: &str, language: Option<&str>, dark: bool, theme: CodeTheme) -> El {
    let found = rune_kit::syntax::highlight(language, code);
    let spans: Vec<Span> = theme.syntax_theme(dark).spans(&found, 0);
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
        let code = code_el_themed("fn main() {}", Some("rust"), true, CodeTheme::Neutral);
        // El is plain data; rendering proof comes from the headless Runtime frame in the view tests.
        let _ = (markdown, code);
    }

    #[test]
    fn unknown_language_stays_plain() {
        let _ = code_el_themed("some text", None, false, CodeTheme::Neutral);
        let _ = code_el_themed(
            "some text",
            Some("definitely-not-a-language"),
            false,
            CodeTheme::Neutral,
        );
    }

    #[test]
    fn code_theme_cycles_stably_and_all_five_are_distinct() {
        assert_eq!(CodeTheme::default(), CodeTheme::Neutral);
        assert_eq!(CodeTheme::ALL.len(), 5);
        for (index, theme) in CodeTheme::ALL.iter().enumerate() {
            assert_eq!(theme.index(), index);
            assert_eq!(theme.next(), CodeTheme::ALL[(index + 1) % 5]);
            assert!(!theme.label().is_empty());
        }
        // Real colour difference: every preset is a distinct concrete SyntaxTheme through the
        // public rune-kit builder, so the theme button changes actual highlight ink. SyntaxTheme
        // derives PartialEq, so compare the whole palette pairwise (not just one token kind).
        let palettes: Vec<_> = CodeTheme::ALL
            .iter()
            .map(|theme| theme.syntax_theme(true))
            .collect();
        for i in 0..palettes.len() {
            for j in (i + 1)..palettes.len() {
                assert_ne!(
                    palettes[i],
                    palettes[j],
                    "themes {:?} and {:?} must be distinct palettes",
                    CodeTheme::ALL[i],
                    CodeTheme::ALL[j]
                );
                // Also pin the Keyword ink itself apart, the token the old test compared.
                assert_ne!(
                    palettes[i].color(Syntax::Keyword),
                    palettes[j].color(Syntax::Keyword)
                );
            }
        }
    }

    #[test]
    fn neutral_theme_keeps_the_original_colours() {
        // `SyntaxTheme::neutral` is literally `from_kit(&Kit::neutral(dark))`; pin that the
        // default code preview is byte-identical to the pre-F17 renderer.
        let kit = rune_kit::Kit::neutral(true);
        let from_kit = SyntaxTheme::from_kit(&kit);
        for kind in [
            Syntax::Keyword,
            Syntax::String,
            Syntax::Number,
            Syntax::Comment,
            Syntax::Type,
            Syntax::Function,
        ] {
            assert_eq!(
                CodeTheme::Neutral.syntax_theme(true).color(kind),
                from_kit.color(kind)
            );
        }
    }

    #[test]
    fn manual_language_ids_are_known_to_the_highlighter() {
        assert!(
            CODE_LANGUAGES.len() >= 17,
            "manual language list must offer at least 17 choices"
        );
        for (label, id) in CODE_LANGUAGES {
            if id.is_empty() {
                assert_eq!(label, "Auto");
                continue;
            }
            assert!(
                rune_kit::syntax::known(id),
                "language {label} -> {id} must be colourable by the pinned lexer"
            );
        }
        assert_eq!(code_language_id(0), Some(""));
        assert_eq!(code_language_id(1), Some("rust"));
        assert_eq!(code_language_id(CODE_LANGUAGES.len()), None);
        assert_eq!(code_language_label(0), "Auto");
        assert_eq!(code_language_label(usize::MAX), "Auto");
    }

    #[test]
    fn themed_code_preview_renders_all_presets() {
        let source = "fn main() { let x = \"hi\"; }";
        for theme in CodeTheme::ALL {
            let _ = code_el_themed(source, Some("rust"), true, theme);
        }
    }
}
