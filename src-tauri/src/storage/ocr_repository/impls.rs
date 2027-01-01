use std::path::PathBuf;

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::domain::{FailedOcrTask, OcrResult};
use crate::ocr::OcrInput;
use crate::storage::{Database, StorageError};

use super::helpers::*;
use super::traits::OcrRepository;

const OCR_COLUMNS: &str = "
    item_id,
    status,
    engine,
    model_version,
    language,
    full_text,
    blocks_json,
    image_hash,
    created_at_ms,
    completed_at_ms,
    error_message
";

/// Manual OCR regeneration accepts clipboard images and supported raster image
/// file entries. Automatic enqueue paths (`enqueue_ocr`,
/// `enqueue_missing_ocr`, `requeue_unavailable_engine_ocr`) stay image-kind
/// only, so file entries run OCR only when the user explicitly requests it.
const OCR_REGENERATE_ELIGIBLE_ITEM: &str = "(
    kind = 'image'
    OR (
        kind = 'file'
        AND (
            LOWER(COALESCE(
                CASE WHEN json_valid(metadata_json)
                     THEN json_extract(metadata_json, '$.files[0].mimeType')
                END,
                ''
            )) IN ('image/png', 'image/jpeg', 'image/gif', 'image/webp', 'image/bmp')
            OR LOWER(COALESCE(
                CASE WHEN json_valid(metadata_json)
                     THEN json_extract(metadata_json, '$.files[0].extension')
                END,
                ''
            )) IN ('png', 'jpg', 'jpeg', 'jpe', 'gif', 'webp', 'bmp')
            OR LOWER(COALESCE(resource_path, '')) LIKE '%.png'
            OR LOWER(COALESCE(resource_path, '')) LIKE '%.jpg'
            OR LOWER(COALESCE(resource_path, '')) LIKE '%.jpeg'
            OR LOWER(COALESCE(resource_path, '')) LIKE '%.jpe'
            OR LOWER(COALESCE(resource_path, '')) LIKE '%.gif'
            OR LOWER(COALESCE(resource_path, '')) LIKE '%.webp'
            OR LOWER(COALESCE(resource_path, '')) LIKE '%.bmp'
        )
    )
)";

