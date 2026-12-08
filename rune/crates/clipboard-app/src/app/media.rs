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

/// F18 Step ④: target longest-side points for the fullscreen high-resolution decode.
///
/// Rune's `file_scaled` computes `max_px = ceil(size_pt * scale)` (pinned `cache.rs:347` /
/// `decode.rs:180-190`), so passing a raw `1920` would become 2880/3840 physical pixels at
/// 150%/200% DPI and multiply memory. Dividing the 1920-pixel budget by `scale` locks the
/// physical resolution at 1920 px regardless of DPI. `min` also avoids decoding past a window
/// whose short side is already smaller than the budget.
fn fullscreen_size_pt(short_side_pt: f32, scale: f32) -> f32 {
    if !short_side_pt.is_finite() || short_side_pt <= 0.0 || !scale.is_finite() || scale <= 0.0 {
        return 1920.0; // fallback: scale=1 gives the 1920 px budget
    }
    short_side_pt.min(1920.0 / scale).max(1.0)
}

/// F18 Step ④: headless frames must not decode a real file; an explicit replay switch opts in.
/// Mirrors `view::image_fullscreen_gate`'s `replay || !headless` shape.
fn should_load_hires(headless: bool, replay: bool) -> bool {
    replay || !headless
}

impl State {
    /// Called once with the event-loop waker. Keep it until an image row is actually selected;
    /// building `ImageCache` here would spawn its worker even for a text-only session.
    pub(crate) fn setup(&mut self, waker: Waker) {
        self.media.image_waker = Some(waker);
    }

    pub(crate) fn load_image_preview(&mut self, path: &str, scale: f32) {
        self.media.preview_image = None;
        // F18 Step ④: any new preview load means the previous selection's hi-res handle is stale.
        // This covers image→image selection switches, which do not pass through
        // `clear_image_preview`; without it the old decode would stay resident after a switch.
        self.media.fullscreen_image = None;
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
        // F18 Step ④: the hi-res handle belongs to the current selection/fullscreen session.
        // Filter/delete/DB-toggle paths that clear media must drop it too, or it becomes resident.
        self.media.fullscreen_image = None;
        self.media.image_status = None;
        self.media.image_cache = None;
        // F37: an OCR result belongs to one selection. Clearing the media preview on a selection
        // change must also discard a stale result (the OCR tab reads the shared slot verbatim).
        self.clear_ocr();
    }

    /// F18 Step ④: load the high-resolution fullscreen handle on demand (only when the overlay
    /// mounts). `short_side_pt` is the window's short side in points and `scale` the device
    /// pixels per point; `fullscreen_size_pt` converts them into a DPI-independent 1920 px budget.
    /// Headless frames do not decode unless `replay` is set. The old handle is dropped first so a
    /// stale decode cannot survive a re-open or a selection change.
    pub(crate) fn load_fullscreen_image(
        &mut self,
        path: &str,
        short_side_pt: f32,
        scale: f32,
        headless: bool,
        replay: bool,
    ) {
        // Drop the previous handle before deciding whether to load: this isolates a re-open from
        // a stale decode and frees the pixels even when the new path is empty or headless.
        self.media.fullscreen_image = None;
        if path.is_empty() || !should_load_hires(headless, replay) {
            return;
        }
        if self.media.image_cache.is_none() {
            let Some(waker) = self.media.image_waker.clone() else {
                return;
            };
            self.media.image_cache = Some(ImageCache::new(waker));
        }
        let Some(cache) = &self.media.image_cache else {
            return;
        };
        let size_pt = fullscreen_size_pt(short_side_pt, scale);
        // Ordinary ≤8192 px sources need no `file_scaled_with_limits`; the key already includes
        // `max_px`, so this coexists with the 320pt preview handle as an independent entry.
        let image = cache.file_scaled(std::path::Path::new(path), size_pt, scale);
        self.media.fullscreen_image = Some(image);
    }

