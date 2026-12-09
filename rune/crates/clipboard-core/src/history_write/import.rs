//! JSON/CSV import: record parsing, dedup snapshot and per-row writes.

use std::collections::HashSet;

use serde_json::Value;

use super::{EXPORT_FORMAT, EXPORT_SCHEMA_VERSION, WriteError, content_hash};
use crate::history_write::WriteStore;

/// Counts from one import invocation: rows actually written, rows intentionally not written
/// (duplicate, already present including soft-deleted, or invalid), and rows whose write failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportReport {
    pub imported: u32,
    pub skipped: u32,
    pub failed: u32,
}

impl WriteStore {
    /// Imports items from a JSON value: either this crate's own export document
    /// (`{version, schema_version, format, items, tags}`) or a bare array of release-style
    /// clipboard items. See [`ImportRecord`] for the accepted fields.
    ///
    /// Dedup uses the exact `(kind, SHA256(trim(text)))` key that [`Self::capture`] writes, and
    /// checks **all** existing rows (live and soft-deleted) before capturing, so importing can
    /// never revive a recycle-bin item or rewrite a stored item's title/favorite/time.
    ///
    /// # Rollback boundary
    /// Every write goes through the public single-row APIs, each of which opens its own
    /// transaction. There is deliberately **no transaction covering the whole batch**: the
    /// write APIs cannot be called while this store's connection mutex is held, and splitting
    /// them into `*_in(&Transaction)` variants is outside this minimal change. Writes are
    /// therefore applied one row at a time; a write failure counts as `failed` for that row and
    /// already written rows are **not** rolled back.
    pub fn import_json(&self, value: &Value) -> Result<ImportReport, WriteError> {
        let (records, unimportable) = parse_json_records(value)?;
        self.import_records(records, unimportable)
    }

    /// Imports items from a CSV document (Rune's `text` column or the release's `text_content`
    /// column), sharing the dedup and write path with [`Self::import_json`]. The same
    /// no-whole-batch-rollback boundary applies.
    pub fn import_csv(&self, text: &str) -> Result<ImportReport, WriteError> {
        let (records, unimportable) = parse_csv_records(text)?;
        self.import_records(records, unimportable)
    }

    fn import_records(
        &self,
        records: Vec<ImportRecord>,
        unimportable: u32,
    ) -> Result<ImportReport, WriteError> {
        // Snapshot the ids already stored, including the recycle bin. Capturing a known id would
        // revive a soft-deleted row and bump its usage time — a data-protection red line
        // (rune-import-contract.md §3.0/§4.4).
        let mut known: HashSet<String> = self.list_live()?.into_iter().collect();
        known.extend(self.list_deleted()?);
        // Rows rejected during parsing (blank text, image/file kind, malformed CSV row,
        // explicit deletion) are intentionally not written. Count them as skipped so the
        // report accounts for every input row.
        let mut report = ImportReport {
            skipped: unimportable,
            ..ImportReport::default()
        };

        for record in records {
            let text = record.text.trim();
            let hash = content_hash(text);
            let id = format!("{}-{}", if record.is_link { "link" } else { "text" }, hash);
            if !known.insert(id.clone()) {
                report.skipped += 1;
                continue;
            }
            // Per-row writes, each in its own transaction: no batch rollback (see method docs).
            let written = (|| -> Result<(), WriteError> {
                self.capture(text, &record.source_app, record.is_link)?;
                self.edit_text(&id, text)?;
                if record.is_favorite {
                    self.set_favorite(&id, true)?;
                }
                for tag in record.tags {
                    self.add_tag(&id, &tag)?;
                }
                Ok(())
            })();
            if written.is_ok() {
                report.imported += 1;
            } else {
                // Capture may have succeeded before a later step failed; that row stays.
                report.failed += 1;
            }
        }
        Ok(report)
    }
}

/// One importable item. Fields Rune cannot express (html/rtf/resources/hash/timestamps) are
/// intentionally absent; `raw_hash` only records the source hash for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ImportRecord {
    text: String,
    is_link: bool,
    source_app: String,
    is_favorite: bool,
    tags: Vec<String>,
    #[allow(dead_code)]
    raw_hash: Option<String>,
}

