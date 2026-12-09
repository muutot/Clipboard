//! Archive/restore family: byte-archive creation (stage B) and verified restore (stage D).
//!
//! Split out of `backup.rs` by a pure structural refactor; every function body is byte-for-byte
//! identical to the original. Shared items (`BackupError`, the ZIP/entry constants and
//! `NEXT_TEMP_ID`) stay in the parent module and are imported through `super::`; the manifest
//! facts used here come from [`super::manifest`].

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Cursor, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::Ordering,
};

use serde_json::{Value, json};
use sha2::Digest;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::manifest::{create_metadata_snapshot, preview_backup_zip, validate_metadata_snapshot};
use super::{
    BACKUP_KIND_BYTES, BACKUP_ZIP_NAME, BACKUP_ZIP_VERSION, BackupError, ITEMS_KEY, MANIFEST_ENTRY,
    NEXT_TEMP_ID, RECORDS_ENTRY, RESOURCE_PREFIX, TAGS_KEY,
};

use crate::file_entries::parse_file_entries;

/// On-disk state of one candidate resource, separated from I/O so the fail-closed admission
/// policy is testable without elevated privileges (creating a real Windows symlink needs admin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SourceState {
    Missing,
    Symlink,
    Directory,
    RegularFile,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Admission {
    Archive,
    Skip,
    Reject(&'static str),
}

/// Decide whether a candidate may contribute bytes. `..` and canonical paths outside `root` are
/// rejected outright; anything that is not a regular file is skipped (record kept, bytes dropped)
/// to mirror the released app's `sanitize_archivable_media`.
pub(super) fn admit_source(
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

pub(super) fn hex_encode(bytes: impl AsRef<[u8]>) -> String {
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
///    the data root. On a later failure only files **created by this restore** are removed; a
///    pre-existing file that was overwritten is left in place (its original bytes are not deleted).
/// 3. Rows are written to `data_root`'s own `WriteStore` through its public `capture` / `add_tag`
///    API, with `set_favorite` / `rename_title` restoring the favorite flag and custom title that
///    `capture` does not carry. This is **non-atomic and row-by-row**: each call opens its own
///    transaction and there is no whole-batch rollback. A failed row is counted in
///    [`RestoreReport::failed`]; rows already written are not undone, and their newly published
///    resources are cleaned up.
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
            // Remember whether this leaf already existed before we touch it. Cleanup on a later
            // failure must only remove files *created by this restore*: deleting a pre-existing
            // file would destroy the user's original bytes after we overwrote them.
            let target_existed = target.exists();
            let copy_result = (|| -> Result<(), BackupError> {
                let mut source = archive.by_name(&entry.name)?;
                let mut file = fs::File::create(&temporary)?;
                std::io::copy(&mut source, &mut file)?;
                if target_existed {
                    fs::remove_file(&target)?;
                }
                fs::rename(&temporary, &target)?;
                Ok(())
            })();
            if let Err(error) = copy_result {
                let _ = fs::remove_file(&temporary);
                return Err(error);
            }
            if !target_existed {
                published.push(target);
            }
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
                let mut fields_ok = true;
                // `export.rs` carries `is_favorite` and `title`, but `capture` hardcodes
                // is_favorite=0 and derives the title from the first 80 body chars. Restore both
                // through the same public APIs the import/rename paths use, so a backup round-trip
                // does not silently drop a favorite or a user-defined title.
                let is_favorite = record
                    .get("is_favorite")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if is_favorite && store.set_favorite(&outcome.id, true).is_err() {
                    fields_ok = false;
                }
                if let Some(title) = record.get("title").and_then(Value::as_str) {
                    let auto_title: String = text.trim().chars().take(80).collect();
                    // Only a title that differs from the auto-derived one is a real custom title;
                    // calling rename_title on the auto title would mark it as user-defined.
                    if !title.is_empty()
                        && title != auto_title
                        && store.rename_title(&outcome.id, title).is_err()
                    {
                        fields_ok = false;
                    }
                }
                if fields_ok && let Some(tags) = record.get("tags").and_then(Value::as_array) {
                    for tag in tags.iter().filter_map(Value::as_str) {
                        if store.add_tag(&outcome.id, tag).is_err() {
                            fields_ok = false;
                            break;
                        }
                    }
                }
                if fields_ok {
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
        // Non-atomic restore: already written rows stay. Only resources newly created by this
        // restore are removed, so no orphan bytes remain — a pre-existing file that was
        // overwritten is never deleted (its original bytes must not be destroyed).
        for path in &published {
            let _ = fs::remove_file(path);
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch;
    use serde_json::json;

    #[test]
    fn restore_failure_keeps_preexisting_resource_file() {
        // A row failure (blank tag -> add_tag Invalid) triggers cleanup. A resource file that
        // already existed in the target before restore may be overwritten, but must never be
        // deleted by that cleanup: deleting it destroys bytes the user already had.
        let source = scratch("restore-keep-existing-src");
        let image = source.join("pic.png");
        let archived = b"ARCHIVE-BYTES";
        fs::write(&image, archived).unwrap();
        let export = json!({
            "version": 1,
            "schema_version": 1,
            "format": "clipboard-rune-preview",
            "items": [
                {"id": "keep-existing", "kind": "image",
                 "resource_path": image.to_string_lossy(), "metadata_json": "{}"},
                {"id": "failing", "kind": "text", "text_content": "fails on tag",
                 "source_app": "test", "metadata_json": "{}"}
            ],
            "tags": {"failing": [""]}, // blank tag -> add_tag returns Invalid -> row failure
        });
        let zip_path = create_backup_zip(&export, &source).unwrap();

        let target = scratch("restore-keep-existing-target");
        let resources = target.join("resources");
        fs::create_dir_all(&resources).unwrap();
        let preexisting = resources.join("keep-existing.png");
        fs::write(&preexisting, b"USER-ORIGINAL-BYTES").unwrap();

        let report = restore_backup_zip(&zip_path, &target).unwrap();
        assert_eq!(report.failed, 1, "{report:?}");
        assert_eq!(report.restored, 0, "{report:?}");
        assert!(
            preexisting.exists(),
            "a pre-existing resource file must survive a failed restore"
        );
        // It was overwritten by the archive bytes, but crucially not removed by cleanup.
        assert_eq!(fs::read(&preexisting).unwrap(), archived.to_vec());
    }

    #[test]
    fn restore_preserves_favorite_and_custom_title() {
        // export.rs writes `is_favorite` and `title` into records.jsonl, but `capture` hardcodes
        // is_favorite=0 and derives the title from the body. Restore must call the public
        // set_favorite / rename_title APIs so a backup round-trip is lossless for these fields.
        let source = scratch("restore-fields-src");
        let export = json!({
            "version": 1,
            "schema_version": 1,
            "format": "clipboard-rune-preview",
            "items": [
                {"id": "fav", "kind": "text", "text_content": "favorite body",
                 "title": "My Custom Title", "is_favorite": true,
                 "source_app": "test", "metadata_json": "{}"},
                {"id": "plain", "kind": "text", "text_content": "plain body",
                 "source_app": "test", "metadata_json": "{}"}
            ],
            "tags": {}
        });
        let zip_path = create_backup_zip(&export, &source).unwrap();

        let target = scratch("restore-fields-target");
        let report = restore_backup_zip(&zip_path, &target).unwrap();
        assert_eq!(report.restored, 2, "{report:?}");
        assert_eq!(report.failed, 0, "{report:?}");

        let store = crate::history_write::WriteStore::open(&target).unwrap();
        let exported = store.export_all().unwrap();
        let items = exported["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let fav = items
            .iter()
            .find(|item| item["text_content"] == json!("favorite body"))
            .expect("favorite row restored");
        assert_eq!(fav["is_favorite"], json!(true), "favorite flag preserved");
        assert_eq!(
            fav["title"],
            json!("My Custom Title"),
            "custom title preserved"
        );
        // rename_title also marks the title as user-defined so a later capture keeps it.
        let metadata: Value = serde_json::from_str(fav["metadata_json"].as_str().unwrap()).unwrap();
        assert_eq!(metadata["customTitle"], json!(1));
    }
}
