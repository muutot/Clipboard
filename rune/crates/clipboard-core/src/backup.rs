//! Metadata-only snapshot for the Rune preview build (matrix F61, stage A), plus the stage-B
//! byte-archive core.
//!
//! Stage A scope is deliberately narrow, matching `dsh/rune-backup-contract.md` §4: this module
//! turns the `WriteStore::export_all` document (`{version, schema_version, format, items, tags}`)
//! into a self-describing JSON snapshot and validates that snapshot before it is trusted. Both
//! functions are **pure**: no file I/O, no database access, no shared state.
//!
//! Stage B adds [`create_backup_zip`]: a self-contained ZIP containing `manifest.json`,
//! `records.jsonl` and `resources/<id>.<ext>` entries with per-entry SHA-256 and byte count. It
//! reads only the caller-supplied `export` value and writes only inside the caller-supplied preview
//! `data_root`; it never opens the released database or released data directory.
//!
//! Stage C (read-only slice) adds [`preview_backup_zip`]: a fail-closed, read-only parse of the
//! archive manifest for display. It extracts no bytes and touches no database, data root or
//! released library.
//!
//! Stage D (core write slice) adds [`restore_backup_zip`]: after the same fail-closed preview gate,
//! it verifies every entry's real bytes against the manifest, publishes resource bytes into the
//! caller-supplied **preview** `data_root`, and writes text/link rows through the public
//! [`crate::history_write::WriteStore`] API. It is deliberately **non-atomic**: each row is written
//! in its own transaction, a failed row is counted in [`RestoreReport::failed`], and already
//! published resources are removed on failure. No CLI/GUI entry is provided here.
//!
//! Honest limitations: the archive is **Rune-native**, not the released app's `.clipbackup`
//! (different hash/field shapes, no interoperability). There is no fingerprint/TOCTOU protocol,
//! no quota, no whole-batch rollback, no CLI/GUI entry, and image/file rows cannot be written back
//! by the public `WriteStore` API (their bytes are published, the rows are counted as skipped) —
//! those are later stages. The manifest validators check declared metadata; restore checks real
//! resource bytes.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Cursor, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde_json::{Map, Value, json};
use sha2::Digest;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::file_entries::parse_file_entries;

/// Marker that distinguishes a stage-A metadata snapshot from any other export document.
pub const BACKUP_KIND_METADATA_ONLY: &str = "metadata-only";

const BACKUP_KIND_KEY: &str = "backup_kind";
const ITEM_COUNT_KEY: &str = "item_count";
const ITEMS_KEY: &str = "items";
const TAGS_KEY: &str = "tags";

/// Kind marker carried by the stage-B byte archive manifest (never `metadata-only`).
pub const BACKUP_KIND_BYTES: &str = "bytes-v1";
/// Format version of the Rune-native ZIP container. Shape changes must bump this.
pub const BACKUP_ZIP_VERSION: u32 = 1;
/// Single output artifact, always written directly under the caller's preview `data_root`.
pub const BACKUP_ZIP_NAME: &str = "backup-v1.zip";
const MANIFEST_ENTRY: &str = "manifest.json";
const RECORDS_ENTRY: &str = "records.jsonl";
const RESOURCE_PREFIX: &str = "resources/";
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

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

// ---------------------------------------------------------------------------
// Stage B — Rune-native byte archive. Preview data root only; no released-library access.
// ---------------------------------------------------------------------------

/// Failures while building a Rune byte archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupError {
    InvalidExport(String),
    UnsafeResourcePath(String),
    Io(String),
    Zip(String),
    Json(String),
}

impl std::fmt::Display for BackupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidExport(reason) => write!(f, "invalid backup export: {reason}"),
            Self::UnsafeResourcePath(reason) => write!(f, "unsafe backup resource path: {reason}"),
            Self::Io(reason) => write!(f, "backup I/O failed: {reason}"),
            Self::Zip(reason) => write!(f, "backup ZIP failed: {reason}"),
            Self::Json(reason) => write!(f, "backup JSON failed: {reason}"),
        }
    }
}
impl std::error::Error for BackupError {}
impl From<std::io::Error> for BackupError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}
impl From<zip::result::ZipError> for BackupError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Zip(error.to_string())
    }
}
impl From<serde_json::Error> for BackupError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error.to_string())
    }
}

/// On-disk state of one candidate resource, separated from I/O so the fail-closed admission
/// policy is testable without elevated privileges (creating a real Windows symlink needs admin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceState {
    Missing,
    Symlink,
    Directory,
    RegularFile,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Admission {
    Archive,
    Skip,
    Reject(&'static str),
}

/// Decide whether a candidate may contribute bytes. `..` and canonical paths outside `root` are
/// rejected outright; anything that is not a regular file is skipped (record kept, bytes dropped)
/// to mirror the released app's `sanitize_archivable_media`.
fn admit_source(
    raw: &Path,
    canonical: Option<&Path>,
    root: &Path,
    state: SourceState,
) -> Admission {
    if raw
        .components()
        .any(|component| component == Component::ParentDir)
    {
        return Admission::Reject("path contains '..'");
    }
    if state != SourceState::RegularFile {
        return Admission::Skip;
    }
    let Some(canonical) = canonical else {
        // A path that vanished between metadata and canonicalize cannot be proven safe.
        return Admission::Skip;
    };
    if !canonical.starts_with(root) {
        return Admission::Reject("path resolves outside the preview data root");
    }
    Admission::Archive
}

/// Probe a path supplied by an untrusted export and return its canonical location when it may be
/// archived. Missing/unreadable files and symlinks yield `None`; traversal and escape are errors.
fn probe_source(raw: &Path, root: &Path) -> Result<Option<PathBuf>, BackupError> {
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        root.join(raw)
    };
    let state = match fs::symlink_metadata(&candidate) {
        Ok(metadata) => {
            let file_type = metadata.file_type();
            if file_type.is_symlink() {
                SourceState::Symlink
            } else if file_type.is_dir() {
                SourceState::Directory
            } else if file_type.is_file() {
                SourceState::RegularFile
            } else {
                SourceState::Other
            }
        }
        Err(_) => SourceState::Missing,
    };
    // canonicalize resolves `.`/symlinks; `admit_source` applies the prefix gate to the result.
    let canonical = fs::canonicalize(&candidate).ok();
    match admit_source(raw, canonical.as_deref(), root, state) {
        Admission::Archive => Ok(canonical),
        Admission::Skip => Ok(None),
        Admission::Reject(reason) => Err(BackupError::UnsafeResourcePath(format!(
            "{}: {reason}",
            raw.display()
        ))),
    }
}

