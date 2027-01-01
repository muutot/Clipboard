//! Item actions shared by the desktop, CLI and loopback API.
use crate::{
    domain::{ClipboardItem, ClipboardKind},
    storage::{ClipboardRepository, Database, StoragePaths},
};
use serde::Serialize;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "kebab-case")]
pub enum CopyError {
    ResourceMissing(String),
    /// The record no longer exists. Callers that track automatic cleanup can
    /// rewrite this into `Cleaned` when the id was removed by cleanup.
    NotFound(String),
    /// The record was removed by automatic cleanup, not by the user.
    Cleaned(String),
    Failed(String),
}
impl std::fmt::Display for CopyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ResourceMissing(message) => write!(f, "resource missing: {message}"),
            Self::NotFound(message) | Self::Cleaned(message) | Self::Failed(message) => {
                f.write_str(message)
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct CopyContext {
    pub paths: Option<StoragePaths>,
    pub self_trigger: Option<Arc<Mutex<crate::content::self_trigger::SelfTriggerGuard>>>,
}
impl CopyContext {
    pub fn write(&self, database: &Database, item: &ClipboardItem) -> Result<(), CopyError> {
        let platform = crate::platform::platform();
        match item.kind {
            ClipboardKind::Text | ClipboardKind::Link => {
                let text = item
                    .text_content
                    .as_deref()
                    .filter(|text| !text.is_empty())
                    .unwrap_or(&item.title);
                self.write_marked(text, || {
                    platform.write_clipboard_text_with_self_trigger(text)
                })
            }
            ClipboardKind::Image | ClipboardKind::File => {
                let paths = self.paths.as_ref().ok_or_else(|| {
                    CopyError::ResourceMissing("storage paths are not configured".into())
                })?;
                let files = resolve_clipboard_file_paths(item, paths, Some(database))?
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect::<Vec<_>>();
                let text = files.join("\n");
                if item.kind == ClipboardKind::Image {
                    match files.first().and_then(|path| std::fs::read(path).ok()) {
                        Some(image_bytes) => {
                            self.write_marked_media(&text, Some(("image", &image_bytes)), || {
                                platform.write_clipboard_image_and_files_with_self_trigger(
                                    &image_bytes,
                                    &files,
                                )
                            })
                        }
                        None => {
                            crate::log_warn!(
                                "[copy] image resource could not be read; writing file reference only"
                            );
                            self.write_marked(&text, || {
                                platform.write_clipboard_files_with_self_trigger(&files)
                            })
                        }
                    }
                } else {
                    self.write_marked(&text, || {
                        platform.write_clipboard_files_with_self_trigger(&files)
                    })
                }
            }
        }
    }
    fn write_marked(
        &self,
        text: &str,
        write: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), CopyError> {
        self.write_marked_media(text, None, write)
    }
    fn write_marked_media(
        &self,
        text: &str,
        media: Option<(&str, &[u8])>,
        write: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), CopyError> {
        let registrations = self.self_trigger.as_ref().and_then(|guard| {
            let mut guard = guard.lock().ok()?;
            let mut registrations = vec![guard.mark_clipboard_write(text)];
            if let Some((kind, data)) = media {
                registrations.push(guard.mark_media_write(kind, data));
            }
            Some(registrations)
        });
        let result = write();
        if result.is_err()
            && let (Some(guard), Some(registrations)) = (&self.self_trigger, registrations)
            && let Ok(mut guard) = guard.lock()
        {
            for registration in registrations {
                guard.cancel_registration(&registration);
            }
        }
        result.map_err(CopyError::Failed)
    }
}

/// The OS write decides copy success. A failed usage stamp is logged, and must
/// never turn an already successful clipboard write into a retryable failure.
pub fn copy_item_with(
    database: &Database,
    id: &str,
    write: impl FnOnce(&ClipboardItem) -> Result<(), CopyError>,
) -> Result<(ClipboardItem, bool), CopyError> {
    let mut item = database
        .get_item(id)
        .map_err(|e| CopyError::Failed(e.to_string()))?
        .ok_or_else(|| CopyError::NotFound(format!("item not found: {id}")))?;
    write(&item)?;
    let updated = match record_usage(database, id) {
        Ok(updated) => updated,
        Err(error) => {
            crate::log_warn!("[copy] clipboard written but usage could not be saved: {error}");
            false
        }
    };
    if updated && let Ok(Some(current)) = database.get_item(id) {
        item.last_used_at_ms = current.last_used_at_ms;
    }
    Ok((item, updated))
}
pub fn record_usage(database: &Database, id: &str) -> Result<bool, String> {
    database.set_last_used(id).map_err(|e| e.to_string())
}
#[derive(Clone, Copy)]
pub enum MembershipAction {
    Delete,
    Restore,
    Remove,
}
pub fn change_membership(
    database: &Database,
    id: &str,
    action: MembershipAction,
) -> Result<bool, String> {
    match action {
        MembershipAction::Delete => database.soft_delete(id),
        MembershipAction::Restore => database.restore_deleted(id),
        MembershipAction::Remove => database.permanently_delete(id),
    }
    .map_err(|e| e.to_string())
}

/// Resolves the existing local files behind an image/file record. Image items
/// use the stored png; file items re-reference the still-existing original
/// file for each entry when it matches the stored body (so pasting keeps the
/// original name) and fall back to
/// the managed storage copy / the record's resource path when the original is
/// gone or changed. When `database` is given and the original for a managed copy
/// is gone or changed,
/// the freshest other record sharing that managed file is consulted so the
/// pasted name stays the one from the most recent copy of the same content.
/// Pass-through files that exceed the copy-size limit keep their original
/// absolute location and are accepted here: the paths originate from the
/// record, never from the webview.
/// Directory captures also remain references to the original directory; only
/// file-kind records may resolve directories (images must be regular files).
///
/// The error type doubles as the command's rejection payload, so "the files are
/// gone" reaches the frontend as a distinct kind rather than as prose.
pub(crate) fn resolve_clipboard_file_paths(
    item: &ClipboardItem,
    paths: &StoragePaths,
    database: Option<&Database>,
) -> Result<Vec<std::path::PathBuf>, CopyError> {
    let mut candidates = Vec::new();
    match item.kind {
        ClipboardKind::Image => {
            if let Some(resource) = item.resource_path.as_deref() {
                candidates.push(resource.to_owned());
            }
        }
        ClipboardKind::File => {
            if let Some(entries) = file_metadata_entries(&item.metadata_json) {
                for (storage, original) in entries {
                    // OS clipboard semantics: re-reference the original file so
                    // the pasted copy keeps its original name instead of the
                    // managed (hash-named) storage copy. The managed copy stays
                    // the fallback when the original is missing or changed;
                    // with a database, the latest copy of the same content then
                    // donates its recorded original name.
                    if let (Some(original), Some(storage)) = (&original, &storage) {
                        let stored = resolve_stored_path(storage, paths, item.kind);
                        let digest = captured_storage_digest(&item.metadata_json, storage, paths);
                        if original_matches_stored(
                            std::path::Path::new(original),
                            &stored,
                            digest.as_deref(),
                        ) {
                            candidates.push(original.clone());
                            continue;
                        }
                    }
                    if let Some(storage) = storage {
                        if let Some(database) = database
                            && let Some(inherited) = latest_copied_original_path(
                                database,
                                &storage,
                                &item.id,
                                paths,
                                captured_storage_digest(&item.metadata_json, &storage, paths)
                                    .as_deref(),
                            )
                        {
                            candidates.push(inherited.to_string_lossy().to_string());
                            continue;
                        }
                        candidates.push(storage);
                    }
                }
            }
            if candidates.is_empty()
                && let Some(resource) = item.resource_path.as_deref()
            {
                candidates.push(resource.to_owned());
            }
        }
        _ => {
            return Err(CopyError::Failed(
                "clipboard item is not an image or file".to_owned(),
            ));
        }
    }

    let mut resolved = Vec::new();
    for candidate in &candidates {
        let path = resolve_stored_path(candidate, paths, item.kind);
        if is_copyable_path(&path, item.kind) {
            resolved.push(path);
        }
    }

    if resolved.is_empty() {
        return Err(CopyError::ResourceMissing(
            "clipboard item has no available files on disk".to_owned(),
        ));
    }
    Ok(resolved)
}

fn resolve_stored_path(
    value: &str,
    paths: &StoragePaths,
    kind: ClipboardKind,
) -> std::path::PathBuf {
    let raw = std::path::Path::new(value);
    if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        [&paths.images, &paths.files, &paths.storage]
            .iter()
            .map(|root| root.join(raw))
            .find(|candidate| is_copyable_path(candidate, kind))
            .unwrap_or_else(|| paths.storage.join(raw))
    }
}

