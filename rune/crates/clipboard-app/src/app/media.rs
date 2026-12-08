//! Lazy image-decoder cache and selection-derived media preview state.

use std::sync::{Arc, Mutex};

use clipboard_core::ocr::OcrResult;
use rune::{ImageCache, Waker};

use crate::State;

/// Shared OCR result slot: the worker writes, the render path reads. Small alias keeps the
/// async signatures readable (and avoids clippy's type-complexity lint).
type OcrSlot = Arc<Mutex<Option<OcrResult>>>;
/// Everything the worker needs, owned so it can outlive the borrow on `State`.
type OcrJob = (String, Waker, OcrSlot);

impl State {
    /// Called once with the event-loop waker. Keep it until an image row is actually selected;
    /// building `ImageCache` here would spawn its worker even for a text-only session.
    pub(crate) fn setup(&mut self, waker: Waker) {
        self.media.image_waker = Some(waker);
    }

    pub(crate) fn load_image_preview(&mut self, path: &str, scale: f32) {
        self.media.preview_image = None;
        if path.is_empty() {
            self.media.image_status = Some("image has no resource path".into());
            return;
        }
        if self.media.image_cache.is_none() {
            let Some(waker) = self.media.image_waker.clone() else {
                self.media.image_status = Some("image cache unavailable".into());
                return;
            };
            self.media.image_cache = Some(ImageCache::new(waker));
        }
        let Some(cache) = &self.media.image_cache else {
            self.media.image_status = Some("image cache unavailable".into());
            return;
        };
        // `file_scaled` reads and downsamples on Rune's worker; the UI only keeps a handle.
        let image = cache.file_scaled(std::path::Path::new(path), 320.0, scale);
        self.media.preview_image = Some(image);
        self.media.image_status = Some(format!("previewing {path}"));
    }

    /// Starts a scaled image preview for the selected row when it is an image resource.
    pub(crate) fn refresh_image_preview(&mut self) {
        // F37: clear OCR on EVERY selection change, including image→image (which goes through
        // `load_image_preview` below and would otherwise show the previous image's result).
        self.clear_ocr();
        let Some(detail) = &self.detail else {
            self.clear_image_preview();
            return;
        };
        if detail.kind == "image" {
            let path = detail.resource_path.clone();
            self.load_image_preview(&path, 1.0);
        } else {
            // The decoder worker pool reserves ~17 MiB (4 threads × large stacks). Dropping the
            // cache on a non-image row lets idle workers be reclaimed; the next image selection
            // recreates it lazily from the stored waker.
            self.clear_image_preview();
        }
    }

    /// Drops the image preview and its worker pool. Called whenever the selection is cleared by a
    /// path that does not go through `refresh_image_preview` (filter change, delete, DB toggle).
    pub(crate) fn clear_image_preview(&mut self) {
        self.media.preview_image = None;
        self.media.image_status = None;
        self.media.image_cache = None;
        // F37: an OCR result belongs to one selection. Clearing the media preview on a selection
        // change must also discard a stale result (the OCR tab reads the shared slot verbatim).
        self.clear_ocr();
    }

    /// Clears the F37 OCR result slot and busy flag for the current selection. Called on every
    /// selection change through `refresh_image_preview`, and before starting a new recognition.
    /// Replacing the `Arc` (rather than only setting its contents to `None`) orphans any worker
    /// still in flight for the old selection: it keeps writing to the old slot, which the UI no
    /// longer reads. This is a two-line staleness guard with no generation counter or new field.
    pub(crate) fn clear_ocr(&mut self) {
        self.ocr_result = Arc::new(Mutex::new(None));
        self.ocr_busy = false;
    }

    /// Pre-flight and state reset for one OCR request. Returns the owned path, waker and result
    /// slot only when a worker should actually be spawned. Kept separate so the busy/clear state
    /// transition is unit-testable without spawning a Windows COM worker.
    fn prepare_ocr(&mut self, path: &str) -> Option<OcrJob> {
        if path.is_empty() || !std::path::Path::new(path).is_file() {
            self.media.image_status = Some("image has no readable resource path".into());
            return None;
        }
        // Rotate the slot before spawning, exactly like `load_image_preview` resets
        // `preview_image`, so an in-flight worker from a previous recognition cannot publish a
        // stale result into the slot the UI will read for this request.
        self.clear_ocr();
        self.ocr_busy = true;
        let Some(waker) = self.media.image_waker.clone() else {
            self.ocr_busy = false;
            self.media.image_status = Some("OCR waker unavailable".into());
            return None;
        };
        Some((path.to_owned(), waker, Arc::clone(&self.ocr_result)))
    }

