//! OCR domain types for the Rune preview build.
//!
//! Pure data structures only: no I/O, no database, no engine. Field names and
//! serde casing mirror the released Tauri build (`src-tauri/src/domain/ocr_result.rs`)
//! and the recommended contract in `dsh/rune-ocr-contract.md` §3.1 so the two
//! builds can be reconciled field by field later.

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

#[cfg(test)]
mod tests {
    use super::{OcrEngineKind, OcrResult, OcrStatus, OcrTextBlock};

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
            OcrEngineKind::Noop,
            OcrEngineKind::Other("custom".to_owned()),
        ] {
            let json = serde_json::to_string(&kind).unwrap();
            let back: OcrEngineKind = serde_json::from_str(&json).unwrap();
            assert_eq!(back, kind);
        }
        assert_eq!(OcrEngineKind::PpOcr.as_str(), "ppocr");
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
}
