mod engine;
pub mod models;
mod noop;
mod ppocr;
mod tesseract;
mod windows_ocr;
mod worker;

pub use engine::{OcrEngine, OcrEngineError, OcrInput, OcrOutput};
pub use noop::NoopOcrEngine;
pub use ppocr::{OCR_IDLE_RELEASE_NEVER, OCR_IDLE_RELEASE_SECS_DEFAULT, PpOcrEngine};
pub use tesseract::TesseractOcrEngine;
pub use windows_ocr::WindowsOcrEngine;
pub use worker::{OcrWorker, OcrWorkerManager};
