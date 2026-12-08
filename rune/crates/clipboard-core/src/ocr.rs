//! OCR domain types for the Rune preview build.
//!
//! Pure data structures only: no I/O, no database, no engine. Field names and
//! serde casing mirror the released Tauri build (`src-tauri/src/domain/ocr_result.rs`)
//! and the recommended contract in `dsh/rune-ocr-contract.md` §3.1 so the two
//! builds can be reconciled field by field later.
//!
//! The one Windows-only exception is [`recognise_image_path_windows`]: a thin
//! path wrapper that reads a preview image from disk, initialises COM on the
//! calling worker thread with a paired RAII guard, and delegates to the WinRT
//! engine below. UI wiring is deliberately out of scope for this crate.

use serde::{Deserialize, Serialize};

/// State machine of a single OCR recognition task.
///
/// Mirrors `domain/ocr_result.rs:5-10`. Wire names are lowercase via
/// `#[serde(rename_all = "camelCase")]` (enum variants are lowercased by that
/// attribute as well, matching the released `pending/processing/completed/failed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OcrStatus {
    Pending,
    Processing,
    Completed,
    Failed,
}

impl OcrStatus {
    /// Whether no further transition is expected for this status.
    ///
    /// Both `Completed` and `Failed` are terminal in the released worker
    /// (`ocr/worker.rs`: the detail panel stops polling on either).
    pub fn is_terminal(self) -> bool {
        matches!(self, OcrStatus::Completed | OcrStatus::Failed)
    }

    /// Stable lowercase name used by the frontend contract.
    pub fn as_str(self) -> &'static str {
        match self {
            OcrStatus::Pending => "pending",
            OcrStatus::Processing => "processing",
            OcrStatus::Completed => "completed",
            OcrStatus::Failed => "failed",
        }
    }
}

/// Engine kind reported with an OCR result.
///
/// The released build stores this as an untyped `String` (`ocr_result.rs:28`),
/// usually `"ppocr"` or `"tesseract"`. This enum gives the Rune side a typed
/// vocabulary while keeping JSON round-trips readable. Each variant is
/// explicitly renamed so the wire value matches the released `engine` strings
/// (e.g. `ppocr`, not `ppOcr`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OcrEngineKind {
    /// PP-OCRv6 via oar-ocr + ONNX Runtime (the primary engine).
    #[serde(rename = "ppocr")]
    PpOcr,
    /// Tesseract compatibility fallback.
    #[serde(rename = "tesseract")]
    Tesseract,
    /// Windows system OCR (`Windows.Media.Ocr`); no downloaded model file.
    #[serde(rename = "windows-ocr")]
    WindowsOcr,
    /// Honest empty implementation: no engine available.
    #[serde(rename = "noop")]
    Noop,
    /// Any other engine name, kept verbatim (forward/backward compatibility
    /// with the released free-form `engine` column).
    Other(String),
}

impl OcrEngineKind {
    pub fn as_str(&self) -> &str {
        match self {
            OcrEngineKind::PpOcr => "ppocr",
            OcrEngineKind::Tesseract => "tesseract",
            OcrEngineKind::WindowsOcr => WINDOWS_OCR_ENGINE,
            OcrEngineKind::Noop => "noop",
            OcrEngineKind::Other(name) => name,
        }
    }
}

/// One recognised text block with its bounding box in source-image pixels.
///
/// Field layout matches `domain/ocr_result.rs:14-21`; `bounding_box` in the
/// task brief is the geometric equivalent of the four released scalars
/// `left/top/width/height`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrTextBlock {
    pub text: String,
    pub confidence: f32,
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

