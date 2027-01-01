//! Portable active-history bundles plus a bounded preference/OCR subset.
//! Credentials, privacy rules, custom CSS, recycle bin and derived previews are excluded.
use super::{ImportSummary, stream::atomic_output};
use crate::background_operations::OperationPhase;
use crate::config::{AutoTagRule, ConfigStore, SavedSearch};
use crate::{
    domain::{ClipboardItem, ClipboardKind},
    storage::{ClipboardRepository, Database, StorageError, StoragePaths},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

mod codec;
mod encrypted;
mod metadata;
mod schedule;
pub(crate) use schedule::{auto_backup_file_name, prune_auto_backups};

type Progress<'a> = &'a mut dyn FnMut(OperationPhase, u64, Option<u64>) -> Result<(), String>;

const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
const MAX_RECORDS: u64 = 512 * 1024 * 1024;
const MAX_RESOURCE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL: u64 = 16 * 1024 * 1024 * 1024;
const MAX_LINE: u64 = 32 * 1024 * 1024;
const MAX_ITEMS: usize = 100_000;
const SCRATCH_MARKER: &str = ".clipboard-backup-scratch";
const SCRATCH_MARKER_CONTENT: &[u8] = b"clipboard-backup-scratch-v1\n";
const STALE_SCRATCH_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    version: u32,
    item_count: usize,
    entries: Vec<Entry>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    name: String,
    bytes: u64,
    sha256: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPreview {
    pub fingerprint: String,
    pub item_count: usize,
    pub duplicate_count: usize,
    pub resource_count: usize,
    pub resource_bytes: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupFormat {
    Zip,
    Encrypted,
}

/// Portable preference subset carried by backups: auto-tag rules and saved
/// searches. Capture this snapshot while holding the config lock, then release
/// it before touching the database.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackupPreferences {
    pub auto_tag_rules: Vec<AutoTagRule>,
    pub saved_searches: Vec<SavedSearch>,
}

impl BackupPreferences {
    pub fn capture(config: &ConfigStore) -> Self {
        Self {
            auto_tag_rules: config.auto_tag_rules().to_vec(),
            saved_searches: config.general_settings().saved_searches(),
        }
    }
}

/// Result of a restore after the database transaction has committed.
#[derive(Debug)]
pub struct RestoreOutcome {
    pub summary: ImportSummary,
    pub preferences: BackupPreferences,
    pub restored_ocr_count: u64,
    pub restored_tag_color_count: u64,
}

/// Each scratch directory is created exclusively and only its owner removes it.
struct Scratch(PathBuf);
impl Scratch {
    fn at(parent: &Path) -> Result<Self, String> {
        fs::create_dir_all(parent).map_err(err)?;
        let path = parent.join(format!("clipboard-backup-{}", uuid::Uuid::new_v4()));
        crate::platform::private_directory::create_private_directory(&path).map_err(err)?;
        if let Err(error) = fs::write(path.join(SCRATCH_MARKER), SCRATCH_MARKER_CONTENT) {
            let _ = fs::remove_dir_all(&path);
            return Err(err(error));
        }
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub fn cleanup_stale_backup_scratch() -> Vec<String> {
    cleanup_stale_backup_scratch_in(&std::env::temp_dir(), STALE_SCRATCH_AGE)
}
fn cleanup_stale_backup_scratch_in(parent: &Path, max_age: Duration) -> Vec<String> {
    let mut errors = Vec::new();
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return errors,
        Err(error) => {
            errors.push(format!(
                "failed to inspect backup scratch directory: {error}"
            ));
            return errors;
        }
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with("clipboard-backup-") {
            continue;
        }
        // DirEntry::file_type does not follow symlinks.
        if !entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_dir() {
            continue;
        }
        let Some(age) = metadata
            .modified()
            .ok()
            .and_then(|modified| modified.elapsed().ok())
        else {
            continue;
        };
        if age < max_age {
            continue;
        }
        let marker = path.join(SCRATCH_MARKER);
        let Ok(marker_metadata) = fs::symlink_metadata(&marker) else {
            continue;
        };
        if !marker_metadata.is_file() {
            continue;
        }
        if fs::read(&marker).ok().as_deref() != Some(SCRATCH_MARKER_CONTENT) {
            continue;
        }
        if let Err(error) = fs::remove_dir_all(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            errors.push(format!(
                "failed to remove stale backup scratch {name}: {error}"
            ));
        }
    }
    errors
}
fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}
fn invalid(error: String) -> StorageError {
    StorageError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

/// Hash exactly the bytes read/written, with a hard expanded-size ceiling.
fn transfer(
    mut reader: impl Read,
    mut writer: impl Write,
    limit: u64,
    progress: Progress<'_>,
) -> Result<(u64, String), String> {
    let mut hash = Sha256::new();
    let mut size = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        progress(OperationPhase::Transferring, size, None)?;
        let count = reader.read(&mut buffer).map_err(err)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        if size > limit {
            return Err("backup entry exceeds its size limit".into());
        }
        writer.write_all(&buffer[..count]).map_err(err)?;
        hash.update(&buffer[..count]);
    }
    Ok((size, hex::encode(hash.finalize())))
}

fn is_regular_file(path: &str) -> bool {
    !path.trim().is_empty()
        && std::fs::metadata(path)
            .map(|metadata| metadata.is_file())
            .unwrap_or(false)
}

fn file_resource_source(file: &serde_json::Value) -> Option<&str> {
    file["storagePath"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| file["path"].as_str().filter(|s| !s.is_empty()))
        .or_else(|| file["originalPath"].as_str())
}

/// Drop only path references that cannot be archived as regular files while
/// preserving the record's tags and other metadata. A directory-valued file
/// capture and an imported media placeholder are valid history rows; they must
/// not make the whole backup fail.
fn sanitize_archivable_media(item: &mut ClipboardItem) {
    if !matches!(item.kind, ClipboardKind::Image | ClipboardKind::File) {
        return;
    }
    if item
        .resource_path
        .as_deref()
        .is_none_or(|path| !is_regular_file(path))
    {
        item.resource_path = None;
    }
    item.preview_path = None;
    item.icon_path = None;
    if item.kind == ClipboardKind::File
        && let Some(text) = &item.text_content
    {
        match serde_json::from_str::<Vec<String>>(text) {
            Ok(paths) => {
                let kept = paths
                    .into_iter()
                    .filter(|path| is_regular_file(path))
                    .collect::<Vec<_>>();
                item.text_content =
                    (!kept.is_empty()).then(|| serde_json::to_string(&kept).unwrap_or_default());
            }
            Err(_) => item.text_content = None,
        }
    }
    let Some(raw) = item.metadata_json.as_deref() else {
        return;
    };
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(raw) else {
        item.metadata_json = None;
        return;
    };
    let Some(object) = value.as_object_mut() else {
        item.metadata_json = None;
        return;
    };
    for key in ["resourcePath", "storagePath", "originalPath"] {
        if object
            .get(key)
            .and_then(|value| value.as_str())
            .is_some_and(|path| !is_regular_file(path))
        {
            object.remove(key);
        }
    }
    object.remove("previewPath");
    object.remove("iconPath");
    if let Some(files) = object
        .get_mut("files")
        .and_then(|value| value.as_array_mut())
    {
        // Match remapping's source priority. A surviving original cannot make
        // an unavailable captured body archivable, nor prove its old bytes.
        files.retain(|file| file_resource_source(file).is_some_and(is_regular_file));
        if files.is_empty() {
            object.remove("files");
        }
    }
    item.metadata_json = Some(value.to_string());
}

/// Rewrite only known resource fields. Foreign paths are never retained during restore.
fn remap_item(
    item: &mut ClipboardItem,
    map: &mut impl FnMut(&str) -> Result<String, String>,
) -> Result<(), String> {
    if let Some(path) = item.resource_path.as_mut() {
        *path = map(path)?;
    }
    item.preview_path = None;
    item.icon_path = None;
    if let Some(raw) = &item.metadata_json {
        let mut value: serde_json::Value = serde_json::from_str(raw).map_err(err)?;
        if let Some(object) = value.as_object_mut() {
            for key in ["resourcePath", "storagePath"] {
                if let Some(path) = object
                    .get(key)
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    let mapped = map(path)?;
                    object.insert(key.into(), mapped.into());
                }
            }
            object.remove("previewPath");
            object.remove("iconPath");
            if object.contains_key("originalPath") {
                object.insert("originalPath".into(), item.resource_path.clone().into());
            }
            if let Some(files) = object.get_mut("files").and_then(|v| v.as_array_mut()) {
                for file in files {
                    let source =
                        file_resource_source(file).ok_or("file entry has no resource path")?;
                    let path = map(source)?;
                    file["storagePath"] = path.clone().into();
                    file["originalPath"] = path.into();
                    file["copied"] = true.into();
                    if let Some(object) = file.as_object_mut() {
                        object.remove("path");
                    }
                }
            }
        }
        item.metadata_json = Some(value.to_string());
    }
    if item.kind == ClipboardKind::File
        && let Some(text) = &item.text_content
    {
        let paths: Vec<String> = serde_json::from_str(text).map_err(err)?;
        item.text_content = Some(
            serde_json::to_string(
                &paths
                    .iter()
                    .map(|path| map(path))
                    .collect::<Result<Vec<_>, _>>()?,
            )
            .map_err(err)?,
        );
    }
    Ok(())
}

