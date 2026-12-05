//! M5 content classification for the Rune preview (rune_adaptor.md §7/§8).
//!
//! The released app stores four storage kinds (`text`, `link`, `image`, `file`). The UI presents
//! ten content types by *detecting* richer shapes inside text (URL, code, Markdown, color, etc.).
//! This module is pure: it classifies a text payload into the presentation type the detail pane
//! should use. Rendering rich previews (image decode, syntax highlighting) is the app crate's job
//! and lands incrementally; classification is testable here without a GPU.

/// Presentation type for the M1 detail pane and the M5 rich-content work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentType {
    PlainText,
    Link,
    Markdown,
    Code,
    Color,
    /// A storage kind that has no text body (image/file) and needs a resource preview.
    Resource,
}

impl ContentType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PlainText => "text",
            Self::Link => "link",
            Self::Markdown => "markdown",
            Self::Code => "code",
            Self::Color => "color",
            Self::Resource => "resource",
        }
    }

    /// Classifies by storage kind first. `image`/`file` never have a usable text body for these
    /// detectors, so they go straight to the resource path.
    pub fn detect(storage_kind: &str, text: &str) -> Self {
        match storage_kind {
            "image" | "file" => return Self::Resource,
            "link" => return Self::Link,
            _ => {}
        }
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

fn is_color(text: &str) -> bool {
    let value = text.trim();
    (value.starts_with('#') && (value.len() == 7 || value.len() == 9))
        || value.starts_with("rgb(")
        || value.starts_with("hsl(")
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
    fn resource_kinds_never_look_at_text() {
        assert_eq!(
            ContentType::detect("image", "https://example.com/x.png"),
            ContentType::Resource
        );
        assert_eq!(
            ContentType::detect("file", "# heading"),
            ContentType::Resource
        );
        assert_eq!(ContentType::detect("link", "plain text"), ContentType::Link);
    }

    #[test]
    fn detects_colors_urls_markdown_and_code() {
        assert_eq!(ContentType::detect("text", "#2576f8"), ContentType::Color);
        assert_eq!(
            ContentType::detect("text", "rgb(30, 40, 50)"),
            ContentType::Color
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
            ContentType::Markdown,
            ContentType::Code,
            ContentType::Color,
            ContentType::Resource,
        ]
        .into_iter()
        .map(ContentType::as_str)
        .collect();
        assert_eq!(
            names,
            vec!["text", "link", "markdown", "code", "color", "resource"]
        );
    }
}