impl OcrTextBlock {
    pub fn new(
        text: impl Into<String>,
        confidence: f32,
        left: u32,
        top: u32,
        width: u32,
        height: u32,
    ) -> Self {
        Self {
            text: text.into(),
            confidence,
            left,
            top,
            width,
            height,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// Full recognition result for one clipboard image item.
///
/// Mirrors `domain/ocr_result.rs:25-37` field for field, including the
/// `model_version`/`image_hash` columns and the nullable completion/error
/// fields. JSON names are camelCase (`itemId`, `modelVersion`, `fullText`, ...)
/// exactly as in the released build.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrResult {
    pub id: String,
    pub item_id: String,
    pub status: OcrStatus,
    pub engine: String,
    pub model_version: String,
    pub language: Option<String>,
    /// Recognised full text. This is the released contract's `full_text`
    /// (`ocr_result.rs:31`) and the single authoritative text field. The task
    /// brief's `text` JSON name is accepted on input via a serde alias, so a
    /// caller can never desynchronise two copies of the same text.
    #[serde(alias = "text")]
    pub full_text: String,
    pub blocks: Vec<OcrTextBlock>,
    pub image_hash: String,
    pub created_at_ms: i64,
    pub completed_at_ms: Option<i64>,
    pub error_message: Option<String>,
}

impl OcrResult {
    /// Construct a pending task for an image item.
    pub fn pending(
        id: impl Into<String>,
        item_id: impl Into<String>,
        image_hash: impl Into<String>,
        created_at_ms: i64,
    ) -> Self {
        Self {
            id: id.into(),
            item_id: item_id.into(),
            status: OcrStatus::Pending,
            engine: String::new(),
            model_version: String::new(),
            language: None,
            full_text: String::new(),
            blocks: Vec::new(),
            image_hash: image_hash.into(),
            created_at_ms,
            completed_at_ms: None,
            error_message: None,
        }
    }

    /// Construct a completed result with no completion timestamp supplied.
    ///
    /// All nine arguments map one-to-one to distinct `OcrResult` fields (identity,
    /// engine metadata, recognition output, provenance), mirroring the released
    /// `OcrResult::completed` all-fields constructor. The groups are heterogeneous
    /// with no cohesive sub-structure to extract, so splitting them into a params
    /// struct would only duplicate `OcrResult` itself; a targeted allow is clearer.
    #[allow(clippy::too_many_arguments)]
    pub fn completed(
        id: impl Into<String>,
        item_id: impl Into<String>,
        engine: impl Into<String>,
        model_version: impl Into<String>,
        language: Option<&str>,
        text: impl Into<String>,
        blocks: Vec<OcrTextBlock>,
        image_hash: impl Into<String>,
        created_at_ms: i64,
    ) -> Self {
        let mut result = Self::pending(id, item_id, image_hash, created_at_ms);
        result.status = OcrStatus::Completed;
        result.engine = engine.into();
        result.model_version = model_version.into();
        result.language = language.map(str::to_owned);
        result.full_text = text.into();
        result.blocks = blocks;
        result.completed_at_ms = Some(created_at_ms);
        result
    }

    /// Construct a failed result carrying the last error message.
    pub fn failed(
        id: impl Into<String>,
        item_id: impl Into<String>,
        image_hash: impl Into<String>,
        error_message: impl Into<String>,
        created_at_ms: i64,
    ) -> Self {
        let mut result = Self::pending(id, item_id, image_hash, created_at_ms);
        result.status = OcrStatus::Failed;
        result.error_message = Some(error_message.into());
        result.completed_at_ms = Some(created_at_ms);
        result
    }

    /// Text of a successful result; `None` for pending/processing/failed.
    ///
    /// An empty `Some("")` for a completed result with no recognised text is
    /// intentional and distinct from a non-completed state.
    pub fn success_text(&self) -> Option<&str> {
        if self.status == OcrStatus::Completed {
            Some(&self.full_text)
        } else {
            None
        }
    }

    /// Whether a completed result carries no text and no blocks.
    pub fn is_empty(&self) -> bool {
        self.status == OcrStatus::Completed && self.full_text.is_empty() && self.blocks.is_empty()
    }
}

/// Engine label written by the Windows system-OCR backend.
///
/// Kept distinct from the released `ppocr`/`tesseract` strings so a result is
/// always traceable to the engine that produced it (`dsh/rune-win-ocr-feasibility.md`
/// §5.6). Exposed as a constant so callers and tests never hand-write the string.
pub const WINDOWS_OCR_ENGINE: &str = "windows-ocr";

/// Model version for the Windows system-OCR backend: deliberately **empty**.
///
/// `Windows.Media.Ocr` has no downloadable model file and therefore no version
/// string comparable to the released PP-OCRv6 `v6-small` tag. Writing a fake
/// PP-OCR version here would make the result indistinguishable from the released
/// engine's output; an empty value honestly means "no model version applies".
pub const WINDOWS_OCR_MODEL_VERSION: &str = "";

/// Intermediate, engine-agnostic payload produced by the Windows backend.
///
/// Pure Rust data so [`build_result`] and the coordinate mapping can be unit
/// tested without ever constructing a COM/WinRT object.
#[derive(Debug, Clone, PartialEq)]
struct OcrPayload {
    full_text: String,
    blocks: Vec<OcrTextBlock>,
    language: Option<String>,
}

/// Round a WinRT `f32` coordinate to a non-negative `u32` source-image pixel.
///
/// `Windows.Foundation.Rect` uses floats while [`OcrTextBlock`] uses `u32`.
/// Negative, NaN and infinite inputs collapse to `0`; large **finite** values
/// saturate to `u32::MAX`. Rounding is to the nearest integer (`.5` up).
fn float_to_u32(value: f32) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        0
    } else {
        value.round() as u32
    }
}