impl OcrRepository for Database {
    fn enqueue_ocr(&self, item_id: &str) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            Ok(connection.execute(
                "INSERT INTO ocr_results (
                    item_id,
                    status,
                    image_hash,
                    created_at_ms
                 )
                 SELECT id, 'pending', content_hash, created_at_ms
                 FROM clipboard_items
                 WHERE id = ?1
                   AND kind = 'image'
                   AND resource_path IS NOT NULL
                 ON CONFLICT(item_id) DO NOTHING",
                [item_id],
            )? > 0)
        })
    }

    fn enqueue_missing_ocr(&self) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let inserted = connection.execute(
                "INSERT INTO ocr_results (
                    item_id,
                    status,
                    image_hash,
                    created_at_ms
                 )
                 SELECT clipboard_items.id, 'pending', clipboard_items.content_hash,
                        clipboard_items.created_at_ms
                 FROM clipboard_items
                 LEFT JOIN ocr_results ON ocr_results.item_id = clipboard_items.id
                 WHERE clipboard_items.kind = 'image'
                   AND clipboard_items.deleted = 0
                   AND clipboard_items.resource_path IS NOT NULL
                   AND ocr_results.item_id IS NULL",
                [],
            )?;
            Ok(inserted as u64)
        })
    }

    fn requeue_unavailable_engine_ocr(&self) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let requeued = connection.execute(
                "UPDATE ocr_results
                 SET status = 'pending',
                     error_message = NULL,
                     completed_at_ms = NULL
                 WHERE status = 'failed'
                   AND EXISTS (
                       SELECT 1
                       FROM clipboard_items
                       WHERE clipboard_items.id = ocr_results.item_id
                         AND clipboard_items.kind = 'image'
                         AND clipboard_items.deleted = 0
                         AND clipboard_items.resource_path IS NOT NULL
                   )
                   AND (
                       LOWER(COALESCE(error_message, '')) LIKE '%no ocr engine configured%'
                       OR LOWER(COALESCE(error_message, '')) LIKE '%ocr engine unavailable%'
                       OR LOWER(COALESCE(error_message, '')) LIKE '%model files are not installed%'
                       OR LOWER(COALESCE(error_message, '')) LIKE '%tesseract is not available%'
                       OR LOWER(COALESCE(error_message, '')) LIKE '%failed to run tesseract%'
                   )",
                [],
            )?;
            Ok(requeued as u64)
        })
    }

    fn claim_next_ocr(&self) -> Result<Option<OcrInput>, StorageError> {
        self.with_connection(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let pending = transaction
                .query_row(
                    "SELECT ocr_results.item_id, clipboard_items.resource_path, ocr_results.image_hash
                     FROM ocr_results
                     INNER JOIN clipboard_items
                        ON clipboard_items.id = ocr_results.item_id
                     WHERE ocr_results.status = 'pending'
                       AND clipboard_items.resource_path IS NOT NULL
                     ORDER BY ocr_results.created_at_ms ASC
                     LIMIT 1",
                    [],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?;

            let Some((item_id, image_path, image_hash)) = pending else {
                transaction.commit()?;
                return Ok(None);
            };

            let claimed = transaction.execute(
                "UPDATE ocr_results
                 SET status = 'processing', error_message = NULL
                 WHERE item_id = ?1 AND status = 'pending'",
                [&item_id],
            )?;
            transaction.commit()?;

            if claimed == 0 {
                return Ok(None);
            }

            Ok(Some(OcrInput {
                item_id,
                image_path: PathBuf::from(image_path),
                image_hash,
            }))
        })
    }

    fn mark_ocr_failed(&self, item_id: &str, error_message: &str) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE ocr_results
                 SET status = 'failed',
                     error_message = ?2,
                     completed_at_ms = NULL
                 WHERE item_id = ?1 AND status = 'processing'",
                params![item_id, error_message],
            )? > 0)
        })
    }

    fn retry_ocr(&self, item_id: &str) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE ocr_results
                 SET status = 'pending', error_message = NULL, completed_at_ms = NULL
                 WHERE item_id = ?1 AND status = 'failed'",
                [item_id],
            )? > 0)
        })
    }

    fn list_failed_ocr(&self, limit: u32) -> Result<Vec<FailedOcrTask>, StorageError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT ocr_results.item_id, clipboard_items.title, ocr_results.error_message
                 FROM ocr_results
                 INNER JOIN clipboard_items
                    ON clipboard_items.id = ocr_results.item_id
                 WHERE ocr_results.status = 'failed'
                 ORDER BY ocr_results.created_at_ms DESC, ocr_results.item_id DESC
                 LIMIT ?1",
            )?;
            let rows = statement.query_map([limit], |row| {
                Ok(FailedOcrTask {
                    item_id: row.get(0)?,
                    title: row.get(1)?,
                    error_message: row.get(2)?,
                })
            })?;
            let mut tasks = Vec::new();
            for row in rows {
                tasks.push(row?);
            }
            Ok(tasks)
        })
    }

    fn retry_failed_ocr(&self, ids: Option<&[String]>) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let updated = match ids {
                None => transaction.execute(
                    "UPDATE ocr_results
                     SET status = 'pending', error_message = NULL, completed_at_ms = NULL
                     WHERE status = 'failed'",
                    [],
                )?,
                Some(ids) => {
                    let mut updated = 0usize;
                    {
                        let mut statement = transaction.prepare(
                            "UPDATE ocr_results
                             SET status = 'pending',
                                 error_message = NULL,
                                 completed_at_ms = NULL
                             WHERE item_id = ?1 AND status = 'failed'",
                        )?;
                        for id in ids {
                            updated += statement.execute([id])?;
                        }
                    }
                    updated
                }
            };
            transaction.commit()?;
            Ok(updated as u64)
        })
    }

    fn regenerate_ocr(&self, item_id: &str) -> Result<bool, StorageError> {
        self.with_connection(|connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let lookup_sql = format!(
                "SELECT content_hash
                 FROM clipboard_items
                 WHERE id = ?1 AND resource_path IS NOT NULL AND {OCR_REGENERATE_ELIGIBLE_ITEM}"
            );
            let image_hash = transaction
                .query_row(&lookup_sql, [item_id], |row| row.get::<_, String>(0))
                .optional()?;

            let Some(image_hash) = image_hash else {
                transaction.commit()?;
                return Ok(false);
            };

            let processing_item = transaction
                .query_row(
                    "SELECT item_id
                     FROM ocr_results
                     WHERE image_hash = ?1 AND status = 'processing'
                     LIMIT 1",
                    [&image_hash],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            if let Some(processing_item) = processing_item {
                return Err(StorageError::OcrRegenerationInProgress(processing_item));
            }

            let now = current_time_ms();
            transaction.execute(
                "UPDATE ocr_results
                 SET status = 'pending',
                     engine = '',
                     model_version = '',
                     language = NULL,
                     full_text = '',
                     blocks_json = '[]',
                     completed_at_ms = NULL,
                     error_message = NULL,
                     created_at_ms = ?2
                 WHERE image_hash = ?1",
                params![image_hash, now.saturating_add(1)],
            )?;
            let insert_sql = format!(
                "INSERT INTO ocr_results (
                    item_id,
                    status,
                    engine,
                    model_version,
                    language,
                    full_text,
                    blocks_json,
                    image_hash,
                    created_at_ms,
                    completed_at_ms,
                    error_message
                 )
                 SELECT id, 'pending', '', '', NULL, '', '[]', content_hash, ?2, NULL, NULL
                 FROM clipboard_items
                 WHERE id = ?1 AND resource_path IS NOT NULL AND {OCR_REGENERATE_ELIGIBLE_ITEM}
                 ON CONFLICT(item_id) DO UPDATE SET
                    status = 'pending',
                    engine = '',
                    model_version = '',
                    language = NULL,
                    full_text = '',
                    blocks_json = '[]',
                    image_hash = excluded.image_hash,
                    created_at_ms = excluded.created_at_ms,
                    completed_at_ms = NULL,
                    error_message = NULL"
            );
            transaction.execute(&insert_sql, params![item_id, now])?;
            transaction.commit()?;
            Ok(true)
        })
    }

    fn requeue_interrupted_ocr(&self) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let count = connection.execute(
                "UPDATE ocr_results
                 SET status = 'pending',
                     error_message = NULL,
                     completed_at_ms = NULL
                 WHERE status = 'processing'",
                [],
            )?;

            Ok(count as u64)
        })
    }

    fn save_ocr_result(&self, result: &OcrResult) -> Result<(), StorageError> {
        let blocks_json = serde_json::to_string(&result.blocks)?;

        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO ocr_results (
                    item_id,
                    status,
                    engine,
                    model_version,
                    language,
                    full_text,
                    blocks_json,
                    image_hash,
                    created_at_ms,
                    completed_at_ms,
                    error_message
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(item_id) DO UPDATE SET
                    status = excluded.status,
                    engine = excluded.engine,
                    model_version = excluded.model_version,
                    language = excluded.language,
                    full_text = excluded.full_text,
                    blocks_json = excluded.blocks_json,
                    image_hash = excluded.image_hash,
                    completed_at_ms = excluded.completed_at_ms,
                    error_message = excluded.error_message",
                params![
                    result.item_id,
                    status_to_storage(result.status),
                    result.engine,
                    result.model_version,
                    result.language,
                    result.full_text,
                    blocks_json,
                    result.image_hash,
                    result.created_at_ms,
                    result.completed_at_ms,
                    result.error_message,
                ],
            )?;

            Ok(())
        })
    }

    fn get_ocr_result(&self, item_id: &str) -> Result<Option<OcrResult>, StorageError> {
        self.with_connection(|connection| {
            let sql = format!("SELECT {OCR_COLUMNS} FROM ocr_results WHERE item_id = ?1");
            let stored_result = connection
                .query_row(&sql, [item_id], StoredOcrResult::from_row)
                .optional()?;

            stored_result.map(TryInto::try_into).transpose()
        })
    }

    fn list_completed_ocr_for_active_images(&self) -> Result<Vec<OcrResult>, StorageError> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT o.item_id, o.status, o.engine, o.model_version, o.language,
                        o.full_text, o.blocks_json, o.image_hash, o.created_at_ms,
                        o.completed_at_ms, o.error_message
                 FROM ocr_results o
                 JOIN clipboard_items ci ON ci.id = o.item_id
                 WHERE o.status = 'completed'
                   AND ci.deleted = 0
                   AND ci.kind = 'image'
                   AND o.image_hash = ci.content_hash
                 ORDER BY o.item_id",
            )?;
            let rows = statement.query_map([], StoredOcrResult::from_row)?;
            let mut results = Vec::new();
            for row in rows {
                let stored = row?;
                match OcrResult::try_from(stored) {
                    Ok(result) => results.push(result),
                    Err(error) => {
                        crate::log_warn!("[backup] skipping unreadable OCR result: {error}")
                    }
                }
            }
            Ok(results)
        })
    }

    fn find_completed_ocr_by_hash(
        &self,
        image_hash: &str,
    ) -> Result<Option<OcrResult>, StorageError> {
        self.with_connection(|connection| {
            let sql = format!(
                "SELECT {OCR_COLUMNS}
                 FROM ocr_results
                 WHERE image_hash = ?1 AND status = 'completed'
                 ORDER BY completed_at_ms DESC
                 LIMIT 1"
            );
            let stored_result = connection
                .query_row(&sql, [image_hash], StoredOcrResult::from_row)
                .optional()?;

            stored_result.map(TryInto::try_into).transpose()
        })
    }

    fn count_pending_ocr(&self) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM ocr_results WHERE status IN ('pending', 'processing')",
                [],
                |row| row.get(0),
            )?;
            Ok(count as u64)
        })
    }

    fn count_completed_ocr(&self) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM ocr_results WHERE status = 'completed'",
                [],
                |row| row.get(0),
            )?;
            Ok(count as u64)
        })
    }

    fn count_failed_ocr(&self) -> Result<u64, StorageError> {
        self.with_connection(|connection| {
            let count: i64 = connection.query_row(
                "SELECT COUNT(*) FROM ocr_results WHERE status = 'failed'",
                [],
                |row| row.get(0),
            )?;
            Ok(count as u64)
        })
    }
}