fn hex_encode(bytes: impl AsRef<[u8]>) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Extension for an archive entry, reduced to at most 16 ASCII alphanumeric characters. Never
/// derived from anything but a file name — the source directory path is not retained.
fn resource_extension(path: &Path) -> String {
    let raw = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let ext: String = raw
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .take(16)
        .collect();
    if ext.is_empty() {
        "bin".to_owned()
    } else {
        ext.to_ascii_lowercase()
    }
}

fn safe_component(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
        .take(32)
        .collect();
    if cleaned.is_empty() {
        fallback.to_owned()
    } else {
        cleaned
    }
}

/// Reserve a collision-free `resources/<id>[-n].<ext>` name. No source path is ever encoded.
fn allocate_entry_name(
    item_id: &str,
    item_index: usize,
    ordinal: usize,
    extension: &str,
    used: &mut HashSet<String>,
) -> String {
    let base = safe_component(item_id, &format!("item-{item_index}"));
    let stem = if ordinal == 0 {
        base
    } else {
        format!("{base}-{ordinal}")
    };
    let mut name = format!("{RESOURCE_PREFIX}{stem}.{extension}");
    let mut suffix = 2u64;
    while !used.insert(name.clone()) {
        name = format!("{RESOURCE_PREFIX}{stem}-{suffix}.{extension}");
        suffix += 1;
    }
    name
}

/// Stream one entry into the ZIP while computing its SHA-256 and byte count.
fn write_zip_entry<R: Read>(
    zip: &mut ZipWriter<fs::File>,
    name: &str,
    mut reader: R,
    method: CompressionMethod,
) -> Result<(u64, String), BackupError> {
    zip.start_file(
        name,
        SimpleFileOptions::default().compression_method(method),
    )?;
    let mut hasher = <sha2::Sha256 as Digest>::new();
    let mut size = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        Digest::update(&mut hasher, &buffer[..count]);
        zip.write_all(&buffer[..count])?;
    }
    Ok((size, hex_encode(Digest::finalize(hasher))))
}

/// Translate a record's original path to the archive entry that now holds its bytes.
fn remap_path(
    raw: &str,
    by_raw: &HashMap<String, String>,
    by_canonical: &HashMap<String, String>,
    root: &Path,
) -> Option<String> {
    if let Some(name) = by_raw.get(raw) {
        return Some(name.clone());
    }
    let candidate = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        root.join(raw)
    };
    let canonical = fs::canonicalize(&candidate).ok()?;
    by_canonical
        .get(&canonical.to_string_lossy().into_owned())
        .cloned()
}

/// Rewrite resource references in one record to archive entry names, dropping references that
/// have no archived bytes. Derived preview/icon paths are never carried into the archive.
fn remap_record(
    record: &mut Value,
    by_raw: &HashMap<String, String>,
    by_canonical: &HashMap<String, String>,
    root: &Path,
) {
    let Some(object) = record.as_object_mut() else {
        return;
    };
    if let Some(path) = object
        .get("resource_path")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
    {
        let mapped = remap_path(path, by_raw, by_canonical, root)
            .map(Value::String)
            .unwrap_or(Value::Null);
        object.insert("resource_path".to_owned(), mapped);
    }
    object.insert("preview_path".to_owned(), Value::Null);
    object.insert("icon_path".to_owned(), Value::Null);

    let Some(raw_metadata) = object.get("metadata_json").and_then(Value::as_str) else {
        return;
    };
    let Ok(mut metadata) = serde_json::from_str::<Value>(raw_metadata) else {
        object.insert("metadata_json".to_owned(), Value::Null);
        return;
    };
    if let Some(meta) = metadata.as_object_mut() {
        for key in ["resourcePath", "storagePath"] {
            if let Some(path) = meta
                .get(key)
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
            {
                match remap_path(path, by_raw, by_canonical, root) {
                    Some(name) => {
                        meta.insert(key.to_owned(), Value::String(name));
                    }
                    None => {
                        meta.remove(key);
                    }
                }
            }
        }
        meta.remove("previewPath");
        meta.remove("iconPath");
        if let Some(files) = meta.get_mut("files").and_then(Value::as_array_mut) {
            for file in files {
                let Some(file_object) = file.as_object_mut() else {
                    continue;
                };
                let source = ["storagePath", "path", "originalPath"]
                    .into_iter()
                    .find_map(|key| {
                        file_object
                            .get(key)
                            .and_then(Value::as_str)
                            .filter(|path| !path.is_empty())
                            .map(str::to_owned)
                    });
                if let Some(source) = source {
                    match remap_path(&source, by_raw, by_canonical, root) {
                        Some(name) => {
                            file_object
                                .insert("storagePath".to_owned(), Value::String(name.clone()));
                            file_object.insert("originalPath".to_owned(), Value::String(name));
                            file_object.remove("path");
                            file_object.insert("copied".to_owned(), Value::Bool(true));
                        }
                        None => {
                            file_object.remove("storagePath");
                            file_object.remove("path");
                            file_object.remove("originalPath");
                        }
                    }
                }
            }
        }
    }
    object.insert(
        "metadata_json".to_owned(),
        Value::String(metadata.to_string()),
    );
}

