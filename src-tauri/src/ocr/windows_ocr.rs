use super::{OcrEngine, OcrEngineError, OcrInput, OcrOutput};

const WINDOWS_OCR_ENGINE_NAME: &str = "windows-ocr";
/// Windows.Media.Ocr exposes no model file or version; stay honest instead of
/// borrowing a PP-OCR/Tesseract version string.
const WINDOWS_OCR_MODEL_VERSION: &str = "";
/// Practical input budget, matching PP-OCR's 4000px longest side. Windows OCR
/// accepts up to `OcrEngine::MaxImageDimension()` (10,000 on current Windows),
/// but capping at 4000 keeps memory bounded and matches the primary engine's
/// preprocessing scale while still covering 4K screenshots at native size.
#[cfg(any(target_os = "windows", test))]
const WINDOWS_OCR_MAX_SIDE: u32 = 4000;

/// Zero-download OCR fallback backed by the Windows.Media.Ocr system API.
///
/// The engine is a unit struct on purpose: WinRT objects are apartment-bound,
/// so each recognition creates its own engine on the calling worker thread.
/// The `windows` crate's factory loader handles COM lazily via
/// `CoIncrementMTAUsage` when a thread has no apartment yet, keeping the MTA
/// alive process-wide so cached factories remain valid across worker restarts.
pub struct WindowsOcrEngine;

impl WindowsOcrEngine {
    /// Returns an engine only when Windows OCR has an installed recognizer
    /// language and can be activated right now.
    pub fn new() -> Option<Self> {
        Self::is_available().then_some(Self)
    }

    pub fn is_available() -> bool {
        #[cfg(target_os = "windows")]
        {
            windows_impl::is_available()
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    }
}

impl OcrEngine for WindowsOcrEngine {
    fn name(&self) -> &'static str {
        WINDOWS_OCR_ENGINE_NAME
    }

    fn model_version(&self) -> &str {
        WINDOWS_OCR_MODEL_VERSION
    }