/// Existing records can contain a foreign originalPath from older sync clients.
/// Existence alone cannot authorize using it instead of the captured body.
/// Pass-through captures (including directories) still refer to one path;
/// separate originals must be regular files matching the recorded snapshot.
/// Valid managed SHA-256 identities hash only the original; legacy entries
/// compare both bodies. Errors fall back to storage; memory and read lengths are bounded.
fn original_matches_stored(
    original: &std::path::Path,
    stored: &std::path::Path,
    digest: Option<&str>,
) -> bool {
    if original == stored {
        return is_copyable_path(original, ClipboardKind::File);
    }
    if let Some(digest) = digest {
        let hash_original = || -> std::io::Result<bool> {
            use sha2::{Digest, Sha256};
            use std::io::Read;
            let mut original = std::fs::File::open(original)?;
            let original_metadata = original.metadata()?;
            let stored_metadata = stored.metadata()?;
            if !original_metadata.is_file()
                || !stored_metadata.is_file()
                || original_metadata.len() != stored_metadata.len()
            {
                return Ok(false);
            }
            let mut remaining = original_metadata.len();
            let mut buffer = [0u8; 64 * 1024];
            let mut hash = Sha256::new();
            while remaining > 0 {
                let amount = remaining.min(buffer.len() as u64) as usize;
                original.read_exact(&mut buffer[..amount])?;
                hash.update(&buffer[..amount]);
                remaining -= amount as u64;
            }
            let mut tail = [0u8; 1];
            Ok(original.read(&mut tail)? == 0
                && hex::encode(hash.finalize()).eq_ignore_ascii_case(digest))
        };
        return hash_original().unwrap_or(false);
    }
    let compare = || -> std::io::Result<bool> {
        use std::io::Read;
        let mut original = std::fs::File::open(original)?;
        let mut stored = std::fs::File::open(stored)?;
        let original_metadata = original.metadata()?;
        let stored_metadata = stored.metadata()?;
        if !original_metadata.is_file()
            || !stored_metadata.is_file()
            || original_metadata.len() != stored_metadata.len()
        {
            return Ok(false);
        }
        let mut remaining = stored_metadata.len();
        let mut original_buffer = [0u8; 64 * 1024];
        let mut stored_buffer = [0u8; 64 * 1024];
        while remaining > 0 {
            let amount = remaining.min(original_buffer.len() as u64) as usize;
            original.read_exact(&mut original_buffer[..amount])?;
            stored.read_exact(&mut stored_buffer[..amount])?;
            if original_buffer[..amount] != stored_buffer[..amount] {
                return Ok(false);
            }
            remaining -= amount as u64;
        }
        let mut tail = [0u8; 1];
        Ok(original.read(&mut tail)? == 0 && stored.read(&mut tail)? == 0)
    };
    compare().unwrap_or(false)
}