/// Build the ZIP into `target` after fully discovering and validating every resource path.
fn write_archive(export: &Value, data_root: &Path, target: &Path) -> Result<(), BackupError> {
    let snapshot = create_metadata_snapshot(export);
    validate_metadata_snapshot(&snapshot).map_err(BackupError::InvalidExport)?;
    let items = snapshot[ITEMS_KEY]
        .as_array()
        .expect("validated snapshot has an items array");
    let tags = snapshot[TAGS_KEY].as_object();
    let root = fs::canonicalize(data_root)?;

    // Pass 1: discover admissible resource bytes. A rejected path aborts before any ZIP exists.
    let mut by_raw: HashMap<String, String> = HashMap::new();
    let mut by_canonical: HashMap<String, String> = HashMap::new();
    let mut used_names: HashSet<String> = HashSet::new();
    let mut resources: Vec<(String, PathBuf)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let mut candidates: Vec<String> = Vec::new();
        if let Some(path) = item
            .get("resource_path")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty())
        {
            candidates.push(path.to_owned());
        }
        if let Some(raw) = item.get("metadata_json").and_then(Value::as_str) {
            for file in parse_file_entries(Some(raw)) {
                for path in [file.storage_path, file.original_path] {
                    if !path.is_empty() {
                        candidates.push(path);
                    }
                }
            }
        }
        for raw in candidates {
            let Some(canonical) = probe_source(Path::new(&raw), &root)? else {
                continue;
            };
            let key = canonical.to_string_lossy().into_owned();
            let name = if let Some(name) = by_canonical.get(&key) {
                name.clone()
            } else {
                let extension = resource_extension(Path::new(&raw));
                let name = allocate_entry_name(
                    item["id"].as_str().unwrap_or(""),
                    index,
                    resources.len(),
                    &extension,
                    &mut used_names,
                );
                by_canonical.insert(key, name.clone());
                resources.push((name.clone(), canonical));
                name
            };
            by_raw.insert(raw, name);
        }
    }

    // Pass 2: write entry bytes, recording sha256/size for every non-manifest entry.
    let mut zip = ZipWriter::new(fs::File::create(target)?);
    let mut entries = Vec::new();
    for (name, source) in &resources {
        let (bytes, sha256) = write_zip_entry(
            &mut zip,
            name,
            fs::File::open(source)?,
            CompressionMethod::Stored,
        )?;
        entries.push(json!({"name": name, "bytes": bytes, "sha256": sha256}));
    }

    let mut records = Vec::new();
    for item in items {
        let mut record = item.clone();
        if let Some(id) = item["id"].as_str()
            && let Some(value) = tags.and_then(|map| map.get(id))
        {
            record["tags"] = value.clone();
        }
        remap_record(&mut record, &by_raw, &by_canonical, &root);
        let line = serde_json::to_vec(&record)?;
        records.extend_from_slice(&line);
        records.push(b'\n');
    }
    let (bytes, sha256) = write_zip_entry(
        &mut zip,
        RECORDS_ENTRY,
        Cursor::new(&records),
        CompressionMethod::Deflated,
    )?;
    entries.push(json!({"name": RECORDS_ENTRY, "bytes": bytes, "sha256": sha256}));

    let manifest = json!({
        "version": BACKUP_ZIP_VERSION,
        "backup_kind": BACKUP_KIND_BYTES,
        "item_count": items.len(),
        "resource_count": resources.len(),
        "entries": entries,
    });
    let encoded = serde_json::to_vec(&manifest)?;
    zip.start_file(MANIFEST_ENTRY, SimpleFileOptions::default())?;
    zip.write_all(&encoded)?;
    zip.finish()?;
    Ok(())
}