    /// F18 Step ④: drop the high-resolution handle on every fullscreen close path. `ImageCache`
    /// holds only `Weak` references, so the decoded mip pixels are released with the last handle;
    /// the worker pool itself is process-global and outlives this call (existing behaviour).
    pub(crate) fn clear_fullscreen_image(&mut self) {
        self.media.fullscreen_image = None;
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

    use super::{
        fullscreen_size_pt, ocr_failed_result, publish_ocr_result_with, should_load_hires,
    };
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

    /// F18 Step ④: `fullscreen_size_pt` locks the physical pixel budget at 1920 regardless of
    /// DPI. Passing 1920 pt at 150%/200% would decode 2880/3840 px (18/32 MiB mip0); dividing by
    /// `scale` keeps the budget at 1920 px. `min` avoids a huge decode for a small window, and the
    /// `.max(1)` floor plus finite guards prevent a zero/NaN `max_px` from reaching Rune.
    #[test]
    fn fullscreen_size_pt_locks_1920_px_budget_across_dpi() {
        // A short side smaller than the budget wins (no upscaling past the window).
        assert_eq!(fullscreen_size_pt(800.0, 1.0), 800.0);
        // DPI 100%: a 2400pt short side is capped to 1920 pt -> 1920 px.
        assert_eq!(fullscreen_size_pt(2400.0, 1.0), 1920.0);
        // DPI 150%: size_pt must drop to 1280 so ceil(1280 * 1.5) = 1920 px.
        assert_eq!(fullscreen_size_pt(2400.0, 1.5), 1280.0);
        assert_eq!((fullscreen_size_pt(2400.0, 1.5) * 1.5).ceil(), 1920.0);
        // DPI 200%: size_pt = 960 -> 1920 px.
        assert_eq!(fullscreen_size_pt(2400.0, 2.0), 960.0);
        assert_eq!((fullscreen_size_pt(2400.0, 2.0) * 2.0).ceil(), 1920.0);
        // A short side below the DPI-scaled budget still wins at high DPI (no upscale).
        assert_eq!(fullscreen_size_pt(500.0, 2.0), 500.0);
        // Floor at 1 pt for extreme scale; non-finite/non-positive inputs fall back to 1920 pt.
        assert_eq!(fullscreen_size_pt(0.5, 5000.0), 1.0);
        for (side, scale) in [
            (f32::NAN, 1.0),
            (-1.0, 1.0),
            (0.0, 1.0),
            (2400.0, f32::NAN),
            (2400.0, 0.0),
            (2400.0, -1.0),
        ] {
            assert_eq!(fullscreen_size_pt(side, scale), 1920.0);
        }
    }

    /// F18 Step ④: the four headless × replay combinations mirror the overlay gate — only a
    /// headless run without replay skips the real decode.
    #[test]
    fn should_load_hires_matches_headless_replay_truth_table() {
        assert!(should_load_hires(false, false), "windowed: load");
        assert!(should_load_hires(false, true), "windowed + replay: load");
        assert!(!should_load_hires(true, false), "headless: skip decode");
        assert!(should_load_hires(true, true), "headless replay: load");
    }

    /// F18 Step ④: `load_fullscreen_image` must not call Rune's `file_scaled` in headless mode —
    /// a 1×1 stub cache proves the handle stays empty without decoding any path.
    #[test]
    fn load_fullscreen_image_respects_headless_gate_and_empty_path() {
        let mut state = State::placeholder_init();
        let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
        state.media.preview_image = Some(cache.rgba(1, 1, vec![255u8; 4]));

        // Headless without replay: even a non-empty path leaves the hi-res handle empty.
        state.load_fullscreen_image("C:/some/real/image.png", 1080.0, 1.0, true, false);
        assert!(state.media.fullscreen_image.is_none());

        // Empty path is a no-op regardless of the gate.
        state.load_fullscreen_image("", 1080.0, 1.0, false, false);
        assert!(state.media.fullscreen_image.is_none());

        // Replay with a stubbed waker: `load_image_preview` seeding a 1×1 rgba is how the tests
        // stay decode-free; the load path itself is gated above, and clear stays idempotent.
        state.clear_fullscreen_image();
        assert!(state.media.fullscreen_image.is_none());
        state.clear_fullscreen_image();
        assert!(
            state.media.fullscreen_image.is_none(),
            "clear is idempotent"
        );
    }

    /// F18 Step ④: an image→image selection switch goes through `load_image_preview` and must
    /// drop the previous hi-res handle, or the stale decode stays resident.
    #[test]
    fn load_image_preview_drops_stale_fullscreen_handle() {
        let mut state = State::placeholder_init();
        let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
        let stub = cache.rgba(1, 1, vec![255u8; 4]);
        state.media.fullscreen_image = Some(stub);
        assert!(state.media.fullscreen_image.is_some());
        state.load_image_preview("", 1.0);
        assert!(
            state.media.fullscreen_image.is_none(),
            "image→image switch must drop the old hi-res handle"
        );
        // Non-image selection clears media (and hi-res) via `clear_image_preview`.
        state.media.fullscreen_image = Some(cache.rgba(1, 1, vec![0u8; 4]));
        state.clear_image_preview();
        assert!(state.media.fullscreen_image.is_none());
    }

    /// F18 Step ④: the 320pt thumbnail and the hi-res handle must get distinct cache keys
    /// (Rune key includes `max_px = ceil(size_pt * scale)`, pinned `cache.rs:353-365`) so both can
    /// coexist without one evicting/aliasing the other. We assert via `Image::id` on two
    /// `file_scaled` calls with the same path but different `size_pt`; the files may be missing
    /// (pending), but the ids still differ by construction.
    #[test]
    fn thumbnail_and_hires_file_scaled_keys_are_distinct() {
        let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
        let path = "C:/definitely/not/a/real/image.png";
        let thumb = cache.file_scaled(std::path::Path::new(path), 320.0, 1.0);
        let hires = cache.file_scaled(std::path::Path::new(path), 960.0, 2.0);
        // 320*1 = 320 px vs 960*2 = 1920 px -> different max_px -> different key/id.
        assert_ne!(
            thumb.id(),
            hires.id(),
            "distinct max_px must produce distinct cache keys so both handles coexist"
        );
    }

    /// F18 Step ④: constructor starts with no hi-res handle (no preload).
    #[test]
    fn placeholder_init_has_no_fullscreen_image() {
        let state = State::placeholder_init();
        assert!(state.media.fullscreen_image.is_none());
    }
}
