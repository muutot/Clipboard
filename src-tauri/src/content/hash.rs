use image::GenericImageView;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::PathBuf,
    sync::{LazyLock, Mutex},
};

use super::file_store::FileStore;
use crate::storage::StorageError;

pub fn compute_content_hash(kind: &str, text: &str, resource_path: Option<&str>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(kind.as_bytes());
    hasher.update(text.as_bytes());
    if let Some(path) = resource_path {
        hasher.update(path.as_bytes());
    }
    hex::encode(hasher.finalize())
}

pub fn compute_media_hash(kind: &str, data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(kind.as_bytes());
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Strict maximum width or height for a decoded clipboard/thumbnail image.
/// Generous for multi-monitor and 16K screenshots while rejecting a crafted
/// decompression bomb that would otherwise allocate gigabytes.
pub const MAX_DECODE_DIMENSION: u32 = 16_384;

/// Decodes untrusted image bytes with a strict dimension limit plus the
/// `image` crate's default 512 MiB allocation budget, so a crafted clipboard
/// image cannot exhaust memory. Returns `None` when the image is too large or
/// cannot be decoded.
pub fn decode_image_bytes(data: &[u8]) -> Option<image::DynamicImage> {
    let reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    decode_with_limits(reader)
}

/// Decodes an image file with the same strict limits as [`decode_image_bytes`].
pub fn decode_image_file(path: &std::path::Path) -> Option<image::DynamicImage> {
    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    decode_with_limits(reader)
}

fn decode_with_limits<R: std::io::BufRead + std::io::Seek>(
    mut reader: image::ImageReader<R>,
) -> Option<image::DynamicImage> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_DIMENSION);
    limits.max_image_height = Some(MAX_DECODE_DIMENSION);
    reader.limits(limits);
    reader.decode().ok()
}

/// Computes an image hash from decoded RGBA pixels instead of the source
/// container bytes. Windows exposes a `ClipboardItem` image as DIB data and
/// the capture path re-encodes it as PNG, so hashing pixels keeps a copied
/// image stable across PNG metadata/encoding differences introduced by the
/// browser or the clipboard implementation.
///
/// Non-image data and undecodable image data intentionally fall back to the
/// byte hash so callers retain a deterministic identity even for malformed
/// or legacy records.
pub fn compute_normalized_media_hash(kind: &str, data: &[u8]) -> String {
    compute_normalized_media_hash_uncached(kind, data)
}

fn compute_normalized_media_hash_uncached(kind: &str, data: &[u8]) -> String {
    if kind != "image" {
        return compute_media_hash(kind, data);
    }

    let Some(image) = decode_image_bytes(data) else {
        return compute_media_hash(kind, data);
    };
    let (width, height) = image.dimensions();
    // Hash the decoded pixel bytes directly: `to_rgba8()` keeps both the
    // original DynamicImage buffer and a second full-size RGBA copy alive for
    // one large screenshot. `as_rgba8()` exposes the same underlying buffer
    // when the decoder already produced RGBA8; other representations keep the
    // historical conversion path and unchanged digest.
    let mut hasher = Sha256::new();
    hasher.update(kind.as_bytes());
    hasher.update(width.to_le_bytes());
    hasher.update(height.to_le_bytes());
    match image.as_rgba8() {
        Some(rgba) => hasher.update(rgba.as_raw()),
        None => hasher.update(image.to_rgba8().as_raw()),
    }
    hex::encode(hasher.finalize())
}

/// Bounded LRU of raw-hash → normalized-hash results. A media write registers
/// both hashes and the capture of that same write derives them again; decoding
/// a large screenshot to RGBA8 twice for one identity is pure waste. The cache
/// is keyed by the already-computed raw SHA-256 and only stores the derived
/// value, so every hash handed to callers stays byte-for-byte identical to the
/// algorithm above — self-trigger dedup and content identity are untouched.
const NORMALIZED_HASH_CACHE_CAPACITY: usize = 64;

struct NormalizedHashCache {
    entries: HashMap<String, String>,
    order: VecDeque<String>,
    #[cfg(test)]
    hits: u64,
}

impl NormalizedHashCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            #[cfg(test)]
            hits: 0,
        }
    }

    #[cfg(test)]
    fn get(&self, key: &str) -> Option<String> {
        self.entries.get(key).cloned()
    }

    fn insert(&mut self, key: String, value: String) {
        if self.order.len() >= NORMALIZED_HASH_CACHE_CAPACITY
            && let Some(evicted) = self.order.pop_front()
        {
            self.entries.remove(&evicted);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
    }

    fn get_or_insert(&mut self, key: &str, compute: impl FnOnce() -> String) -> String {
        if let Some(value) = self.entries.get(key) {
            #[cfg(test)]
            {
                self.hits += 1;
            }
            self.order.retain(|cached| cached != key);
            self.order.push_back(key.to_owned());
            return value.clone();
        }
        let value = compute();
        self.insert(key.to_owned(), value.clone());
        value
    }
}