/// Create a Rune-native byte archive from an `export_all` document.
///
/// The only files read are regular files under `data_root`; symlinks, directories, missing files
/// and paths that escape `data_root` never contribute bytes, and `..`/escape paths fail the whole
/// operation. The ZIP is written to a temporary file in `data_root` and renamed to
/// [`BACKUP_ZIP_NAME`] on success; the released library is never touched. There is intentionally
/// no restore counterpart here (stages C/D).
pub fn create_backup_zip(export: &Value, data_root: &Path) -> Result<PathBuf, BackupError> {
    fs::create_dir_all(data_root)?;
    let target = data_root.join(BACKUP_ZIP_NAME);
    let temporary = data_root.join(format!(
        "{BACKUP_ZIP_NAME}.tmp-{}-{}",
        std::process::id(),
        NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
    ));
    match write_archive(export, data_root, &temporary) {
        Ok(()) => {
            // A stale preview artifact is ours to replace; `fs::rename` cannot overwrite on Windows.
            if target.exists() {
                fs::remove_file(&target)?;
            }
            fs::rename(&temporary, &target)?;
            Ok(target)
        }
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}

// ---------------------------------------------------------------------------
// Stage C (read-only slice) — manifest preview. No extraction, no write, no DB access.
// ---------------------------------------------------------------------------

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

/// Validate that a manifest entry name is safe to *display/reference*: no `..` component, no
/// absolute path, no Windows drive prefix, no backslash and no embedded NUL. Forwards-slash
/// nesting is limited to one level with a non-empty final component; resource names must also
/// start with [`RESOURCE_PREFIX`] and have a non-empty extension. This mirrors the `admit_source`
/// / `safe_component` policy used when writing the archive, but works purely on the name string
/// (no filesystem access).
fn admit_manifest_entry(name: &str, resource: bool) -> Result<(), BackupError> {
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
fn parse_manifest(manifest: &Value) -> Result<BackupPreview, BackupError> {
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

// ---------------------------------------------------------------------------
// Stage D (core write slice) — verified restore into the preview data root only.
// ---------------------------------------------------------------------------

/// Counts from one [`restore_backup_zip`] call.
///
/// `restored` is the number of text/link rows successfully written through the public
/// [`crate::history_write::WriteStore`] API; `skipped` covers rows that cannot be written through
/// that API (image/file/blank text/soft-deleted) and duplicate rows already present; `failed`
/// counts rows whose individual write failed. A non-zero `failed` never means the batch was
/// rolled back — see [`restore_backup_zip`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RestoreReport {
    pub restored: u32,
    pub skipped: u32,
    pub failed: u32,
}

/// Verify that one archive entry's real bytes match the manifest's declared size and SHA-256.
///
/// Streams the entry through a 64 KiB buffer so a large resource never needs to be held in memory;
/// `hex_encode` is the same digest encoder used by the archive writer. Any mismatch returns
/// `InvalidExport`, which the caller treats as a whole-package rejection before any write.
fn verify_entry<R: Read>(
    reader: R,
    expected_bytes: u64,
    expected_sha256: &str,
    name: &str,
) -> Result<(), BackupError> {
    let mut hasher = <sha2::Sha256 as Digest>::new();
    let mut size = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    let mut reader = reader;
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        Digest::update(&mut hasher, &buffer[..count]);
    }
    if size != expected_bytes {
        return Err(BackupError::InvalidExport(format!(
            "entry '{name}' has {size} bytes, manifest declares {expected_bytes}"
        )));
    }
    let actual = hex_encode(Digest::finalize(hasher));
    if actual != expected_sha256 {
        return Err(BackupError::InvalidExport(format!(
            "entry '{name}' sha256 mismatch: got {actual}, manifest declares {expected_sha256}"
        )));
    }
    Ok(())
}

/// Restore a Rune-native byte archive into the caller-supplied **preview** `data_root`.
///
/// # Safety and write boundary
///
/// 1. The archive is re-validated with [`preview_backup_zip`] first (fail-closed), then opened
///    read-only. Every entry's real bytes are hashed and compared to the manifest before **any**
///    write: a corrupt or tampered archive is rejected with zero writes.
/// 2. Resource bytes are published to `data_root/resources/<safe entry name>` via a temp file and
///    `fs::rename`. Only names admitted by [`parse_manifest`] are ever used, so no entry can escape
///    the data root. Resources are removed again if a later step fails.
/// 3. Rows are written to `data_root`'s own `WriteStore` through its public `capture` / `add_tag`
///    API. This is **non-atomic and row-by-row**: each call opens its own transaction and there is
///    no whole-batch rollback. A failed row is counted in [`RestoreReport::failed`]; rows already
///    written are not undone, and their published resources are cleaned up.
/// 4. The `data_root` must be a preview root chosen by the caller (ADR-06): this function never
///    opens or guesses the released library's database or data directory.
///
/// # Honest limitations
///
/// No CLI/GUI entry, no interoperability with the released app's `.clipbackup`, no quota, no
/// fingerprint/TOCTOU protocol, and no image/file row write-back — the public `WriteStore` API can
/// only store text/link rows, so image/file rows are counted as [`RestoreReport::skipped`] while
/// their bytes are still published. Dedup follows `capture`: a row already present (live or
/// soft-deleted) is skipped, never revived or overwritten.
pub fn restore_backup_zip(path: &Path, data_root: &Path) -> Result<RestoreReport, BackupError> {
    // Fail-closed gate: manifest shape, entry-name safety and digest *format* must be sane before
    // any byte is read or written. This returns the validated view used for the verify pass.
    let preview = preview_backup_zip(path)?;

    // Read-only archive handle. `ZipArchive::new` never writes to `path`.
    let mut archive = zip::ZipArchive::new(fs::File::open(path)?)?;

    // Pass 1 — verify every declared entry (resource bytes + records.jsonl) against the manifest.
    // Nothing has been written at this point; any mismatch is a whole-package rejection.
    for entry in &preview.entries {
        let reader = archive.by_name(&entry.name)?;
        verify_entry(reader, entry.bytes, &entry.sha256, &entry.name)?;
    }

    // Pass 2 — publish resource bytes into the preview data root via temp + rename. Track every
    // published path so a later failure can remove all of them (best-effort cleanup).
    let resources_root = data_root.join(RESOURCE_PREFIX.trim_end_matches('/'));
    fs::create_dir_all(&resources_root)?;
    let mut published: Vec<PathBuf> = Vec::new();
    let publish_result = (|| -> Result<(), BackupError> {
        for entry in preview
            .entries
            .iter()
            .filter(|entry| entry.name.starts_with(RESOURCE_PREFIX))
        {
            // `admit_manifest_entry` in `parse_manifest` already proved this is exactly
            // `resources/<file>` with no traversal; re-derive the leaf defensively.
            let leaf = entry.name.rsplit('/').next().unwrap_or("");
            let target = resources_root.join(leaf);
            let temporary = resources_root.join(format!(
                "{}.tmp-{}-{}",
                leaf,
                std::process::id(),
                NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
            ));
            let copy_result = (|| -> Result<(), BackupError> {
                let mut source = archive.by_name(&entry.name)?;
                let mut file = fs::File::create(&temporary)?;
                std::io::copy(&mut source, &mut file)?;
                if target.exists() {
                    fs::remove_file(&target)?;
                }
                fs::rename(&temporary, &target)?;
                Ok(())
            })();
            if let Err(error) = copy_result {
                let _ = fs::remove_file(&temporary);
                return Err(error);
            }
            published.push(target);
        }
        Ok(())
    })();
    if let Err(error) = publish_result {
        for path in &published {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }

    // Pass 3 — parse records.jsonl and write text/link rows through the public WriteStore API.
    let mut records = Vec::new();
    archive.by_name(RECORDS_ENTRY)?.read_to_end(&mut records)?;
    let lines: Vec<&[u8]> = records
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .collect();
    if lines.len() != preview.item_count {
        for path in &published {
            let _ = fs::remove_file(path);
        }
        return Err(BackupError::InvalidExport(format!(
            "records.jsonl has {} lines, manifest declares {} items",
            lines.len(),
            preview.item_count
        )));
    }

    let store = match crate::history_write::WriteStore::open(data_root) {
        Ok(store) => store,
        Err(error) => {
            for path in &published {
                let _ = fs::remove_file(path);
            }
            return Err(BackupError::Io(format!(
                "cannot open preview store for restore: {error}"
            )));
        }
    };
    // Snapshot all ids already stored (live and soft-deleted) before any capture: `capture`
    // revives a soft-deleted row on a dedup hit, so a pre-existing id must never be touched.
    // Dedup uses the exact `(kind, SHA256(trim(text)))` key that `capture` itself writes.
    let mut known: std::collections::HashSet<String> = store
        .list_live()
        .map_err(|error| BackupError::Io(format!("cannot list preview store: {error}")))?
        .into_iter()
        .collect();
    known.extend(
        store
            .list_deleted()
            .map_err(|error| BackupError::Io(format!("cannot list preview store: {error}")))?,
    );

    let mut report = RestoreReport::default();
    let mut failed = false;
    for line in lines {
        let record: Value = match serde_json::from_slice(line) {
            Ok(record) => record,
            Err(_) => {
                report.skipped += 1;
                continue;
            }
        };
        // Only the public API is available: text/link rows with non-empty text can be written;
        // image/file rows keep their published bytes but have no row-write path in Rune.
        let kind = record.get("kind").and_then(Value::as_str).unwrap_or("");
        let text = record
            .get("text_content")
            .and_then(Value::as_str)
            .unwrap_or("");
        let is_link = kind == "link";
        let writeable = matches!(kind, "text" | "link") && !text.trim().is_empty();
        if record
            .get("deleted")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            report.skipped += 1;
            continue;
        }
        if !writeable {
            report.skipped += 1;
            continue;
        }

        let id = format!(
            "{}-{}",
            kind,
            hex_encode(sha2::Sha256::digest(text.trim().as_bytes()))
        );
        if !known.insert(id.clone()) {
            // Duplicate of a row already present (live or soft-deleted), or of an earlier line in
            // this same archive. Never revive or overwrite an existing row.
            report.skipped += 1;
            continue;
        }

        let source_app = record
            .get("source_app")
            .and_then(Value::as_str)
            .unwrap_or("");
        match store.capture(text, source_app, is_link) {
            Ok(outcome) => {
                let mut tags_ok = true;
                if let Some(tags) = record.get("tags").and_then(Value::as_array) {
                    for tag in tags.iter().filter_map(Value::as_str) {
                        if store.add_tag(&outcome.id, tag).is_err() {
                            tags_ok = false;
                            break;
                        }
                    }
                }
                if tags_ok {
                    report.restored += 1;
                } else {
                    report.failed += 1;
                    failed = true;
                }
            }
            Err(_) => {
                report.failed += 1;
                failed = true;
            }
        }
    }

    if failed {
        // Non-atomic restore: already written rows stay, but their resources are cleaned up so no
        // orphan bytes remain. The report tells the caller exactly how many rows failed.
        for path in &published {
            let _ = fs::remove_file(path);
        }
    }
    Ok(report)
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

    // ---- Stage B: byte archive ----

    use std::sync::atomic::AtomicUsize;

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(tag: &str) -> Self {
            // Stay inside the Cargo target tree: sandboxed test runners may deny writes to the
            // OS temp directory even though an interactive shell can create files there.
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/backup-ut")
                .join(format!(
                    "{tag}-{}-{}",
                    std::process::id(),
                    NEXT_DIR.fetch_add(1, Ordering::Relaxed)
                ));
            fs::create_dir_all(&path).expect("create temp data root");
            // Canonicalize so test-supplied resource paths never carry their own `..`.
            Self(fs::canonicalize(&path).expect("canonicalize temp data root"))
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn export_with(items: Vec<Value>) -> Value {
        json!({
            "version": 1,
            "schema_version": 1,
            "format": "clipboard-rune-preview",
            "items": items,
            "tags": {}
        })
    }

    fn read_entry(archive: &mut zip::ZipArchive<fs::File>, name: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        archive
            .by_name(name)
            .unwrap_or_else(|error| panic!("missing ZIP entry {name}: {error}"))
            .read_to_end(&mut bytes)
            .expect("read ZIP entry");
        bytes
    }

    fn manifest_from(archive: &mut zip::ZipArchive<fs::File>) -> Value {
        serde_json::from_slice(&read_entry(archive, MANIFEST_ENTRY)).expect("parse manifest")
    }

    #[test]
    fn stage_b_round_trip_preserves_bytes_and_rewrites_resource_paths() {
        let root = TempRoot::new("round-trip");
        let image = root.path().join("pic.png");
        let payload = b"\x89PNG\r\n\x1a\nrune-stage-b-bytes";
        fs::write(&image, payload).unwrap();
        let export = export_with(vec![json!({
            "id": "img-1",
            "kind": "image",
            "resource_path": image.to_string_lossy(),
            "preview_path": "C:/released/preview.png",
            "icon_path": "C:/released/icon.png",
            "metadata_json": "{}"
        })]);

        let zip_path = create_backup_zip(&export, root.path()).unwrap();
        assert_eq!(zip_path, root.path().join(BACKUP_ZIP_NAME));

        let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().unwrap().to_string())
            .collect();
        assert!(names.contains(&MANIFEST_ENTRY.to_owned()));
        assert!(names.contains(&RECORDS_ENTRY.to_owned()));

        let resource_names: Vec<&String> = names
            .iter()
            .filter(|name| name.starts_with(RESOURCE_PREFIX))
            .collect();
        assert_eq!(resource_names.len(), 1);
        let entry_name = resource_names[0].clone();
        assert!(!entry_name.contains("pic.png"));
        assert!(!entry_name.contains(&root.path().to_string_lossy().into_owned()));
        assert_eq!(read_entry(&mut archive, &entry_name), payload.to_vec());

        let records = read_entry(&mut archive, RECORDS_ENTRY);
        let record: Value = serde_json::from_slice(&records).unwrap();
        assert_eq!(record["resource_path"], json!(entry_name));
        assert_eq!(record["preview_path"], Value::Null);
        assert_eq!(record["icon_path"], Value::Null);
    }

    #[test]
    fn stage_b_missing_resource_keeps_the_record_without_bytes() {
        let root = TempRoot::new("missing");
        let missing = root.path().join("gone.png");
        let export = export_with(vec![json!({
            "id": "gone",
            "kind": "image",
            "resource_path": missing.to_string_lossy(),
            "metadata_json": "{}"
        })]);

        let zip_path = create_backup_zip(&export, root.path()).unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(zip_path).unwrap()).unwrap();
        let has_resource = (0..archive.len()).any(|index| {
            archive
                .by_index(index)
                .unwrap()
                .name()
                .unwrap()
                .starts_with(RESOURCE_PREFIX)
        });
        assert!(!has_resource);
        let records = read_entry(&mut archive, RECORDS_ENTRY);
        assert_eq!(records.iter().filter(|byte| **byte == b'\n').count(), 1);
        let record: Value = serde_json::from_slice(&records).unwrap();
        assert_eq!(record["resource_path"], Value::Null);
        let manifest = manifest_from(&mut archive);
        assert_eq!(manifest["item_count"], json!(1));
        assert_eq!(manifest["resource_count"], json!(0));
    }

    #[test]
    fn stage_b_parent_dir_and_outside_root_paths_are_rejected() {
        let root = TempRoot::new("traversal");
        let sibling = root.path().parent().unwrap().join(format!(
            "rune-backup-outside-{}.txt",
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&sibling, b"secret").unwrap();

        for path in [
            format!("../{}", sibling.file_name().unwrap().to_string_lossy()),
            sibling.to_string_lossy().into_owned(),
        ] {
            let export = export_with(vec![json!({
                "id": "bad",
                "kind": "image",
                "resource_path": path,
                "metadata_json": "{}"
            })]);
            let error = create_backup_zip(&export, root.path()).unwrap_err();
            assert!(
                matches!(error, BackupError::UnsafeResourcePath(_)),
                "{error}"
            );
            assert!(!root.path().join(BACKUP_ZIP_NAME).exists());
        }
        fs::remove_file(&sibling).unwrap();
    }

    #[test]
    fn stage_b_symlinks_and_non_regular_sources_are_excluded() {
        let root = TempRoot::new("symlink");
        let canonical_root = fs::canonicalize(root.path()).unwrap();
        let inside = canonical_root.join("real.txt");

        // The admission gate is probed with explicit states: real symlink creation needs admin
        // rights on Windows, but the decision that drops symlinks is identical either way.
        assert_eq!(
            admit_source(
                Path::new("real.txt"),
                Some(&inside),
                &canonical_root,
                SourceState::Symlink
            ),
            Admission::Skip
        );
        assert_eq!(
            admit_source(
                Path::new("real.txt"),
                Some(&inside),
                &canonical_root,
                SourceState::Directory
            ),
            Admission::Skip
        );
        assert_eq!(
            admit_source(
                Path::new("real.txt"),
                Some(&inside),
                &canonical_root,
                SourceState::RegularFile
            ),
            Admission::Archive
        );
        assert!(matches!(
            admit_source(
                Path::new("../real.txt"),
                Some(&inside),
                &canonical_root,
                SourceState::RegularFile
            ),
            Admission::Reject(_)
        ));
        let outside = canonical_root.parent().unwrap().join("outside.txt");
        assert!(matches!(
            admit_source(
                Path::new("outside.txt"),
                Some(&outside),
                &canonical_root,
                SourceState::RegularFile
            ),
            Admission::Reject(_)
        ));

        // End-to-end: a directory is a non-regular source, so it contributes no bytes.
        let directory = root.path().join("a-directory");
        fs::create_dir(&directory).unwrap();
        let export = export_with(vec![json!({
            "id": "dir",
            "kind": "file",
            "resource_path": directory.to_string_lossy(),
            "metadata_json": "{}"
        })]);
        let zip_path = create_backup_zip(&export, root.path()).unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(zip_path).unwrap()).unwrap();
        assert!(!(0..archive.len()).any(|index| {
            archive
                .by_index(index)
                .unwrap()
                .name()
                .unwrap()
                .starts_with(RESOURCE_PREFIX)
        }));
    }

    #[test]
    fn stage_b_manifest_sha256_and_size_match_extracted_bytes() {
        let root = TempRoot::new("sha256");
        let image = root.path().join("a.png");
        let pdf = root.path().join("b.pdf");
        fs::write(&image, b"first resource payload").unwrap();
        fs::write(&pdf, b"second resource payload").unwrap();
        let export = export_with(vec![
            json!({
                "id": "img",
                "kind": "image",
                "resource_path": image.to_string_lossy(),
                "metadata_json": json!({"files":[
                    {"name": "b.pdf", "extension": "pdf", "storagePath": pdf.to_string_lossy()}
                ]}).to_string()
            }),
            json!({"id": "txt", "kind": "text", "text_content": "hello"}),
        ]);

        let zip_path = create_backup_zip(&export, root.path()).unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(zip_path).unwrap()).unwrap();
        let manifest = manifest_from(&mut archive);
        assert_eq!(manifest["backup_kind"], json!(BACKUP_KIND_BYTES));
        assert_eq!(manifest["item_count"], json!(2));
        assert_eq!(manifest["resource_count"], json!(2));

        let entries = manifest["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 3); // two resources + records.jsonl
        let mut names = std::collections::HashSet::new();
        for entry in entries {
            let name = entry["name"].as_str().unwrap();
            assert!(names.insert(name.to_owned()), "duplicate ZIP entry {name}");
            let bytes = read_entry(&mut archive, name);
            assert_eq!(entry["bytes"], json!(bytes.len() as u64));
            assert_eq!(
                entry["sha256"],
                json!(hex_encode(<sha2::Sha256 as Digest>::digest(&bytes)))
            );
        }
    }

    #[test]
    fn stage_b_malformed_export_is_rejected_before_publishing_an_archive() {
        let root = TempRoot::new("invalid");
        let error = create_backup_zip(&json!({"version": 1}), root.path()).unwrap_err();
        assert!(matches!(error, BackupError::InvalidExport(_)), "{error}");
        assert!(!root.path().join(BACKUP_ZIP_NAME).exists());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    // ---- Stage C: read-only manifest preview ----

    fn stage_c_manifest() -> Value {
        json!({
            "version": BACKUP_ZIP_VERSION,
            "backup_kind": BACKUP_KIND_BYTES,
            "item_count": 1,
            "resource_count": 0,
            "entries": [{
                "name": RECORDS_ENTRY,
                "bytes": 42,
                "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
            }]
        })
    }

    fn write_preview_zip(path: &Path, manifest: &Value) {
        let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
        let encoded = serde_json::to_vec(manifest).unwrap();
        zip.start_file(MANIFEST_ENTRY, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&encoded).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn stage_c_preview_matches_created_archive_manifest() {
        // Read-only preview of a real archive: every declared field must round-trip exactly.
        let root = crate::test_support::scratch("preview-roundtrip");
        let image = root.join("pic.png");
        fs::write(&image, b"preview payload").unwrap();
        let export = export_with(vec![json!({
            "id": "img-1",
            "kind": "image",
            "resource_path": image.to_string_lossy(),
            "metadata_json": "{}"
        })]);
        let zip_path = create_backup_zip(&export, &root).unwrap();

        let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
        let declared = manifest_from(&mut archive);
        drop(archive);

        let preview = preview_backup_zip(&zip_path).unwrap();
        assert_eq!(preview.backup_kind, BACKUP_KIND_BYTES);
        assert_eq!(preview.item_count, 1);
        assert_eq!(preview.resource_count, 1);
        assert_eq!(preview.entries.len(), 2);
        assert_eq!(declared["item_count"], json!(preview.item_count));
        assert_eq!(declared["resource_count"], json!(preview.resource_count));
        let expected: Vec<BackupEntrySummary> = declared["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| BackupEntrySummary {
                name: entry["name"].as_str().unwrap().to_owned(),
                bytes: entry["bytes"].as_u64().unwrap(),
                sha256: entry["sha256"].as_str().unwrap().to_owned(),
            })
            .collect();
        assert_eq!(preview.entries, expected);
        // A preview must not modify the archive on disk.
        assert!(zip_path.exists());
    }

    #[test]
    fn stage_c_preview_rejects_tampered_backup_kind() {
        let root = crate::test_support::scratch("preview-kind");
        let path = root.join("bad-kind.zip");
        let mut manifest = stage_c_manifest();
        manifest["backup_kind"] = json!("full");
        write_preview_zip(&path, &manifest);

        let error = preview_backup_zip(&path).unwrap_err();
        assert!(matches!(error, BackupError::InvalidExport(_)), "{error}");
        assert!(error.to_string().contains("backup_kind"));
    }

    #[test]
    fn stage_c_preview_rejects_traversal_entry_name() {
        let root = crate::test_support::scratch("preview-traversal");
        for bad_name in [
            "../evil.png",
            "/abs/evil.png",
            "resources\\evil.png",
            "C:/evil.png",
        ] {
            let path = root.join(format!(
                "traversal-{}.zip",
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            let manifest = json!({
                "version": BACKUP_ZIP_VERSION,
                "backup_kind": BACKUP_KIND_BYTES,
                "item_count": 1,
                "resource_count": 1,
                "entries": [
                    {"name": RECORDS_ENTRY, "bytes": 0,
                     "sha256": "0000000000000000000000000000000000000000000000000000000000000000"},
                    {"name": bad_name, "bytes": 0,
                     "sha256": "0000000000000000000000000000000000000000000000000000000000000000"}
                ]
            });
            write_preview_zip(&path, &manifest);
            let error = preview_backup_zip(&path).unwrap_err();
            assert!(
                matches!(error, BackupError::InvalidExport(_)),
                "{error} for {bad_name}"
            );
        }
    }

    #[test]
    fn stage_c_preview_rejects_invalid_sha256_format() {
        let root = crate::test_support::scratch("preview-sha256");
        for bad_hash in [
            "not-a-hash",
            "ABCDEF",
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0",
        ] {
            let path = root.join(format!(
                "sha-{}.zip",
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            let mut manifest = stage_c_manifest();
            manifest["entries"][0]["sha256"] = json!(bad_hash);
            write_preview_zip(&path, &manifest);
            let error = preview_backup_zip(&path).unwrap_err();
            assert!(
                matches!(error, BackupError::InvalidExport(_)),
                "{error} for {bad_hash}"
            );
            assert!(error.to_string().contains("sha256"), "{error}");
        }
    }

    #[test]
    fn stage_c_preview_rejects_non_zip_file() {
        let root = crate::test_support::scratch("preview-not-zip");
        let path = root.join("plain.txt");
        fs::write(&path, b"this is not a zip archive").unwrap();
        let error = preview_backup_zip(&path).unwrap_err();
        assert!(matches!(error, BackupError::Zip(_)), "{error}");
    }

    // ---- Stage D: core write restore ----

    /// Rebuild a ZIP in place, applying `mutate` to its manifest while keeping every other entry
    /// byte-identical. Used to simulate a tampered manifest without changing the real bytes.
    fn rebuild_zip_with_manifest(path: &Path, mut mutate: impl FnMut(&mut Value)) {
        let mut archive = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            entries.push((name, bytes));
        }
        drop(archive);

        let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
        for (name, bytes) in entries {
            let payload = if name == MANIFEST_ENTRY {
                let mut manifest: Value = serde_json::from_slice(&bytes).unwrap();
                mutate(&mut manifest);
                serde_json::to_vec(&manifest).unwrap()
            } else {
                bytes
            };
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(&payload).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn stage_d_restore_round_trip_writes_rows_tags_and_resource_bytes() {
        let source = TempRoot::new("restore-source");
        let image = source.path().join("pic.png");
        let payload = b"\x89PNG\r\n\x1a\nstage-d-restore-bytes";
        fs::write(&image, payload).unwrap();
        let export = json!({
            "version": 1,
            "schema_version": 1,
            "format": "clipboard-rune-preview",
            "items": [
                {"id": "img-1", "kind": "image", "resource_path": image.to_string_lossy(), "metadata_json": "{}"},
                {"id": "txt-1", "kind": "text", "text_content": "  hello restore  ", "source_app": "test", "metadata_json": "{}"}
            ],
            "tags": {"txt-1": ["work", "rune"]}
        });
        let zip_path = create_backup_zip(&export, source.path()).unwrap();

        let target = TempRoot::new("restore-target");
        let report = restore_backup_zip(&zip_path, target.path()).unwrap();
        assert_eq!(report.restored, 1, "{report:?}");
        assert_eq!(report.skipped, 1, "{report:?}"); // image rows have no public write API
        assert_eq!(report.failed, 0, "{report:?}");

        let store = crate::history_write::WriteStore::open(target.path()).unwrap();
        let exported = store.export_all().unwrap();
        let items = exported["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["text_content"], json!("hello restore")); // capture trims
        let id = items[0]["id"].as_str().unwrap();
        assert_eq!(exported["tags"][id], json!(["rune", "work"])); // export_all orders tags

        let resources_dir = target.path().join("resources");
        let published: Vec<PathBuf> = fs::read_dir(&resources_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(published.len(), 1);
        assert_eq!(fs::read(&published[0]).unwrap(), payload.to_vec());
    }

    #[test]
    fn stage_d_restore_rejects_tampered_sha256_with_zero_writes() {
        let source = TempRoot::new("restore-tamper-src");
        let image = source.path().join("a.png");
        fs::write(&image, b"original bytes").unwrap();
        let export = export_with(vec![
            json!({
                "id": "img",
                "kind": "image",
                "resource_path": image.to_string_lossy(),
                "metadata_json": "{}"
            }),
            json!({"id": "txt", "kind": "text", "text_content": "hello", "metadata_json": "{}"}),
        ]);
        let zip_path = create_backup_zip(&export, source.path()).unwrap();
        rebuild_zip_with_manifest(&zip_path, |manifest| {
            for entry in manifest["entries"].as_array_mut().unwrap().iter_mut() {
                if entry["name"].as_str().unwrap().starts_with(RESOURCE_PREFIX) {
                    entry["sha256"] =
                        json!("1111111111111111111111111111111111111111111111111111111111111111");
                    break;
                }
            }
        });

        let target = TempRoot::new("restore-tamper-target");
        let error = restore_backup_zip(&zip_path, target.path()).unwrap_err();
        assert!(matches!(error, BackupError::InvalidExport(_)), "{error}");
        assert!(error.to_string().contains("sha256"), "{error}");
        assert!(!target.path().join("resources").exists());
        assert!(!target.path().join("storage").exists());
    }

    #[test]
    fn stage_d_restore_rejects_traversal_entry_with_zero_writes() {
        let root = crate::test_support::scratch("restore-traversal");
        let path = root.join("evil.zip");
        let hash = "0000000000000000000000000000000000000000000000000000000000000000";
        let manifest = json!({
            "version": BACKUP_ZIP_VERSION,
            "backup_kind": BACKUP_KIND_BYTES,
            "item_count": 1,
            "resource_count": 1,
            "entries": [
                {"name": RECORDS_ENTRY, "bytes": 0, "sha256": hash},
                {"name": "../evil.png", "bytes": 0, "sha256": hash}
            ]
        });
        write_preview_zip(&path, &manifest);

        let target = TempRoot::new("restore-traversal-target");
        let error = restore_backup_zip(&path, target.path()).unwrap_err();
        assert!(matches!(error, BackupError::InvalidExport(_)), "{error}");
        assert!(!target.path().join("resources").exists());
        assert!(!target.path().join("storage").exists());
    }

    #[test]
    fn stage_d_restore_without_resources_keeps_row_and_succeeds() {
        let source = TempRoot::new("restore-missing-src");
        let missing = source.path().join("gone.png");
        let export = export_with(vec![
            json!({
                "id": "gone",
                "kind": "image",
                "resource_path": missing.to_string_lossy(),
                "metadata_json": "{}"
            }),
            json!({"id": "txt", "kind": "text", "text_content": "still here", "metadata_json": "{}"}),
        ]);
        let zip_path = create_backup_zip(&export, source.path()).unwrap();

        let target = TempRoot::new("restore-missing-target");
        let report = restore_backup_zip(&zip_path, target.path()).unwrap();
        assert_eq!(report.restored, 1, "{report:?}");
        assert_eq!(report.skipped, 1, "{report:?}");
        assert_eq!(report.failed, 0, "{report:?}");

        let resources_dir = target.path().join("resources");
        assert_eq!(fs::read_dir(&resources_dir).unwrap().count(), 0);
        let store = crate::history_write::WriteStore::open(target.path()).unwrap();
        let exported = store.export_all().unwrap();
        assert_eq!(exported["items"].as_array().unwrap().len(), 1);
        assert_eq!(exported["items"][0]["text_content"], json!("still here"));
    }
}