    fn recognize(&self, input: &OcrInput) -> Result<OcrOutput, OcrEngineError> {
        #[cfg(target_os = "windows")]
        {
            windows_impl::recognize_image(&input.image_path)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = input;
            Err(OcrEngineError::new(
                "Windows OCR is only available on Windows",
            ))
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn is_ready(&self) -> bool {
        false
    }
}

/// Scales `(width, height)` so the longest side fits `max_dimension`, keeping
/// the aspect ratio and never collapsing a side to zero.
#[cfg(any(target_os = "windows", test))]
fn fit_to_max_dimension(width: u32, height: u32, max_dimension: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest == 0 || max_dimension == 0 || longest <= max_dimension {
        return (width, height);
    }
    let ratio = f64::from(max_dimension) / f64::from(longest);
    let target_width = ((f64::from(width) * ratio).round() as u32)
        .max(1)
        .min(max_dimension);
    let target_height = ((f64::from(height) * ratio).round() as u32)
        .max(1)
        .min(max_dimension);
    (target_width, target_height)
}

/// Converts RGBA8 pixels in place to premultiplied BGRA8, the layout
/// `SoftwareBitmap::CreateCopyFromBuffer(..., BitmapPixelFormat::Bgra8, ...)`
/// expects. That API takes no alpha mode and treats input as premultiplied;
/// leaving straight alpha in place would brighten semi-transparent edges.
#[cfg(any(target_os = "windows", test))]
fn premultiply_rgba_to_bgra_in_place(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let red = u16::from(pixel[0]);
        let green = u16::from(pixel[1]);
        let blue = u16::from(pixel[2]);
        let alpha = pixel[3];
        let alpha_u16 = u16::from(alpha);
        pixel[0] = ((blue * alpha_u16 + 127) / 255) as u8;
        pixel[1] = ((green * alpha_u16 + 127) / 255) as u8;
        pixel[2] = ((red * alpha_u16 + 127) / 255) as u8;
        pixel[3] = alpha;
    }
}

/// Bounding union of finite, non-empty rectangles as `(x, y, width, height)`.
#[cfg(any(target_os = "windows", test))]
fn union_rects(rects: &[(f32, f32, f32, f32)]) -> Option<(f32, f32, f32, f32)> {
    let mut bounds: Option<(f32, f32, f32, f32)> = None;
    for &(x, y, width, height) in rects {
        if !x.is_finite() || !y.is_finite() || !width.is_finite() || !height.is_finite() {
            continue;
        }
        if width <= 0.0 || height <= 0.0 {
            continue;
        }
        let right = x + width;
        let bottom = y + height;
        if !right.is_finite() || !bottom.is_finite() {
            continue;
        }
        bounds = Some(match bounds {
            Some((min_x, min_y, max_x, max_y)) => (
                min_x.min(x),
                min_y.min(y),
                max_x.max(right),
                max_y.max(bottom),
            ),
            None => (x, y, right, bottom),
        });
    }
    bounds.map(|(min_x, min_y, max_x, max_y)| (min_x, min_y, max_x - min_x, max_y - min_y))
}

/// Maps a rectangle from the possibly scaled OCR input back to original image
/// pixels, expanding fractional edges outward and clamping to the canvas.
#[cfg(any(target_os = "windows", test))]
fn map_rect_to_original(
    rect: (f32, f32, f32, f32),
    target_width: u32,
    target_height: u32,
    original_width: u32,
    original_height: u32,
) -> Option<(u32, u32, u32, u32)> {
    let (x, y, width, height) = rect;
    if target_width == 0 || target_height == 0 || original_width == 0 || original_height == 0 {
        return None;
    }
    if !x.is_finite() || !y.is_finite() || !width.is_finite() || !height.is_finite() {
        return None;
    }
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let scale_x = original_width as f32 / target_width as f32;
    let scale_y = original_height as f32 / target_height as f32;
    let max_x = original_width as f32;
    let max_y = original_height as f32;
    let left = (x * scale_x).clamp(0.0, max_x).floor() as u32;
    let top = (y * scale_y).clamp(0.0, max_y).floor() as u32;
    let right = ((x + width) * scale_x).clamp(0.0, max_x).ceil() as u32;
    let bottom = ((y + height) * scale_y).clamp(0.0, max_y).ceil() as u32;
    if right <= left || bottom <= top {
        return None;
    }
    Some((left, top, right - left, bottom - top))
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use std::path::Path;

    use image::GenericImageView;
    use image::imageops::FilterType;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::{OcrEngine as WinOcrEngine, OcrLine};
    use windows::Storage::Streams::DataWriter;

    use super::{
        WINDOWS_OCR_MAX_SIDE, fit_to_max_dimension, map_rect_to_original,
        premultiply_rgba_to_bgra_in_place, union_rects,
    };
    use crate::domain::OcrTextBlock;
    use crate::ocr::{OcrEngineError, OcrOutput};

    pub(super) fn is_available() -> bool {
        create_engine().is_ok()
    }

    pub(super) fn recognize_image(path: &Path) -> Result<OcrOutput, OcrEngineError> {
        if !path.exists() {
            return Err(OcrEngineError::new(format!(
                "image file not found: {}",
                path.display()
            )));
        }

        let (engine, language) = create_engine()?;
        let max_dimension = match WinOcrEngine::MaxImageDimension() {
            Ok(max) if max > 0 => max.min(WINDOWS_OCR_MAX_SIDE),
            _ => WINDOWS_OCR_MAX_SIDE,
        };

        let decoded = crate::content::hash::decode_image_file(path).ok_or_else(|| {
            OcrEngineError::new(format!("Failed to load image: {}", path.display()))
        })?;
        let (original_width, original_height) = decoded.dimensions();
        if original_width == 0 || original_height == 0 {
            return Err(OcrEngineError::new("Image has zero dimensions"));
        }
        let (target_width, target_height) =
            fit_to_max_dimension(original_width, original_height, max_dimension);
        let resized = if (target_width, target_height) == (original_width, original_height) {
            decoded
        } else {
            let resized = decoded.resize_exact(target_width, target_height, FilterType::Lanczos3);
            drop(decoded);
            resized
        };
        let buffer = {
            let mut pixels = resized.into_rgba8().into_raw();
            premultiply_rgba_to_bgra_in_place(&mut pixels);
            let writer = DataWriter::new().map_err(|error| winrt_error("create buffer", &error))?;
            writer
                .WriteBytes(&pixels)
                .map_err(|error| winrt_error("create buffer", &error))?;
            writer
                .DetachBuffer()
                .map_err(|error| winrt_error("create buffer", &error))?
        };
        let width = i32::try_from(target_width)
            .map_err(|_| OcrEngineError::new("Image width exceeds Windows OCR limits"))?;
        let height = i32::try_from(target_height)
            .map_err(|_| OcrEngineError::new("Image height exceeds Windows OCR limits"))?;
        let bitmap =
            SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, width, height)
                .map_err(|error| winrt_error("create bitmap", &error))?;

        let result = engine
            .RecognizeAsync(&bitmap)
            .map_err(|error| winrt_error("start recognition", &error))?
            .join()
            .map_err(|error| winrt_error("run recognition", &error))?;

        let lines = result
            .Lines()
            .map_err(|error| winrt_error("read lines", &error))?;
        let line_count = lines
            .Size()
            .map_err(|error| winrt_error("read lines", &error))?;
        let mut full_text_lines = Vec::new();
        let mut blocks = Vec::new();
        for line_index in 0..line_count {
            let line = lines
                .GetAt(line_index)
                .map_err(|error| winrt_error("read lines", &error))?;
            let text = line
                .Text()
                .map_err(|error| winrt_error("read line text", &error))?
                .to_string_lossy();
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            full_text_lines.push(text.to_owned());
            if let Some(block) = line_block(
                text,
                &line,
                target_width,
                target_height,
                original_width,
                original_height,
            )? {
                blocks.push(block);
            }
        }

        Ok(OcrOutput {
            language,
            full_text: full_text_lines.join("\n"),
            blocks,
        })
    }