static NORMALIZED_HASH_CACHE: LazyLock<Mutex<NormalizedHashCache>> =
    LazyLock::new(|| Mutex::new(NormalizedHashCache::new()));

/// Returns the hashes that can be observed for a media write. The raw hash
/// keeps compatibility with existing persisted image records, while the
/// normalized hash is the stable identity used across clipboard encodings.
pub fn compute_media_write_hashes(kind: &str, data: &[u8]) -> Vec<String> {
    if kind != "image" {
        return vec![compute_media_hash(kind, data)];
    }
    let mut cache = NORMALIZED_HASH_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    compute_media_write_hashes_with_cache(&mut cache, kind, data)
}

fn compute_media_write_hashes_with_cache(
    cache: &mut NormalizedHashCache,
    kind: &str,
    data: &[u8],
) -> Vec<String> {
    let raw = compute_media_hash(kind, data);
    let normalized =
        cache.get_or_insert(&raw, || compute_normalized_media_hash_uncached(kind, data));
    if normalized == raw {
        vec![raw]
    } else {
        vec![raw, normalized]
    }
}

pub fn compute_clipboard_write_hashes(text: &str) -> Vec<String> {
    let text_variants = newline_variants(text);
    let mut hashes = Vec::with_capacity(text_variants.len() * 4);
    for variant in &text_variants {
        for kind in ["text", "link", "file"] {
            hashes.push(compute_content_hash(kind, variant, None));
        }
    }

    let mut sorted_paths = text_variants
        .first()
        .filter(|variant| variant.contains('\n'))
        .map(|variant| variant.lines().map(str::to_owned).collect::<Vec<_>>());
    if let Some(paths) = &mut sorted_paths {
        paths.sort();
        let joined = paths.join("\n");
        for variant in newline_variants(&joined) {
            hashes.push(compute_content_hash("files", &variant, None));
        }
    }

    hashes
}

/// Canonical hash for a CF_HDROP file capture: a single path hashes as
/// "file", a multi-path group hashes as the sorted "files" join. Text
/// write-backs register the same hashes via `compute_clipboard_write_hashes`,
/// so capture and write-back share one rule.
pub fn compute_file_capture_hash(paths: &[String]) -> String {
    if let [single] = paths {
        return compute_content_hash("file", single, None);
    }
    let mut sorted = paths.to_vec();
    sorted.sort();
    compute_content_hash("files", &sorted.join("\n"), None)
}

fn newline_variants(text: &str) -> Vec<String> {
    let normalized_lf = text.replace("\r\n", "\n").replace('\r', "\n");
    let normalized_crlf = normalized_lf.replace('\n', "\r\n");
    let mut variants = vec![text.to_owned()];
    for variant in [normalized_lf, normalized_crlf] {
        if !variants.contains(&variant) {
            variants.push(variant);
        }
    }
    variants
}

pub fn icon_key(source_app: &str) -> String {
    source_app
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect::<String>()
        .trim_matches('_')
        .to_owned()
}

pub struct AppIconStore {
    icons_dir: PathBuf,
}

impl AppIconStore {
    pub fn new(icons_dir: PathBuf) -> Result<Self, StorageError> {
        fs::create_dir_all(&icons_dir)?;
        Ok(Self { icons_dir })
    }

    pub fn store_icon(&self, key: &str, data: &[u8]) -> Result<PathBuf, StorageError> {
        let hash = compute_content_hash("icon", key, None);
        let ext = infer_icon_extension(data);
        let filename = format!("{}.{}", hash, ext);
        let path = self.icons_dir.join(&filename);

        // Atomic write: concurrent extractions of the same app icon must not
        // interleave into a truncated file, and a crash mid-write must not
        // leave one behind. Only byte-identical files are reused; even
        // equal-length corruption is repaired.
        FileStore::save_bytes_atomically(&path, data)?;

        Ok(path)
    }

    pub fn get_icon_path(&self, key: &str) -> PathBuf {
        let hash = compute_content_hash("icon", key, None);
        let possible_exts = ["png", "ico", "svg", "jpg", "jpeg", "webp"];
        for ext in &possible_exts {
            let path = self.icons_dir.join(format!("{}.{}", hash, ext));
            if path.exists() {
                return path;
            }
        }
        self.icons_dir.join(format!("{}.png", hash))
    }
}