/// Map a `Windows.Foundation.Rect` (X/Y/Width/Height) onto an [`OcrTextBlock`].
///
/// WinRT does **not** expose a per-word confidence score, so `confidence` is
/// passed through verbatim by the caller (currently `0.0`, meaning "unreported")
/// rather than fabricated. Kept as a free function on plain `f32` inputs so the
/// mapping is testable on any platform.
fn block_from_geo(
    text: &str,
    confidence: f32,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> OcrTextBlock {
    OcrTextBlock::new(
        text,
        confidence,
        float_to_u32(x),
        float_to_u32(y),
        float_to_u32(width),
        float_to_u32(height),
    )
}

/// Turn a backend outcome into a wire-ready [`OcrResult`].
///
/// Success becomes `OcrResult::completed` with the honest `windows-ocr` engine
/// tag and empty model version; any failure becomes `OcrResult::failed` with the
/// original error message. This is the single place that decides success vs.
/// failed status, so the downgrade is fully unit-testable without touching WinRT.
fn build_result(
    id: String,
    item_id: String,
    image_hash: String,
    created_at_ms: i64,
    outcome: Result<OcrPayload, String>,
) -> OcrResult {
    match outcome {
        Ok(payload) => OcrResult::completed(
            id,
            item_id,
            WINDOWS_OCR_ENGINE,
            WINDOWS_OCR_MODEL_VERSION,
            payload.language.as_deref(),
            payload.full_text,
            payload.blocks,
            image_hash,
            created_at_ms,
        ),
        Err(message) => OcrResult::failed(id, item_id, image_hash, message, created_at_ms),
    }
}

/// Low-level SHA-256 hex digest, reused as the result's `image_hash` identity.
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = <sha2::Sha256 as sha2::Digest>::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Wall-clock timestamp in milliseconds, mirroring `history_write::now_ms`.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

// ---- Windows path wrapper: COM apartment lifetime ---------------------------
//
// `windows::Win32::System::Com::{CoInitializeEx, CoUninitialize}` would be the
// canonical bindings, but that module is gated on the `Win32_System_Com`
// cargo feature, which is NOT in `clipboard-core`'s resolved windows 0.61
// feature set (only Foundation / Globalization / Graphics / Media / Storage —
// verified with `cargo tree -p clipboard-core -e features`). Adding that
// feature means editing `Cargo.toml`, which is outside this task's scope, so
// the two imports below are declared locally. They are ABI-identical to
// windows-link 0.1.3's `link!("ole32.dll" "system" ...)` expansion, so the
// behaviour matches the documented COM approach and no dependency changes.
//
// `COINIT_APARTMENTTHREADED` is windows 0.61's `COINIT(2)` (`Win32/System/
// Com/mod.rs:1802`). STA is the conventional apartment for WinRT image APIs.

/// `COINIT_APARTMENTTHREADED` from windows 0.61 (`COINIT(2)`).
#[cfg(target_os = "windows")]
const COINIT_APARTMENTTHREADED: u32 = 2;

// `import_name_type = "undecorated"` is only valid on 32-bit x86 (matching
// windows-link 0.1.3's cfg split); x86_64 and other targets omit it.
#[cfg(all(target_os = "windows", target_arch = "x86"))]
#[link(
    name = "ole32",
    kind = "raw-dylib",
    modifiers = "+verbatim",
    import_name_type = "undecorated"
)]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *const core::ffi::c_void, dw_co_init: u32) -> i32;
    fn CoUninitialize();
}

#[cfg(all(target_os = "windows", not(target_arch = "x86")))]
#[link(name = "ole32", kind = "raw-dylib", modifiers = "+verbatim")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *const core::ffi::c_void, dw_co_init: u32) -> i32;
    fn CoUninitialize();
}

/// Initialise COM for the calling worker thread.
///
/// Returns `true` for S_OK (first init) **and** S_FALSE (already initialised):
/// both outcomes require exactly one matching `CoUninitialize`. A negative
/// HRESULT (for example `RPC_E_CHANGED_MODE`, `0x80010106`) is a real failure
/// and must not be balanced.
#[cfg(target_os = "windows")]
fn com_init() -> bool {
    // SAFETY: a null reserved pointer and a valid COINIT flag are passed. This
    // runs once per worker thread before any WinRT call, and its success is
    // tracked by `ComApartmentGuard` for a paired `CoUninitialize`.
    unsafe { CoInitializeEx(core::ptr::null(), COINIT_APARTMENTTHREADED) >= 0 }
}

/// Balance one successful [`com_init`] call.
#[cfg(target_os = "windows")]
fn com_uninit() {
    // SAFETY: `ComApartmentGuard::drop` calls this exactly once for each
    // successful `com_init`; it is never called when initialisation failed.
    unsafe { CoUninitialize() }
}

/// RAII guard guaranteeing a paired `CoUninitialize` for a successful
/// `CoInitializeEx`, including on `?` early returns and panics.
///
/// The uninit action is generic so init/drop pairing is unit-testable with
/// counters without ever entering COM.
#[cfg(target_os = "windows")]
struct ComApartmentGuard<F: FnMut()> {
    uninit: F,
}

#[cfg(target_os = "windows")]
impl<F: FnMut()> ComApartmentGuard<F> {
    /// Run `init` first; only on success build a guard that runs `uninit`.
    fn enter<I: FnOnce() -> bool>(init: I, uninit: F) -> Result<Self, String> {
        if !init() {
            return Err(
                "CoInitializeEx failed on this thread (COM apartment unavailable)".to_owned(),
            );
        }
        Ok(Self { uninit })
    }
}

#[cfg(target_os = "windows")]
impl<F: FnMut()> Drop for ComApartmentGuard<F> {
    fn drop(&mut self) {
        (self.uninit)();
    }
}

/// Read the image bytes for a pre-flight-failed result.
///
/// The path comes from the caller's preview data root and is opened read-only;
/// this crate never creates, rewrites or cleans up resource files.
#[cfg(target_os = "windows")]
fn read_image_file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("read image '{}': {error}", path.display()))
}