#[cfg(test)]
pub fn create(database: &Database, target: &Path) -> Result<u64, String> {
    create_with_progress(database, target, &mut |_, _, _| Ok(()))
}
#[cfg(test)]
pub fn create_with_progress(
    database: &Database,
    target: &Path,
    progress: Progress<'_>,
) -> Result<u64, String> {
    create_zip_with_progress(database, None, target, progress)
}
fn create_zip_with_progress(
    database: &Database,
    preferences: Option<&BackupPreferences>,
    target: &Path,
    progress: Progress<'_>,
) -> Result<u64, String> {
    progress(OperationPhase::Creating, 0, None)?;
    let scratch = Scratch::at(&std::env::temp_dir())?;
    atomic_output(target, |output| {
        let mut zip = ZipWriter::new(output);
        let mut records = File::create(scratch.0.join("records.jsonl")).map_err(err)?;
        let mut paths: HashMap<String, String> = HashMap::new();
        let mut manifest = Manifest {
            version: 1,
            item_count: 0,
            entries: Vec::new(),
        };
        let mut total = 0;
        let mut record_bytes = 0;
        database
            .visit_active_items(|mut item| {
                progress(OperationPhase::Creating, manifest.item_count as u64, None)
                    .map_err(invalid)?;
                Database::validate_restore_items(std::slice::from_ref(&item))?;
                sanitize_archivable_media(&mut item);
                remap_item(&mut item, &mut |path| {
                    if let Some(name) = paths.get(path) {
                        return Ok(name.clone());
                    }
                    let source = File::open(path)
                        .map_err(|e| format!("missing or unreadable resource {path}: {e}"))?;
                    if !source.metadata().map_err(err)?.is_file() {
                        return Err("resource is not a regular file".into());
                    }
                    // Names contain no source path and only a safe extension.
                    let ext = Path::new(path)
                        .extension()
                        .and_then(|x| x.to_str())
                        .unwrap_or("bin")
                        .chars()
                        .filter(char::is_ascii_alphanumeric)
                        .take(16)
                        .collect::<String>();
                    let name = format!(
                        "resources/{}.{}",
                        manifest.entries.len(),
                        if ext.is_empty() { "bin" } else { &ext }
                    );
                    zip.start_file(
                        &name,
                        SimpleFileOptions::default()
                            .compression_method(zip::CompressionMethod::Stored),
                    )
                    .map_err(err)?;
                    let (bytes, sha256) = transfer(source, &mut zip, MAX_RESOURCE, progress)?;
                    total += bytes;
                    if total > MAX_TOTAL {
                        return Err("backup resources exceed 16 GiB".into());
                    }
                    manifest.entries.push(Entry {
                        name: name.clone(),
                        bytes,
                        sha256,
                    });
                    paths.insert(path.into(), name.clone());
                    Ok(name)
                })
                .map_err(invalid)?;
                let line = serde_json::to_vec(&item)?;
                record_bytes += line.len() as u64 + 1;
                if line.len() as u64 >= MAX_LINE
                    || record_bytes > MAX_RECORDS
                    || manifest.item_count >= MAX_ITEMS
                {
                    return Err(invalid("backup record limit exceeded".into()));
                }
                records.write_all(&line)?;
                records.write_all(b"\n")?;
                manifest.item_count += 1;
                Ok(())
            })
            .map_err(err)?;
        drop(records);
        zip.start_file("records.jsonl", SimpleFileOptions::default())
            .map_err(err)?;
        let (bytes, sha256) = transfer(
            File::open(scratch.0.join("records.jsonl")).map_err(err)?,
            &mut zip,
            MAX_RECORDS,
            progress,
        )?;
        manifest.entries.push(Entry {
            name: "records.jsonl".into(),
            bytes,
            sha256,
        });
        let metadata = metadata::collect(
            database,
            preferences
                .map(|value| value.auto_tag_rules.as_slice())
                .unwrap_or(&[]),
            preferences
                .map(|value| value.saved_searches.as_slice())
                .unwrap_or(&[]),
        )?;
        if !metadata.is_empty() {
            let mut metadata_file = File::create(scratch.0.join("metadata.jsonl")).map_err(err)?;
            metadata.visit_lines(|line| {
                if line.len() as u64 >= MAX_LINE
                    || record_bytes + line.len() as u64 + 1 > MAX_RECORDS
                {
                    return Err("backup record limit exceeded".into());
                }
                record_bytes += line.len() as u64 + 1;
                metadata_file.write_all(line).map_err(err)?;
                metadata_file.write_all(b"\n").map_err(err)?;
                Ok(())
            })?;
            drop(metadata_file);
            manifest.version = 2;
            zip.start_file("metadata.jsonl", SimpleFileOptions::default())
                .map_err(err)?;
            let (bytes, sha256) = transfer(
                File::open(scratch.0.join("metadata.jsonl")).map_err(err)?,
                &mut zip,
                MAX_RECORDS,
                progress,
            )?;
            manifest.entries.push(Entry {
                name: "metadata.jsonl".into(),
                bytes,
                sha256,
            });
        }
        let encoded = serde_json::to_vec(&manifest).map_err(err)?;
        if encoded.len() as u64 > MAX_MANIFEST {
            return Err("backup manifest exceeds 16 MiB".into());
        }
        zip.start_file("manifest.json", SimpleFileOptions::default())
            .map_err(err)?;
        zip.write_all(&encoded).map_err(err)?;
        zip.finish().map_err(err)?;
        progress(
            OperationPhase::Creating,
            manifest.item_count as u64,
            Some(manifest.item_count as u64),
        )?;
        Ok(())
    })
}

fn safe_entry(name: &str) -> bool {
    if name == "records.jsonl" || name == "metadata.jsonl" {
        return true;
    }
    name.strip_prefix("resources/").is_some_and(|file| {
        !file.is_empty()
            && !file.starts_with('.')
            && file.len() < 100
            && file.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.')
    })
}

