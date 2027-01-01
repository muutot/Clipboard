use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    thread::{self, JoinHandle},
};

use image::GenericImageView;
use image::codecs::jpeg::JpegEncoder;
use serde::Serialize;

use crate::storage::{Database, StorageError};

/// Raster formats the local thumbnail generator can decode with the `image`
/// crate. File captures use this to decide whether a record gets an initial
/// preview and a thumbnail job; SVG, TIFF, ICO, HEIF and AVIF files stay on
/// their generic file preview instead of queueing a job that cannot succeed.
pub fn supports_thumbnail_mime(mime_type: &str) -> bool {
    let mime = mime_type.split(';').next().unwrap_or_default().trim();
    [
        "image/jpeg",
        "image/png",
        "image/gif",
        "image/webp",
        "image/bmp",
    ]
    .iter()
    .any(|supported| mime.eq_ignore_ascii_case(supported))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailInfo {
    pub preview_path: String,
    pub width: u32,
    pub height: u32,
    pub original_size: u64,
    pub preview_size: u64,
}

pub struct ThumbnailGenerator {
    max_width: u32,
    quality: u8,
}

impl ThumbnailGenerator {
    pub fn new() -> Self {
        Self {
            max_width: 400,
            quality: 85,
        }
    }

    pub fn generate(
        &self,
        image_path: &Path,
        preview_dir: &Path,
    ) -> Result<ThumbnailInfo, StorageError> {
        let original_size = fs::metadata(image_path)?.len();
        let img = super::hash::decode_image_file(image_path).ok_or_else(|| {
            StorageError::Io(std::io::Error::other(
                "image decode error or image dimensions exceed the decode limit",
            ))
        })?;
        let (orig_w, orig_h) = img.dimensions();
        let (w, h) = if orig_w > self.max_width {
            let ratio = self.max_width as f64 / orig_w as f64;
            (self.max_width, (orig_h as f64 * ratio) as u32)
        } else {
            (orig_w, orig_h)
        };
        let resized = img.resize_exact(w.max(1), h.max(1), image::imageops::FilterType::Lanczos3);

        fs::create_dir_all(preview_dir)?;
        let preview_filename = format!("{}.jpg", hash_path(image_path));
        let preview_path = preview_dir.join(&preview_filename);

        let rgb = resized.into_rgb8();
        // Write through a temporary file and rename: the preview path is
        // deterministic, so an in-place encode that fails or is interrupted by
        // a crash would truncate the JPEG the database already references.
        super::file_store::store_atomically(&preview_path, |temporary| {
            let file = fs::File::create(temporary)?;
            let mut encoder = JpegEncoder::new_with_quality(file, self.quality);
            encoder
                .encode(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|e| std::io::Error::other(format!("jpeg encode error: {e}")))
        })?;

        let preview_size = fs::metadata(&preview_path)?.len();

        Ok(ThumbnailInfo {
            preview_path: preview_path.display().to_string(),
            width: w,
            height: h,
            original_size,
            preview_size,
        })
    }
}

impl Default for ThumbnailGenerator {
    fn default() -> Self {
        Self::new()
    }
}

fn hash_path(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(path.display().to_string().as_bytes());
    hex::encode(hasher.finalize())[..16].to_owned()
}

enum ThumbnailTask {
    Generate {
        item_id: String,
        image_path: PathBuf,
    },
    Shutdown,
}

/// Cloneable enqueue handle so producer threads (e.g. the capture worker)
/// never own the worker lifecycle.
#[derive(Clone)]
pub struct ThumbnailQueue {
    sender: Sender<ThumbnailTask>,
    stopped: Arc<AtomicBool>,
}

impl ThumbnailQueue {
    pub fn enqueue(&self, item_id: String, image_path: PathBuf) {
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        let _ = self.sender.send(ThumbnailTask::Generate {
            item_id,
            image_path,
        });
    }
}

pub struct ThumbnailWorker {
    sender: Sender<ThumbnailTask>,
    stopped: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ThumbnailWorker {
    pub fn start(preview_dir: PathBuf, database: Arc<Database>) -> Result<Self, String> {
        let generator = ThumbnailGenerator::new();
        Self::start_with_process(move |item_id, image_path| {
            let _resource_publication = match database.begin_resource_write() {
                Ok(guard) => guard,
                Err(error) => {
                    crate::log_error!("[thumbnail] resource coordination failed: {error}");
                    return;
                }
            };
            match generator.generate(&image_path, &preview_dir) {
                Ok(info) => {
                    let preview_path = &info.preview_path;
                    if let Err(e) = database.set_preview_path(&item_id, preview_path) {
                        crate::log_error!(
                            "[thumbnail] failed to update preview for {item_id}: {e}"
                        );
                    }
                }
                Err(e) => {
                    crate::log_error!("[thumbnail] thumbnail generation failed for {item_id}: {e}");
                }
            }
        })
    }

    fn start_with_process(
        mut process: impl FnMut(String, PathBuf) + Send + 'static,
    ) -> Result<Self, String> {
        let (sender, receiver) = mpsc::channel::<ThumbnailTask>();
        let stopped = Arc::new(AtomicBool::new(false));
        let worker_stopped = stopped.clone();
        let handle = thread::Builder::new()
            .name("thumbnail".to_owned())
            .spawn(move || {
                while let Ok(ThumbnailTask::Generate {
                    item_id,
                    image_path,
                }) = receiver.recv()
                {
                    if worker_stopped.load(Ordering::Acquire) {
                        break;
                    }
                    process(item_id, image_path);
                }
            })
            .map_err(|error| format!("failed to spawn the thumbnail worker thread: {error}"))?;

        Ok(Self {
            sender,
            stopped,
            handle: Some(handle),
        })
    }

    pub fn queue(&self) -> ThumbnailQueue {
        ThumbnailQueue {
            sender: self.sender.clone(),
            stopped: self.stopped.clone(),
        }
    }

    pub fn enqueue(&self, item_id: String, image_path: PathBuf) {
        self.queue().enqueue(item_id, image_path);
    }

    fn request_stop(&self) {
        if !self.stopped.swap(true, Ordering::AcqRel) {
            // Wake an idle receiver; the independent flag bypasses queued work.
            let _ = self.sender.send(ThumbnailTask::Shutdown);
        }
    }

    pub fn stop(&mut self) {
        self.request_stop();
        if let Some(handle) = self.handle.take()
            && handle.thread().id() != thread::current().id()
            && handle.join().is_err()
        {
            crate::log_error!("[thumbnail] worker thread terminated with a panic");
        }
    }
}

impl Drop for ThumbnailWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime};

    use crate::domain::{ClipboardItem, ClipboardKind};
    use crate::storage::{ClipboardRepository, Database};

    use super::{ThumbnailGenerator, ThumbnailWorker};

    fn temporary_dir(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "clipboard-thumbnail-{label}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_png(dir: &std::path::Path, width: u32, height: u32) -> PathBuf {
        let path = dir.join("source.png");
        image::RgbImage::new(width, height).save(&path).unwrap();
        path
    }

    fn image_item(id: &str, image_path: &std::path::Path) -> ClipboardItem {
        ClipboardItem {
            id: id.to_owned(),
            kind: ClipboardKind::Image,
            title: id.to_owned(),
            text_content: None,
            html_content: None,
            rtf_content: None,
            resource_path: Some(image_path.display().to_string()),
            preview_path: Some(image_path.display().to_string()),
            content_hash: format!("hash-{id}"),
            source_app: None,
            size_bytes: 1,
            created_at_ms: 1,
            last_used_at_ms: None,
            is_favorite: false,
            icon_path: None,
            metadata_json: None,
        }
    }

    #[test]
    fn stop_discards_pending_jobs_after_the_in_flight_job_finishes() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc,
        };
        let processed = Arc::new(AtomicUsize::new(0));
        let count = processed.clone();
        let (entered, wait_entered) = mpsc::channel();
        let (release, wait_release) = mpsc::channel();
        let mut worker = ThumbnailWorker::start_with_process(move |_, _| {
            if count.fetch_add(1, Ordering::SeqCst) == 0 {
                entered.send(()).unwrap();
                wait_release.recv_timeout(Duration::from_secs(10)).unwrap();
            }
        })
        .unwrap();
        worker.enqueue("first".into(), PathBuf::from("synthetic"));
        wait_entered.recv_timeout(Duration::from_secs(10)).unwrap();
        for index in 0..100 {
            worker
                .queue()
                .enqueue(index.to_string(), PathBuf::from("synthetic"));
        }
        worker.request_stop();
        release.send(()).unwrap();
        worker.stop();
        assert_eq!(processed.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn thumbnail_support_matches_the_decodable_raster_formats() {
        for supported in [
            "image/jpeg",
            "image/png",
            "image/gif",
            "image/webp",
            "image/bmp",
            "IMAGE/PNG",
            "image/jpeg; charset=binary",
        ] {
            assert!(super::supports_thumbnail_mime(supported), "{supported}");
        }
        for unsupported in [
            "image/svg+xml",
            "image/tiff",
            "image/x-icon",
            "image/heif",
            "image/avif",
            "text/plain",
            "application/pdf",
            "",
        ] {
            assert!(
                !super::supports_thumbnail_mime(unsupported),
                "{unsupported}"
            );
        }
    }

    #[test]
    fn generator_caps_preview_width_and_writes_the_file() {
        let dir = temporary_dir("generator");
        let source = write_png(&dir, 800, 40);

        let info = ThumbnailGenerator::new().generate(&source, &dir).unwrap();

        assert_eq!(info.width, 400);
        assert_eq!(info.height, 20);
        assert!(std::fs::metadata(&info.preview_path).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_updates_the_preview_path_and_stops_cleanly() {
        let dir = temporary_dir("worker");
        let source = write_png(&dir, 100, 60);
        let database = Arc::new(Database::open(dir.join("db.sqlite")).unwrap());
        database.save_item(&image_item("img", &source)).unwrap();

        let mut worker =
            ThumbnailWorker::start(dir.join("previews"), Arc::clone(&database)).unwrap();
        worker.queue().enqueue("img".to_owned(), source.clone());

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let stored = database.get_item("img").unwrap().unwrap();
            if stored.preview_path.as_deref() != Some(source.display().to_string().as_str()) {
                assert!(stored.preview_path.unwrap().ends_with(".jpg"));
                break;
            }
            assert!(Instant::now() < deadline, "thumbnail was never generated");
            std::thread::sleep(Duration::from_millis(20));
        }

        worker.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_updates_the_preview_path_for_an_image_file_record() {
        let dir = temporary_dir("file-worker");
        let source = write_png(&dir, 120, 80);
        let database = Arc::new(Database::open(dir.join("db.sqlite")).unwrap());
        let mut item = image_item("file-image", &source);
        item.kind = ClipboardKind::File;
        item.title = "photo.png".to_owned();
        database.save_item(&item).unwrap();

        let mut worker =
            ThumbnailWorker::start(dir.join("previews"), Arc::clone(&database)).unwrap();
        worker
            .queue()
            .enqueue("file-image".to_owned(), source.clone());

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let stored = database.get_item("file-image").unwrap().unwrap();
            if stored.preview_path.as_deref() != Some(source.display().to_string().as_str()) {
                assert!(stored.preview_path.unwrap().ends_with(".jpg"));
                assert_eq!(stored.kind, ClipboardKind::File);
                break;
            }
            assert!(Instant::now() < deadline, "thumbnail was never generated");
            std::thread::sleep(Duration::from_millis(20));
        }

        worker.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_is_idempotent_and_enqueue_after_stop_does_not_panic() {
        let dir = temporary_dir("stop");
        let database = Arc::new(Database::open(dir.join("db.sqlite")).unwrap());

        let mut worker = ThumbnailWorker::start(dir.join("previews"), database).unwrap();
        let queue = worker.queue();
        worker.stop();
        worker.stop();
        queue.enqueue("img".to_owned(), dir.join("missing.png"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