/// Build an honest failed result for an error that happened before the WinRT
/// engine could produce an identity. `identity` is the path string on a read
/// failure and the file bytes on a COM-init failure.
#[cfg(target_os = "windows")]
fn preflight_failure(identity: &[u8], error: impl Into<String>) -> OcrResult {
    let created_at_ms = now_ms();
    let image_hash = sha256_hex(identity);
    let item_id = image_hash.clone();
    let id = format!("{image_hash}-{created_at_ms}");
    OcrResult::failed(id, item_id, image_hash, error, created_at_ms)
}

/// Recognise the image at `path` with the Windows system OCR engine.
///
/// # Platform and threading contract
///
/// - Compiled **only** on Windows (`#[cfg(target_os = "windows")]`). Other
///   platforms keep the honest no-op / `m5-ocr-unavailable` path.
/// - `std::fs::read(path)` reads the original encoded image bytes from the
///   caller's preview data root (read-only, ADR-06 compliant). The decoded,
///   downsampled RGBA in `MediaState.preview_image` is deliberately **not**
///   used: WinRT's `BitmapDecoder` needs the encoded stream.
/// - COM is initialised here with a paired RAII guard (`ComApartmentGuard`)
///   via `CoInitializeEx`/`CoUninitialize`, so the apartment is released on
///   success, error and panic. `recognise_image_windows` blocks inside
///   `IAsyncOperation::get()`, therefore **the caller must run this function
///   on a background worker thread**, never on the UI thread. Passing a
///   shared, reused pool thread is still unsafe because its apartment state
///   may already be MTA; use a dedicated worker.
/// - No model download: the engine and language packs ship with Windows.
///   Available languages depend on the system.
///
/// # Return value
///
/// Every recognition outcome is returned as `Ok(OcrResult)`: success is
/// `OcrResult::completed` tagged `windows-ocr`, and any failure (unreadable
/// path, COM-init failure, decode error, no recognizer language, oversized
/// image, `RecognizeAsync` error) is downgraded to `OcrResult::failed` with
/// the error message. `engine` and `model_version` are never fabricated.
/// The outer `Result` is reserved for hard pre-flight errors before an
/// `OcrResult` identity can be formed; it is currently always `Ok` here.
/// Core of the path wrapper, parameterised over COM init/uninit and the
/// recogniser so the read-failure and guard-pairing logic is unit-testable
/// without entering COM. The public [`recognise_image_path_windows`] supplies
/// the real functions.
#[cfg(target_os = "windows")]
fn recognise_image_path_with<I, F, R>(
    path: &std::path::Path,
    init: I,
    uninit: F,
    recognise: R,
) -> Result<OcrResult, String>
where
    I: FnOnce() -> bool,
    F: FnMut(),
    R: FnOnce(&[u8]) -> Result<OcrResult, String>,
{
    let bytes = match read_image_file(path) {
        Ok(bytes) => bytes,
        Err(message) => {
            return Ok(preflight_failure(
                path.as_os_str().as_encoded_bytes(),
                message,
            ));
        }
    };

    // Keep the guard alive for the whole blocking recognition. If COM is
    // already initialised in an incompatible mode we fail honestly rather
    // than risking RPC_E_CHANGED_MODE later inside WinRT.
    let _apartment = match ComApartmentGuard::enter(init, uninit) {
        Ok(guard) => guard,
        Err(message) => return Ok(preflight_failure(&bytes, message)),
    };

    // BLOCKING `.get()` inside — this function must be on a worker thread.
    recognise(&bytes)
}

#[cfg(target_os = "windows")]
#[allow(clippy::unnecessary_wraps)]
pub fn recognise_image_path_windows(path: &std::path::Path) -> Result<OcrResult, String> {
    recognise_image_path_with(path, com_init, com_uninit, recognise_image_windows)
}

/// Recognise a clipboard image with the Windows system OCR engine.
///
/// # Platform and threading contract
///
/// - Compiled **only** on Windows (`#[cfg(target_os = "windows")]`). Other
///   platforms keep the existing honest no-op / `m5-ocr-unavailable` path.
/// - `.get()` on `IAsyncOperation` blocks the calling thread. **The caller must
///   invoke this function on a background thread**, never the UI thread; the
///   thread should also be COM/WinRT-initialised. The Rune worker thread's COM
///   apartment state is still an unverified real-device gap
///   (`dsh/rune-win-ocr-feasibility.md` §5.2 / §7.1) — WinRT may return
///   `RPC_E_CHANGED_MODE` until that is confirmed or initialised.
/// - No model download: the engine and language packs ship with Windows 11.
///   Available languages depend on the system; there is no guarantee that
///   `en-US` (or any specific language) is installed.
///
/// # Return value
///
/// Every recognition outcome is returned as `Ok(OcrResult)`: success is
/// `OcrResult::completed` tagged `windows-ocr`, and any failure (decode error,
/// no recognizer language, oversized image, `RecognizeAsync` error) is downgraded
/// to `OcrResult::failed` carrying the error message. The outer `Result` is part
/// of the specified signature and is reserved for future hard pre-flight errors
/// that occur before an [`OcrResult`] identity can be formed; it is currently
/// always `Ok`.
#[cfg(target_os = "windows")]
#[allow(clippy::unnecessary_wraps)]
pub fn recognise_image_windows(bytes: &[u8]) -> Result<OcrResult, String> {
    let created_at_ms = now_ms();
    let image_hash = sha256_hex(bytes);
    let item_id = image_hash.clone();
    let id = format!("{image_hash}-{created_at_ms}");
    Ok(build_result(
        id,
        item_id,
        image_hash,
        created_at_ms,
        run_windows_ocr(bytes),
    ))
}