struct Validated {
    scratch: Scratch,
    items: Vec<ClipboardItem>,
    resources: HashMap<String, PathBuf>,
    metadata: metadata::RestoreMetadata,
    preview: BackupPreview,
}
enum ValidationMode {
    Preview,
    Restore,
}
fn validate(
    path: &Path,
    database: &Database,
    mode: ValidationMode,
    progress: Progress<'_>,
) -> Result<Validated, String> {
    progress(OperationPhase::Validating, 0, None)?;
    let scratch = Scratch::at(&std::env::temp_dir())?;
    let mut file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(scratch.0.join("archive.zip"))
        .map_err(err)?;
    let (_, fingerprint) = transfer(
        File::open(path).map_err(err)?,
        &mut file,
        MAX_TOTAL + MAX_RECORDS + MAX_MANIFEST * 2,
        progress,
    )?;
    file.seek(SeekFrom::Start(0)).map_err(err)?;
    let mut zip = ZipArchive::new(file).map_err(err)?;
    if zip.len() > MAX_ITEMS * 10 {
        return Err("too many archive entries".into());
    }
    let mut names = HashSet::new();
    for index in 0..zip.len() {
        progress(
            OperationPhase::Validating,
            index as u64,
            Some(zip.len() as u64),
        )?;
        let entry = zip.by_index(index).map_err(err)?;
        let name = entry.name().map_err(err)?;
        if !names.insert(name.to_string())
            || (name != "manifest.json" && !safe_entry(&name))
            || entry.is_dir()
            || entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err("unsafe or duplicate archive entry".into());
        }
    }
    let mut manifest_bytes = Vec::new();
    transfer(
        zip.by_name("manifest.json").map_err(err)?,
        &mut manifest_bytes,
        MAX_MANIFEST,
        progress,
    )?;
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes).map_err(err)?;
    if !matches!(manifest.version, 1 | 2)
        || manifest.item_count > MAX_ITEMS
        || manifest.entries.len() + 1 != names.len()
    {
        return Err("unsupported or inconsistent backup manifest".into());
    }
    let mut resources = HashMap::new();
    let mut total = 0;
    let mut record_entry_bytes = 0;
    let mut seen = HashSet::new();
    for entry in &manifest.entries {
        if !safe_entry(&entry.name) || !seen.insert(entry.name.clone()) {
            return Err("invalid manifest entry".into());
        }
        let target = scratch.0.join(format!("entry-{}", seen.len()));
        let mut output = File::create(&target).map_err(err)?;
        let is_record_entry = entry.name == "records.jsonl" || entry.name == "metadata.jsonl";
        let limit = if is_record_entry {
            MAX_RECORDS
        } else {
            MAX_RESOURCE
        };
        if entry.bytes > limit {
            return Err("manifest entry exceeds size limit".into());
        }
        let (bytes, hash) = transfer(
            zip.by_name(&entry.name).map_err(err)?,
            &mut output,
            entry.bytes,
            progress,
        )?;
        if hash != entry.sha256 || bytes != entry.bytes {
            return Err(format!("checksum mismatch: {}", entry.name));
        }
        if is_record_entry {
            record_entry_bytes += bytes;
            if record_entry_bytes > MAX_RECORDS {
                return Err("backup record limit exceeded".into());
            }
        }
        total += bytes;
        if total > MAX_TOTAL + MAX_RECORDS {
            return Err("backup exceeds total size limit".into());
        }
        resources.insert(entry.name.clone(), target);
    }
    let record_file = resources
        .remove("records.jsonl")
        .ok_or("missing records.jsonl")?;
    let metadata_file = resources.remove("metadata.jsonl");
    if (manifest.version == 1 && metadata_file.is_some())
        || (manifest.version == 2 && metadata_file.is_none())
    {
        return Err("unsupported or inconsistent backup manifest".into());
    }
    let mut reader = BufReader::new(File::open(record_file).map_err(err)?);
    let mut items = Vec::new();
    let mut identities = metadata::ItemIdentities::new();
    let mut hashes = std::collections::BTreeSet::new();
    let mut duplicates = 0;
    let mut item_count = 0usize;
    loop {
        progress(
            OperationPhase::Validating,
            item_count as u64,
            Some(manifest.item_count as u64),
        )?;
        let mut line = Vec::new();
        let bytes = reader
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)
            .map_err(err)?;
        if bytes == 0 {
            break;
        }
        if bytes as u64 > MAX_LINE {
            return Err("record exceeds size limit".into());
        }
        let mut item: ClipboardItem = serde_json::from_slice(&line).map_err(err)?;
        Database::validate_restore_items(std::slice::from_ref(&item)).map_err(err)?;
        if identities.contains_key(&item.id)
            || !hashes.insert((item.kind, item.content_hash.clone()))
        {
            return Err("duplicate record identity in backup".into());
        }
        // Validate every path reference even when this record is already present locally.
        remap_item(&mut item, &mut |name| {
            resources
                .contains_key(name)
                .then(|| name.to_owned())
                .ok_or_else(|| format!("resource missing from manifest: {name}"))
        })?;
        if database
            .content_exists(item.kind, &item.content_hash)
            .map_err(err)?
        {
            duplicates += 1;
        } else if database.get_item(&item.id).map_err(err)?.is_some() {
            return Err(format!(
                "record id conflicts with local content: {}",
                item.id
            ));
        }
        identities.insert(
            item.id.clone(),
            metadata::ItemIdentity {
                kind: item.kind,
                content_hash: item.content_hash.clone(),
            },
        );
        item_count += 1;
        if item_count > MAX_ITEMS {
            return Err("too many records".into());
        }
        // A preview needs identities/counts, never the complete clipboard bodies.
        if matches!(mode, ValidationMode::Restore) {
            items.push(item);
        }
    }
    if item_count != manifest.item_count {
        return Err("record count does not match manifest".into());
    }
    let mut metadata_validator =
        metadata::MetadataValidator::new(matches!(mode, ValidationMode::Restore));
    if let Some(metadata_file) = metadata_file {
        let mut reader = BufReader::new(File::open(metadata_file).map_err(err)?);
        let mut metadata_lines = 0usize;
        loop {
            let mut line = Vec::new();
            let bytes = reader
                .by_ref()
                .take(MAX_LINE + 1)
                .read_until(b'\n', &mut line)
                .map_err(err)?;
            if bytes == 0 {
                break;
            }
            if bytes as u64 > MAX_LINE {
                return Err("metadata record exceeds size limit".into());
            }
            metadata_validator.accept_line(&line, &identities)?;
            metadata_lines += 1;
            if metadata_lines > MAX_ITEMS + 1 {
                return Err("too many metadata records".into());
            }
        }
    }
    let metadata = metadata_validator.finish();
    let resource_bytes = manifest
        .entries
        .iter()
        .filter(|e| e.name != "records.jsonl" && e.name != "metadata.jsonl")
        .map(|e| e.bytes)
        .sum();
    let resource_count = resources.len();
    Ok(Validated {
        scratch,
        items,
        resources,
        metadata,
        preview: BackupPreview {
            fingerprint,
            item_count: manifest.item_count,
            duplicate_count: duplicates,
            resource_count,
            resource_bytes,
        },
    })
}

#[cfg(test)]
pub fn preview(path: &Path, database: &Database) -> Result<BackupPreview, String> {
    preview_with_progress(path, database, &mut |_, _, _| Ok(()))
}
pub fn preview_with_progress(
    path: &Path,
    database: &Database,
    progress: Progress<'_>,
) -> Result<BackupPreview, String> {
    Ok(validate(path, database, ValidationMode::Preview, progress)?.preview)
}