/// Returns the importable records plus the count of rows rejected during parsing.
fn parse_json_records(value: &Value) -> Result<(Vec<ImportRecord>, u32), WriteError> {
    let (items, tags) = if value.is_array() {
        (value.as_array().expect("array"), None)
    } else {
        let format = value.get("format").and_then(Value::as_str).unwrap_or("");
        if format != EXPORT_FORMAT {
            return Err(WriteError::Invalid(format!(
                "unsupported import format '{format}'"
            )));
        }
        let version = value
            .get("schema_version")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if version != u64::from(EXPORT_SCHEMA_VERSION) {
            return Err(WriteError::Invalid(format!(
                "unsupported schema version {version}"
            )));
        }
        let items = value
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| WriteError::Invalid("missing items array".into()))?;
        (items, value.get("tags").and_then(Value::as_object))
    };

    let mut records = Vec::new();
    let mut unimportable = 0_u32;
    for item in items {
        let text = item
            .get("text_content")
            .or_else(|| item.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        if text.is_empty() {
            unimportable += 1; // an invalid row is skipped before any write
            continue;
        }
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("text");
        if kind != "text" && kind != "link" {
            unimportable += 1; // no content write path for image/file in Rune
            continue;
        }
        // Explicitly soft-deleted source rows are not imported (never revive a deletion).
        if item
            .get("deleted")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            unimportable += 1;
            continue;
        }
        let source_app = item
            .get("source_app")
            .and_then(Value::as_str)
            .unwrap_or("import")
            .to_owned();
        let is_favorite = item
            .get("is_favorite")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let id = item.get("id").and_then(Value::as_str);
        let mut tag_names: Vec<String> = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(values) = tags
            .and_then(|map| id.and_then(|id| map.get(id)))
            .and_then(Value::as_array)
        {
            tag_names.extend(
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .map(str::to_owned),
            );
        }
        let tag_names = tag_names
            .into_iter()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        records.push(ImportRecord {
            text,
            is_link: kind == "link",
            source_app,
            is_favorite,
            tags: tag_names,
            raw_hash: item
                .get("content_hash")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
    }
    Ok((records, unimportable))
}

fn parse_csv_records(text: &str) -> Result<(Vec<ImportRecord>, u32), WriteError> {
    let rows = parse_csv_rows(text);
    let Some(header) = rows.first() else {
        return Ok((Vec::new(), 0));
    };
    let columns: Vec<String> = header
        .iter()
        .map(|field| field.trim().to_ascii_lowercase())
        .collect();
    let column = |name: &str| columns.iter().position(|field| field == name);
    let text_column = column("text_content").or_else(|| column("text"));
    let kind_column = column("kind");
    let app_column = column("source_app");
    let favorite_column = column("is_favorite");
    let hash_column = column("content_hash");
    let encoding_column = column("clipboard_text_encoding");
    // This marker is a **per-row** contract: whether one row's leading apostrophe is an
    // encoding escape depends on that row's own `clipboard_text_encoding` value. Do not hoist a
    // single `apostrophe-v1` row into a whole-file switch — a plain row whose body genuinely
    // starts with `'` would lose its first character.

    let mut records = Vec::new();
    let mut unimportable = 0_u32;
    for row in rows.iter().skip(1) {
        // Blank lines and short/malformed rows cannot be mapped safely: skip them.
        if row.len() != columns.len() || row.iter().all(|field| field.trim().is_empty()) {
            unimportable += 1;
            continue;
        }
        let field = |index: Option<usize>| -> &str {
            index
                .and_then(|index| row.get(index))
                .map_or("", String::as_str)
        };
        let mut text = field(text_column).trim().to_owned();
        if text.is_empty() {
            unimportable += 1;
            continue;
        }
        // Strip the leading apostrophe only for rows explicitly marked `apostrophe-v1`;
        // every other row keeps its body verbatim even if it starts with a real `'`.
        let row_apostrophe = encoding_column.is_some_and(|index| {
            field(Some(index))
                .trim()
                .eq_ignore_ascii_case("apostrophe-v1")
        });
        if row_apostrophe && let Some(rest) = text.strip_prefix('\'') {
            text = rest.to_owned();
        }
        let kind = field(kind_column).trim().to_ascii_lowercase();
        if kind == "image" || kind == "file" {
            unimportable += 1; // Rune has no resource write path
            continue;
        }
        let favorite = matches!(
            field(favorite_column).trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "y"
        );
        let source = field(app_column).trim();
        records.push(ImportRecord {
            text,
            is_link: kind == "link",
            source_app: if source.is_empty() {
                "import".to_owned()
            } else {
                source.to_owned()
            },
            is_favorite: favorite,
            tags: Vec::new(),
            raw_hash: hash_column.and_then(|index| row.get(index)).cloned(),
        });
    }
    Ok((records, unimportable))
}

/// Minimal RFC 4180 reader: quoted fields, `""` escapes, `,`/`\n`/`\r\n` separators.
fn parse_csv_rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if in_quotes && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                row.push(std::mem::take(&mut field));
            }
            '\r' if !in_quotes => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            '\n' if !in_quotes => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ => field.push(ch),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_write::test_support::*;
    use rusqlite::params;
    use serde_json::json;

    #[test]
    fn import_json_imports_items_with_favorite_and_tags() {
        let (_root, store) = store("import-json");
        let value = json!({
            "version": EXPORT_SCHEMA_VERSION,
            "schema_version": EXPORT_SCHEMA_VERSION,
            "format": EXPORT_FORMAT,
            "items": [
                {"id": "a", "kind": "text", "text_content": "hello", "source_app": "src",
                 "is_favorite": true, "content_hash": "external"},
                {"id": "b", "kind": "link", "text_content": "https://example.com", "is_favorite": false}
            ],
            "tags": {"a": ["work", "important"]},
        });
        assert_eq!(
            store.import_json(&value).expect("import"),
            ImportReport {
                imported: 2,
                skipped: 0,
                failed: 0
            }
        );
        let hello = store
            .conn()
            .query_row(
                "SELECT text_content, is_favorite FROM clipboard_items WHERE text_content = 'hello'",
                [],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1)?)),
            )
            .expect("hello row");
        assert_eq!(hello, ("hello".to_owned(), 1));
        assert_eq!(
            store
                .tags(&format!("text-{}", content_hash("hello")))
                .expect("tags"),
            vec!["important", "work"]
        );
        assert_eq!(store.list_live().expect("live").len(), 2);
    }

    #[test]
    fn import_json_skips_in_batch_and_existing_duplicates() {
        let (_root, store) = store("import-dup");
        let value = json!({
            "version": EXPORT_SCHEMA_VERSION,
            "schema_version": EXPORT_SCHEMA_VERSION,
            "format": EXPORT_FORMAT,
            "items": [
                {"id": "1", "text_content": "same"},
                {"id": "2", "text_content": " same "},
                {"id": "3", "text_content": "other"}
            ]
        });
        assert_eq!(
            store.import_json(&value).expect("first import"),
            ImportReport {
                imported: 2,
                skipped: 1,
                failed: 0
            }
        );
        assert_eq!(
            store.import_json(&value).expect("second import"),
            ImportReport {
                imported: 0,
                skipped: 3,
                failed: 0
            }
        );
        assert_eq!(store.list_live().expect("live").len(), 2);
    }

    #[test]
    fn import_skips_soft_deleted_rows_without_reviving_them() {
        let (_root, store) = store("import-soft-deleted");
        let existing = store.capture("trashed", "test", false).expect("capture");
        store.soft_delete(&existing.id).expect("soft delete");
        let value = json!({
            "version": EXPORT_SCHEMA_VERSION,
            "schema_version": EXPORT_SCHEMA_VERSION,
            "format": EXPORT_FORMAT,
            "items": [
                {"id": "ext", "text_content": "trashed"},
                {"id": "new", "text_content": "fresh"}
            ]
        });
        assert_eq!(
            store.import_json(&value).expect("import"),
            ImportReport {
                imported: 1,
                skipped: 1,
                failed: 0
            }
        );
        assert!(
            store
                .list_deleted()
                .expect("deleted")
                .contains(&existing.id)
        );
        assert_eq!(store.list_live().expect("live").len(), 1);
        assert!(!store.list_live().expect("live").contains(&existing.id));
    }

    #[test]
    fn import_csv_parses_quoted_fields_and_counts_unimportable_rows_as_skipped() {
        let (_root, store) = store("import-csv");
        let csv = "id,kind,title,text,source_app,is_favorite\n\
                   1,text,,\"a,b \"\"quoted\"\"\",app,yes\n\
                   2,image,,only-a-placeholder,app,false\n\
                   3,link,,\"https://example.com\",,true\n\
                   4,text,,dup,app,no\n\
                   5,text,,dup,app,no\n";
        assert_eq!(
            store.import_csv(csv).expect("csv import"),
            ImportReport {
                imported: 3,
                skipped: 2,
                failed: 0
            }
        );
        let row: (String, String, i32) = store
            .conn()
            .query_row(
                "SELECT text_content, source_app, is_favorite FROM clipboard_items WHERE source_app = 'app' AND text_content LIKE 'a,%'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("quoted row");
        assert_eq!(row, ("a,b \"quoted\"".to_owned(), "app".to_owned(), 1));
        assert_eq!(store.list_live().expect("live").len(), 3);
    }

    #[test]
    fn import_csv_apostrophe_marker_is_per_row() {
        // `clipboard_text_encoding=apostrophe-v1` is a per-row contract. A plain row whose body
        // genuinely starts with `'` must keep it even when another row in the same file is marked
        // apostrophe-v1 (the old `.any()` hoist silently stripped that leading character).
        let (_root, store) = store("import-csv-apostrophe-per-row");
        let csv = "text_content,clipboard_text_encoding\n\
                   'quoted-data,apostrophe-v1\n\
                   'real-leading-apostrophe,plain\n";
        assert_eq!(
            store.import_csv(csv).expect("csv import"),
            ImportReport {
                imported: 2,
                skipped: 0,
                failed: 0
            }
        );
        // The marked row has its escape apostrophe stripped.
        assert!(
            store
                .list_live()
                .expect("live")
                .contains(&format!("text-{}", content_hash("quoted-data")))
        );
        // The plain row keeps the real leading apostrophe verbatim.
        assert!(store.list_live().expect("live").contains(&format!(
            "text-{}",
            content_hash("'real-leading-apostrophe")
        )));
    }

    #[test]
    fn import_reports_failed_rows_without_rolling_back_earlier_writes() {
        // Pre-seed a row with the same (kind, hash) but a different id. The dedup snapshot only
        // knows the stored id, so capture() takes its ON CONFLICT update path while the following
        // edit_text() on the derived id fails — a deterministic per-row write failure.
        let (_root, store) = store("import-fail");
        let hash = content_hash("will-fail");
        let conflicting_id = format!("text-{hash}-seed");
        store
            .conn()
            .execute(
                "INSERT INTO clipboard_items
                    (id, kind, title, text_content, content_hash, size_bytes,
                     created_at_ms, last_used_at_ms, is_favorite, deleted, metadata_json)
                 VALUES (?1, 'text', 'seed', 'seed', ?2, 0, 1000, 1000, 0, 0, '{}')",
                params![conflicting_id, hash],
            )
            .expect("seed conflicting row");
        let value = json!({
            "version": EXPORT_SCHEMA_VERSION,
            "schema_version": EXPORT_SCHEMA_VERSION,
            "format": EXPORT_FORMAT,
            "items": [
                {"id": "bad", "text_content": "will-fail"},
                {"id": "good", "text_content": "will-succeed"}
            ]
        });
        assert_eq!(
            store.import_json(&value).expect("import"),
            ImportReport {
                imported: 1,
                skipped: 0,
                failed: 1
            }
        );
        assert_eq!(
            store.list_live().expect("live").len(),
            2,
            "no batch rollback"
        );
        assert!(
            store.list_live().expect("live").contains(&conflicting_id),
            "the row capture() updated survives the failed row"
        );
    }
}
