//! Metadata-only snapshot for the Rune preview build (matrix F61, stage A).
//!
//! Scope is deliberately narrow, matching `dsh/rune-backup-contract.md` §4 stage A: this module
//! turns the `WriteStore::export_all` document (`{version, schema_version, format, items, tags}`)
//! into a self-describing JSON snapshot and validates that snapshot before it is trusted. Both
//! functions are **pure**: no file I/O, no database access, no shared state.
//!
//! Honest limitation: the output is a *metadata snapshot*, **not** the released app's `.clipbackup`
//! ZIP. It contains no image/file resource bytes and no preview/restore protocol. `validate`
//! only checks that the metadata is internally consistent (kind marker plus `item_count` against
//! `items.len()`); it does not and cannot prove that any resource is recoverable. Callers must not
//! present a successful validation as "backup can be restored".

use serde_json::{Map, Value, json};

/// Marker that distinguishes a stage-A metadata snapshot from any other export document.
pub const BACKUP_KIND_METADATA_ONLY: &str = "metadata-only";

const BACKUP_KIND_KEY: &str = "backup_kind";
const ITEM_COUNT_KEY: &str = "item_count";
const ITEMS_KEY: &str = "items";
const TAGS_KEY: &str = "tags";

/// Build a metadata-only snapshot from an `export_all` document.
///
/// The `items` and `tags` values are carried over verbatim; `item_count` is derived from the
/// item array rather than trusted from the input. The export's `version`, `schema_version` and
/// `format` are copied when present so a future importer can still identify the source document.
/// A malformed input (e.g. missing `items`) still produces a value, but [`validate_metadata_snapshot`]
/// will reject it — the snapshot builder never launders a bad export into a "valid" snapshot.
pub fn create_metadata_snapshot(export: &Value) -> Value {
    let items = export.get(ITEMS_KEY).cloned().unwrap_or(Value::Null);
    let item_count = items.as_array().map_or(0, Vec::len);
    let tags = export.get(TAGS_KEY).cloned().unwrap_or(Value::Null);

    let mut snapshot = Map::new();
    for key in ["version", "schema_version", "format"] {
        if let Some(value) = export.get(key) {
            snapshot.insert(key.to_owned(), value.clone());
        }
    }
    snapshot.insert(
        BACKUP_KIND_KEY.to_owned(),
        Value::String(BACKUP_KIND_METADATA_ONLY.to_owned()),
    );
    snapshot.insert(ITEM_COUNT_KEY.to_owned(), json!(item_count));
    snapshot.insert(ITEMS_KEY.to_owned(), items);
    snapshot.insert(TAGS_KEY.to_owned(), tags);
    Value::Object(snapshot)
}

/// Validate the internal consistency of a metadata snapshot (fail-closed).
///
/// Requires: a string `backup_kind` equal to [`BACKUP_KIND_METADATA_ONLY`], an `items` array, an
/// integer `item_count`, and `item_count == items.len()`. Any missing, wrong-typed or mismatched
/// field is an error. This does **not** validate resource bytes — there are none — and does not
/// claim that a future restore can reconstruct the original clipboard history.
pub fn validate_metadata_snapshot(value: &Value) -> Result<(), String> {
    let kind = value
        .get(BACKUP_KIND_KEY)
        .and_then(Value::as_str)
        .ok_or_else(|| "invalid metadata snapshot: missing or non-string backup_kind".to_owned())?;
    if kind != BACKUP_KIND_METADATA_ONLY {
        return Err(format!(
            "invalid metadata snapshot: unsupported backup_kind '{kind}'"
        ));
    }

    let items = value
        .get(ITEMS_KEY)
        .and_then(Value::as_array)
        .ok_or_else(|| "invalid metadata snapshot: missing or non-array items".to_owned())?;

    let declared = value
        .get(ITEM_COUNT_KEY)
        .and_then(Value::as_u64)
        .ok_or_else(|| "invalid metadata snapshot: missing or non-integer item_count".to_owned())?;
    let actual = items.len() as u64;
    if declared != actual {
        return Err(format!(
            "invalid metadata snapshot: item_count {declared} does not match {actual} items"
        ));
    }

    Ok(())
}

