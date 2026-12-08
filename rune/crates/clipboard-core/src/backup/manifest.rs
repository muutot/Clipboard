//! Manifest/preview family: metadata snapshots (stage A) and read-only backup manifest
//! previews (stage C).
//!
//! Split out of `backup.rs` by a pure structural refactor; every function body is byte-for-byte
//! identical to the original. Shared items (`BackupError`, the ZIP/entry constants and
//! `NEXT_TEMP_ID`) stay in the parent module and are imported through `super::`.

use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Component, Path},
};

use serde_json::{Map, Value, json};

use super::{
    BACKUP_KIND_BYTES, BACKUP_KIND_KEY, BACKUP_KIND_METADATA_ONLY, BACKUP_ZIP_VERSION, BackupError,
    ITEM_COUNT_KEY, ITEMS_KEY, MANIFEST_ENTRY, RECORDS_ENTRY, RESOURCE_PREFIX, TAGS_KEY,
};

/// One manifest entry as shown by a read-only backup preview. All fields are the declared values
/// from `manifest.json`; nothing is verified against real archive bytes here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupEntrySummary {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

/// A validated, read-only summary of a Rune byte archive manifest (stage C preview).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupPreview {
    pub backup_kind: String,
    pub item_count: usize,
    pub resource_count: usize,
    pub entries: Vec<BackupEntrySummary>,
}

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

/// Validate that a manifest entry name is safe to *display/reference*: no `..` component, no
/// absolute path, no Windows drive prefix, no backslash and no embedded NUL. Forwards-slash
/// nesting is limited to one level with a non-empty final component; resource names must also
/// start with [`RESOURCE_PREFIX`] and have a non-empty extension. This mirrors the `admit_source`
/// / `safe_component` policy used when writing the archive, but works purely on the name string
/// (no filesystem access).
pub(super) fn admit_manifest_entry(name: &str, resource: bool) -> Result<(), BackupError> {
    let reject = |reason: &str| {
        BackupError::InvalidExport(format!("unsafe manifest entry name '{name}': {reason}"))
    };
    if name.is_empty()
        || name.contains('\0')
        || name.contains('\\')
        || Path::new(name).is_absolute()
    {
        return Err(reject("empty, NUL, backslash or absolute path"));
    }
    // A Windows drive prefix ("C:...") is not absolute on Unix; reject it explicitly.
    if name.len() >= 2 && name.as_bytes()[1] == b':' && name.as_bytes()[0].is_ascii_alphabetic() {
        return Err(reject("Windows drive prefix"));
    }
    let components: Vec<Component<'_>> = Path::new(name).components().collect();
    if components.contains(&Component::ParentDir) {
        return Err(reject("contains '..'"));
    }
    // Bare names (e.g. records.jsonl) use one component; names under `resources/` use two.
    if !matches!(components.len(), 1 | 2) {
        return Err(reject("too many path components"));
    }
    if resource {
        if !name.starts_with(RESOURCE_PREFIX) {
            return Err(reject("resource entry is not under resources/"));
        }
        if components.len() != 2 {
            return Err(reject("resource entry has no file name"));
        }
    }
    let leaf = components
        .last()
        .and_then(|component| component.as_os_str().to_str())
        .unwrap_or("");
    let (stem, extension) = leaf.rsplit_once('.').unwrap_or((leaf, ""));
    if stem.is_empty() {
        return Err(reject("empty entry stem"));
    }
    if resource && extension.is_empty() {
        return Err(reject("resource entry has no extension"));
    }
    Ok(())
}