fn is_copyable_path(path: &std::path::Path, kind: ClipboardKind) -> bool {
    path.metadata().is_ok_and(|metadata| {
        metadata.is_file() || (kind == ClipboardKind::File && metadata.is_dir())
    })
}

/// Locates the original file recorded by the most recent copy of the same
/// managed file (excluding `exclude_id`) and returns its path only when it
/// still matches the stored bytes. The original path can change independently
/// or come from older imported metadata; matching a managed path alone does
/// not prove that its original still carries the same content.
fn latest_copied_original_path(
    database: &Database,
    storage: &str,
    exclude_id: &str,
    paths: &StoragePaths,
    digest: Option<&str>,
) -> Option<std::path::PathBuf> {
    let record = database
        .latest_file_record_referencing_storage(storage, exclude_id)
        .ok()??;
    let original = file_metadata_entries(&record.metadata_json)?
        .into_iter()
        .find_map(
            |(entry_storage, entry_original)| match (entry_storage, entry_original) {
                (Some(entry_storage), Some(entry_original))
                    if entry_storage.as_str() == storage =>
                {
                    Some(entry_original)
                }
                _ => None,
            },
        )?;
    let path = std::path::PathBuf::from(&original);
    let stored = resolve_stored_path(storage, paths, ClipboardKind::File);
    (path.is_file() && original_matches_stored(&path, &stored, digest)).then_some(path)
}

