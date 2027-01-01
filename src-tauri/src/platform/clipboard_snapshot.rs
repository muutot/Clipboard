//! Bounded multi-format reads. Native revisions protect Windows/macOS; on
//! displays without one, two equal reads provide a best-effort stable sample.
use super::{ClipboardImageData, PlatformClipboard};

/// Raw multi-format payload read from the clipboard before capture-limit
/// filtering. Platforms with a single-lock read (Windows) override
/// `PlatformClipboard::read_clipboard_contents`; others fall back to the
/// per-format readers.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ClipboardContents {
    pub text: Option<String>,
    pub html: Option<String>,
    pub rtf: Option<String>,
    pub image: Option<(ClipboardImageData, u32, u32)>,
    pub files: Vec<String>,
    pub source_url: Option<String>,
    /// True when the platform could not open/read the clipboard at all, as
    /// opposed to a successfully read empty clipboard. Only platforms that
    /// can distinguish the two (Windows open failure) set this.
    pub read_failed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    pub text: Option<String>,
    /// Original UTF-8 byte length when `text` was cut to the read limit.
    /// `None` when the plain text is complete (or absent).
    pub text_truncated_bytes: Option<usize>,
    pub html: Option<String>,
    pub rtf: Option<String>,
    pub image: Option<(ClipboardImageData, u32, u32)>,
    pub files: Vec<String>,
    /// Originating page URL from the CF_HTML `SourceURL:` header
    /// (Windows/Chromium only; `None` elsewhere).
    pub source_url: Option<String>,
    /// The clipboard could not be opened/read for this sample.
    pub read_failed: bool,
}

impl ClipboardSnapshot {
    fn read(platform: &dyn PlatformClipboard, limit: usize) -> Self {
        let contents = platform.read_clipboard_contents();
        let (text, text_truncated_bytes) = bounded_text(contents.text, limit);
        Self {
            text,
            text_truncated_bytes,
            html: bounded_rich_format(contents.html, limit),
            rtf: bounded_rich_format(contents.rtf, limit),
            image: contents.image,
            files: contents.files,
            source_url: contents
                .source_url
                .filter(|s| !s.trim().is_empty() && s.len() <= limit),
            read_failed: contents.read_failed,
        }
    }
}

/// Plain text above the configured capture limit is truncated on a UTF-8
/// character boundary (and flagged with its original byte length) so a huge
/// copy is still retained instead of silently dropped.
fn bounded_text(value: Option<String>, limit: usize) -> (Option<String>, Option<usize>) {
    let Some(value) = value.filter(|text| !text.trim().is_empty()) else {
        return (None, None);
    };
    if value.len() <= limit {
        return (Some(value), None);
    }
    let original_len = value.len();
    let mut end = limit.min(original_len);
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    let truncated = value[..end].to_owned();
    if truncated.trim().is_empty() {
        return (None, None);
    }
    (Some(truncated), Some(original_len))
}

/// Rich HTML/RTF fragments are never truncated: a partial CP_HTML header or
/// RTF group would be invalid payload for paste, so over-limit rich formats
/// are still dropped (plain text still captures when present).
fn bounded_rich_format(value: Option<String>, limit: usize) -> Option<String> {
    value.filter(|text| !text.trim().is_empty() && text.len() <= limit)
}

