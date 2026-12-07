//! Lazy image-decoder cache and selection-derived media preview state.

use rune::{ImageCache, Waker};

use crate::State;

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
    }
}