/// The fast path uses only a recorded SHA-256 tied to a content-addressed
/// regular file inside managed storage. Legacy/renamed/imported paths retain
/// byte comparison. The name and metadata identify the published snapshot;
/// this is not a fresh integrity check of the managed body.
fn captured_storage_digest(
    metadata: &Option<String>,
    storage: &str,
    paths: &StoragePaths,
) -> Option<String> {
    let resolved = resolve_stored_path(storage, paths, ClipboardKind::File);
    let canonical = resolved.canonicalize().ok()?;
    if !canonical.is_file()
        || ![&paths.files, &paths.images].iter().any(|root| {
            root.canonicalize()
                .is_ok_and(|root| canonical.starts_with(root))
        })
    {
        return None;
    }
    let json: serde_json::Value = serde_json::from_str(metadata.as_deref()?).ok()?;
    let files = json.get("files")?.as_array()?;
    let entry = files.iter().find(|entry| {
        entry
            .get("storagePath")
            .or_else(|| entry.get("path"))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|value| value.trim() == storage)
    })?;
    let digest = entry.get("contentHash")?.as_str()?;
    if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let stem = canonical.file_stem()?.to_str()?;
    stem.eq_ignore_ascii_case(digest)
        .then(|| digest.to_ascii_lowercase())
}