/// All WinRT interaction lives here so it stays out of unit tests.
#[cfg(target_os = "windows")]
fn run_windows_ocr(bytes: &[u8]) -> Result<OcrPayload, String> {
    use windows::Media::Ocr::OcrEngine;

    let bitmap = decode_bitmap(bytes)?;

    let max_dimension =
        OcrEngine::MaxImageDimension().map_err(|error| format!("MaxImageDimension: {error}"))?;
    let width = bitmap
        .PixelWidth()
        .map_err(|error| format!("PixelWidth: {error}"))?;
    let height = bitmap
        .PixelHeight()
        .map_err(|error| format!("PixelHeight: {error}"))?;
    if width <= 0 || height <= 0 {
        return Err(format!("decoded bitmap has no pixels ({width}x{height})"));
    }
    // Conservative: reject oversized input instead of resampling. The released
    // build scales with coordinate write-back; that needs a real-image test and
    // is intentionally out of scope for this minimal, compilable backend.
    if width as u32 > max_dimension || height as u32 > max_dimension {
        return Err(format!(
            "image {width}x{height} exceeds Windows OCR MaxImageDimension {max_dimension}; downscale before retry"
        ));
    }

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|error| format!("TryCreateFromUserProfileLanguages: {error}"))?;
    let language = engine
        .RecognizerLanguage()
        .and_then(|language| language.LanguageTag())
        .map(|tag| tag.to_string())
        .ok();

    let operation = engine
        .RecognizeAsync(&bitmap)
        .map_err(|error| format!("RecognizeAsync: {error}"))?;
    // BLOCKING: must be on a background, COM-initialised thread — see the
    // threading contract on `recognise_image_windows`.
    let result = operation
        .get()
        .map_err(|error| format!("RecognizeAsync.get: {error}"))?;

    let full_text = result
        .Text()
        .map_err(|error| format!("OcrResult.Text: {error}"))?
        .to_string();

    let mut blocks = Vec::new();
    if let Ok(lines) = result.Lines() {
        for line_index in 0..lines.Size().unwrap_or(0) {
            let Ok(line) = lines.GetAt(line_index) else {
                continue;
            };
            let Ok(words) = line.Words() else {
                continue;
            };
            for word_index in 0..words.Size().unwrap_or(0) {
                let Ok(word) = words.GetAt(word_index) else {
                    continue;
                };
                let text = word.Text().map(|text| text.to_string()).unwrap_or_default();
                if text.is_empty() {
                    continue;
                }
                let rect = word.BoundingRect().unwrap_or_default();
                // 0.0 = "no confidence reported"; WinRT exposes no score.
                blocks.push(block_from_geo(
                    &text,
                    0.0,
                    rect.X,
                    rect.Y,
                    rect.Width,
                    rect.Height,
                ));
            }
        }
    }

    Ok(OcrPayload {
        full_text,
        blocks,
        language,
    })
}