    fn create_engine() -> Result<(WinOcrEngine, Option<String>), OcrEngineError> {
        if let Ok(engine) = WinOcrEngine::TryCreateFromUserProfileLanguages() {
            let language = engine
                .RecognizerLanguage()
                .ok()
                .and_then(|language| language_tag(&language));
            return Ok((engine, language));
        }

        let languages = WinOcrEngine::AvailableRecognizerLanguages()
            .map_err(|error| winrt_error("query languages", &error))?;
        let count = languages
            .Size()
            .map_err(|error| winrt_error("query languages", &error))?;
        for index in 0..count {
            let language = languages
                .GetAt(index)
                .map_err(|error| winrt_error("query languages", &error))?;
            if let Ok(engine) = WinOcrEngine::TryCreateFromLanguage(&language) {
                return Ok((engine, language_tag(&language)));
            }
        }

        Err(OcrEngineError::new(
            "Windows OCR has no installed recognition language",
        ))
    }

    fn language_tag(language: &Language) -> Option<String> {
        language
            .LanguageTag()
            .ok()
            .map(|tag| tag.to_string_lossy().trim().to_owned())
            .filter(|tag| !tag.is_empty())
    }

    fn line_block(
        text: &str,
        line: &OcrLine,
        target_width: u32,
        target_height: u32,
        original_width: u32,
        original_height: u32,
    ) -> Result<Option<OcrTextBlock>, OcrEngineError> {
        let words = line
            .Words()
            .map_err(|error| winrt_error("read words", &error))?;
        let word_count = words
            .Size()
            .map_err(|error| winrt_error("read words", &error))?;
        let mut rects = Vec::with_capacity(word_count as usize);
        for word_index in 0..word_count {
            let word = words
                .GetAt(word_index)
                .map_err(|error| winrt_error("read words", &error))?;
            let rect = word
                .BoundingRect()
                .map_err(|error| winrt_error("read word bounds", &error))?;
            rects.push((rect.X, rect.Y, rect.Width, rect.Height));
        }
        let Some(rect) = union_rects(&rects) else {
            return Ok(None);
        };
        let Some((left, top, width, height)) = map_rect_to_original(
            rect,
            target_width,
            target_height,
            original_width,
            original_height,
        ) else {
            return Ok(None);
        };
        Ok(Some(OcrTextBlock {
            text: text.to_owned(),
            // Windows.Media.Ocr reports no per-word confidence. Keep zero
            // rather than inventing one; the geometry is real.
            confidence: 0.0,
            left,
            top,
            width,
            height,
        }))
    }

