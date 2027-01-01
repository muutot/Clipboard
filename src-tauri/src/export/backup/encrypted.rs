//! Encrypted CLIPENC2 portable backups: direct streaming export, authenticated
//! validation, preview and two-pass restore.
use super::{
    BackupPreferences, BackupPreview, MAX_ITEMS, MAX_LINE, MAX_RECORDS, MAX_RESOURCE, MAX_TOTAL,
    Progress, RestoreOutcome, Scratch, ValidationMode, codec, err, invalid, metadata, remap_item,
    sanitize_archivable_media, transfer,
};
use crate::{
    background_operations::OperationPhase,
    domain::{ClipboardItem, ClipboardKind},
    export::{ImportSummary, stream::atomic_output},
    storage::{ClipboardRepository, Database, StoragePaths},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use zeroize::Zeroizing;

const RESOURCE_TOKEN_PREFIX: &str = "clipenc2-resource-";
/// Header plus the largest possible plaintext payload and per-frame overhead.
const MAX_CIPHERTEXT: u64 = codec::HEADER_LEN as u64
    + codec::MAX_RECORD_BYTES
    + codec::MAX_RESOURCE_TOTAL_BYTES
    + codec::MAX_FRAMES as u64 * 64
    + 1024;

fn require_password(password: Option<&str>) -> Result<&str, String> {
    match password {
        Some(value) if !value.is_empty() => Ok(value),
        _ => Err("a non-empty password is required for encrypted backups".into()),
    }
}

fn encode_error(error: std::io::Error) -> String {
    if error.to_string() == codec::AUTH_FAILED {
        "encrypted backup could not be encoded within format limits".into()
    } else {
        error.to_string()
    }
}

fn resource_token(id: u32) -> String {
    format!("{RESOURCE_TOKEN_PREFIX}{id}")
}

fn parse_resource_token(token: &str) -> Option<u32> {
    let id = token
        .strip_prefix(RESOURCE_TOKEN_PREFIX)?
        .parse::<u32>()
        .ok()?;
    (id != 0).then_some(id)
}

pub(super) fn create(
    database: &Database,
    preferences: Option<&BackupPreferences>,
    target: &Path,
    password: &str,
    progress: Progress<'_>,
) -> Result<u64, String> {
    if password.is_empty() {
        return Err("a non-empty password is required for encrypted backups".into());
    }
    if password.len() > codec::MAX_PASSWORD_BYTES {
        return Err("backup password is too long".into());
    }
    progress(OperationPhase::Creating, 0, None)?;
    atomic_output(target, |output| {
        let mut encoder = codec::Encoder::new(output, password).map_err(encode_error)?;
        // Check cancellation after the KDF and before any record or resource is written.
        progress(OperationPhase::Creating, 0, None)?;
        let mut paths = HashMap::<String, u32>::new();
        let mut resource_count = 0u32;
        let mut total_resource_bytes = 0u64;
        let mut item_count = 0usize;
        let mut record_count = 0u64;
        let mut record_bytes = 0u64;
        database
            .visit_active_items(|mut item| {
                progress(OperationPhase::Creating, item_count as u64, None).map_err(invalid)?;
                Database::validate_restore_items(std::slice::from_ref(&item))?;
                sanitize_archivable_media(&mut item);
                remap_item(&mut item, &mut |path| {
                    if let Some(id) = paths.get(path) {
                        return Ok(resource_token(*id));
                    }
                    let mut source = File::open(path)
                        .map_err(|_| "missing or unreadable backup resource".to_string())?;
                    let metadata = source
                        .metadata()
                        .map_err(|_| "unreadable backup resource".to_string())?;
                    if !metadata.is_file() {
                        return Err("backup resource is not a regular file".into());
                    }
                    let size = metadata.len();
                    if size > MAX_RESOURCE {
                        return Err("backup resource exceeds 2 GiB".into());
                    }
                    if resource_count as u64 >= codec::MAX_RESOURCES {
                        return Err("too many backup resources".into());
                    }
                    resource_count += 1;
                    let id = resource_count;
                    let extension = Path::new(path)
                        .extension()
                        .and_then(|value| value.to_str())
                        .unwrap_or("bin")
                        .chars()
                        .filter(char::is_ascii_alphanumeric)
                        .take(16)
                        .collect::<String>();
                    let extension = if extension.is_empty() {
                        "bin".to_owned()
                    } else {
                        extension
                    };
                    encoder
                        .resource_start(id, size, &extension)
                        .map_err(encode_error)?;
                    let mut written = 0u64;
                    let mut buffer = [0u8; 64 * 1024];
                    loop {
                        progress(OperationPhase::Transferring, written, None)?;
                        let count = source
                            .read(&mut buffer)
                            .map_err(|_| "failed to read backup resource".to_string())?;
                        if count == 0 {
                            break;
                        }
                        written += count as u64;
                        total_resource_bytes += count as u64;
                        if written > size || total_resource_bytes > MAX_TOTAL {
                            return Err("backup resource changed or exceeds size limit".into());
                        }
                        encoder
                            .resource_data(&buffer[..count])
                            .map_err(encode_error)?;
                    }
                    if written != size {
                        return Err("backup resource changed while reading".into());
                    }
                    encoder.resource_end().map_err(encode_error)?;
                    paths.insert(path.into(), id);
                    Ok(resource_token(id))
                })
                .map_err(invalid)?;
                let line = serde_json::to_vec(&item)?;
                record_bytes += line.len() as u64 + 1;
                if line.len() as u64 >= MAX_LINE
                    || record_bytes > MAX_RECORDS
                    || item_count >= MAX_ITEMS
                {
                    return Err(invalid("backup record limit exceeded".into()));
                }
                let mut data = Zeroizing::new(Vec::with_capacity(line.len() + 1));
                data.extend_from_slice(&line);
                data.push(b'\n');
                for chunk in data.chunks(codec::MAX_CHUNK) {
                    encoder
                        .record_chunk(chunk)
                        .map_err(|error| invalid(encode_error(error)))?;
                }
                item_count += 1;
                record_count += 1;
                Ok(())
            })
            .map_err(err)?;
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
            metadata.visit_lines(|line| {
                if line.len() as u64 >= MAX_LINE
                    || record_bytes + line.len() as u64 + 1 > MAX_RECORDS
                {
                    return Err("backup record limit exceeded".into());
                }
                record_bytes += line.len() as u64 + 1;
                let mut data = Zeroizing::new(Vec::with_capacity(line.len() + 1));
                data.extend_from_slice(line);
                data.push(b'\n');
                for chunk in data.chunks(codec::MAX_CHUNK) {
                    encoder.record_chunk(chunk).map_err(encode_error)?;
                }
                record_count += 1;
                Ok(())
            })?;
        }
        progress(OperationPhase::Creating, item_count as u64, None)?;
        encoder.finish(record_count).map_err(encode_error)?;
        progress(
            OperationPhase::Creating,
            item_count as u64,
            Some(item_count as u64),
        )?;
        Ok(())
    })
}