/// Retry immediately: a polling monitor may already have consumed the change
/// that invalidated the first read and need not emit another notification.
/// Equal repeated reads are not an atomic snapshot (an ABA replacement is
/// unobservable without a native revision), but never rely on a lagging local
/// notification counter as if it were the clipboard server's revision.
pub fn read_consistent_snapshot(
    platform: &dyn PlatformClipboard,
    limit: usize,
) -> Option<ClipboardSnapshot> {
    for _ in 0..3 {
        let before = platform.read_clipboard_sequence();
        let snapshot = ClipboardSnapshot::read(platform, limit);
        let after = platform.read_clipboard_sequence();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if super::bounded_command::capture_aborted() {
            return None;
        }
        match (before, after) {
            (Some(a), Some(b)) if a == b => return Some(snapshot),
            (None, None) => {
                let repeated = ClipboardSnapshot::read(platform, limit);
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if super::bounded_command::capture_aborted() {
                    return None;
                }
                if snapshot == repeated && platform.read_clipboard_sequence().is_none() {
                    return Some(repeated);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::ForegroundApp;
    use std::{cell::Cell, path::Path};

    struct Clipboard {
        reads: Cell<u32>,
        native: bool,
        settle_after: u32,
    }

    impl PlatformClipboard for Clipboard {
        fn read_clipboard_sequence(&self) -> Option<u32> {
            self.native.then(|| self.reads.get().min(self.settle_after))
        }
        fn read_clipboard_text(&self) -> Option<String> {
            let n = self.reads.get();
            self.reads.set(n + 1);
            Some(n.min(self.settle_after).to_string())
        }
        fn read_clipboard_html(&self) -> Option<String> {
            Some(self.reads.get().min(self.settle_after).to_string())
        }
        fn read_clipboard_image(&self) -> Option<(ClipboardImageData, u32, u32)> {
            None
        }
        fn read_clipboard_file_paths(&self) -> Vec<String> {
            vec![]
        }
        fn get_foreground_app(&self) -> ForegroundApp {
            ForegroundApp::empty()
        }
        fn write_clipboard_text_with_self_trigger(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn extract_app_icon(&self, _: &Path, _: &str, _: &str) -> Option<String> {
            None
        }
    }

    #[test]
    fn retries_replacement_instead_of_saving_mixed_formats() {
        for native in [false, true] {
            let clipboard = Clipboard {
                reads: Cell::new(0),
                native,
                settle_after: 1,
            };
            let snapshot = read_consistent_snapshot(&clipboard, 100).unwrap();
            assert_eq!(snapshot.text.as_deref(), Some("1"));
            assert_eq!(snapshot.html.as_deref(), Some("1"));
        }
    }

    #[test]
    fn continuous_changes_have_a_bounded_retry_budget() {
        for native in [false, true] {
            let clipboard = Clipboard {
                reads: Cell::new(0),
                native,
                settle_after: 100,
            };
            assert!(read_consistent_snapshot(&clipboard, 100).is_none());
            assert_eq!(clipboard.reads.get(), if native { 3 } else { 6 });
        }
    }

    struct Oversized;

    impl PlatformClipboard for Oversized {
        fn read_clipboard_sequence(&self) -> Option<u32> {
            Some(1)
        }
        fn read_clipboard_text(&self) -> Option<String> {
            Some("x".repeat(200))
        }
        fn read_clipboard_html(&self) -> Option<String> {
            Some("y".repeat(200))
        }
        fn read_clipboard_image(&self) -> Option<(ClipboardImageData, u32, u32)> {
            None
        }
        fn read_clipboard_file_paths(&self) -> Vec<String> {
            vec![]
        }
        fn get_foreground_app(&self) -> ForegroundApp {
            ForegroundApp::empty()
        }
        fn write_clipboard_text_with_self_trigger(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn extract_app_icon(&self, _: &Path, _: &str, _: &str) -> Option<String> {
            None
        }
    }

    #[test]
    fn snapshot_truncates_plain_text_and_drops_oversized_rich_formats() {
        let snapshot = read_consistent_snapshot(&Oversized, 100).unwrap();
        assert_eq!(snapshot.text, Some("x".repeat(100)));
        assert_eq!(snapshot.text_truncated_bytes, Some(200));
        assert_eq!(snapshot.html, None);
    }

    struct SingleLockContents;

    impl PlatformClipboard for SingleLockContents {
        fn read_clipboard_sequence(&self) -> Option<u32> {
            Some(7)
        }
        fn read_clipboard_text(&self) -> Option<String> {
            panic!("snapshot must use read_clipboard_contents when provided");
        }
        fn read_clipboard_html(&self) -> Option<String> {
            panic!("snapshot must use read_clipboard_contents when provided");
        }
        fn read_clipboard_rtf(&self) -> Option<String> {
            panic!("snapshot must use read_clipboard_contents when provided");
        }
        fn read_clipboard_image(&self) -> Option<(ClipboardImageData, u32, u32)> {
            panic!("snapshot must use read_clipboard_contents when provided");
        }
        fn read_clipboard_file_paths(&self) -> Vec<String> {
            panic!("snapshot must use read_clipboard_contents when provided");
        }
        fn read_clipboard_source_url(&self) -> Option<String> {
            panic!("snapshot must use read_clipboard_contents when provided");
        }
        fn read_clipboard_contents(&self) -> ClipboardContents {
            ClipboardContents {
                text: Some("one".to_owned()),
                html: Some("<b>one</b>".to_owned()),
                rtf: Some("{\\rtf1 one}".to_owned()),
                image: None,
                files: vec!["C:/one.txt".to_owned()],
                source_url: Some("https://example.com/page".to_owned()),
                read_failed: false,
            }
        }
        fn get_foreground_app(&self) -> ForegroundApp {
            ForegroundApp::empty()
        }
        fn write_clipboard_text_with_self_trigger(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn extract_app_icon(&self, _: &Path, _: &str, _: &str) -> Option<String> {
            None
        }
    }

    #[test]
    fn snapshot_uses_single_contents_read_when_platform_overrides_it() {
        let snapshot = read_consistent_snapshot(&SingleLockContents, 100).unwrap();
        assert_eq!(snapshot.text.as_deref(), Some("one"));
        assert_eq!(snapshot.html.as_deref(), Some("<b>one</b>"));
        assert_eq!(snapshot.rtf.as_deref(), Some("{\\rtf1 one}"));
        assert_eq!(snapshot.files, vec!["C:/one.txt".to_owned()]);
        assert_eq!(
            snapshot.source_url.as_deref(),
            Some("https://example.com/page")
        );
        assert!(!snapshot.read_failed);
    }

    struct ReadFailed;

    impl PlatformClipboard for ReadFailed {
        fn read_clipboard_sequence(&self) -> Option<u32> {
            Some(9)
        }
        fn read_clipboard_contents(&self) -> ClipboardContents {
            ClipboardContents {
                read_failed: true,
                ..Default::default()
            }
        }
        fn read_clipboard_text(&self) -> Option<String> {
            None
        }
        fn read_clipboard_image(&self) -> Option<(ClipboardImageData, u32, u32)> {
            None
        }
        fn read_clipboard_file_paths(&self) -> Vec<String> {
            vec![]
        }
        fn get_foreground_app(&self) -> ForegroundApp {
            ForegroundApp::empty()
        }
        fn write_clipboard_text_with_self_trigger(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn extract_app_icon(&self, _: &Path, _: &str, _: &str) -> Option<String> {
            None
        }
    }

    #[test]
    fn snapshot_preserves_clipboard_read_failure_for_capture_notice() {
        let snapshot = read_consistent_snapshot(&ReadFailed, 100).unwrap();
        assert!(snapshot.read_failed);
        assert_eq!(snapshot.text, None);
    }

    #[test]
    fn bounded_text_respects_utf8_boundaries_and_exact_limit() {
        let (text, truncated) = bounded_text(Some("你好世界".to_owned()), 4);
        assert_eq!(text.as_deref(), Some("你"));
        assert_eq!(truncated, Some(12));

        let (text, truncated) = bounded_text(Some("abcd".to_owned()), 4);
        assert_eq!(text.as_deref(), Some("abcd"));
        assert_eq!(truncated, None);

        let (text, truncated) = bounded_text(Some("   ".to_owned()), 100);
        assert_eq!(text, None);
        assert_eq!(truncated, None);
    }
}