fn infer_icon_extension(data: &[u8]) -> &'static str {
    if data.len() >= 4 && &data[0..4] == b"\x89PNG" {
        return "png";
    }
    if data.len() >= 3 && &data[0..3] == b"\xff\xd8\xff" {
        return "jpg";
    }
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return "webp";
    }
    if data.len() >= 4 && &data[0..4] == b"\x00\x00\x01\x00" {
        return "ico";
    }
    if data.starts_with(b"<svg") || data.starts_with(b"<?xml") {
        return "svg";
    }
    "png"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_hash_is_deterministic() {
        let a = compute_content_hash("text", "hello", None);
        let b = compute_content_hash("text", "hello", None);
        assert_eq!(a, b);
    }

    #[test]
    fn content_hash_differs_by_kind() {
        let a = compute_content_hash("text", "hello", None);
        let b = compute_content_hash("link", "hello", None);
        assert_ne!(a, b);
    }

    #[test]
    fn content_hash_includes_resource_path() {
        let a = compute_content_hash("file", "test", Some("/path/a.txt"));
        let b = compute_content_hash("file", "test", Some("/path/b.txt"));
        assert_ne!(a, b);
    }

    #[test]
    fn icon_key_normalizes_app_names() {
        assert_eq!(icon_key("Google Chrome"), "google_chrome");
        assert_eq!(icon_key("Visual Studio Code"), "visual_studio_code");
        assert_eq!(icon_key("  1Password  "), "1password");
    }

    #[test]
    fn app_icon_store_creates_and_retrieves_icons() {
        let temp = std::env::temp_dir().join(format!(
            "clipboard-icon-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = AppIconStore::new(temp.clone()).unwrap();

        let png_data: &[u8] = &[0x89, b'P', b'N', b'G', 0, 0, 0];
        let path = store.store_icon("firefox", png_data).unwrap();
        assert!(path.exists());

        let retrieved = store.get_icon_path("firefox");
        assert_eq!(retrieved, path);

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn infer_icon_extension_detects_png() {
        assert_eq!(infer_icon_extension(&[0x89, b'P', b'N', b'G', 0]), "png");
    }

    #[test]
    fn infer_icon_extension_detects_jpg() {
        assert_eq!(infer_icon_extension(&[0xff, 0xd8, 0xff, 0]), "jpg");
    }

    #[test]
    fn app_icon_store_retrieves_webp_icons() {
        let temp = std::env::temp_dir().join(format!(
            "clipboard-icon-webp-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = AppIconStore::new(temp.clone()).unwrap();

        let mut webp_data = b"RIFF".to_vec();
        webp_data.extend_from_slice(&[0, 0, 0, 0]);
        webp_data.extend_from_slice(b"WEBP");
        let path = store.store_icon("edge", &webp_data).unwrap();
        assert!(path.extension().map(|e| e == "webp").unwrap_or(false));

        let retrieved = store.get_icon_path("edge");
        assert_eq!(retrieved, path);

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn decode_limits_reject_oversized_dimensions() {
        use image::ImageEncoder;

        let encode = |image: &image::RgbaImage| {
            let mut bytes = Vec::new();
            image::codecs::png::PngEncoder::new(&mut bytes)
                .write_image(
                    image.as_raw(),
                    image.width(),
                    image.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .unwrap();
            bytes
        };

        // One pixel over the strict width limit: only 65 KiB of pixels, but the
        // declared width must be rejected before any large allocation.
        let too_wide = encode(&image::RgbaImage::new(MAX_DECODE_DIMENSION + 1, 1));
        assert!(decode_image_bytes(&too_wide).is_none());

        let small = encode(&image::RgbaImage::new(2, 2));
        assert!(decode_image_bytes(&small).is_some());
    }

    #[test]
    fn media_write_cache_reuses_normalized_hash_for_identical_bytes() {
        use std::io::Cursor;

        let image = image::RgbaImage::from_pixel(3, 2, image::Rgba([9, 40, 250, 255]));
        let mut png = Cursor::new(Vec::new());
        image
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("PNG encoding should succeed");
        let bytes = png.into_inner();

        let mut cache = NormalizedHashCache::new();
        let first = compute_media_write_hashes_with_cache(&mut cache, "image", &bytes);
        assert_eq!(cache.hits, 0, "first derivation must decode");
        let second = compute_media_write_hashes_with_cache(&mut cache, "image", &bytes);
        assert_eq!(cache.hits, 1, "identical bytes must hit the cache");
        assert_eq!(first, second);
        assert_eq!(second.len(), 2);
        assert_eq!(second[0], compute_media_hash("image", &bytes));
        assert_eq!(
            second[1],
            compute_normalized_media_hash("image", &bytes),
            "cached and uncached normalized identities must match exactly"
        );
    }

    #[test]
    fn normalized_hash_cache_evicts_oldest_at_capacity() {
        let mut cache = NormalizedHashCache::new();
        for n in 0..NORMALIZED_HASH_CACHE_CAPACITY + 5 {
            cache.insert(format!("raw-{n}"), format!("normalized-{n}"));
        }
        assert_eq!(cache.entries.len(), NORMALIZED_HASH_CACHE_CAPACITY);
        assert!(cache.get("raw-0").is_none(), "oldest entry must be evicted");
        assert_eq!(
            cache.get(&format!("raw-{}", NORMALIZED_HASH_CACHE_CAPACITY + 4)),
            Some(format!("normalized-{}", NORMALIZED_HASH_CACHE_CAPACITY + 4))
        );
    }
}