struct ResourceInfo {
    extension: String,
    size: u64,
    sha256: [u8; 32],
}

struct Validated {
    scratch: Scratch,
    items: Vec<ClipboardItem>,
    resources: HashMap<u32, ResourceInfo>,
    needed: BTreeSet<(bool, u32)>,
    metadata: metadata::RestoreMetadata,
    record_count: u64,
    preview: BackupPreview,
}

struct RecordSink<'a> {
    database: &'a Database,
    restore: bool,
    referenced: &'a mut BTreeSet<(bool, u32)>,
    items: &'a mut Vec<ClipboardItem>,
    identities: &'a mut metadata::ItemIdentities,
    hashes: &'a mut BTreeSet<(ClipboardKind, String)>,
    duplicates: &'a mut usize,
    item_count: &'a mut usize,
}

impl RecordSink<'_> {
    fn accept(&mut self, raw: &[u8]) -> Result<(), String> {
        let mut item: ClipboardItem =
            serde_json::from_slice(raw).map_err(|_| "invalid backup record".to_string())?;
        Database::validate_restore_items(std::slice::from_ref(&item)).map_err(err)?;
        if self.identities.contains_key(&item.id)
            || !self.hashes.insert((item.kind, item.content_hash.clone()))
        {
            return Err("duplicate record identity in backup".into());
        }
        let image = item.kind == ClipboardKind::Image;
        remap_item(&mut item, &mut |token| {
            let id = parse_resource_token(token)
                .ok_or_else(|| "invalid backup resource reference".to_string())?;
            self.referenced.insert((image, id));
            Ok(token.to_owned())
        })?;
        if self
            .database
            .content_exists(item.kind, &item.content_hash)
            .map_err(err)?
        {
            *self.duplicates += 1;
        } else if self.database.get_item(&item.id).map_err(err)?.is_some() {
            return Err(format!(
                "record id conflicts with local content: {}",
                item.id
            ));
        }
        self.identities.insert(
            item.id.clone(),
            metadata::ItemIdentity {
                kind: item.kind,
                content_hash: item.content_hash.clone(),
            },
        );
        *self.item_count += 1;
        if *self.item_count > MAX_ITEMS {
            return Err("too many records".into());
        }
        // A preview needs identities/counts, never the complete clipboard bodies.
        if self.restore {
            self.items.push(item);
        }
        Ok(())
    }
}

fn validate(
    path: &Path,
    password: &str,
    database: &Database,
    mode: ValidationMode,
    progress: Progress<'_>,
) -> Result<Validated, String> {
    progress(OperationPhase::Validating, 0, None)?;
    let scratch = Scratch::at(&std::env::temp_dir())?;
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(scratch.0.join("backup.cipher"))
        .map_err(err)?;
    let (_, fingerprint) = transfer(
        File::open(path).map_err(err)?,
        &mut file,
        MAX_CIPHERTEXT,
        progress,
    )?;
    file.seek(SeekFrom::Start(0)).map_err(err)?;
    let mut decoder =
        codec::Decoder::new(file, password).map_err(|_| codec::AUTH_FAILED.to_string())?;
    // Check cancellation after the KDF and before any frame is interpreted.
    progress(OperationPhase::Validating, 0, None)?;
    let restore = matches!(mode, ValidationMode::Restore);
    let mut resources = HashMap::<u32, ResourceInfo>::new();
    let mut referenced = BTreeSet::<(bool, u32)>::new();
    let mut current_resource: Option<u32> = None;
    let mut items = Vec::new();
    let mut identities = metadata::ItemIdentities::new();
    let mut hashes = BTreeSet::new();
    let mut duplicates = 0usize;
    let mut item_count = 0usize;
    let mut record_lines = 0u64;
    let mut metadata_started = false;
    let mut metadata_validator = metadata::MetadataValidator::new(restore);
    let mut line = Zeroizing::new(Vec::<u8>::new());
    let mut record_stream_bytes = 0u64;
    let mut resource_stream_bytes = 0u64;
    let mut final_counts: Option<(u64, u64, u64, u64)> = None;
    while let Some(frame) = decoder
        .next_frame()
        .map_err(|_| codec::AUTH_FAILED.to_string())?
    {
        progress(OperationPhase::Validating, record_lines, None)?;
        match frame {
            codec::Frame::Record { data } => {
                record_stream_bytes += data.len() as u64;
                let mut rest: &[u8] = &data;
                while let Some(index) = rest.iter().position(|byte| *byte == b'\n') {
                    let (head, tail) = rest.split_at(index);
                    if line.len() as u64 + head.len() as u64 + 1 > MAX_LINE {
                        return Err("record exceeds size limit".into());
                    }
                    line.extend_from_slice(head);
                    if metadata::is_metadata_line(&line) {
                        metadata_started = true;
                        metadata_validator.accept_line(&line, &identities)?;
                    } else if metadata_started {
                        return Err("backup metadata must follow records".into());
                    } else {
                        let mut sink = RecordSink {
                            database,
                            restore,
                            referenced: &mut referenced,
                            items: &mut items,
                            identities: &mut identities,
                            hashes: &mut hashes,
                            duplicates: &mut duplicates,
                            item_count: &mut item_count,
                        };
                        sink.accept(&line)?;
                    }
                    record_lines += 1;
                    line.clear();
                    rest = &tail[1..];
                }
                if line.len() as u64 + rest.len() as u64 > MAX_LINE {
                    return Err("record exceeds size limit".into());
                }
                line.extend_from_slice(rest);
            }
            codec::Frame::ResourceStart {
                id,
                size,
                extension,
            } => {
                resources.insert(
                    id,
                    ResourceInfo {
                        extension,
                        size,
                        sha256: [0u8; 32],
                    },
                );
                current_resource = Some(id);
            }
            codec::Frame::ResourceData { .. } => {}
            codec::Frame::ResourceEnd { bytes, sha256 } => {
                let id = current_resource
                    .take()
                    .ok_or_else(|| codec::AUTH_FAILED.to_string())?;
                let info = resources
                    .get_mut(&id)
                    .ok_or_else(|| codec::AUTH_FAILED.to_string())?;
                if bytes != info.size {
                    return Err("backup resource size does not match its declaration".into());
                }
                info.sha256 = sha256;
                resource_stream_bytes += bytes;
            }
            codec::Frame::Final {
                record_count,
                resource_count,
                record_bytes,
                resource_bytes,
            } => {
                progress(OperationPhase::Validating, record_lines, Some(record_count))?;
                final_counts = Some((record_count, resource_count, record_bytes, resource_bytes));
            }
        }
    }
    let Some((record_count, resource_count, final_record_bytes, final_resource_bytes)) =
        final_counts
    else {
        return Err(codec::AUTH_FAILED.to_string());
    };
    if !line.is_empty() {
        return Err("backup record stream is truncated".into());
    }
    if record_lines != record_count {
        return Err("record count does not match encrypted backup".into());
    }
    if resources.len() as u64 != resource_count {
        return Err("resource count does not match encrypted backup".into());
    }
    if record_stream_bytes != final_record_bytes || resource_stream_bytes != final_resource_bytes {
        return Err("encrypted backup counters are inconsistent".into());
    }
    for (_, id) in &referenced {
        if !resources.contains_key(id) {
            return Err("resource missing from backup".into());
        }
    }
    let needed = if restore { referenced } else { BTreeSet::new() };
    let preview = BackupPreview {
        fingerprint: fingerprint.clone(),
        item_count,
        duplicate_count: duplicates,
        resource_count: resources.len(),
        resource_bytes: resource_stream_bytes,
    };
    let metadata = metadata_validator.finish();
    Ok(Validated {
        scratch,
        items,
        resources,
        needed,
        metadata,
        record_count,
        preview,
    })
}

