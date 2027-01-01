use std::{error::Error, fmt, path::PathBuf, time::Duration};

use crate::domain::OcrTextBlock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrInput {
    pub item_id: String,
    pub image_path: PathBuf,
    pub image_hash: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OcrOutput {
    pub language: Option<String>,
    pub full_text: String,
    pub blocks: Vec<OcrTextBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrEngineError {
    message: String,
}

impl OcrEngineError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for OcrEngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for OcrEngineError {}

/// Cross-platform OCR boundary. Implementations may use ONNX Runtime,
/// platform APIs or a test double without changing the application pipeline.
pub trait OcrEngine: Send + Sync {
    fn name(&self) -> &'static str;
    fn model_version(&self) -> &str;
    fn recognize(&self, input: &OcrInput) -> Result<OcrOutput, OcrEngineError>;

    /// Whether this engine can process queued work at all.
    ///
    /// Only the placeholder engine used when no real engine is configured
    /// returns `false`; real engines keep the default so the worker loop can
    /// check this cheaply on every poll without spawning probes or touching
    /// model files. Callers use it to leave pending rows untouched while no
    /// engine is installed and to avoid enqueueing new OCR tasks that would
    /// only fail.
    fn is_ready(&self) -> bool {
        true
    }

    /// Best-effort release of engine-held resources (model sessions, caches)
    /// when the OCR worker has been idle for `idle_for`. Implementations that
    /// hold nothing may keep the default no-op.
    ///
    /// The worker calls this between polls, outside any in-flight
    /// recognition, so an implementation may drop its session here without
    /// racing a concurrent `recognize`.
    fn release_idle_memory(&self, _idle_for: Duration) {}
}
