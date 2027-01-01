//! System-clipboard clearing for bulk history removals.
//!
//! Clearing the history (or a whole storage kind, or the recycle bin) used to
//! leave the deleted content sitting on the system clipboard. When the current
//! clipboard payload still matches one of the removed records, these helpers
//! clear it too. Everything here is guarded by the clipboard revision number
//! so a copy that lands after the removal is never erased.

use std::collections::HashSet;

use crate::commands::capture::{normalize_platform_image_to_png, text_capture_identity};
use crate::content;
use crate::platform::PlatformClipboard;
use crate::platform::clipboard_snapshot::{ClipboardSnapshot, read_consistent_snapshot};

/// Hashes the capture pipeline would store for this clipboard snapshot,
/// following the worker's format priority: image first, then files, then
/// text (a capture stores exactly one of those per clipboard revision). An
/// image payload that cannot be normalized falls through to files/text, the
/// same data the snapshot still carries.
pub(crate) fn clipboard_snapshot_hashes(snapshot: &ClipboardSnapshot) -> Vec<String> {
    if let Some((image, width, height)) = snapshot.image.clone() {
        let png = normalize_platform_image_to_png(image, width, height);
        if !png.is_empty() {
            return content::hash::compute_media_write_hashes("image", &png);
        }
    }
    if !snapshot.files.is_empty() {
        return vec![content::hash::compute_file_capture_hash(&snapshot.files)];
    }
    text_capture_identity(
        snapshot.text.clone(),
        snapshot.text_truncated_bytes,
        snapshot.html.clone(),
        snapshot.rtf.clone(),
    )
    .map(|(_, hash)| vec![hash])
    .unwrap_or_default()
}