/// Reads the `(storagePath, originalPath)` pair (legacy `path` for storage) of
/// each entry in the `files` array of the record's resource metadata. The
/// original path is optional: it is absent when the source is not a file on
/// disk (for example an in-memory screenshot).
pub(crate) fn file_metadata_entries(
    metadata_json: &Option<String>,
) -> Option<Vec<(Option<String>, Option<String>)>> {
    let json = metadata_json.as_deref()?;
    let parsed: serde_json::Value = serde_json::from_str(json).ok()?;
    let files = parsed.get("files")?.as_array()?;
    let mut entries = Vec::new();
    for file in files {
        let storage = file
            .get("storagePath")
            .or_else(|| file.get("path"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let original = file
            .get("originalPath")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        if storage.is_some() || original.is_some() {
            entries.push((storage, original));
        }
    }
    if entries.is_empty() {
        None
    } else {
        Some(entries)
    }
}

/// Broad invalidation is also used for changes committed by independent CLI/API
/// connections; their writes cannot reach the GUI's in-process event emitters.
pub(crate) fn invalidate_desktop(app: &tauri::AppHandle) {
    use tauri::{Emitter, Manager};
    if let Some(cache) = app.try_state::<crate::commands::clipboard::SearchResultCache>() {
        cache.clear();
    }
    if let Err(error) = app.emit(
        "clipboard-history-invalidated",
        crate::commands::clipboard::ClipboardHistoryInvalidated {
            deleted_ids: Vec::new(),
        },
    ) {
        crate::log_warn!("[items] unable to broadcast invalidation: {error}");
    }
}

pub(crate) struct ExternalChangeWorker {
    stop: std::sync::mpsc::Sender<()>,
    handle: Option<std::thread::JoinHandle<()>>,
}
impl ExternalChangeWorker {
    pub fn start(app: tauri::AppHandle) -> Result<Self, String> {
        use tauri::Manager;
        let mut last = app
            .state::<Database>()
            .data_version()
            .map_err(|e| e.to_string())?;
        let (stop, receiver) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("external-item-changes".into())
            .spawn(move || {
                while matches!(
                    receiver.recv_timeout(std::time::Duration::from_millis(500)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    match app.state::<Database>().data_version() {
                        Ok(version) if version != last => {
                            last = version;
                            invalidate_desktop(&app);
                        }
                        Ok(_) => {}
                        Err(error) => {
                            crate::log_warn!("[items] external change probe failed: {error}")
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }
    pub fn stop(&mut self) {
        let _ = self.stop.send(());
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
impl Drop for ExternalChangeWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record() -> ClipboardItem {
        crate::cli::build_text_clipboard_item(
            "full body".into(),
            ClipboardKind::Text,
            "test",
            "test",
        )
    }
    #[test]
    fn captured_digest_checks_original_changes_and_legacy_fallback() {
        let root = std::env::temp_dir().join(format!("copy-sha-{}", uuid::Uuid::new_v4()));
        let paths = StoragePaths::initialize(root.join("managed")).unwrap();
        let original = root.join("original.txt");
        std::fs::write(&original, b"captured").unwrap();
        let inputs = vec![original.to_string_lossy().into_owned()];
        let refs =
            crate::commands::capture::store_captured_file_references(&inputs, &paths.files, 1024);
        let mut row = record();
        row.kind = ClipboardKind::File;
        row.resource_path = Some(refs[0].storage_path.clone());
        row.metadata_json = Some(crate::commands::capture::captured_file_metadata(&refs));
        let stored = std::path::PathBuf::from(&refs[0].storage_path);
        assert!(
            captured_storage_digest(&row.metadata_json, &refs[0].storage_path, &paths).is_some()
        );
        assert_eq!(
            resolve_clipboard_file_paths(&row, &paths, None).unwrap(),
            vec![original.clone()]
        );
        // Equal size must not hide changed bytes.
        std::fs::write(&original, b"modified").unwrap();
        assert_eq!(
            resolve_clipboard_file_paths(&row, &paths, None).unwrap(),
            vec![stored.clone()]
        );
        std::fs::write(&original, b"captured").unwrap();
        let mut legacy: serde_json::Value =
            serde_json::from_str(row.metadata_json.as_deref().unwrap()).unwrap();
        legacy["files"][0]
            .as_object_mut()
            .unwrap()
            .remove("contentHash");
        row.metadata_json = Some(legacy.to_string());
        assert_eq!(
            resolve_clipboard_file_paths(&row, &paths, None).unwrap(),
            vec![original.clone()]
        );
        std::fs::write(&original, b"modified").unwrap();
        assert_eq!(
            resolve_clipboard_file_paths(&row, &paths, None).unwrap(),
            vec![stored]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn captured_digest_does_not_open_the_stored_body_for_reading() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_WRITE};
        let root = std::env::temp_dir().join(format!("copy-sha-lock-{}", uuid::Uuid::new_v4()));
        let paths = StoragePaths::initialize(root.join("managed")).unwrap();
        let original = root.join("original.txt");
        std::fs::write(&original, b"captured").unwrap();
        let inputs = vec![original.to_string_lossy().into_owned()];
        let refs =
            crate::commands::capture::store_captured_file_references(&inputs, &paths.files, 1024);
        let metadata = Some(crate::commands::capture::captured_file_metadata(&refs));
        let stored = std::path::PathBuf::from(&refs[0].storage_path);
        let digest = captured_storage_digest(&metadata, &refs[0].storage_path, &paths).unwrap();
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&stored)
            .unwrap();
        assert!(std::fs::File::open(&stored).is_err());
        assert!(original_matches_stored(&original, &stored, Some(&digest)));
        assert!(!original_matches_stored(&original, &stored, None));
        drop(locked);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn usage_follows_successful_write_and_metadata_failure_keeps_copy_successful() {
        let db = Database::open_in_memory().unwrap();
        let mut row = record();
        row.last_used_at_ms = Some(1);
        db.save_item(&row).unwrap();
        assert!(copy_item_with(&db, &row.id, |_| Err(CopyError::Failed("busy".into()))).is_err());
        assert_eq!(
            db.get_item(&row.id).unwrap().unwrap().last_used_at_ms,
            Some(1)
        );
        let (_, updated) = copy_item_with(&db, &row.id, |item| {
            assert_eq!(item.text_content.as_deref(), Some("full body"));
            assert_eq!(
                db.get_item(&row.id).unwrap().unwrap().last_used_at_ms,
                Some(1)
            );
            Ok(())
        })
        .unwrap();
        assert!(updated);
        db.with_connection(|conn| { conn.execute_batch("CREATE TRIGGER reject_usage BEFORE UPDATE OF last_used_at_ms ON clipboard_items BEGIN SELECT RAISE(ABORT, 'test failure'); END;")?; Ok(()) }).unwrap();
        assert!(!copy_item_with(&db, &row.id, |_| Ok(())).unwrap().1);
    }
    #[test]
    fn missing_record_returns_not_found_with_legacy_message() {
        let db = Database::open_in_memory().unwrap();
        let error = copy_item_with(&db, "gone", |_| Ok(())).unwrap_err();
        assert!(matches!(error, CopyError::NotFound(_)));
        assert_eq!(error.to_string(), "item not found: gone");
        let cleaned = CopyError::Cleaned("removed by cleanup".into());
        assert_eq!(cleaned.to_string(), "removed by cleanup");
        assert_eq!(
            serde_json::to_value(&cleaned).unwrap(),
            serde_json::json!({ "kind": "cleaned", "message": "removed by cleanup" })
        );
    }

    #[test]
    fn missing_media_never_copies_its_title_or_updates_usage() {
        let db = Database::open_in_memory().unwrap();
        for kind in [ClipboardKind::Image, ClipboardKind::File] {
            let mut row = record();
            row.id = format!("missing-{kind:?}");
            row.kind = kind;
            row.last_used_at_ms = Some(1);
            db.save_item(&row).unwrap();
            let context = CopyContext::default();
            assert!(matches!(
                copy_item_with(&db, &row.id, |item| context.write(&db, item)),
                Err(CopyError::ResourceMissing(_))
            ));
            assert_eq!(
                db.get_item(&row.id).unwrap().unwrap().last_used_at_ms,
                Some(1)
            );
        }
    }
    #[test]
    fn captured_directories_remain_copyable_without_becoming_image_resources() {
        let root = std::env::temp_dir().join(format!("clipboard-folders-{}", uuid::Uuid::new_v4()));
        let paths = StoragePaths::initialize(root.join("managed")).unwrap();
        let directory = root.join("original-folder");
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("child.txt"), b"keep").unwrap();
        let inputs = vec![directory.to_string_lossy().into_owned()];
        let refs =
            crate::commands::capture::store_captured_file_references(&inputs, &paths.files, 1024);
        let mut row = record();
        row.kind = ClipboardKind::File;
        row.resource_path = Some(refs[0].storage_path.clone());
        row.metadata_json = Some(crate::commands::capture::captured_file_metadata(&refs));
        assert_eq!(
            resolve_clipboard_file_paths(&row, &paths, None).unwrap(),
            vec![directory.clone()]
        );
        row.metadata_json = None; // Legacy single-path records follow the same contract.
        assert_eq!(
            resolve_clipboard_file_paths(&row, &paths, None).unwrap(),
            vec![directory.clone()]
        );
        row.kind = ClipboardKind::Image;
        assert!(matches!(
            resolve_clipboard_file_paths(&row, &paths, None),
            Err(CopyError::ResourceMissing(_))
        ));
        assert_eq!(std::fs::read(directory.join("child.txt")).unwrap(), b"keep");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn failed_write_removes_the_shared_capture_marker() {
        let guard = Arc::new(Mutex::new(
            crate::content::self_trigger::SelfTriggerGuard::new(),
        ));
        let context = CopyContext {
            paths: None,
            self_trigger: Some(guard.clone()),
        };
        assert!(
            context
                .write_marked("sample", || {
                    assert!(
                        guard
                            .lock()
                            .unwrap()
                            .is_text_write_self_triggered("text", "sample")
                    );
                    Err("busy".into())
                })
                .is_err()
        );
        assert!(
            !guard
                .lock()
                .unwrap()
                .is_text_write_self_triggered("text", "sample")
        );
    }

    #[test]
    fn delayed_failed_write_keeps_a_concurrent_successful_capture_marker() {
        let guard = Arc::new(Mutex::new(
            crate::content::self_trigger::SelfTriggerGuard::new(),
        ));
        let context = CopyContext {
            paths: None,
            self_trigger: Some(guard.clone()),
        };
        let (marked_tx, marked_rx) = std::sync::mpsc::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let delayed = context.clone();
        let writer = std::thread::spawn(move || {
            delayed.write_marked("https://example.com", || {
                marked_tx.send(()).unwrap();
                finish_rx
                    .recv_timeout(std::time::Duration::from_secs(2))
                    .unwrap();
                Err("delayed failure".into())
            })
        });
        marked_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        context
            .write_marked("https://example.com", || Ok(()))
            .unwrap();
        finish_tx.send(()).unwrap();
        assert!(writer.join().unwrap().is_err());
        assert!(crate::commands::capture::should_skip_self_triggered_text(
            &mut guard.lock().unwrap(),
            ClipboardKind::Link,
            "https://example.com",
        ));
    }

    #[test]
    fn failed_retry_keeps_an_earlier_successful_capture_marker() {
        let guard = Arc::new(Mutex::new(
            crate::content::self_trigger::SelfTriggerGuard::new(),
        ));
        let context = CopyContext {
            paths: None,
            self_trigger: Some(guard.clone()),
        };
        context.write_marked("first\nsecond", || Ok(())).unwrap();
        assert!(
            context
                .write_marked("first\nsecond", || Err("retry failure".into()))
                .is_err()
        );
        assert!(crate::commands::capture::should_skip_self_triggered_text(
            &mut guard.lock().unwrap(),
            ClipboardKind::Text,
            "first\r\nsecond",
        ));
    }
    #[test]
    fn image_write_registers_media_hashes_and_cancels_them_on_failure() {
        let guard = Arc::new(Mutex::new(
            crate::content::self_trigger::SelfTriggerGuard::new(),
        ));
        let context = CopyContext {
            paths: None,
            self_trigger: Some(guard.clone()),
        };
        let path = r"C:\managed\image.png";
        assert!(
            context
                .write_marked_media(path, Some(("image", b"image-bytes")), || {
                    assert!(
                        guard
                            .lock()
                            .unwrap()
                            .is_media_write_self_triggered("image", b"image-bytes")
                    );
                    assert!(
                        guard
                            .lock()
                            .unwrap()
                            .is_text_write_self_triggered("file", path)
                    );
                    Err("busy".into())
                })
                .is_err()
        );
        assert!(
            !guard
                .lock()
                .unwrap()
                .is_media_write_self_triggered("image", b"image-bytes")
        );
        assert!(
            !guard
                .lock()
                .unwrap()
                .is_text_write_self_triggered("file", path)
        );

        context
            .write_marked_media(path, Some(("image", b"image-bytes")), || Ok(()))
            .unwrap();
        assert!(
            guard
                .lock()
                .unwrap()
                .is_media_write_self_triggered("image", b"image-bytes")
        );
        assert!(
            guard
                .lock()
                .unwrap()
                .is_text_write_self_triggered("file", path)
        );
    }

    #[test]
    fn membership_actions_preserve_favorites_and_recycle_guards() {
        let db = Database::open_in_memory().unwrap();
        let mut row = record();
        row.is_favorite = true;
        db.save_item(&row).unwrap();
        assert!(change_membership(&db, &row.id, MembershipAction::Delete).is_err());
        assert!(!change_membership(&db, &row.id, MembershipAction::Remove).unwrap());
        db.set_favorite(&row.id, false).unwrap();
        assert!(change_membership(&db, &row.id, MembershipAction::Delete).unwrap());
        assert!(change_membership(&db, &row.id, MembershipAction::Restore).unwrap());
        assert!(!change_membership(&db, &row.id, MembershipAction::Remove).unwrap());
        assert!(change_membership(&db, &row.id, MembershipAction::Delete).unwrap());
        assert!(change_membership(&db, &row.id, MembershipAction::Remove).unwrap());
    }
    #[test]
    fn data_version_detects_external_usage_and_membership_without_outbox_events() {
        let dir = std::env::temp_dir().join(format!("clipboard-version-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(dir.join("history.sqlite")).unwrap();
        let cli = Database::open(dir.join("history.sqlite")).unwrap();
        let row = record();
        db.save_item(&row).unwrap();
        let before = db.data_version().unwrap();
        db.set_last_used(&row.id).unwrap();
        assert_eq!(
            db.data_version().unwrap(),
            before,
            "same-connection writes do not loop"
        );
        cli.set_last_used(&row.id).unwrap();
        let after = db.data_version().unwrap();
        assert_ne!(after, before);
        cli.soft_delete(&row.id).unwrap();
        assert_ne!(db.data_version().unwrap(), after);
        drop(cli);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