/// Extract the display summary `(backup_kind, item_count)` from a validated metadata snapshot.
///
/// Returns `None` for anything [`validate_metadata_snapshot`] rejects, so a caller can never render
/// a summary (and imply a usable snapshot) from malformed or inconsistent metadata. This is a pure
/// read of the already-validated value: it does no I/O and does not claim resource bytes or a
/// restore path — the snapshot still cannot recover image/file bytes.
pub fn snapshot_summary(value: &Value) -> Option<(String, usize)> {
    validate_metadata_snapshot(value).ok()?;
    let kind = value.get(BACKUP_KIND_KEY)?.as_str()?.to_owned();
    let count = usize::try_from(value.get(ITEM_COUNT_KEY)?.as_u64()?).ok()?;
    Some((kind, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_export() -> Value {
        json!({
            "version": 1,
            "schema_version": 1,
            "format": "clipboard-rune-preview",
            "items": [
                {"id": "a", "kind": "text", "text_content": "hello"},
                {"id": "b", "kind": "link", "text_content": "https://example.com"}
            ],
            "tags": {"a": ["work"], "b": []}
        })
    }

    #[test]
    fn create_snapshot_marks_kind_and_count_and_keeps_payload_verbatim() {
        let export = sample_export();
        let snapshot = create_metadata_snapshot(&export);
        assert_eq!(snapshot["backup_kind"], json!(BACKUP_KIND_METADATA_ONLY));
        assert_eq!(snapshot["item_count"], json!(2));
        assert_eq!(snapshot["items"], export["items"]);
        assert_eq!(snapshot["tags"], export["tags"]);
        assert_eq!(snapshot["format"], export["format"]);
        assert_eq!(snapshot["version"], export["version"]);
        // Pure function: the input document is untouched.
        assert_eq!(export, sample_export());
    }

    #[test]
    fn validate_accepts_a_snapshot_created_from_an_export() {
        let snapshot = create_metadata_snapshot(&sample_export());
        assert!(validate_metadata_snapshot(&snapshot).is_ok());

        let empty = json!({"items": [], "tags": {}});
        let empty_snapshot = create_metadata_snapshot(&empty);
        assert_eq!(empty_snapshot["item_count"], json!(0));
        assert!(validate_metadata_snapshot(&empty_snapshot).is_ok());
    }

    #[test]
    fn validate_rejects_item_count_mismatch() {
        let mut snapshot = create_metadata_snapshot(&sample_export());
        snapshot["item_count"] = json!(3);
        let error = validate_metadata_snapshot(&snapshot).unwrap_err();
        assert!(error.contains("item_count"), "{error}");

        snapshot["item_count"] = json!(1);
        assert!(validate_metadata_snapshot(&snapshot).is_err());
    }

    #[test]
    fn validate_rejects_missing_wrong_typed_and_wrong_kind_fields() {
        let valid = create_metadata_snapshot(&sample_export());

        let mut missing_kind = valid.clone();
        missing_kind
            .as_object_mut()
            .unwrap()
            .remove(BACKUP_KIND_KEY);
        assert!(validate_metadata_snapshot(&missing_kind).is_err());

        let mut wrong_kind = valid.clone();
        wrong_kind[BACKUP_KIND_KEY] = json!("full");
        assert!(validate_metadata_snapshot(&wrong_kind).is_err());

        let mut missing_count = valid.clone();
        missing_count
            .as_object_mut()
            .unwrap()
            .remove(ITEM_COUNT_KEY);
        assert!(validate_metadata_snapshot(&missing_count).is_err());

        let mut string_count = valid.clone();
        string_count[ITEM_COUNT_KEY] = json!("2");
        assert!(validate_metadata_snapshot(&string_count).is_err());

        let mut negative_count = valid.clone();
        negative_count[ITEM_COUNT_KEY] = json!(-1);
        assert!(validate_metadata_snapshot(&negative_count).is_err());

        let mut missing_items = valid.clone();
        missing_items.as_object_mut().unwrap().remove(ITEMS_KEY);
        assert!(validate_metadata_snapshot(&missing_items).is_err());

        let mut non_array_items = valid;
        non_array_items[ITEMS_KEY] = json!({"0": "not an array"});
        assert!(validate_metadata_snapshot(&non_array_items).is_err());
    }

    #[test]
    fn missing_items_in_export_cannot_become_a_valid_snapshot() {
        // `export_all` always emits an array; a malformed export must not be laundered into a
        // snapshot that passes validation with a zero count.
        let snapshot = create_metadata_snapshot(&json!({"version": 1}));
        assert!(validate_metadata_snapshot(&snapshot).is_err());
    }

    #[test]
    fn snapshot_summary_returns_kind_and_count_for_valid_snapshot() {
        let snapshot = create_metadata_snapshot(&sample_export());
        assert_eq!(
            snapshot_summary(&snapshot),
            Some((BACKUP_KIND_METADATA_ONLY.to_owned(), 2))
        );

        let empty = create_metadata_snapshot(&json!({"items": [], "tags": {}}));
        assert_eq!(
            snapshot_summary(&empty),
            Some((BACKUP_KIND_METADATA_ONLY.to_owned(), 0))
        );
    }

    #[test]
    fn snapshot_summary_is_none_for_invalid_or_unvalidated_metadata() {
        // A bare export document (no backup_kind) must not yield a summary.
        assert_eq!(snapshot_summary(&sample_export()), None);

        let valid = create_metadata_snapshot(&sample_export());

        let mut mismatch = valid.clone();
        mismatch[ITEM_COUNT_KEY] = json!(99);
        assert_eq!(snapshot_summary(&mismatch), None);

        let mut wrong_kind = valid.clone();
        wrong_kind[BACKUP_KIND_KEY] = json!("full");
        assert_eq!(snapshot_summary(&wrong_kind), None);

        let mut missing_kind = valid;
        missing_kind
            .as_object_mut()
            .unwrap()
            .remove(BACKUP_KIND_KEY);
        assert_eq!(snapshot_summary(&missing_kind), None);

        // Pure function: the input value is untouched.
        let original = create_metadata_snapshot(&sample_export());
        let inspected = original.clone();
        let _ = snapshot_summary(&inspected);
        assert_eq!(inspected, original);
    }
}