/// Clears the system clipboard when its current content matches one of the
/// removed records. Returns whether the clipboard was actually cleared.
///
/// Sequence guard: the revision is read before the snapshot and re-checked
/// after it, then handed to `clear_clipboard_if_sequence`, which re-verifies
/// it under the clipboard lock on Windows. Content copied after the snapshot
/// therefore stays untouched. Platforms without a revision counter never
/// clear here, because an unguarded clear could erase newer content.
pub(crate) fn clear_clipboard_if_matches(
    platform: &dyn PlatformClipboard,
    removed_hashes: &HashSet<String>,
    text_limit: usize,
) -> bool {
    if removed_hashes.is_empty() {
        return false;
    }
    let Some(sequence) = platform.read_clipboard_sequence() else {
        return false;
    };
    let Some(snapshot) = read_consistent_snapshot(platform, text_limit) else {
        return false;
    };
    if snapshot.read_failed || platform.read_clipboard_sequence() != Some(sequence) {
        return false;
    }
    let matches = clipboard_snapshot_hashes(&snapshot)
        .iter()
        .any(|hash| removed_hashes.contains(hash));
    if !matches {
        return false;
    }
    match platform.clear_clipboard_if_sequence(sequence) {
        Ok(cleared) => cleared,
        Err(error) => {
            crate::log_warn!("[clipboard] failed to clear matching system clipboard: {error}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::clipboard_snapshot::ClipboardContents;
    use crate::platform::{ClipboardImageData, ForegroundApp};
    use std::cell::{Cell, RefCell};
    use std::path::Path;

    /// Scripted clipboard double: reports a fixed snapshot, an optional
    /// revision, and records every conditional clear request.
    struct FakeClipboard {
        snapshot: ClipboardContents,
        sequence: Option<u32>,
        cleared_for: RefCell<Vec<u32>>,
        clear_result: Result<bool, String>,
        reads: Cell<u32>,
    }

    impl FakeClipboard {
        fn new(snapshot: ClipboardContents) -> Self {
            Self {
                snapshot,
                sequence: Some(11),
                cleared_for: RefCell::new(Vec::new()),
                clear_result: Ok(true),
                reads: Cell::new(0),
            }
        }
    }

    impl PlatformClipboard for FakeClipboard {
        fn read_clipboard_sequence(&self) -> Option<u32> {
            self.sequence
        }
        fn read_clipboard_contents(&self) -> ClipboardContents {
            self.reads.set(self.reads.get() + 1);
            self.snapshot.clone()
        }
        fn read_clipboard_text(&self) -> Option<String> {
            self.snapshot.text.clone()
        }
        fn read_clipboard_image(&self) -> Option<(ClipboardImageData, u32, u32)> {
            self.snapshot.image.clone()
        }
        fn read_clipboard_file_paths(&self) -> Vec<String> {
            self.snapshot.files.clone()
        }
        fn clear_clipboard_if_sequence(&self, expected: u32) -> Result<bool, String> {
            self.cleared_for.borrow_mut().push(expected);
            self.clear_result.clone()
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

    fn text_contents(text: &str) -> ClipboardContents {
        ClipboardContents {
            text: Some(text.to_owned()),
            ..Default::default()
        }
    }

    fn removed(hashes: &[String]) -> HashSet<String> {
        hashes.iter().cloned().collect()
    }

    #[test]
    fn clears_when_clipboard_text_matches_a_removed_text_record() {
        let text = "removed secret";
        let hash = text_capture_identity(Some(text.to_owned()), None, None, None)
            .unwrap()
            .1;
        let clipboard = FakeClipboard::new(text_contents(text));
        assert!(clear_clipboard_if_matches(
            &clipboard,
            &removed(&[hash]),
            1024
        ));
        assert_eq!(*clipboard.cleared_for.borrow(), vec![11]);
    }

    #[test]
    fn link_text_matches_a_removed_link_record() {
        let url = "https://example.com/page";
        let clipboard = FakeClipboard::new(text_contents(url));
        let hash = content::hash::compute_content_hash("link", url, None);
        assert!(clear_clipboard_if_matches(
            &clipboard,
            &removed(&[hash]),
            1024
        ));
        assert_eq!(*clipboard.cleared_for.borrow(), vec![11]);
    }

    #[test]
    fn leaves_a_different_clipboard_payload_untouched() {
        let removed_hash = content::hash::compute_content_hash("text", "old", None);
        let clipboard = FakeClipboard::new(text_contents("new content"));
        assert!(!clear_clipboard_if_matches(
            &clipboard,
            &removed(&[removed_hash]),
            1024
        ));
        assert!(clipboard.cleared_for.borrow().is_empty());
    }

    #[test]
    fn matches_a_removed_file_record_with_the_capture_hash() {
        let paths = vec!["C:/one.txt".to_owned(), "C:/two.txt".to_owned()];
        let hash = content::hash::compute_file_capture_hash(&paths);
        let clipboard = FakeClipboard::new(ClipboardContents {
            files: paths,
            ..Default::default()
        });
        assert!(clear_clipboard_if_matches(
            &clipboard,
            &removed(&[hash]),
            1024
        ));
        assert_eq!(*clipboard.cleared_for.borrow(), vec![11]);
    }

    #[test]
    fn matches_a_removed_image_record_by_raw_or_normalized_hash() {
        let frame = image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(frame)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let bytes = png.into_inner();
        let hashes = content::hash::compute_media_write_hashes("image", &bytes);
        for hash in hashes {
            let clipboard = FakeClipboard::new(ClipboardContents {
                text: Some("fallback text".to_owned()),
                image: Some((ClipboardImageData::Png(bytes.clone()), 2, 2)),
                ..Default::default()
            });
            assert!(clear_clipboard_if_matches(
                &clipboard,
                &removed(&[hash]),
                1024
            ));
            assert_eq!(*clipboard.cleared_for.borrow(), vec![11]);
        }
    }

    #[test]
    fn rich_only_clipboard_matches_the_derived_plain_text_record() {
        let clipboard = FakeClipboard::new(ClipboardContents {
            html: Some("<p>hello <b>world</b></p>".to_owned()),
            ..Default::default()
        });
        let hash = clipboard_snapshot_hashes(&clipboard_snapshot(&clipboard))
            .into_iter()
            .next()
            .expect("rich-only snapshot derives a text identity");
        assert!(clear_clipboard_if_matches(
            &clipboard,
            &removed(&[hash]),
            1024
        ));
    }

    fn clipboard_snapshot(clipboard: &FakeClipboard) -> ClipboardSnapshot {
        read_consistent_snapshot(clipboard, 1024).unwrap()
    }

    #[test]
    fn refuses_to_clear_without_a_sequence_counter_or_with_mismatched_revision() {
        let text = "removed secret";
        let hash = text_capture_identity(Some(text.to_owned()), None, None, None)
            .unwrap()
            .1;

        let mut clipboard = FakeClipboard::new(text_contents(text));
        clipboard.sequence = None;
        assert!(!clear_clipboard_if_matches(
            &clipboard,
            &removed(std::slice::from_ref(&hash)),
            1024
        ));

        // Sequence moves while the snapshot is being read.
        struct MovingSequence(FakeClipboard);
        impl PlatformClipboard for MovingSequence {
            fn read_clipboard_sequence(&self) -> Option<u32> {
                let reads = self.0.reads.get();
                Some(11 + reads)
            }
            fn read_clipboard_contents(&self) -> ClipboardContents {
                self.0.reads.set(self.0.reads.get() + 1);
                self.0.snapshot.clone()
            }
            fn read_clipboard_text(&self) -> Option<String> {
                None
            }
            fn read_clipboard_image(&self) -> Option<(ClipboardImageData, u32, u32)> {
                None
            }
            fn read_clipboard_file_paths(&self) -> Vec<String> {
                Vec::new()
            }
            fn clear_clipboard_if_sequence(&self, expected: u32) -> Result<bool, String> {
                self.0.cleared_for.borrow_mut().push(expected);
                Ok(true)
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
        let moving = MovingSequence(FakeClipboard::new(text_contents(text)));
        assert!(!clear_clipboard_if_matches(
            &moving,
            &removed(&[hash]),
            1024
        ));
        assert!(moving.0.cleared_for.borrow().is_empty());
    }

    #[test]
    fn refuses_when_read_failed_removed_set_empty_or_clear_errors() {
        let text = "removed secret";
        let hash = text_capture_identity(Some(text.to_owned()), None, None, None)
            .unwrap()
            .1;

        let failed = FakeClipboard::new(ClipboardContents {
            read_failed: true,
            ..text_contents(text)
        });
        assert!(!clear_clipboard_if_matches(
            &failed,
            &removed(std::slice::from_ref(&hash)),
            1024
        ));

        let clipboard = FakeClipboard::new(text_contents(text));
        assert!(!clear_clipboard_if_matches(
            &clipboard,
            &HashSet::new(),
            1024
        ));

        let mut erroring = FakeClipboard::new(text_contents(text));
        erroring.clear_result = Err("locked".to_owned());
        assert!(!clear_clipboard_if_matches(
            &erroring,
            &removed(&[hash]),
            1024
        ));
    }
}