/// Decode in-memory image bytes into a `SoftwareBitmap` via WinRT only.
#[cfg(target_os = "windows")]
fn decode_bitmap(bytes: &[u8]) -> Result<windows::Graphics::Imaging::SoftwareBitmap, String> {
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat};
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

    let stream = InMemoryRandomAccessStream::new()
        .map_err(|error| format!("InMemoryRandomAccessStream: {error}"))?;
    let output = stream
        .GetOutputStreamAt(0)
        .map_err(|error| format!("GetOutputStreamAt: {error}"))?;
    let writer = DataWriter::CreateDataWriter(&output)
        .map_err(|error| format!("CreateDataWriter: {error}"))?;
    writer
        .WriteBytes(bytes)
        .map_err(|error| format!("WriteBytes: {error}"))?;
    writer
        .StoreAsync()
        .and_then(|operation| operation.get())
        .map_err(|error| format!("StoreAsync: {error}"))?;
    writer
        .FlushAsync()
        .and_then(|operation| operation.get())
        .map_err(|error| format!("FlushAsync: {error}"))?;
    stream.Seek(0).map_err(|error| format!("Seek: {error}"))?;

    let decoder = BitmapDecoder::CreateAsync(&stream)
        .and_then(|operation| operation.get())
        .map_err(|error| format!("BitmapDecoder::CreateAsync: {error}"))?;
    decoder
        .GetSoftwareBitmapConvertedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied)
        .and_then(|operation| operation.get())
        .map_err(|error| format!("GetSoftwareBitmapConvertedAsync: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{
        OcrEngineKind, OcrPayload, OcrResult, OcrStatus, OcrTextBlock, WINDOWS_OCR_ENGINE,
        WINDOWS_OCR_MODEL_VERSION, block_from_geo, build_result, float_to_u32, sha256_hex,
    };

    fn sample_block() -> OcrTextBlock {
        OcrTextBlock::new("hello", 0.9, 10, 20, 30, 40)
    }

    #[test]
    fn status_wire_names_match_released_contract() {
        assert_eq!(
            serde_json::to_string(&OcrStatus::Pending).unwrap(),
            "\"pending\""
        );
        assert_eq!(
            serde_json::to_string(&OcrStatus::Processing).unwrap(),
            "\"processing\""
        );
        assert_eq!(
            serde_json::to_string(&OcrStatus::Completed).unwrap(),
            "\"completed\""
        );
        assert_eq!(
            serde_json::to_string(&OcrStatus::Failed).unwrap(),
            "\"failed\""
        );
        assert_eq!(
            serde_json::from_str::<OcrStatus>("\"completed\"").unwrap(),
            OcrStatus::Completed
        );
    }

    #[test]
    fn terminal_states_are_completed_and_failed() {
        assert!(!OcrStatus::Pending.is_terminal());
        assert!(!OcrStatus::Processing.is_terminal());
        assert!(OcrStatus::Completed.is_terminal());
        assert!(OcrStatus::Failed.is_terminal());
    }

    #[test]
    fn result_status_state_machine() {
        let mut result = OcrResult::pending("r1", "item1", "hash1", 1000);
        assert_eq!(result.status, OcrStatus::Pending);
        assert!(!result.status.is_terminal());
        assert_eq!(result.success_text(), None);
        assert!(!result.is_empty());

        result.status = OcrStatus::Processing;
        assert!(!result.status.is_terminal());

        result.status = OcrStatus::Completed;
        assert!(result.status.is_terminal());
        assert_eq!(result.success_text(), Some(""));
        assert!(result.is_empty());

        result.status = OcrStatus::Failed;
        assert!(result.status.is_terminal());
        assert_eq!(result.success_text(), None);
    }

    #[test]
    fn status_serde_round_trip() {
        for status in [
            OcrStatus::Pending,
            OcrStatus::Processing,
            OcrStatus::Completed,
            OcrStatus::Failed,
        ] {
            let json = serde_json::to_string(&status).unwrap();
            let back: OcrStatus = serde_json::from_str(&json).unwrap();
            assert_eq!(back, status);
        }
    }

    #[test]
    fn block_serde_uses_camel_case_fields() {
        let block = sample_block();
        let json = serde_json::to_string(&block).unwrap();
        assert_eq!(
            json,
            r#"{"text":"hello","confidence":0.9,"left":10,"top":20,"width":30,"height":40}"#
        );
        let back: OcrTextBlock = serde_json::from_str(&json).unwrap();
        assert_eq!(back, block);
    }

    #[test]
    fn engine_kind_serde_round_trip() {
        for kind in [
            OcrEngineKind::PpOcr,
            OcrEngineKind::Tesseract,
            OcrEngineKind::WindowsOcr,
            OcrEngineKind::Noop,
            OcrEngineKind::Other("custom".to_owned()),
        ] {
            let json = serde_json::to_string(&kind).unwrap();
            let back: OcrEngineKind = serde_json::from_str(&json).unwrap();
            assert_eq!(back, kind);
        }
        assert_eq!(OcrEngineKind::PpOcr.as_str(), "ppocr");
        assert_eq!(OcrEngineKind::WindowsOcr.as_str(), WINDOWS_OCR_ENGINE);
        assert_eq!(
            serde_json::to_string(&OcrEngineKind::WindowsOcr).unwrap(),
            "\"windows-ocr\""
        );
    }

    #[test]
    fn result_serde_round_trip() {
        let result = OcrResult::completed(
            "r2",
            "item2",
            "ppocr",
            "v6-small",
            Some("zh"),
            "你好",
            vec![sample_block()],
            "hash2",
            2000,
        );
        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("\"itemId\":\"item2\""));
        assert!(json.contains("\"modelVersion\":\"v6-small\""));
        assert!(json.contains("\"fullText\":\"你好\""));
        // Only one text field is emitted: the old duplicated `text` key must be gone
        // (the nested block's own `text` field is unrelated).
        assert!(!json.contains("\"text\":\"你好\""));
        let back: OcrResult = serde_json::from_str(&json).unwrap();
        assert_eq!(back, result);
        assert_eq!(back.success_text(), Some("你好"));
        assert!(!back.is_empty());
    }

    #[test]
    fn result_deserializes_legacy_text_key_into_full_text() {
        // The released task-brief JSON used `text` instead of `fullText`; the serde
        // alias keeps that payload readable while `full_text` stays the sole field.
        let json = r#"{
            "id": "r5", "itemId": "item5", "status": "completed", "engine": "ppocr",
            "modelVersion": "v6-small", "language": null, "text": "legacy text",
            "blocks": [], "imageHash": "hash5", "createdAtMs": 5000,
            "completedAtMs": 5000, "errorMessage": null
        }"#;
        let result: OcrResult = serde_json::from_str(json).unwrap();
        assert_eq!(result.full_text, "legacy text");
        assert_eq!(result.success_text(), Some("legacy text"));
    }

    #[test]
    fn failed_result_carries_error() {
        let result = OcrResult::failed("r3", "item3", "hash3", "engine crashed", 3000);
        assert_eq!(result.status, OcrStatus::Failed);
        assert_eq!(result.error_message.as_deref(), Some("engine crashed"));
        assert_eq!(result.completed_at_ms, Some(3000));
        assert!(result.status.is_terminal());
        assert_eq!(result.success_text(), None);
    }

    #[test]
    fn empty_completed_result_is_distinct_from_pending() {
        let mut result = OcrResult::pending("r4", "item4", "hash4", 4000);
        result.status = OcrStatus::Completed;
        assert!(result.is_empty());
        assert_eq!(result.success_text(), Some(""));
        result.full_text = "recognized".to_owned();
        assert!(!result.is_empty());
        assert_eq!(result.success_text(), Some("recognized"));
    }

    // ---- Windows system-OCR pure-logic tests --------------------------------
    // These exercise only Rust-side conversion/mapping. Real WinRT calls are
    // deliberately NOT unit tested: they need a COM-initialised worker thread,
    // whose apartment state in Rune is still a real-device verification gap
    // (`dsh/rune-win-ocr-feasibility.md` §5.2 / §7.1).

    #[test]
    fn windows_engine_label_is_stable_and_model_version_is_honest() {
        assert_eq!(WINDOWS_OCR_ENGINE, "windows-ocr");
        assert_eq!(WINDOWS_OCR_MODEL_VERSION, "");
        assert_eq!(OcrEngineKind::WindowsOcr.as_str(), "windows-ocr");
    }

    #[test]
    fn float_coordinates_round_to_non_negative_u32() {
        assert_eq!(float_to_u32(10.4), 10);
        assert_eq!(float_to_u32(10.5), 11);
        assert_eq!(float_to_u32(0.0), 0);
        assert_eq!(float_to_u32(-1.5), 0);
        assert_eq!(float_to_u32(f32::NAN), 0);
        assert_eq!(float_to_u32(f32::NEG_INFINITY), 0);
        assert_eq!(float_to_u32(f32::INFINITY), 0);
        assert_eq!(float_to_u32(1e20), u32::MAX);
    }

    #[test]
    fn block_from_geo_maps_bounding_rect_to_pixel_u32() {
        let block = block_from_geo("你好", 0.0, 10.49, 20.5, 30.4, 40.6);
        assert_eq!(block.text, "你好");
        assert_eq!(block.confidence, 0.0);
        assert_eq!(
            (block.left, block.top, block.width, block.height),
            (10, 21, 30, 41)
        );
    }

    #[test]
    fn build_result_maps_failure_to_failed_ocr_result() {
        let result = build_result(
            "id-1".to_owned(),
            "item-1".to_owned(),
            "hash-1".to_owned(),
            1234,
            Err("no recognizer language".to_owned()),
        );
        assert_eq!(result.status, OcrStatus::Failed);
        assert_eq!(
            result.error_message.as_deref(),
            Some("no recognizer language")
        );
        assert_eq!(result.success_text(), None);
        assert_eq!(result.completed_at_ms, Some(1234));
        assert_eq!(result.id, "id-1");
        assert_eq!(result.item_id, "item-1");
        assert_eq!(result.image_hash, "hash-1");
    }

    #[test]
    fn build_result_tags_success_with_windows_engine_and_no_fake_model_version() {
        let payload = OcrPayload {
            full_text: "你好 world".to_owned(),
            blocks: vec![block_from_geo("你好", 0.0, 1.5, 2.5, 3.5, 4.5)],
            language: Some("zh-Hans-CN".to_owned()),
        };
        let result = build_result(
            "id-2".to_owned(),
            "item-2".to_owned(),
            "hash-2".to_owned(),
            5678,
            Ok(payload),
        );
        assert_eq!(result.status, OcrStatus::Completed);
        assert_eq!(result.engine, WINDOWS_OCR_ENGINE);
        assert_eq!(result.engine, "windows-ocr");
        assert_eq!(result.model_version, WINDOWS_OCR_MODEL_VERSION);
        assert_eq!(result.model_version, "");
        assert_eq!(result.language.as_deref(), Some("zh-Hans-CN"));
        assert_eq!(result.success_text(), Some("你好 world"));
        assert_eq!(result.blocks.len(), 1);
        assert_eq!(
            (
                result.blocks[0].left,
                result.blocks[0].top,
                result.blocks[0].width,
                result.blocks[0].height
            ),
            (2, 3, 4, 5)
        );
        assert_eq!(result.completed_at_ms, Some(5678));
        assert!(!result.is_empty());
    }

    #[test]
    fn sha256_hex_is_stable_lowercase_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(sha256_hex(b"abc"), sha256_hex(b"abc"));
        assert_ne!(sha256_hex(b"abc"), sha256_hex(b"abd"));
    }

    // ---- Windows path-wrapper pure-logic tests ------------------------------
    // These exercise read-failure downgrade, honest metadata and COM-guard
    // pairing with injected counters. They never call CoInitializeEx,
    // CoUninitialize or any WinRT API, so they run on any developer machine.
    #[cfg(target_os = "windows")]
    mod windows_path_tests {
        use std::cell::Cell;
        use std::path::PathBuf;

        use super::super::{ComApartmentGuard, OcrResult, OcrStatus, recognise_image_path_with};

        /// A path that cannot exist: its parent is a file, not a directory.
        fn impossible_path() -> PathBuf {
            let dir =
                std::env::temp_dir().join(format!("clipboard-ocr-ut-{}-{}", std::process::id(), {
                    static COUNTER: std::sync::atomic::AtomicU64 =
                        std::sync::atomic::AtomicU64::new(0);
                    COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                }));
            std::fs::write(&dir, b"not a directory").unwrap();
            dir.join("missing.png")
        }

        #[test]
        fn missing_path_downgrades_to_failed_with_error() {
            let path = impossible_path();
            let init = Cell::new(0);
            let uninit = Cell::new(0);
            let recognise = Cell::new(0);

            let result = recognise_image_path_with(
                &path,
                || {
                    init.set(init.get() + 1);
                    true
                },
                || {
                    uninit.set(uninit.get() + 1);
                },
                |_bytes| {
                    recognise.set(recognise.get() + 1);
                    unreachable!("no bytes can be read from a missing path");
                },
            )
            .unwrap();

            assert_eq!(result.status, OcrStatus::Failed);
            assert!(
                result
                    .error_message
                    .as_deref()
                    .unwrap_or("")
                    .contains("read image")
            );
            assert_eq!(result.engine, "");
            assert_eq!(result.model_version, "");
            assert_eq!(init.get(), 0, "COM must not init when read fails");
            assert_eq!(uninit.get(), 0, "no init means no uninit");
            assert_eq!(recognise.get(), 0);
            std::fs::remove_file(path.parent().unwrap()).unwrap();
        }

        #[test]
        fn non_image_bytes_with_fake_com_and_recogniser_fail_honestly() {
            let dir = std::env::temp_dir().join(format!(
                "clipboard-ocr-bytes-{}-{}",
                std::process::id(),
                {
                    static COUNTER: std::sync::atomic::AtomicU64 =
                        std::sync::atomic::AtomicU64::new(0);
                    COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                }
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("not-an-image.png");
            std::fs::write(&path, b"plain text, not a PNG").unwrap();

            let init_count = Cell::new(0);
            let uninit_count = Cell::new(0);
            let seen_bytes = Cell::new(0);
            let result = recognise_image_path_with(
                &path,
                || {
                    init_count.set(init_count.get() + 1);
                    true
                },
                || {
                    uninit_count.set(uninit_count.get() + 1);
                },
                |bytes| {
                    seen_bytes.set(bytes.len());
                    Ok(OcrResult::failed("id", "item", "hash", "decode error", 123))
                },
            )
            .unwrap();

            assert_eq!(result.status, OcrStatus::Failed);
            assert_eq!(result.error_message.as_deref(), Some("decode error"));
            assert_eq!(seen_bytes.get(), b"plain text, not a PNG".len());
            // Paired COM init/uninit even on the recogniser's failure path.
            assert_eq!(init_count.get(), 1);
            assert_eq!(uninit_count.get(), 1);
            std::fs::remove_file(&path).unwrap();
            std::fs::remove_dir(&dir).unwrap();
        }

        #[test]
        fn com_init_failure_is_downgraded_without_uninit() {
            let dir = std::env::temp_dir().join(format!(
                "clipboard-ocr-comfail-{}-{}",
                std::process::id(),
                {
                    static COUNTER: std::sync::atomic::AtomicU64 =
                        std::sync::atomic::AtomicU64::new(0);
                    COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                }
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("x.png");
            std::fs::write(&path, b"bytes").unwrap();

            let uninit_count = Cell::new(0);
            let result = recognise_image_path_with(
                &path,
                || false, // CoInitializeEx failed
                || {
                    uninit_count.set(uninit_count.get() + 1);
                },
                |_| unreachable!("recogniser must not run without COM"),
            )
            .unwrap();

            assert_eq!(result.status, OcrStatus::Failed);
            assert!(
                result
                    .error_message
                    .as_deref()
                    .unwrap_or("")
                    .contains("CoInitializeEx failed")
            );
            assert_eq!(uninit_count.get(), 0);
            std::fs::remove_file(&path).unwrap();
            std::fs::remove_dir(&dir).unwrap();
        }

        #[test]
        fn guard_pairs_uninit_on_success_error_and_panic() {
            // Success: one init -> exactly one uninit on drop.
            let drops = Cell::new(0);
            {
                let _guard = ComApartmentGuard::enter(|| true, || drops.set(drops.get() + 1))
                    .expect("init succeeds");
                assert_eq!(drops.get(), 0, "not yet dropped");
            }
            assert_eq!(drops.get(), 1);

            // Failed init: no guard, no uninit.
            let failed_drops = Cell::new(0);
            let failed =
                ComApartmentGuard::enter(|| false, || failed_drops.set(failed_drops.get() + 1));
            assert!(failed.is_err());
            assert_eq!(failed_drops.get(), 0);

            // Panic inside the guard's scope still uninitialises exactly once.
            let panic_drops = Cell::new(0);
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _guard =
                    ComApartmentGuard::enter(|| true, || panic_drops.set(panic_drops.get() + 1))
                        .expect("init succeeds");
                panic!("simulated recogniser panic");
            }));
            assert!(outcome.is_err());
            assert_eq!(panic_drops.get(), 1, "drop runs on unwind");
        }
    }
}
