use crate::domain::{FailedOcrTask, OcrResult};
use crate::ocr::OcrInput;
use crate::storage::StorageError;

pub trait OcrRepository {
    fn enqueue_ocr(&self, item_id: &str) -> Result<bool, StorageError>;
    fn enqueue_missing_ocr(&self) -> Result<u64, StorageError>;
    fn requeue_unavailable_engine_ocr(&self) -> Result<u64, StorageError>;
    fn claim_next_ocr(&self) -> Result<Option<OcrInput>, StorageError>;
    fn mark_ocr_failed(&self, item_id: &str, error_message: &str) -> Result<bool, StorageError>;
    fn retry_ocr(&self, item_id: &str) -> Result<bool, StorageError>;
    fn regenerate_ocr(&self, item_id: &str) -> Result<bool, StorageError>;
    fn list_failed_ocr(&self, limit: u32) -> Result<Vec<FailedOcrTask>, StorageError>;
    fn retry_failed_ocr(&self, ids: Option<&[String]>) -> Result<u64, StorageError>;
    fn requeue_interrupted_ocr(&self) -> Result<u64, StorageError>;
    fn save_ocr_result(&self, result: &OcrResult) -> Result<(), StorageError>;
    fn get_ocr_result(&self, item_id: &str) -> Result<Option<OcrResult>, StorageError>;
    /// Completed OCR rows whose active image item still matches `image_hash`,
    /// for portable backup metadata.
    fn list_completed_ocr_for_active_images(&self) -> Result<Vec<OcrResult>, StorageError>;
    fn find_completed_ocr_by_hash(
        &self,
        image_hash: &str,
    ) -> Result<Option<OcrResult>, StorageError>;
    fn count_pending_ocr(&self) -> Result<u64, StorageError>;
    fn count_completed_ocr(&self) -> Result<u64, StorageError>;
    fn count_failed_ocr(&self) -> Result<u64, StorageError>;
}