/// Parse and validate a `manifest.json` document from a Rune byte archive, fail-closed.
///
/// Requires: a string `backup_kind` equal to [`BACKUP_KIND_BYTES`], an integer [`BACKUP_ZIP_VERSION`]
/// `version`, integer `item_count` and `resource_count` that fit `usize`, and an `entries` array
/// whose length equals `resource_count + 1` (`resource_count` resource entries plus one
/// `records.jsonl`). Each entry must have a safe name, a non-negative integer `bytes`, and a
/// lowercase 64-hex-digit `sha256`. `item_count` is checked for shape only: proving it would
/// require reading `records.jsonl`, which this read-only manifest preview deliberately avoids.
pub(super) fn parse_manifest(manifest: &Value) -> Result<BackupPreview, BackupError> {
    let invalid =
        |reason: String| BackupError::InvalidExport(format!("invalid backup manifest: {reason}"));
    let kind = manifest
        .get("backup_kind")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("missing or non-string backup_kind".to_owned()))?;
    if kind != BACKUP_KIND_BYTES {
        return Err(invalid(format!("unsupported backup_kind '{kind}'")));
    }
    let version = manifest
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| invalid("missing or non-integer version".to_owned()))?;
    if version != u64::from(BACKUP_ZIP_VERSION) {
        return Err(invalid(format!("unsupported version {version}")));
    }

    let usize_field = |name: &str| -> Result<usize, BackupError> {
        let value = manifest
            .get(name)
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid(format!("missing or non-integer {name}")))?;
        usize::try_from(value).map_err(|_| invalid(format!("{name} {value} overflows usize")))
    };
    let item_count = usize_field("item_count")?;
    let resource_count = usize_field("resource_count")?;

    let raw_entries = manifest
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("missing or non-array entries".to_owned()))?;
    let expected = resource_count
        .checked_add(1)
        .ok_or_else(|| invalid("resource_count overflows when adding records".to_owned()))?;
    if raw_entries.len() != expected {
        return Err(invalid(format!(
            "entries length {} does not match resource_count + 1 ({expected})",
            raw_entries.len()
        )));
    }

    let mut entries = Vec::with_capacity(raw_entries.len());
    let mut names = HashSet::new();
    let mut records_seen = 0usize;
    for (index, raw_entry) in raw_entries.iter().enumerate() {
        let name = raw_entry
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("entry {index} has a missing or non-string name")))?;
        let is_records = name == RECORDS_ENTRY;
        admit_manifest_entry(name, !is_records)?;
        if !names.insert(name.to_owned()) {
            return Err(invalid(format!("duplicate entry name '{name}'")));
        }
        if is_records {
            records_seen += 1;
        }
        let bytes = raw_entry
            .get("bytes")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid(format!("entry '{name}' has a missing or non-integer bytes")))?;
        let sha256 = raw_entry
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("entry '{name}' has a missing or non-string sha256")))?;
        if sha256.len() != 64
            || !sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(invalid(format!(
                "entry '{name}' has an invalid sha256 '{sha256}'"
            )));
        }
        entries.push(BackupEntrySummary {
            name: name.to_owned(),
            bytes,
            sha256: sha256.to_owned(),
        });
    }
    if records_seen != 1 {
        return Err(invalid(format!(
            "expected exactly one '{RECORDS_ENTRY}' entry, found {records_seen}"
        )));
    }

    Ok(BackupPreview {
        backup_kind: kind.to_owned(),
        item_count,
        resource_count,
        entries,
    })
}

/// Preview a Rune byte archive without extracting it or touching any data root.
///
/// The archive is opened read-only; only `manifest.json` is read and parsed. Manifest fields are
/// checked for kind/version, count consistency, safe entry names, valid byte counts and valid
/// SHA-256 *format* (lowercase 64-hex). Declared digests are never compared to actual entry bytes,
/// so this proves metadata sanity only — not that a future restore could recover data. Errors are
/// returned as [`BackupError`] from `Io`, `Zip`, `Json` or `InvalidExport` (fail-closed: a caller
/// never receives a partial preview).
pub fn preview_backup_zip(path: &Path) -> Result<BackupPreview, BackupError> {
    // `ZipArchive::new` is the read-only constructor in zip 9.x (the old `ZipArchive::open`
    // no longer exists); it only reads the central directory and never writes to the file.
    let mut archive = zip::ZipArchive::new(fs::File::open(path)?)?;
    let manifest = manifest_from_archive(&mut archive)?;
    parse_manifest(&manifest)
}

/// Read and JSON-decode the manifest entry from an already-opened ZIP archive.
fn manifest_from_archive(archive: &mut zip::ZipArchive<fs::File>) -> Result<Value, BackupError> {
    let mut manifest = Vec::new();
    archive
        .by_name(MANIFEST_ENTRY)?
        .read_to_end(&mut manifest)?;
    Ok(serde_json::from_slice(&manifest)?)
}
