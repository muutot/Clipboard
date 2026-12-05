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
}