#[cfg(test)]
pub fn restore(
    path: &Path,
    fingerprint: &str,
    database: &Database,
    paths: &StoragePaths,
) -> Result<ImportSummary, String> {
    restore_with_progress(path, fingerprint, database, paths, &mut |_, _, _| Ok(()))
        .map(|outcome| outcome.summary)
}
pub fn restore_with_progress(
    path: &Path,
    fingerprint: &str,
    database: &Database,
    paths: &StoragePaths,
    progress: Progress<'_>,
) -> Result<RestoreOutcome, String> {
    let _resource_publication = database.begin_resource_write().map_err(|e| e.to_string())?;
    let mut validated = validate(path, database, ValidationMode::Restore, progress)?;
    if validated.preview.fingerprint != fingerprint {
        return Err("backup changed since preview; preview it again".into());
    }
    struct Published {
        paths: Vec<PathBuf>,
        committed: bool,
    }
    impl Drop for Published {
        fn drop(&mut self) {
            if !self.committed {
                for path in &self.paths {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
    let mut published = Published {
        paths: Vec::new(),
        committed: false,
    };
    let prefix = uuid::Uuid::new_v4();
    let mut local_paths = HashMap::<(bool, String), String>::new();
    for item in &mut validated.items {
        // Sync validates resources against their role's root. One archive entry
        // may serve both an image and a file record, so cache per role as well
        // as entry name instead of making either role reference the wrong root.
        let image = item.kind == ClipboardKind::Image;
        let root = if image { &paths.images } else { &paths.files };
        remap_item(item, &mut |name| {
            let key = (image, name.to_owned());
            if let Some(path) = local_paths.get(&key) {
                return Ok(path.clone());
            }
            let source = validated
                .resources
                .get(name)
                .ok_or("missing restored resource")?;
            progress(OperationPhase::Restoring, local_paths.len() as u64, None)?;
            let target = root.join(format!(
                "backup-{prefix}-{}",
                name.strip_prefix("resources/").ok_or("invalid resource")?
            ));
            atomic_output(&target, |out| {
                let input = File::open(source).map_err(err)?;
                transfer(input, out, MAX_RESOURCE, progress)?;
                Ok(())
            })?;
            published.paths.push(target.clone());
            let path = target.to_string_lossy().into_owned();
            local_paths.insert(key, path.clone());
            Ok(path)
        })?;
    }
    let metadata = validated.metadata;
    let result = database
        .restore_backup_transactional_with_progress(
            &validated.items,
            &metadata.ocr_results,
            &metadata.tag_colors,
            |completed, total| {
                progress(OperationPhase::Applying, completed, Some(total)).map_err(invalid)
            },
        )
        .map_err(err)?;
    // Flat managed paths participate in existing orphan cleanup. Any unused duplicate resources
    // are eligible after its grace period; a failed DB transaction removes all newly published files.
    published.committed = result.items.imported_count > 0;
    drop(validated.scratch);
    Ok(RestoreOutcome {
        summary: ImportSummary {
            imported_count: result.items.imported_count,
            skipped_count: result.items.skipped_count,
            errors: result.items.errors,
            pending_truncation: 0,
            max_items: 0,
        },
        preferences: BackupPreferences {
            auto_tag_rules: metadata.auto_tag_rules,
            saved_searches: metadata.saved_searches,
        },
        restored_ocr_count: result.restored_ocr_count,
        restored_tag_color_count: result.restored_tag_color_count,
    })
}

pub fn inspect_backup(path: &Path) -> Result<BackupFormat, String> {
    let mut file = File::open(path).map_err(err)?;
    let mut magic = [0u8; 8];
    let count = file.read(&mut magic).map_err(err)?;
    let magic = &magic[..count];
    if magic.starts_with(b"CLIPENC2") {
        Ok(BackupFormat::Encrypted)
    } else if magic.starts_with(b"PK\x03\x04")
        || magic.starts_with(b"PK\x05\x06")
        || magic.starts_with(b"PK\x07\x08")
    {
        Ok(BackupFormat::Zip)
    } else {
        Err("unsupported backup format".into())
    }
}

pub fn create_backup_with_progress(
    database: &Database,
    preferences: Option<&BackupPreferences>,
    target: &Path,
    password: Option<&str>,
    progress: Progress<'_>,
) -> Result<u64, String> {
    match password {
        None => create_zip_with_progress(database, preferences, target, progress),
        Some("") => Err("a non-empty password is required for encrypted backups".into()),
        Some(password) => encrypted::create(database, preferences, target, password, progress),
    }
}

pub fn preview_backup_with_progress(
    path: &Path,
    password: Option<&str>,
    database: &Database,
    progress: Progress<'_>,
) -> Result<BackupPreview, String> {
    match inspect_backup(path)? {
        BackupFormat::Zip => preview_with_progress(path, database, progress),
        BackupFormat::Encrypted => encrypted::preview(path, password, database, progress),
    }
}

pub fn restore_backup_with_progress(
    path: &Path,
    fingerprint: &str,
    password: Option<&str>,
    database: &Database,
    paths: &StoragePaths,
    progress: Progress<'_>,
) -> Result<RestoreOutcome, String> {
    match inspect_backup(path)? {
        BackupFormat::Zip => restore_with_progress(path, fingerprint, database, paths, progress),
        BackupFormat::Encrypted => {
            encrypted::restore(path, fingerprint, password, database, paths, progress)
        }
    }
}

#[cfg(test)]
mod scale_bench;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{OcrResult, OcrStatus, OcrTextBlock};
    use crate::storage::OcrRepository;

    #[cfg(target_os = "windows")]
    #[test]
    fn backup_scratch_is_private_before_writing_under_a_shared_temp_parent() {
        use std::process::Command;

        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let parent = root.0.join("shared-temp");
        fs::create_dir(&parent).unwrap();
        let grant = Command::new("icacls")
            .arg(&parent)
            .arg("/grant")
            .arg("*S-1-1-0:(OI)(CI)R")
            .output()
            .unwrap();
        assert!(grant.status.success());
        let read_acl = |path: &Path, label: &str| {
            let saved = root.0.join(format!("{label}-acl.txt"));
            let result = Command::new("icacls")
                .arg(path)
                .arg("/save")
                .arg(&saved)
                .arg("/q")
                .output()
                .unwrap();
            assert!(result.status.success());
            let bytes = fs::read(saved).unwrap();
            let words: Vec<_> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|word| u16::from_le_bytes([word[0], word[1]]))
                .collect();
            String::from_utf16(&words).unwrap()
        };
        let has_everyone = |acl: &str| acl.contains(";;;WD)") || acl.contains(";;;S-1-1-0)");
        let ordinary = parent.join("ordinary.txt");
        fs::write(&ordinary, b"synthetic control").unwrap();
        assert!(has_everyone(&read_acl(&ordinary, "control")));

        let scratch = Scratch::at(&parent).unwrap();
        let before = read_acl(&scratch.0, "private-directory");
        assert!(
            !has_everyone(&before),
            "scratch is public before the first sensitive write: {before}"
        );
        assert!(before.contains("D:P"));
        let records = scratch.0.join("records.jsonl");
        fs::write(&records, b"synthetic clipboard records").unwrap();
        let nested = scratch.0.join("nested");
        fs::create_dir(&nested).unwrap();
        let resource = nested.join("resource.bin");
        fs::write(&resource, b"synthetic resource bytes").unwrap();
        for (path, label) in [(&records, "records"), (&resource, "resource")] {
            assert!(!has_everyone(&read_acl(path, label)));
        }
        let path = scratch.0.clone();
        drop(scratch);
        assert!(!path.exists());
    }

    pub(super) fn assert_no_published_resources(paths: &StoragePaths) {
        for root in [&paths.images, &paths.files] {
            assert!(!fs::read_dir(root).unwrap().any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("backup-")
            }));
        }
    }
    pub(super) fn item(id: &str, kind: ClipboardKind, path: Option<String>) -> ClipboardItem {
        ClipboardItem {
            id: id.into(),
            kind,
            title: format!("{id} 中文"),
            text_content: (kind == ClipboardKind::Text).then(|| "original\r\ntext".into()),
            html_content: Some("<b>original</b>".into()),
            rtf_content: Some("{\\rtf1 original}".into()),
            resource_path: path,
            preview_path: Some("discarded-preview".into()),
            content_hash: id.into(),
            source_app: Some("Editor".into()),
            icon_path: Some("discarded-icon".into()),
            size_bytes: 8,
            created_at_ms: 1000,
            last_used_at_ms: Some(2000),
            is_favorite: true,
            metadata_json: Some(r#"{"tags":["manual"],"width":2}"#.into()),
        }
    }
    fn rewrite(path: &Path, alter: impl Fn(&str, &mut Vec<u8>)) {
        let mut original = ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut entries = Vec::new();
        for i in 0..original.len() {
            let mut entry = original.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            alter(&name, &mut bytes);
            entries.push((name, bytes));
        }
        drop(original);
        let mut zip = ZipWriter::new(File::create(path).unwrap());
        for (name, bytes) in entries {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.finish().unwrap();
    }
    #[test]
    fn portable_backup_restores_media_rich_text_tags_and_skips_duplicates() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let source = Database::open_in_memory().unwrap();
        let binary = root.0.join("image.png");
        fs::write(&binary, b"synthetic image bytes").unwrap();
        let image = item(
            "image",
            ClipboardKind::Image,
            Some(binary.to_string_lossy().into()),
        );
        let text = item("text", ClipboardKind::Text, None);
        let mut files = item("files", ClipboardKind::File, image.resource_path.clone());
        files.text_content = Some(serde_json::json!([binary]).to_string());
        files.metadata_json = Some(serde_json::json!({"tags":["manual"], "files":[{"name":"photo.png", "storagePath":binary, "originalPath":"Z:/foreign/original.png"}]}).to_string());
        for entry in [&image, &text, &files] {
            source.save_item(entry).unwrap();
        }
        let archive = root.0.join("bundle.clipbackup");
        create(&source, &archive).unwrap();
        fs::remove_file(binary).unwrap(); // Restoring cannot depend on the old machine.
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let checked = preview(&archive, &target).unwrap();
        assert_eq!((checked.item_count, checked.resource_count), (3, 1));
        assert_eq!(target.item_count().unwrap(), 0);
        assert_eq!(
            restore(&archive, &checked.fingerprint, &target, &paths)
                .unwrap()
                .imported_count,
            3
        );
        let restored = target.get_item("image").unwrap().unwrap();
        let path = Path::new(restored.resource_path.as_ref().unwrap());
        assert!(path.starts_with(&paths.images));
        assert_eq!(fs::read(path).unwrap(), b"synthetic image bytes");
        assert_eq!(restored.preview_path, None);
        let restored = target.get_item("text").unwrap().unwrap();
        assert_eq!(restored.text_content, text.text_content);
        assert_eq!(restored.html_content, text.html_content);
        assert_eq!(restored.rtf_content, text.rtf_content);
        assert_eq!(restored.metadata_json, text.metadata_json);
        let restored = target.get_item("files").unwrap().unwrap();
        let metadata: serde_json::Value =
            serde_json::from_str(restored.metadata_json.as_ref().unwrap()).unwrap();
        assert_eq!(
            metadata["files"][0]["storagePath"],
            metadata["files"][0]["originalPath"]
        );
        let checked = preview(&archive, &target).unwrap();
        assert_eq!(checked.duplicate_count, 3);
        assert_eq!(
            restore(&archive, &checked.fingerprint, &target, &paths)
                .unwrap()
                .skipped_count,
            3
        );
    }
    #[test]
    fn backup_creation_skips_unarchivable_media_instead_of_failing() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let database = Database::open_in_memory().unwrap();
        let directory = root.0.join("folder");
        fs::create_dir(&directory).unwrap();
        let directory_text = directory.to_string_lossy().into_owned();

        let mut directory_item = item(
            "directory",
            ClipboardKind::File,
            Some(directory_text.clone()),
        );
        directory_item.metadata_json = Some(
            serde_json::json!({
                "tags": ["keep"],
                "files": [{
                    "storagePath": directory_text.clone(),
                    "originalPath": directory_text
                }]
            })
            .to_string(),
        );
        database.save_item(&directory_item).unwrap();

        let mut placeholder = item("placeholder", ClipboardKind::Image, None);
        placeholder.metadata_json = Some(serde_json::json!({"tags": ["keep"]}).to_string());
        database.save_item(&placeholder).unwrap();

        let archive = root.0.join("bundle.clipbackup");
        create(&database, &archive).unwrap();
        let target = Database::open_in_memory().unwrap();
        let checked = preview(&archive, &target).unwrap();
        assert_eq!((checked.item_count, checked.resource_count), (2, 0));

        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        assert_eq!(
            restore(&archive, &checked.fingerprint, &target, &paths)
                .unwrap()
                .imported_count,
            2
        );
        let restored = target.get_item("directory").unwrap().unwrap();
        assert_eq!(restored.resource_path, None);
        assert!(restored.metadata_json.as_deref().unwrap().contains("keep"));
        let restored = target.get_item("placeholder").unwrap().unwrap();
        assert_eq!(restored.resource_path, None);
        assert!(restored.metadata_json.as_deref().unwrap().contains("keep"));
    }

    fn assert_backup_keeps_history_with_unavailable_body(directory: bool) {
        use crate::commands::capture::{captured_file_metadata, store_captured_file_references};

        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let paths = StoragePaths::initialize(root.0.join("source")).unwrap();
        let database = Database::open_in_memory().unwrap();
        let originals = [root.0.join("original.txt")];
        for (index, original) in originals.iter().enumerate() {
            fs::write(original, format!("captured body {index}")).unwrap();
            let captured = store_captured_file_references(
                &[original.to_string_lossy().into_owned()],
                &paths.files,
                1024,
            );
            assert!(captured[0].copied);
            let mut entry = item(
                &format!("unavailable-{index}"),
                ClipboardKind::File,
                Some(captured[0].storage_path.clone()),
            );
            let mut metadata: serde_json::Value =
                serde_json::from_str(&captured_file_metadata(&captured)).unwrap();
            metadata["tags"] = serde_json::json!(["keep"]);
            entry.metadata_json = Some(metadata.to_string());
            database.save_item(&entry).unwrap();
            fs::remove_file(&captured[0].storage_path).unwrap();
            if directory {
                fs::create_dir(&captured[0].storage_path).unwrap();
            }
            fs::write(
                original,
                b"changed original must not replace captured bytes",
            )
            .unwrap();
        }
        database
            .save_item(&item("text", ClipboardKind::Text, None))
            .unwrap();

        let archive = root.0.join("bundle.clipbackup");
        fs::write(&archive, b"previous backup").unwrap();
        create(&database, &archive).unwrap();
        let target = Database::open_in_memory().unwrap();
        let checked = preview(&archive, &target).unwrap();
        assert_eq!((checked.item_count, checked.resource_count), (2, 0));
        let target_paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        assert_eq!(
            restore(&archive, &checked.fingerprint, &target, &target_paths)
                .unwrap()
                .imported_count,
            2
        );
        for index in 0..1 {
            let restored = target
                .get_item(&format!("unavailable-{index}"))
                .unwrap()
                .unwrap();
            assert_eq!(restored.resource_path, None);
            let metadata: serde_json::Value =
                serde_json::from_str(restored.metadata_json.as_ref().unwrap()).unwrap();
            assert_eq!(metadata["tags"], serde_json::json!(["keep"]));
            assert!(metadata.get("files").is_none());
        }
    }

    #[test]
    fn backup_creation_keeps_history_when_captured_file_body_is_missing() {
        assert_backup_keeps_history_with_unavailable_body(false);
    }

    #[test]
    fn backup_creation_keeps_history_when_captured_file_body_is_a_directory() {
        assert_backup_keeps_history_with_unavailable_body(true);
    }

    #[test]
    fn backup_creation_preserves_available_multi_file_bodies_and_original_only_entries() {
        use crate::commands::capture::{captured_file_metadata, store_captured_file_references};

        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let paths = StoragePaths::initialize(root.0.join("source")).unwrap();
        let database = Database::open_in_memory().unwrap();
        let missing = root.0.join("missing.txt");
        let available = root.0.join("available.txt");
        fs::write(&missing, b"missing captured body").unwrap();
        fs::write(&available, b"available captured body").unwrap();
        let captured = store_captured_file_references(
            &[
                missing.to_string_lossy().into_owned(),
                available.to_string_lossy().into_owned(),
            ],
            &paths.files,
            1024,
        );
        let mut multi = item(
            "multi",
            ClipboardKind::File,
            Some(captured[0].storage_path.clone()),
        );
        multi.text_content = Some(
            serde_json::json!([captured[0].storage_path, captured[1].storage_path]).to_string(),
        );
        multi.metadata_json = Some(captured_file_metadata(&captured));
        database.save_item(&multi).unwrap();
        fs::remove_file(&captured[0].storage_path).unwrap();
        fs::write(&available, b"changed original").unwrap();

        let original_only = root.0.join("original-only.txt");
        fs::write(&original_only, b"original-only body").unwrap();
        let mut original_item = item("original-only", ClipboardKind::File, None);
        original_item.metadata_json =
            Some(serde_json::json!({"files": [{"originalPath": original_only}]}).to_string());
        database.save_item(&original_item).unwrap();

        let archive = root.0.join("bundle.clipbackup");
        create(&database, &archive).unwrap();
        let target = Database::open_in_memory().unwrap();
        let checked = preview(&archive, &target).unwrap();
        assert_eq!((checked.item_count, checked.resource_count), (2, 2));
        let target_paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        restore(&archive, &checked.fingerprint, &target, &target_paths).unwrap();
        let restored = target.get_item("multi").unwrap().unwrap();
        let metadata: serde_json::Value =
            serde_json::from_str(restored.metadata_json.as_ref().unwrap()).unwrap();
        assert_eq!(metadata["files"].as_array().unwrap().len(), 1);
        assert_eq!(metadata["files"][0]["name"], "available.txt");
        let body = metadata["files"][0]["storagePath"].as_str().unwrap();
        assert_eq!(fs::read(body).unwrap(), b"available captured body");
        assert_eq!(
            restored.text_content,
            Some(serde_json::json!([body]).to_string())
        );
        let restored = target.get_item("original-only").unwrap().unwrap();
        let metadata: serde_json::Value =
            serde_json::from_str(restored.metadata_json.as_ref().unwrap()).unwrap();
        assert_eq!(
            fs::read(metadata["files"][0]["storagePath"].as_str().unwrap()).unwrap(),
            b"original-only body"
        );
    }

    #[test]
    fn portable_backup_preserves_imported_legacy_file_list_resources() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let first = root.0.join("first.txt");
        let second = root.0.join("second.txt");
        fs::write(&first, b"first legacy body").unwrap();
        fs::write(&second, b"second legacy body").unwrap();
        let mut legacy = item("legacy", ClipboardKind::File, None);
        legacy.metadata_json = Some(serde_json::json!({
            "tags": ["keep"],
            "files": [{"name": "first.txt", "path": first}, {"name": "second.txt", "path": second}]
        }).to_string());
        let source = Database::open_in_memory().unwrap();
        let source_paths = StoragePaths::initialize(root.0.join("source")).unwrap();
        let summary =
            super::super::import_from_json(&serde_json::to_string(&[legacy]).unwrap(), &source)
                .unwrap();
        assert_eq!(summary.imported_count, 1);
        let before = source.get_item("legacy").unwrap().unwrap();
        let copy_paths = crate::item_operations::resolve_clipboard_file_paths(
            &before,
            &source_paths,
            Some(&source),
        )
        .unwrap();
        assert_eq!(copy_paths, vec![first.clone(), second.clone()]);

        let archive = root.0.join("bundle.clipbackup");
        create(&source, &archive).unwrap();
        let target = Database::open_in_memory().unwrap();
        let checked = preview(&archive, &target).unwrap();
        assert_eq!((checked.item_count, checked.resource_count), (1, 2));
        fs::remove_file(first).unwrap();
        fs::remove_file(second).unwrap();
        let target_paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        restore(&archive, &checked.fingerprint, &target, &target_paths).unwrap();
        let restored = target.get_item("legacy").unwrap().unwrap();
        let copy_paths = crate::item_operations::resolve_clipboard_file_paths(
            &restored,
            &target_paths,
            Some(&target),
        )
        .unwrap();
        assert_eq!(copy_paths.len(), 2);
        assert_eq!(fs::read(&copy_paths[0]).unwrap(), b"first legacy body");
        assert_eq!(fs::read(&copy_paths[1]).unwrap(), b"second legacy body");
        let metadata: serde_json::Value =
            serde_json::from_str(restored.metadata_json.as_ref().unwrap()).unwrap();
        assert_eq!(metadata["tags"], serde_json::json!(["keep"]));
        assert!(
            metadata["files"]
                .as_array()
                .unwrap()
                .iter()
                .all(|file| file.get("path").is_none())
        );
    }

    #[test]
    fn portable_backup_prefers_canonical_storage_over_legacy_aliases() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let captured = root.0.join("captured.txt");
        let legacy = root.0.join("legacy.txt");
        fs::write(&captured, b"captured body").unwrap();
        fs::write(&legacy, b"different legacy body").unwrap();
        let mut entry = item("canonical", ClipboardKind::File, None);
        entry.metadata_json = Some(
            serde_json::json!({"files": [{
                "storagePath": captured, "path": legacy, "originalPath": legacy
            }]})
            .to_string(),
        );
        let source = Database::open_in_memory().unwrap();
        source.save_item(&entry).unwrap();
        let archive = root.0.join("bundle.clipbackup");
        create(&source, &archive).unwrap();
        let target = Database::open_in_memory().unwrap();
        let checked = preview(&archive, &target).unwrap();
        assert_eq!(checked.resource_count, 1);
        let target_paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        restore(&archive, &checked.fingerprint, &target, &target_paths).unwrap();
        let restored = target.get_item("canonical").unwrap().unwrap();
        let metadata: serde_json::Value =
            serde_json::from_str(restored.metadata_json.as_ref().unwrap()).unwrap();
        assert!(metadata["files"][0].get("path").is_none());
        assert_eq!(
            fs::read(metadata["files"][0]["storagePath"].as_str().unwrap()).unwrap(),
            b"captured body"
        );
    }

    #[test]
    fn corrupt_or_changed_bundles_and_traversal_are_rejected_without_writes() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let database = Database::open_in_memory().unwrap();
        database
            .save_item(&item("text", ClipboardKind::Text, None))
            .unwrap();
        let archive = root.0.join("bundle.clipbackup");
        create(&database, &archive).unwrap();
        let checked = preview(&archive, &database).unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        assert!(
            restore(&archive, "old fingerprint", &database, &paths)
                .unwrap_err()
                .contains("changed")
        );
        rewrite(&archive, |name, bytes| {
            if name == "records.jsonl" {
                bytes[3] ^= 1;
            }
        });
        assert!(
            restore(&archive, &checked.fingerprint, &database, &paths)
                .unwrap_err()
                .contains("checksum")
        );
        let mut zip = ZipWriter::new(File::create(&archive).unwrap());
        zip.start_file("../escape", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"bad").unwrap();
        zip.finish().unwrap();
        assert!(preview(&archive, &database).unwrap_err().contains("unsafe"));
        assert_eq!(database.item_count().unwrap(), 1);
        assert!(!root.0.join("escape").exists());
    }

    #[test]
    fn preview_and_restore_validate_the_final_record_even_when_already_present() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let database = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let archive = root.0.join("bundle.clipbackup");
        let first = item("first", ClipboardKind::Text, None);
        let mut last = item("last", ClipboardKind::Text, None);
        database.save_item(&first).unwrap();
        database.save_item(&last).unwrap();
        // Valid checksum and count, but the final duplicate row is invalid.
        // Both modes must still reject it before any publication or database change.
        last.created_at_ms = -1;
        let records = format!(
            "{}\n{}\n",
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&last).unwrap()
        );
        let manifest = Manifest {
            version: 1,
            item_count: 2,
            entries: vec![Entry {
                name: "records.jsonl".into(),
                bytes: records.len() as u64,
                sha256: hex::encode(Sha256::digest(records.as_bytes())),
            }],
        };
        let mut zip = ZipWriter::new(File::create(&archive).unwrap());
        zip.start_file("records.jsonl", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(records.as_bytes()).unwrap();
        zip.start_file("manifest.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&serde_json::to_vec(&manifest).unwrap())
            .unwrap();
        zip.finish().unwrap();
        assert!(
            preview(&archive, &database)
                .unwrap_err()
                .contains("negative")
        );
        assert!(
            restore(&archive, "unused", &database, &paths)
                .unwrap_err()
                .contains("negative")
        );
        assert_eq!(database.item_count().unwrap(), 2);
    }

    #[test]
    fn preview_cancellation_at_eof_keeps_counts_and_database_intact() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let database = Database::open_in_memory().unwrap();
        database
            .save_item(&item("text", ClipboardKind::Text, None))
            .unwrap();
        let archive = root.0.join("bundle.clipbackup");
        create(&database, &archive).unwrap();
        let result = preview_with_progress(&archive, &database, &mut |phase, completed, total| {
            if matches!(phase, OperationPhase::Validating) && total == Some(1) && completed == 1 {
                return Err("operation cancelled".into());
            }
            Ok(())
        });
        assert!(result.unwrap_err().contains("cancelled"));
        let result = preview(&archive, &database).unwrap();
        assert_eq!((result.item_count, result.duplicate_count), (1, 1));
        assert_eq!(database.item_count().unwrap(), 1);
    }
    #[test]
    fn failed_restore_rolls_back_rows_and_published_files() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let source = Database::open_in_memory().unwrap();
        let binary = root.0.join("asset.png");
        fs::write(&binary, b"asset").unwrap();
        source
            .save_item(&item(
                "a",
                ClipboardKind::Image,
                Some(binary.to_string_lossy().into()),
            ))
            .unwrap();
        source
            .save_item(&item("b", ClipboardKind::Text, None))
            .unwrap();
        let archive = root.0.join("bundle.clipbackup");
        create(&source, &archive).unwrap();
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let checked = preview(&archive, &target).unwrap();
        target.with_connection(|c| { c.execute_batch("CREATE TRIGGER reject_a BEFORE INSERT ON clipboard_items WHEN NEW.id = 'a' BEGIN SELECT RAISE(ABORT, 'injected'); END;")?; Ok(()) }).unwrap();
        assert!(restore(&archive, &checked.fingerprint, &target, &paths).is_err());
        assert_eq!(target.item_count().unwrap(), 0);
        assert_no_published_resources(&paths);
    }

    #[test]
    fn cancellation_during_resource_copy_preserves_existing_backup() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let database = Database::open_in_memory().unwrap();
        let binary = root.0.join("asset.png");
        fs::write(&binary, vec![0u8; 128 * 1024]).unwrap();
        database
            .save_item(&item(
                "image",
                ClipboardKind::Image,
                Some(binary.to_string_lossy().into()),
            ))
            .unwrap();
        let archive = root.0.join("bundle.clipbackup");
        fs::write(&archive, b"previous backup").unwrap();
        let error = create_with_progress(&database, &archive, &mut |phase, completed, _| {
            if matches!(phase, OperationPhase::Transferring) && completed >= 64 * 1024 {
                return Err("operation cancelled".into());
            }
            Ok(())
        })
        .unwrap_err();
        assert!(error.contains("cancelled"));
        assert_eq!(fs::read(archive).unwrap(), b"previous backup");
    }

    #[test]
    fn cancellation_before_restore_commit_removes_rows_and_published_resources() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let source = Database::open_in_memory().unwrap();
        let binary = root.0.join("asset.png");
        fs::write(&binary, b"synthetic bytes").unwrap();
        source
            .save_item(&item(
                "image",
                ClipboardKind::Image,
                Some(binary.to_string_lossy().into()),
            ))
            .unwrap();
        source
            .save_item(&item("text", ClipboardKind::Text, None))
            .unwrap();
        let archive = root.0.join("bundle.clipbackup");
        create(&source, &archive).unwrap();
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let checked = preview(&archive, &target).unwrap();
        let error = restore_with_progress(
            &archive,
            &checked.fingerprint,
            &target,
            &paths,
            &mut |phase, completed, total| {
                if matches!(phase, OperationPhase::Applying) && Some(completed) == total {
                    return Err("operation cancelled".into());
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.contains("cancelled"));
        assert_eq!(target.item_count().unwrap(), 0);
        assert_no_published_resources(&paths);
        assert_eq!(
            restore(&archive, &checked.fingerprint, &target, &paths)
                .unwrap()
                .imported_count,
            2
        );
    }

    fn image(id: &str, hash: &str, path: &Path) -> ClipboardItem {
        let mut entry = item(
            id,
            ClipboardKind::Image,
            Some(path.to_string_lossy().into_owned()),
        );
        entry.content_hash = hash.into();
        entry
    }

    fn ocr(item_id: &str, hash: &str, text: &str) -> OcrResult {
        OcrResult {
            item_id: item_id.into(),
            status: OcrStatus::Completed,
            engine: "tesseract".into(),
            model_version: "5.4".into(),
            language: Some("eng+chi_sim".into()),
            full_text: text.into(),
            blocks: vec![OcrTextBlock {
                text: text.into(),
                confidence: 0.875,
                left: 1,
                top: 2,
                width: 30,
                height: 40,
            }],
            image_hash: hash.into(),
            created_at_ms: 100,
            completed_at_ms: Some(200),
            error_message: None,
        }
    }

    fn rule(pattern: &str, tag: &str) -> AutoTagRule {
        AutoTagRule {
            pattern: pattern.into(),
            tag: tag.into(),
            ..AutoTagRule::default()
        }
    }

    fn search(id: &str, name: &str) -> SavedSearch {
        SavedSearch {
            id: id.into(),
            name: name.into(),
            query: "needle".into(),
            active_filter: "text".into(),
            tag_filter: Some("work".into()),
            source_app_filter: "Editor".into(),
            date_filter: "week".into(),
            sort_rules: vec![crate::config::SavedSearchSortRule {
                field: "createdAt".into(),
                direction: "asc".into(),
            }],
        }
    }

    fn write_zip_bundle(
        path: &Path,
        version: u32,
        records: &str,
        metadata: Option<&str>,
        resources: &[(&str, &[u8])],
    ) {
        let mut entries = vec![("records.jsonl".to_owned(), records.as_bytes().to_vec())];
        if let Some(metadata) = metadata {
            entries.push(("metadata.jsonl".to_owned(), metadata.as_bytes().to_vec()));
        }
        for (name, bytes) in resources {
            entries.push(((*name).to_owned(), bytes.to_vec()));
        }
        let manifest = Manifest {
            version,
            item_count: records.lines().count(),
            entries: entries
                .iter()
                .map(|(name, bytes)| Entry {
                    name: name.clone(),
                    bytes: bytes.len() as u64,
                    sha256: hex::encode(Sha256::digest(bytes)),
                })
                .collect(),
        };
        let mut zip = ZipWriter::new(File::create(path).unwrap());
        for (name, bytes) in &entries {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.start_file("manifest.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&serde_json::to_vec(&manifest).unwrap())
            .unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn portable_backup_roundtrips_ocr_tag_colors_and_preferences_with_local_first_merge() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let source = Database::open_in_memory().unwrap();
        let write_file = |name: &str, bytes: &[u8]| {
            let path = root.0.join(name);
            fs::write(&path, bytes).unwrap();
            path
        };
        let dup_path = write_file("dup.png", b"dup-image");
        let new_path = write_file("new.png", b"new-image-bytes");
        let keep_path = write_file("keep.png", b"keep-image-bytes");
        let pending_path = write_file("pending.png", b"pending-image");
        let dup = image("img-dup", "hash-dup", &dup_path);
        let new = image("img-new", "hash-new", &new_path);
        let keep = image("img-keep", "hash-keep", &keep_path);
        let pending = image("img-pending", "hash-pending", &pending_path);
        let mut text = item("text-1", ClipboardKind::Text, None);
        text.content_hash = "hash-text".into();
        text.metadata_json = Some(r#"{"tags":["work","palette","todo"]}"#.into());
        for entry in [&dup, &new, &keep, &pending, &text] {
            source.save_item(entry).unwrap();
        }
        source
            .save_ocr_result(&ocr("img-dup", "hash-dup", "dup ocr"))
            .unwrap();
        source
            .save_ocr_result(&ocr("img-new", "hash-new", "new ocr"))
            .unwrap();
        source
            .save_ocr_result(&ocr("img-keep", "hash-keep", "backup ocr"))
            .unwrap();
        source
            .save_ocr_result(&OcrResult {
                item_id: "img-pending".into(),
                status: OcrStatus::Pending,
                engine: String::new(),
                model_version: String::new(),
                language: None,
                full_text: String::new(),
                blocks: Vec::new(),
                image_hash: "hash-pending".into(),
                created_at_ms: 100,
                completed_at_ms: None,
                error_message: None,
            })
            .unwrap();
        for (name, color) in [
            ("work", "#ff0000"),
            ("todo", "#00aa00"),
            ("palette", "#abcdef"),
            ("unused", "#123456"),
        ] {
            assert!(source.set_tag_color(name, color).unwrap());
        }

        let preferences = BackupPreferences {
            auto_tag_rules: vec![rule("TODO", "todo"), rule(r"BUG-\d+", "bug")],
            saved_searches: vec![search("backup-search", "Backup Search")],
        };
        let archive = root.0.join("bundle.clipbackup");
        create_backup_with_progress(
            &source,
            Some(&preferences),
            &archive,
            None,
            &mut |_, _, _| Ok(()),
        )
        .unwrap();

        let mut zip = ZipArchive::new(File::open(&archive).unwrap()).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
        assert_eq!(manifest["version"], 2);
        assert_eq!(manifest["itemCount"], 5);
        let mut metadata = String::new();
        zip.by_name("metadata.jsonl")
            .unwrap()
            .read_to_string(&mut metadata)
            .unwrap();
        let lines: Vec<&str> = metadata.lines().collect();
        assert_eq!(
            lines.len(),
            4,
            "one settings line plus three completed OCR records"
        );
        assert!(
            lines
                .iter()
                .all(|line| line.starts_with(r#"{"clipboardBackupRecord":""#))
        );
        let settings: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(settings["clipboardBackupRecord"], "settings");
        assert_eq!(
            settings["data"]["tagColors"],
            serde_json::json!([
                {"name": "palette", "color": "#abcdef"},
                {"name": "todo", "color": "#00aa00"},
                {"name": "work", "color": "#ff0000"}
            ]),
            "unused registry colors are not portable metadata"
        );
        assert_eq!(
            settings["data"]["autoTagRules"].as_array().unwrap().len(),
            2
        );
        assert_eq!(settings["data"]["savedSearches"][0]["id"], "backup-search");
        let ocr_ids: Vec<String> = lines[1..]
            .iter()
            .map(|line| {
                let record: serde_json::Value = serde_json::from_str(line).unwrap();
                assert_eq!(record["clipboardBackupRecord"], "ocr");
                record["data"]["itemId"].as_str().unwrap().to_owned()
            })
            .collect();
        assert_eq!(ocr_ids, ["img-dup", "img-keep", "img-new"]);
        drop(zip);

        let target = Database::open_in_memory().unwrap();
        let local_dup_path = write_file("local-dup.png", b"local dup");
        let local_keep_path = write_file("local-keep.png", b"local keep");
        target
            .save_item(&image("local-dup", "hash-dup", &local_dup_path))
            .unwrap();
        target
            .save_item(&image("local-keep", "hash-keep", &local_keep_path))
            .unwrap();
        target
            .save_ocr_result(&ocr("local-keep", "hash-keep", "local ocr"))
            .unwrap();
        assert!(target.set_tag_color("work", "#0000ff").unwrap());
        assert!(target.set_tag_color("todo", "").unwrap());
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let checked = preview(&archive, &target).unwrap();
        assert_eq!(checked.item_count, 5);
        assert_eq!(checked.duplicate_count, 2);
        assert_eq!(checked.resource_count, 4);
        assert_eq!(
            checked.resource_bytes,
            (b"dup-image".len()
                + b"new-image-bytes".len()
                + b"keep-image-bytes".len()
                + b"pending-image".len()) as u64
        );

        let outcome = restore_backup_with_progress(
            &archive,
            &checked.fingerprint,
            None,
            &target,
            &paths,
            &mut |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(
            (
                outcome.summary.imported_count,
                outcome.summary.skipped_count
            ),
            (3, 2)
        );
        assert_eq!(outcome.restored_ocr_count, 2);
        assert_eq!(outcome.restored_tag_color_count, 2);
        assert_eq!(
            outcome.preferences.auto_tag_rules,
            preferences.auto_tag_rules
        );
        assert_eq!(
            outcome.preferences.saved_searches,
            preferences.saved_searches
        );

        let restored_dup = target
            .get_ocr_result("local-dup")
            .unwrap()
            .expect("OCR attaches to a local duplicate by image hash");
        assert_eq!(restored_dup.status, OcrStatus::Completed);
        assert_eq!(restored_dup.engine, "tesseract");
        assert_eq!(restored_dup.model_version, "5.4");
        assert_eq!(restored_dup.language.as_deref(), Some("eng+chi_sim"));
        assert_eq!(restored_dup.full_text, "dup ocr");
        assert_eq!(restored_dup.blocks.len(), 1);
        assert_eq!(restored_dup.blocks[0].text, "dup ocr");
        assert_eq!(restored_dup.blocks[0].confidence, 0.875);
        assert_eq!(restored_dup.image_hash, "hash-dup");
        assert_eq!(restored_dup.created_at_ms, 100);
        assert_eq!(restored_dup.completed_at_ms, Some(200));
        assert!(target.get_ocr_result("img-dup").unwrap().is_none());
        assert_eq!(
            target.get_ocr_result("img-new").unwrap().unwrap().full_text,
            "new ocr"
        );
        assert_eq!(
            target
                .get_ocr_result("local-keep")
                .unwrap()
                .unwrap()
                .full_text,
            "local ocr",
            "existing local OCR is never overwritten"
        );
        assert!(target.get_ocr_result("img-keep").unwrap().is_none());
        assert!(target.get_ocr_result("img-pending").unwrap().is_none());
        assert_eq!(target.enqueue_missing_ocr().unwrap(), 1);
        assert_eq!(
            target
                .get_ocr_result("img-pending")
                .unwrap()
                .unwrap()
                .status,
            OcrStatus::Pending
        );

        let tags = target.list_all_tags().unwrap();
        let color = |name: &str| {
            tags.iter()
                .find(|tag| tag.name == name)
                .unwrap_or_else(|| panic!("missing tag {name}"))
                .color
                .clone()
        };
        assert_eq!(color("work"), "#0000ff", "local tag color wins");
        assert_eq!(color("todo"), "#00aa00", "empty local color is filled");
        assert_eq!(color("palette"), "#abcdef", "missing color is inserted");

        let config_root = root.0.join("config");
        let mut config = ConfigStore::load(&config_root).unwrap();
        config
            .set_auto_tag_rules(vec![rule("TODO", "todo")])
            .unwrap();
        let mut general = config.general_settings().clone();
        general.set_saved_searches(&[search("shared", "Local Name")]);
        config.set_general_settings(general).unwrap();
        let applied = config
            .merge_restored_preferences(
                &outcome.preferences.auto_tag_rules,
                &outcome.preferences.saved_searches,
            )
            .unwrap();
        assert!(applied.auto_tag_rules_changed);
        assert!(applied.saved_searches_changed);
        assert_eq!(
            applied.auto_tag_rules,
            vec![rule("TODO", "todo"), rule(r"BUG-\d+", "bug")]
        );
        let reloaded = ConfigStore::load(&config_root).unwrap();
        assert_eq!(reloaded.auto_tag_rules(), applied.auto_tag_rules.as_slice());
        let searches = reloaded.general_settings().saved_searches();
        assert_eq!(
            searches
                .iter()
                .map(|entry| (entry.id.as_str(), entry.name.as_str()))
                .collect::<Vec<_>>(),
            vec![("shared", "Local Name"), ("backup-search", "Backup Search")]
        );
        let repeated = config
            .merge_restored_preferences(
                &outcome.preferences.auto_tag_rules,
                &outcome.preferences.saved_searches,
            )
            .unwrap();
        assert!(!repeated.auto_tag_rules_changed);
        assert!(!repeated.saved_searches_changed);
    }

    #[test]
    fn backup_without_metadata_stays_version_one() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let database = Database::open_in_memory().unwrap();
        database
            .save_item(&item("text", ClipboardKind::Text, None))
            .unwrap();
        let archive = root.0.join("bundle.clipbackup");
        create_backup_with_progress(
            &database,
            Some(&BackupPreferences::default()),
            &archive,
            None,
            &mut |_, _, _| Ok(()),
        )
        .unwrap();
        let mut zip = ZipArchive::new(File::open(&archive).unwrap()).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
        assert_eq!(manifest["version"], 1);
        assert!(zip.by_name("metadata.jsonl").is_err());
    }

    #[test]
    fn backup_validation_rejects_malformed_or_inconsistent_metadata() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let resource = b"image-bytes";
        let image_line = serde_json::to_string(&item(
            "img",
            ClipboardKind::Image,
            Some("resources/a.png".into()),
        ))
        .unwrap();
        let text_line = serde_json::to_string(&item("text", ClipboardKind::Text, None)).unwrap();
        let records = format!("{image_line}\n{text_line}\n");
        let valid_ocr = serde_json::json!({
            "clipboardBackupRecord": "ocr",
            "data": {
                "itemId": "img",
                "engine": "tesseract",
                "modelVersion": "5.4",
                "language": "eng",
                "fullText": "recognized",
                "blocks": [{"text": "recognized", "confidence": 0.9, "left": 1, "top": 2, "width": 3, "height": 4}],
                "imageHash": "img",
                "createdAtMs": 10,
                "completedAtMs": 20
            }
        });
        let archive = root.0.join("crafted.clipbackup");
        let valid_settings = r##"{"clipboardBackupRecord":"settings","data":{"tagColors":[{"name":"work","color":"#ff0000"}],"autoTagRules":[],"savedSearches":[]}}"##;

        let check =
            |version: u32, metadata: Option<&str>, resources: &[(&str, &[u8])], expected: &str| {
                write_zip_bundle(&archive, version, &records, metadata, resources);
                let error = preview(&archive, &target).unwrap_err();
                assert!(
                    error.contains(expected),
                    "expected {expected:?}, got {error:?}"
                );
            };

        check(2, None, &[("resources/a.png", resource)], "inconsistent");
        check(
            1,
            Some(&format!("{valid_settings}\n")),
            &[("resources/a.png", resource)],
            "inconsistent",
        );
        check(
            2,
            Some("{\"id\":\"not-metadata\"}\n"),
            &[("resources/a.png", resource)],
            "metadata record",
        );
        check(
            2,
            Some("{\"clipboardBackupRecord\":\"settings\",\"data\":{\"credentials\":[]}}\n"),
            &[("resources/a.png", resource)],
            "metadata record",
        );
        check(
            2,
            Some(
                "{\"clipboardBackupRecord\":\"settings\",\"data\":{\"tagColors\":[{\"name\":\"work\",\"color\":\"red\"}]}}\n",
            ),
            &[("resources/a.png", resource)],
            "tag color",
        );
        check(
            2,
            Some(&format!("{valid_settings}\n{valid_settings}\n")),
            &[("resources/a.png", resource)],
            "duplicate backup settings",
        );
        let mut missing_item = valid_ocr.clone();
        missing_item["data"]["itemId"] = "missing".into();
        check(
            2,
            Some(&format!("{missing_item}\n")),
            &[("resources/a.png", resource)],
            "missing item",
        );
        let mut non_image = valid_ocr.clone();
        non_image["data"]["itemId"] = "text".into();
        check(
            2,
            Some(&format!("{non_image}\n")),
            &[("resources/a.png", resource)],
            "non-image",
        );
        let mut wrong_hash = valid_ocr.clone();
        wrong_hash["data"]["imageHash"] = "other".into();
        check(
            2,
            Some(&format!("{wrong_hash}\n")),
            &[("resources/a.png", resource)],
            "does not match",
        );
        check(
            2,
            Some(&format!("{valid_ocr}\n{valid_ocr}\n")),
            &[("resources/a.png", resource)],
            "duplicate OCR",
        );

        write_zip_bundle(
            &archive,
            2,
            &records,
            Some(&format!("{valid_settings}\n{valid_ocr}\n")),
            &[("resources/a.png", resource)],
        );
        let checked = preview(&archive, &target).unwrap();
        assert_eq!((checked.item_count, checked.resource_count), (2, 1));
        assert_eq!(target.item_count().unwrap(), 0);

        write_zip_bundle(
            &archive,
            2,
            &records,
            Some(&format!("{missing_item}\n")),
            &[("resources/a.png", resource)],
        );
        let error =
            restore_with_progress(&archive, "unused", &target, &paths, &mut |_, _, _| Ok(()))
                .unwrap_err();
        assert!(error.contains("missing item"));
        assert_eq!(target.item_count().unwrap(), 0);
        assert_no_published_resources(&paths);
    }
}