    /// Starts Windows OCR for `path` on a dedicated worker thread (the WinRT `.get()` blocks and
    /// needs its own COM apartment). The worker publishes into the shared slot and wakes the UI;
    /// it never touches `State` or UI directly. On non-Windows it still publishes an honest
    /// failed result so the state machine behaves identically on every platform.
    pub(crate) fn start_ocr(&mut self, path: String) {
        let Some((path, waker, slot)) = self.prepare_ocr(&path) else {
            return;
        };
        self.media.image_status = Some(format!("recognising {path}"));
        std::thread::spawn(move || publish_ocr_result(&path, waker, slot));
    }
}

/// Worker body: recognise `path`, write the result into the shared slot, then wake the UI.
/// Deliberately free of `State` and UI references so it is safe to run off the event loop.
fn publish_ocr_result(path: &str, waker: Waker, slot: OcrSlot) {
    publish_ocr_result_with(path, waker, slot, recognise_for_ocr_path);
}

/// Generic publish step, parameterised over the recogniser so the slot/wake contract is testable
/// with a stub that never enters COM or spawns a worker.
fn publish_ocr_result_with(
    path: &str,
    waker: Waker,
    slot: OcrSlot,
    recognise: impl FnOnce(&str) -> OcrResult,
) {
    let result = recognise(path);
    *slot.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(result);
    waker();
}

/// Platform seam around core's Windows-only recogniser. Every outcome becomes an `OcrResult`:
/// success is `completed`, failure is `failed` with the original error message (no fabricated
/// engine or model version).
fn recognise_for_ocr_path(path: &str) -> OcrResult {
    #[cfg(target_os = "windows")]
    {
        clipboard_core::ocr::recognise_image_path_windows(std::path::Path::new(path))
            .unwrap_or_else(|error| ocr_failed_result(path, error))
    }
    #[cfg(not(target_os = "windows"))]
    {
        ocr_failed_result(path, "OCR is only available on Windows")
    }
}

/// Build an honest failed result using the source path as its identity. No model version is
/// invented; the error message is carried verbatim.
fn ocr_failed_result(path: &str, error: impl Into<String>) -> OcrResult {
    let created_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0);
    OcrResult::failed(path, path, "", error, created_at_ms)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use clipboard_core::ocr::{OcrResult, OcrStatus};

    use super::{ocr_failed_result, publish_ocr_result_with};
    use crate::State;

    /// A `Waker` is an `Arc<dyn Fn() + Send + Sync>`; a counting closure lets the publish test
    /// assert the UI is woken exactly once without a real event loop.
    fn counting_waker(flag: &std::sync::Arc<AtomicBool>) -> rune::Waker {
        let flag = std::sync::Arc::clone(flag);
        std::sync::Arc::new(move || flag.store(true, Ordering::SeqCst))
    }

    #[test]
    fn start_ocr_rejects_empty_and_missing_paths_without_going_busy() {
        let mut state = State::placeholder_init();
        assert!(!state.ocr_busy);
        state.start_ocr(String::new());
        assert!(!state.ocr_busy, "empty path must not start a worker");
        assert!(state.media.image_status.is_some());
        state.start_ocr("B:/definitely/not/a/real/image.png".into());
        assert!(!state.ocr_busy, "missing file must not start a worker");
        assert!(state.ocr_result.lock().unwrap().is_none());
    }

    #[test]
    fn clear_ocr_resets_busy_and_slot() {
        let mut state = State::placeholder_init();
        *state.ocr_result.lock().unwrap() = Some(ocr_failed_result("img", "old error"));
        state.ocr_busy = true;
        state.clear_ocr();
        assert!(!state.ocr_busy);
        assert!(state.ocr_result.lock().unwrap().is_none());
    }

    #[test]
    fn clear_ocr_orphans_an_inflight_worker_slot() {
        let mut state = State::placeholder_init();
        let old_slot = std::sync::Arc::clone(&state.ocr_result);
        // Simulate a worker publishing after the selection changed (i.e. after clear_ocr rotated
        // the Arc). The stale slot must not affect the slot the UI now reads.
        state.clear_ocr();
        *old_slot.lock().unwrap() = Some(ocr_failed_result("old", "stale result"));
        assert!(
            state.ocr_result.lock().unwrap().is_none(),
            "a late result from a previous selection must not surface"
        );
    }

    #[test]
    fn publish_with_stub_writes_slot_and_wakes_ui() {
        let woken = std::sync::Arc::new(AtomicBool::new(false));
        let waker = counting_waker(&woken);
        let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
        let seen = slot.clone();
        publish_ocr_result_with("image.png", waker, slot, |path| {
            assert_eq!(path, "image.png");
            OcrResult::failed("id", "item", "hash", "stub error", 1)
        });
        assert!(woken.load(Ordering::SeqCst), "UI must be woken once");
        let result = seen.lock().unwrap();
        let result = result.as_ref().expect("slot must be written");
        assert_eq!(result.status, OcrStatus::Failed);
        assert_eq!(result.error_message.as_deref(), Some("stub error"));
    }
}