pub(super) fn preview(
    path: &Path,
    password: Option<&str>,
    database: &Database,
    progress: Progress<'_>,
) -> Result<BackupPreview, String> {
    let password = require_password(password)?;
    Ok(validate(path, password, database, ValidationMode::Preview, progress)?.preview)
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

static STAGE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Managed-root staging file. It is removed on drop unless published.
struct Staged {
    image: bool,
    target: PathBuf,
    temporary: PathBuf,
    file: Option<File>,
    bytes: u64,
    hash: Sha256,
}

impl Staged {
    fn create(root: &Path, target: PathBuf, image: bool) -> Result<Self, String> {
        fs::create_dir_all(root).map_err(err)?;
        let temporary = root.join(format!(
            ".clipboard-restore-{}-{}.tmp",
            std::process::id(),
            STAGE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(err)?;
        Ok(Self {
            image,
            target,
            temporary,
            file: Some(file),
            bytes: 0,
            hash: Sha256::new(),
        })
    }

    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        self.bytes += data.len() as u64;
        if self.bytes > MAX_RESOURCE {
            return Err("restored resource exceeds size limit".into());
        }
        let file = self
            .file
            .as_mut()
            .ok_or("restored resource is not staged")?;
        file.write_all(data).map_err(err)?;
        self.hash.update(data);
        Ok(())
    }

    fn publish(mut self) -> Result<PathBuf, String> {
        let file = self.file.take().ok_or("restored resource is not staged")?;
        file.sync_all().map_err(err)?;
        drop(file);
        crate::storage::replace_file(&self.temporary, &self.target).map_err(err)?;
        Ok(self.target.clone())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        self.file.take();
        let _ = fs::remove_file(&self.temporary);
    }
}

fn publish_resources(
    validated: &Validated,
    password: &str,
    paths: &StoragePaths,
    prefix: &uuid::Uuid,
    published: &mut Published,
    published_paths: &mut HashMap<(bool, u32), String>,
    progress: Progress<'_>,
) -> Result<(), String> {
    progress(OperationPhase::Restoring, 0, None)?;
    let file = File::open(validated.scratch.0.join("backup.cipher")).map_err(err)?;
    let mut decoder =
        codec::Decoder::new(file, password).map_err(|_| codec::AUTH_FAILED.to_string())?;
    let mut active = Vec::<Staged>::new();
    let mut current: Option<u32> = None;
    let mut record_bytes = 0u64;
    let mut resource_bytes = 0u64;
    let mut resource_count = 0u64;
    let mut final_seen = false;
    while let Some(frame) = decoder
        .next_frame()
        .map_err(|_| codec::AUTH_FAILED.to_string())?
    {
        progress(
            OperationPhase::Restoring,
            published_paths.len() as u64,
            None,
        )?;
        match frame {
            codec::Frame::Record { data } => record_bytes += data.len() as u64,
            codec::Frame::ResourceStart {
                id,
                size,
                extension,
            } => {
                current = Some(id);
                let info = validated.resources.get(&id).ok_or_else(|| {
                    "encrypted backup changed between validation and restore".to_string()
                })?;
                if info.size != size || info.extension != extension {
                    return Err("encrypted backup changed between validation and restore".into());
                }
                for image in [true, false] {
                    if !validated.needed.contains(&(image, id)) {
                        continue;
                    }
                    let root = if image { &paths.images } else { &paths.files };
                    let target = root.join(format!("backup-{prefix}-{id}.{}", info.extension));
                    active.push(Staged::create(root, target, image)?);
                }
            }
            codec::Frame::ResourceData { data } => {
                for staged in &mut active {
                    progress(OperationPhase::Transferring, staged.bytes, None)?;
                    staged.write(&data)?;
                }
            }
            codec::Frame::ResourceEnd { bytes, sha256 } => {
                let id = current
                    .take()
                    .ok_or_else(|| codec::AUTH_FAILED.to_string())?;
                let info = validated.resources.get(&id).ok_or_else(|| {
                    "encrypted backup changed between validation and restore".to_string()
                })?;
                if bytes != info.size || sha256 != info.sha256 {
                    return Err("encrypted backup changed between validation and restore".into());
                }
                for staged in active.drain(..) {
                    let digest = staged.hash.clone().finalize();
                    if staged.bytes != info.size || digest[..] != sha256[..] {
                        return Err("restored resource checksum mismatch".into());
                    }
                    let image = staged.image;
                    let target = staged.publish()?;
                    published.paths.push(target.clone());
                    published_paths.insert((image, id), target.to_string_lossy().into_owned());
                }
                resource_bytes += bytes;
                resource_count += 1;
            }
            codec::Frame::Final {
                record_count,
                resource_count: final_resources,
                record_bytes: final_record_bytes,
                resource_bytes: final_resource_bytes,
            } => {
                if record_count != validated.record_count
                    || final_resources != resource_count
                    || final_record_bytes != record_bytes
                    || final_resource_bytes != resource_bytes
                {
                    return Err("encrypted backup changed between validation and restore".into());
                }
                final_seen = true;
            }
        }
    }
    if !final_seen || published_paths.len() != validated.needed.len() {
        return Err("missing restored resource".into());
    }
    Ok(())
}

pub(super) fn restore(
    path: &Path,
    fingerprint: &str,
    password: Option<&str>,
    database: &Database,
    paths: &StoragePaths,
    progress: Progress<'_>,
) -> Result<RestoreOutcome, String> {
    let password = require_password(password)?;
    let _resource_publication = database.begin_resource_write().map_err(|e| e.to_string())?;
    let mut validated = validate(path, password, database, ValidationMode::Restore, progress)?;
    if validated.preview.fingerprint != fingerprint {
        return Err("backup changed since preview; preview it again".into());
    }
    let mut published = Published {
        paths: Vec::new(),
        committed: false,
    };
    let prefix = uuid::Uuid::new_v4();
    let mut published_paths = HashMap::<(bool, u32), String>::new();
    publish_resources(
        &validated,
        password,
        paths,
        &prefix,
        &mut published,
        &mut published_paths,
        progress,
    )?;
    for item in &mut validated.items {
        let image = item.kind == ClipboardKind::Image;
        remap_item(item, &mut |token| {
            let id = parse_resource_token(token)
                .ok_or_else(|| "invalid backup resource reference".to_string())?;
            published_paths
                .get(&(image, id))
                .cloned()
                .ok_or_else(|| "missing restored resource".to_string())
        })?;
    }
    let result = database
        .restore_backup_transactional_with_progress(
            &validated.items,
            &validated.metadata.ocr_results,
            &validated.metadata.tag_colors,
            |completed, total| {
                progress(OperationPhase::Applying, completed, Some(total)).map_err(invalid)
            },
        )
        .map_err(err)?;
    published.committed = result.items.imported_count > 0;
    let metadata = validated.metadata;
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

#[cfg(test)]
mod tests {
    use super::super::tests::{assert_no_published_resources, item};
    use super::super::{
        BackupFormat, SCRATCH_MARKER, cleanup_stale_backup_scratch_in, create_backup_with_progress,
        create_with_progress, inspect_backup, preview_backup_with_progress,
        restore_backup_with_progress,
    };
    use super::*;
    use std::time::Duration;

    const PASSWORD: &str = "synthetic encrypted backup password";
    const AUTH_FAILED: &str = "wrong password or damaged backup";

    fn create_encrypted(database: &Database, target: &Path) -> u64 {
        create_backup_with_progress(
            database,
            None,
            target,
            Some(PASSWORD),
            &mut |_, _, _| Ok(()),
        )
        .unwrap()
    }

    fn preview_encrypted(path: &Path, database: &Database) -> BackupPreview {
        preview_backup_with_progress(path, Some(PASSWORD), database, &mut |_, _, _| Ok(())).unwrap()
    }

    fn restore_encrypted(
        path: &Path,
        fingerprint: &str,
        database: &Database,
        paths: &StoragePaths,
    ) -> ImportSummary {
        restore_backup_with_progress(
            path,
            fingerprint,
            Some(PASSWORD),
            database,
            paths,
            &mut |_, _, _| Ok(()),
        )
        .unwrap()
        .summary
    }

    #[test]
    fn encrypted_backup_roundtrip_restores_media_rich_text_and_skips_duplicates() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let source = Database::open_in_memory().unwrap();
        let secret = b"synthetic secret image bytes";
        let binary = root.0.join("private-image-name.png");
        fs::write(&binary, secret).unwrap();
        let image = item(
            "image",
            ClipboardKind::Image,
            Some(binary.to_string_lossy().into()),
        );
        let text = item("text", ClipboardKind::Text, None);
        let mut files = item("files", ClipboardKind::File, image.resource_path.clone());
        files.text_content = Some(serde_json::json!([binary]).to_string());
        files.metadata_json = Some(
            serde_json::json!({
                "tags": ["manual"],
                "files": [{
                    "name": "secret-file.txt",
                    "storagePath": binary,
                    "originalPath": "Z:/foreign/original.png"
                }]
            })
            .to_string(),
        );
        for entry in [&image, &text, &files] {
            source.save_item(entry).unwrap();
        }
        let archive = root.0.join("bundle.clipbackup");
        let bytes = create_encrypted(&source, &archive);
        assert_eq!(bytes, fs::metadata(&archive).unwrap().len());
        assert_eq!(inspect_backup(&archive).unwrap(), BackupFormat::Encrypted);
        let ciphertext = fs::read(&archive).unwrap();
        assert!(ciphertext.starts_with(b"CLIPENC2"));
        for secret in [
            secret.as_slice(),
            "image 中文".as_bytes(),
            b"original\r\ntext",
            b"private-image-name.png",
            b"secret-file.txt",
            PASSWORD.as_bytes(),
        ] {
            assert!(
                !ciphertext
                    .windows(secret.len())
                    .any(|window| window == secret)
            );
        }
        fs::remove_file(&binary).unwrap();
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let checked = preview_encrypted(&archive, &target);
        assert_eq!(
            (
                checked.item_count,
                checked.duplicate_count,
                checked.resource_count,
                checked.resource_bytes
            ),
            (3, 0, 1, secret.len() as u64)
        );
        assert_eq!(target.item_count().unwrap(), 0);
        let summary = restore_encrypted(&archive, &checked.fingerprint, &target, &paths);
        assert_eq!(summary.imported_count, 3);
        let restored = target.get_item("image").unwrap().unwrap();
        let path = Path::new(restored.resource_path.as_ref().unwrap());
        assert!(path.starts_with(&paths.images));
        assert_eq!(fs::read(path).unwrap(), secret);
        assert_eq!(restored.preview_path, None);
        assert!(!path.to_string_lossy().contains("private-image-name"));
        let restored_text = target.get_item("text").unwrap().unwrap();
        assert_eq!(restored_text.text_content, text.text_content);
        assert_eq!(restored_text.html_content, text.html_content);
        assert_eq!(restored_text.rtf_content, text.rtf_content);
        assert_eq!(restored_text.metadata_json, text.metadata_json);
        let restored_files = target.get_item("files").unwrap().unwrap();
        let metadata: serde_json::Value =
            serde_json::from_str(restored_files.metadata_json.as_ref().unwrap()).unwrap();
        assert_eq!(
            metadata["files"][0]["storagePath"],
            metadata["files"][0]["originalPath"]
        );
        let file_path = metadata["files"][0]["storagePath"].as_str().unwrap();
        assert!(Path::new(file_path).starts_with(&paths.files));
        assert_eq!(fs::read(file_path).unwrap(), secret);
        assert_eq!(
            restored_files.text_content,
            Some(serde_json::json!([file_path]).to_string())
        );
        let checked = preview_encrypted(&archive, &target);
        assert_eq!(checked.duplicate_count, 3);
        let summary = restore_encrypted(&archive, &checked.fingerprint, &target, &paths);
        assert_eq!((summary.imported_count, summary.skipped_count), (0, 3));
        assert_eq!(target.item_count().unwrap(), 3);
    }

    #[test]
    fn encrypted_backup_rejects_wrong_password_tampering_and_preserves_destination() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let database = Database::open_in_memory().unwrap();
        database
            .save_item(&item("text", ClipboardKind::Text, None))
            .unwrap();
        let archive = root.0.join("bundle.clipbackup");
        fs::write(&archive, b"previous backup").unwrap();
        let error =
            create_backup_with_progress(&database, None, &archive, Some(""), &mut |_, _, _| Ok(()))
                .unwrap_err();
        assert!(error.contains("required"));
        assert_eq!(fs::read(&archive).unwrap(), b"previous backup");
        let mut creating_calls = 0;
        let error = create_backup_with_progress(
            &database,
            None,
            &archive,
            Some(PASSWORD),
            &mut |phase, completed, total| {
                if matches!(phase, OperationPhase::Creating) && completed == 0 && total.is_none() {
                    creating_calls += 1;
                    if creating_calls == 2 {
                        return Err("operation cancelled".into());
                    }
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.contains("cancelled"));
        assert_eq!(fs::read(&archive).unwrap(), b"previous backup");

        create_encrypted(&database, &archive);
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let error = preview_backup_with_progress(
            &archive,
            Some("wrong synthetic password"),
            &target,
            &mut |_, _, _| Ok(()),
        )
        .unwrap_err();
        assert_eq!(error, AUTH_FAILED);
        assert!(!error.contains(PASSWORD));
        let error = preview_backup_with_progress(&archive, None, &target, &mut |_, _, _| Ok(()))
            .unwrap_err();
        assert!(error.contains("required"));
        let checked = preview_encrypted(&archive, &target);
        let error = restore_backup_with_progress(
            &archive,
            "stale fingerprint",
            Some(PASSWORD),
            &target,
            &paths,
            &mut |_, _, _| Ok(()),
        )
        .unwrap_err();
        assert!(error.contains("changed"));
        let ciphertext = fs::read(&archive).unwrap();
        let damaged = root.0.join("damaged.clipbackup");
        for index in [8usize, 9, 41, 49, 53, ciphertext.len() - 1] {
            let mut bytes = ciphertext.clone();
            bytes[index] ^= 1;
            fs::write(&damaged, &bytes).unwrap();
            assert_eq!(
                preview_backup_with_progress(&damaged, Some(PASSWORD), &target, &mut |_, _, _| Ok(
                    ()
                ))
                .unwrap_err(),
                AUTH_FAILED,
                "byte {index}"
            );
        }
        for length in [8usize, 48, 49, ciphertext.len() - 1] {
            fs::write(&damaged, &ciphertext[..length]).unwrap();
            assert_eq!(
                preview_backup_with_progress(&damaged, Some(PASSWORD), &target, &mut |_, _, _| Ok(
                    ()
                ))
                .unwrap_err(),
                AUTH_FAILED,
                "length {length}"
            );
        }
        let mut appended = ciphertext.clone();
        appended.push(0);
        fs::write(&damaged, &appended).unwrap();
        assert_eq!(
            preview_backup_with_progress(&damaged, Some(PASSWORD), &target, &mut |_, _, _| Ok(()))
                .unwrap_err(),
            AUTH_FAILED
        );
        let mut bad_magic = ciphertext;
        bad_magic[0] ^= 1;
        fs::write(&damaged, &bad_magic).unwrap();
        assert!(
            preview_backup_with_progress(&damaged, Some(PASSWORD), &target, &mut |_, _, _| Ok(()))
                .unwrap_err()
                .contains("unsupported")
        );
        assert_eq!(target.item_count().unwrap(), 0);
        assert_no_published_resources(&paths);
        assert_eq!(
            restore_encrypted(&archive, &checked.fingerprint, &target, &paths).imported_count,
            1
        );
    }

    #[test]
    fn encrypted_backup_handles_empty_and_chunk_boundaries() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let empty = Database::open_in_memory().unwrap();
        let empty_archive = root.0.join("empty.clipbackup");
        create_encrypted(&empty, &empty_archive);
        let target = Database::open_in_memory().unwrap();
        let checked = preview_encrypted(&empty_archive, &target);
        assert_eq!(
            (
                checked.item_count,
                checked.resource_count,
                checked.resource_bytes
            ),
            (0, 0, 0)
        );
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let summary = restore_encrypted(&empty_archive, &checked.fingerprint, &target, &paths);
        assert_eq!((summary.imported_count, summary.skipped_count), (0, 0));
        assert_eq!(target.item_count().unwrap(), 0);

        let source = Database::open_in_memory().unwrap();
        let exact = vec![b'a'; codec::MAX_CHUNK];
        let over = vec![b'b'; codec::MAX_CHUNK + 1];
        let first = root.0.join("exact.bin");
        let second = root.0.join("over.bin");
        fs::write(&first, &exact).unwrap();
        fs::write(&second, &over).unwrap();
        let exact_item = item(
            "exact",
            ClipboardKind::Image,
            Some(first.to_string_lossy().into()),
        );
        let mut over_item = item(
            "over",
            ClipboardKind::File,
            Some(second.to_string_lossy().into()),
        );
        over_item.text_content = Some(serde_json::json!([second]).to_string());
        over_item.metadata_json = Some(
            serde_json::json!({"files": [{
                "name": "over.bin", "storagePath": second, "originalPath": second
            }]})
            .to_string(),
        );
        let mut large_text = item("large-text", ClipboardKind::Text, None);
        large_text.text_content = Some("c".repeat(codec::MAX_CHUNK + 4096));
        source.save_item(&exact_item).unwrap();
        source.save_item(&over_item).unwrap();
        source.save_item(&large_text).unwrap();
        let archive = root.0.join("boundary.clipbackup");
        create_encrypted(&source, &archive);
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target-boundary")).unwrap();
        let checked = preview_encrypted(&archive, &target);
        assert_eq!((checked.item_count, checked.resource_count), (3, 2));
        assert_eq!(checked.resource_bytes, (exact.len() + over.len()) as u64);
        fs::remove_file(&first).unwrap();
        fs::remove_file(&second).unwrap();
        let summary = restore_encrypted(&archive, &checked.fingerprint, &target, &paths);
        assert_eq!(summary.imported_count, 3);
        let restored = target.get_item("exact").unwrap().unwrap();
        assert_eq!(
            fs::read(restored.resource_path.as_ref().unwrap()).unwrap(),
            exact
        );
        let restored = target.get_item("over").unwrap().unwrap();
        let metadata: serde_json::Value =
            serde_json::from_str(restored.metadata_json.as_ref().unwrap()).unwrap();
        assert_eq!(
            fs::read(metadata["files"][0]["storagePath"].as_str().unwrap()).unwrap(),
            over
        );
        assert_eq!(
            target.get_item("large-text").unwrap().unwrap().text_content,
            large_text.text_content
        );
    }

    #[test]
    fn encrypted_backup_cancellation_and_failed_restore_cleanup() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let source = Database::open_in_memory().unwrap();
        let binary = root.0.join("asset.png");
        fs::write(&binary, vec![0u8; 128 * 1024]).unwrap();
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
        fs::write(&archive, b"previous backup").unwrap();
        let error = create_backup_with_progress(
            &source,
            None,
            &archive,
            Some(PASSWORD),
            &mut |phase, completed, _| {
                if matches!(phase, OperationPhase::Transferring) && completed >= 64 * 1024 {
                    return Err("operation cancelled".into());
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.contains("cancelled"));
        assert_eq!(fs::read(&archive).unwrap(), b"previous backup");
        create_encrypted(&source, &archive);
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let checked = preview_encrypted(&archive, &target);
        let error = preview_backup_with_progress(
            &archive,
            Some(PASSWORD),
            &target,
            &mut |phase, completed, total| {
                if matches!(phase, OperationPhase::Validating) && total == Some(2) && completed == 2
                {
                    return Err("operation cancelled".into());
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.contains("cancelled"));
        let error = restore_backup_with_progress(
            &archive,
            &checked.fingerprint,
            Some(PASSWORD),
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
        target
            .with_connection(|connection| {
                connection.execute_batch(
                    "CREATE TRIGGER reject_a BEFORE INSERT ON clipboard_items WHEN NEW.id = 'a' BEGIN SELECT RAISE(ABORT, 'injected'); END;",
                )?;
                Ok(())
            })
            .unwrap();
        assert!(
            restore_backup_with_progress(
                &archive,
                &checked.fingerprint,
                Some(PASSWORD),
                &target,
                &paths,
                &mut |_, _, _| Ok(())
            )
            .is_err()
        );
        assert_eq!(target.item_count().unwrap(), 0);
        assert_no_published_resources(&paths);
    }

    #[test]
    fn stale_backup_scratch_cleanup_removes_only_owned_stale_directories() {
        let parent =
            std::env::temp_dir().join(format!("clipboard-backup-cleanup-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&parent).unwrap();
        let owned = Scratch::at(&parent).unwrap();
        let owned_path = owned.0.clone();
        assert!(cleanup_stale_backup_scratch_in(&parent, Duration::from_secs(3600)).is_empty());
        assert!(owned_path.exists());
        assert!(cleanup_stale_backup_scratch_in(&parent, Duration::ZERO).is_empty());
        assert!(!owned_path.exists());
        drop(owned);
        let fake = parent.join("clipboard-backup-fake");
        fs::create_dir_all(&fake).unwrap();
        let wrong_marker = parent.join("clipboard-backup-wrong-marker");
        fs::create_dir_all(&wrong_marker).unwrap();
        fs::write(wrong_marker.join(SCRATCH_MARKER), b"other").unwrap();
        let file_lookalike = parent.join("clipboard-backup-file");
        fs::write(&file_lookalike, b"keep").unwrap();
        let unrelated = parent.join("unrelated");
        fs::create_dir_all(&unrelated).unwrap();
        assert!(cleanup_stale_backup_scratch_in(&parent, Duration::ZERO).is_empty());
        assert!(fake.exists());
        assert!(wrong_marker.exists());
        assert!(file_lookalike.exists());
        assert!(unrelated.exists());
        assert!(
            cleanup_stale_backup_scratch_in(&parent.join("missing"), Duration::ZERO).is_empty()
        );
        fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn backup_dispatch_detects_format_and_preserves_legacy_zip() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let source = Database::open_in_memory().unwrap();
        let binary = root.0.join("legacy.png");
        fs::write(&binary, b"legacy zip bytes").unwrap();
        source
            .save_item(&item(
                "legacy",
                ClipboardKind::Image,
                Some(binary.to_string_lossy().into()),
            ))
            .unwrap();
        let zip = root.0.join("legacy.zip");
        create_with_progress(&source, &zip, &mut |_, _, _| Ok(())).unwrap();
        assert_eq!(inspect_backup(&zip).unwrap(), BackupFormat::Zip);
        let encrypted = root.0.join("encrypted.zip");
        create_encrypted(&source, &encrypted);
        assert_eq!(inspect_backup(&encrypted).unwrap(), BackupFormat::Encrypted);
        let legacy_dispatch = root.0.join("legacy-dispatch.clipbackup");
        create_backup_with_progress(&source, None, &legacy_dispatch, None, &mut |_, _, _| Ok(()))
            .unwrap();
        assert_eq!(inspect_backup(&legacy_dispatch).unwrap(), BackupFormat::Zip);
        fs::remove_file(&binary).unwrap();
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let checked =
            preview_backup_with_progress(&zip, Some(PASSWORD), &target, &mut |_, _, _| Ok(()))
                .unwrap();
        assert_eq!(checked.item_count, 1);
        let summary = restore_backup_with_progress(
            &zip,
            &checked.fingerprint,
            Some(PASSWORD),
            &target,
            &paths,
            &mut |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(summary.summary.imported_count, 1);
        let error = preview_backup_with_progress(&encrypted, None, &target, &mut |_, _, _| Ok(()))
            .unwrap_err();
        assert!(error.contains("required"));
        let unknown = root.0.join("unknown.clipbackup");
        fs::write(&unknown, b"not a backup").unwrap();
        assert!(
            inspect_backup(&unknown)
                .unwrap_err()
                .contains("unsupported")
        );
        assert!(
            preview_backup_with_progress(&unknown, Some(PASSWORD), &target, &mut |_, _, _| Ok(()))
                .unwrap_err()
                .contains("unsupported")
        );
    }

    fn write_resource(encoder: &mut codec::Encoder<File>, id: u32, extension: &str, data: &[u8]) {
        encoder
            .resource_start(id, data.len() as u64, extension)
            .unwrap();
        if !data.is_empty() {
            encoder.resource_data(data).unwrap();
        }
        encoder.resource_end().unwrap();
    }

    #[test]
    fn encrypted_backup_rejects_authenticated_streams_that_break_semantic_contracts() {
        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let archive = root.0.join("crafted.clipbackup");

        let record = serde_json::to_vec(&item("one", ClipboardKind::Text, None)).unwrap();
        let mut line = record.clone();
        line.push(b'\n');
        {
            let file = File::create(&archive).unwrap();
            let mut encoder = codec::Encoder::new(file, PASSWORD).unwrap();
            encoder.record_chunk(&line).unwrap();
            encoder.finish(2).unwrap();
        }
        assert!(
            preview_backup_with_progress(&archive, Some(PASSWORD), &target, &mut |_, _, _| Ok(()))
                .unwrap_err()
                .contains("record count")
        );

        let missing = item("missing", ClipboardKind::Image, Some(resource_token(9)));
        let mut line = serde_json::to_vec(&missing).unwrap();
        line.push(b'\n');
        {
            let file = File::create(&archive).unwrap();
            let mut encoder = codec::Encoder::new(file, PASSWORD).unwrap();
            encoder.record_chunk(&line).unwrap();
            encoder.finish(1).unwrap();
        }
        assert!(
            preview_backup_with_progress(&archive, Some(PASSWORD), &target, &mut |_, _, _| Ok(()))
                .unwrap_err()
                .contains("resource missing")
        );

        {
            let file = File::create(&archive).unwrap();
            let mut encoder = codec::Encoder::new(file, PASSWORD).unwrap();
            encoder.resource_start(1, 5, "bin").unwrap();
            encoder.resource_data(b"abc").unwrap();
            encoder.resource_end().unwrap();
            encoder.finish(0).unwrap();
        }
        assert!(
            preview_backup_with_progress(&archive, Some(PASSWORD), &target, &mut |_, _, _| Ok(()))
                .unwrap_err()
                .contains("declaration")
        );

        // A record may precede the resource it references; the whole stream is
        // authenticated before the reference is resolved.
        let crafted = item("crafted", ClipboardKind::Image, Some(resource_token(1)));
        let mut line = serde_json::to_vec(&crafted).unwrap();
        line.push(b'\n');
        {
            let file = File::create(&archive).unwrap();
            let mut encoder = codec::Encoder::new(file, PASSWORD).unwrap();
            encoder.record_chunk(&line).unwrap();
            write_resource(&mut encoder, 1, "png", b"crafted resource");
            encoder.finish(1).unwrap();
        }
        let checked = preview_encrypted(&archive, &target);
        assert_eq!(
            (
                checked.item_count,
                checked.resource_count,
                checked.resource_bytes
            ),
            (1, 1, 16)
        );
        let summary = restore_encrypted(&archive, &checked.fingerprint, &target, &paths);
        assert_eq!(summary.imported_count, 1);
        let restored = target.get_item("crafted").unwrap().unwrap();
        let path = restored.resource_path.as_ref().unwrap();
        assert!(Path::new(path).starts_with(&paths.images));
        assert_eq!(fs::read(path).unwrap(), b"crafted resource");
    }

    #[test]
    fn encrypted_backup_roundtrips_metadata_and_validates_record_order() {
        use crate::config::{AutoTagRule, SavedSearch, SavedSearchSortRule};
        use crate::domain::{OcrResult, OcrStatus, OcrTextBlock};
        use crate::storage::OcrRepository;

        let root = Scratch::at(&std::env::temp_dir()).unwrap();
        let source = Database::open_in_memory().unwrap();
        let image_path = root.0.join("source.png");
        fs::write(&image_path, b"synthetic ocr image").unwrap();
        let mut image = item(
            "image",
            ClipboardKind::Image,
            Some(image_path.to_string_lossy().into()),
        );
        image.content_hash = "hash-image".into();
        image.metadata_json = Some(r#"{"tags":["work"]}"#.into());
        source.save_item(&image).unwrap();
        source
            .save_ocr_result(&OcrResult {
                item_id: "image".into(),
                status: OcrStatus::Completed,
                engine: "tesseract".into(),
                model_version: "5.4".into(),
                language: Some("eng".into()),
                full_text: "encrypted ocr text".into(),
                blocks: vec![OcrTextBlock {
                    text: "encrypted ocr text".into(),
                    confidence: 0.75,
                    left: 3,
                    top: 4,
                    width: 50,
                    height: 60,
                }],
                image_hash: "hash-image".into(),
                created_at_ms: 10,
                completed_at_ms: Some(20),
                error_message: None,
            })
            .unwrap();
        assert!(source.set_tag_color("work", "#123abc").unwrap());
        let preferences = BackupPreferences {
            auto_tag_rules: vec![AutoTagRule {
                pattern: "TODO".into(),
                tag: "todo".into(),
                ..AutoTagRule::default()
            }],
            saved_searches: vec![SavedSearch {
                id: "saved".into(),
                name: "Saved".into(),
                query: "needle".into(),
                active_filter: "all".into(),
                tag_filter: None,
                source_app_filter: String::new(),
                date_filter: "all".into(),
                sort_rules: vec![SavedSearchSortRule {
                    field: "title".into(),
                    direction: "asc".into(),
                }],
            }],
        };
        let archive = root.0.join("encrypted.clipbackup");
        create_backup_with_progress(
            &source,
            Some(&preferences),
            &archive,
            Some(PASSWORD),
            &mut |_, _, _| Ok(()),
        )
        .unwrap();
        let target = Database::open_in_memory().unwrap();
        let paths = StoragePaths::initialize(root.0.join("target")).unwrap();
        let mut validating = Vec::new();
        let checked = preview_backup_with_progress(
            &archive,
            Some(PASSWORD),
            &target,
            &mut |phase, completed, total| {
                if matches!(phase, OperationPhase::Validating) && total.is_some() {
                    validating.push((completed, total));
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(checked.item_count, 1);
        assert_eq!(checked.resource_count, 1);
        assert_eq!(
            validating.last(),
            Some(&(3, Some(3))),
            "the final record count includes the item plus metadata lines"
        );
        let outcome = restore_backup_with_progress(
            &archive,
            &checked.fingerprint,
            Some(PASSWORD),
            &target,
            &paths,
            &mut |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(outcome.summary.imported_count, 1);
        assert_eq!(outcome.restored_ocr_count, 1);
        assert_eq!(outcome.restored_tag_color_count, 1);
        assert_eq!(
            outcome.preferences.auto_tag_rules,
            preferences.auto_tag_rules
        );
        assert_eq!(
            outcome.preferences.saved_searches,
            preferences.saved_searches
        );
        let restored = target.get_ocr_result("image").unwrap().unwrap();
        assert_eq!(restored.status, OcrStatus::Completed);
        assert_eq!(restored.full_text, "encrypted ocr text");
        assert_eq!(restored.blocks.len(), 1);
        assert_eq!(restored.completed_at_ms, Some(20));
        let tags = target.list_all_tags().unwrap();
        assert_eq!(
            tags.iter().find(|tag| tag.name == "work").unwrap().color,
            "#123abc"
        );

        let item_line = |id: &str| {
            let mut line = serde_json::to_vec(&item(id, ClipboardKind::Text, None)).unwrap();
            line.push(b'\n');
            line
        };
        let settings_line: &[u8] =
            b"{\"clipboardBackupRecord\":\"settings\",\"data\":{\"tagColors\":[],\"autoTagRules\":[],\"savedSearches\":[]}}\n";
        let crafted = root.0.join("crafted.clipbackup");
        let write_stream = |lines: &[&[u8]], count: u64| {
            let file = File::create(&crafted).unwrap();
            let mut encoder = codec::Encoder::new(file, PASSWORD).unwrap();
            for line in lines {
                encoder.record_chunk(line).unwrap();
            }
            encoder.finish(count).unwrap();
        };
        let one = item_line("one");
        let two = item_line("two");
        write_stream(&[one.as_slice(), settings_line, two.as_slice()], 3);
        assert!(
            preview_backup_with_progress(&crafted, Some(PASSWORD), &target, &mut |_, _, _| Ok(()))
                .unwrap_err()
                .contains("metadata must follow records")
        );
        write_stream(
            &[b"{\"clipboardBackupRecord\":\"unknown\",\"data\":{}}\n".as_slice()],
            1,
        );
        assert!(
            preview_backup_with_progress(&crafted, Some(PASSWORD), &target, &mut |_, _, _| Ok(()))
                .unwrap_err()
                .contains("invalid backup metadata record")
        );
        write_stream(&[one.as_slice(), settings_line], 1);
        assert!(
            preview_backup_with_progress(&crafted, Some(PASSWORD), &target, &mut |_, _, _| Ok(()))
                .unwrap_err()
                .contains("record count")
        );
        write_stream(&[settings_line], 1);
        let checked = preview_encrypted(&crafted, &target);
        assert_eq!(checked.item_count, 0);
        let metadata_paths = StoragePaths::initialize(root.0.join("target-metadata-only")).unwrap();
        let outcome = restore_backup_with_progress(
            &crafted,
            &checked.fingerprint,
            Some(PASSWORD),
            &target,
            &metadata_paths,
            &mut |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(
            (
                outcome.summary.imported_count,
                outcome.summary.skipped_count
            ),
            (0, 0)
        );
        assert!(outcome.preferences.auto_tag_rules.is_empty());
        assert!(outcome.preferences.saved_searches.is_empty());
    }
}