    fn winrt_error(context: &str, error: &windows::core::Error) -> OcrEngineError {
        OcrEngineError::new(format!("Windows OCR {context}: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_to_max_dimension_preserves_images_within_limit() {
        assert_eq!(fit_to_max_dimension(4000, 100, 4000), (4000, 100));
        assert_eq!(fit_to_max_dimension(120, 80, 4000), (120, 80));
        assert_eq!(fit_to_max_dimension(0, 80, 4000), (0, 80));
        assert_eq!(fit_to_max_dimension(100, 100, 0), (100, 100));
    }

    #[test]
    fn fit_to_max_dimension_scales_longest_side_and_keeps_minimum_one() {
        assert_eq!(fit_to_max_dimension(20000, 10000, 10000), (10000, 5000));
        assert_eq!(fit_to_max_dimension(100, 20000, 10000), (50, 10000));
        assert_eq!(fit_to_max_dimension(16384, 12288, 4000), (4000, 3000));
        assert_eq!(fit_to_max_dimension(4001, 3, 4000), (4000, 3));
        assert_eq!(fit_to_max_dimension(10000, 1, 4000), (4000, 1));
    }

    #[test]
    fn premultiplies_rgba_to_bgra_in_place() {
        let mut pixels = vec![10, 20, 30, 255, 100, 150, 200, 128, 12, 34, 56, 0];
        premultiply_rgba_to_bgra_in_place(&mut pixels);
        assert_eq!(pixels[0..4], [30, 20, 10, 255]);
        assert_eq!(pixels[4..8], [100, 75, 50, 128]);
        assert_eq!(pixels[8..12], [0, 0, 0, 0]);
    }

    #[test]
    fn union_rects_ignores_invalid_rectangles_and_computes_bounds() {
        assert_eq!(union_rects(&[]), None);
        assert_eq!(
            union_rects(&[(0.0, 0.0, 0.0, 10.0), (f32::NAN, 0.0, 1.0, 1.0)]),
            None
        );
        let union = union_rects(&[(10.0, 20.0, 30.0, 40.0), (50.0, 5.0, 10.0, 10.0)]).unwrap();
        assert_eq!(union, (10.0, 5.0, 50.0, 55.0));
    }

    #[test]
    fn map_rect_to_original_identity_downscale_and_fractional_edges() {
        assert_eq!(
            map_rect_to_original((10.0, 20.0, 30.0, 40.0), 100, 100, 100, 100),
            Some((10, 20, 30, 40))
        );
        assert_eq!(
            map_rect_to_original((10.0, 20.0, 30.0, 40.0), 4000, 3000, 8000, 6000),
            Some((20, 40, 60, 80))
        );
        assert_eq!(
            map_rect_to_original((1.0, 1.0, 2.0, 2.0), 3, 3, 10, 10),
            Some((3, 3, 7, 7))
        );
    }

    #[test]
    fn map_rect_to_original_clamps_out_of_canvas_and_rejects_invalid() {
        assert_eq!(
            map_rect_to_original((-5.0, -5.0, 8.0, 8.0), 100, 100, 100, 100),
            Some((0, 0, 3, 3))
        );
        assert_eq!(
            map_rect_to_original((95.0, 95.0, 20.0, 20.0), 100, 100, 100, 100),
            Some((95, 95, 5, 5))
        );
        assert_eq!(
            map_rect_to_original((150.0, 150.0, 20.0, 20.0), 100, 100, 100, 100),
            None
        );
        assert_eq!(
            map_rect_to_original((0.0, 0.0, 0.0, 10.0), 100, 100, 100, 100),
            None
        );
        assert_eq!(
            map_rect_to_original((f32::NAN, 0.0, 10.0, 10.0), 100, 100, 100, 100),
            None
        );
        assert_eq!(
            map_rect_to_original((0.0, 0.0, 10.0, 10.0), 0, 100, 100, 100),
            None
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "requires a Windows recognizer language pack and CLIPBOARD_WINDOWS_OCR_TEST_IMAGE"]
    fn windows_ocr_recognizes_sample_image() {
        use image::GenericImageView;

        let path = std::env::var_os("CLIPBOARD_WINDOWS_OCR_TEST_IMAGE")
            .expect("set CLIPBOARD_WINDOWS_OCR_TEST_IMAGE to a text image path");
        let path = std::path::PathBuf::from(path);
        let (width, height) = crate::content::hash::decode_image_file(&path)
            .expect("test image should decode")
            .dimensions();
        let output = std::thread::spawn(move || {
            let engine = WindowsOcrEngine::new().expect("Windows OCR should be available");
            assert_eq!(engine.name(), "windows-ocr");
            assert_eq!(engine.model_version(), "");
            engine
                .recognize(&OcrInput {
                    item_id: "windows-ocr-test".to_owned(),
                    image_path: path,
                    image_hash: "windows-ocr-test".to_owned(),
                })
                .expect("Windows OCR should recognize the sample image")
        })
        .join()
        .expect("OCR worker thread should not panic");

        eprintln!(
            "windows-ocr language={:?} blocks={} full_text={:?}",
            output.language,
            output.blocks.len(),
            output.full_text
        );
        assert!(!output.full_text.trim().is_empty());
        assert!(
            output.full_text.contains("12345"),
            "expected digits in {:?}",
            output.full_text
        );
        assert!(!output.blocks.is_empty());
        assert!(output.blocks.iter().all(|block| {
            block.confidence == 0.0
                && block.width > 0
                && block.height > 0
                && block.left + block.width <= width
                && block.top + block.height <= height
        }));
    }
}
