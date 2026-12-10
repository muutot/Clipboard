//! Application icon cache: the inventory shown in the icon settings panel and
//! the delete command that prunes orphan icon files.

use std::{
    collections::{HashMap, VecDeque},
    sync::{LazyLock, Mutex},
    time::SystemTime,
};

use serde::Serialize;

use crate::content::{compute_content_hash, compute_normalized_media_hash, icon_key};
use crate::storage::{ClipboardRepository, Database, StoragePaths};

const ICON_FILE_EXTENSIONS: &[&str] = &["png", "ico", "svg", "jpg", "jpeg", "webp", "xpm"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IconCacheEntry {
    /// Some(app) when a recorded application backs this row; None for orphan icon files.
    pub app_name: Option<String>,
    /// Column-1 text: the application name, or the icon file name without extension.
    pub display_name: String,
    /// Existing icon file name in the icons directory; None when an app has no cached icon.
    pub icon_name: Option<String>,
    /// Content hash of the icon file so identical images with different names deduplicate.
    pub content_hash: Option<String>,
    /// File name that a replace action writes to (may not exist yet for icon-less apps).
    pub target_icon_name: String,
    /// Size of the icon file in bytes; 0 when no cached icon exists.
    pub size_bytes: u64,
    /// First display character used for the letter-text icon.
    pub first_char: String,
}

fn icon_first_char(value: &str) -> String {
    value
        .chars()
        .next()
        .map(|c| c.to_string().to_uppercase())
        .unwrap_or_default()
}

const ICON_HASH_CACHE_CAPACITY: usize = 512;

type IconHashKey = (std::path::PathBuf, SystemTime, u64);

/// Bounded memory cache of `(path, mtime, size) -> content hash`. Opening the
/// icon panel previously re-read and re-hashed every icon file on every call.
/// A file with unchanged mtime and size still has the same content hash, so
/// reuse it and skip the full-file read. The bounded FIFO stops the cache from
/// growing without limit as icons are replaced over a session.
struct IconHashCache {
    entries: HashMap<IconHashKey, String>,
    order: VecDeque<IconHashKey>,
    #[cfg(test)]
    hit_paths: HashMap<std::path::PathBuf, u64>,
}

impl IconHashCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            #[cfg(test)]
            hit_paths: HashMap::new(),
        }
    }

    fn get(&mut self, key: &IconHashKey) -> Option<String> {
        let cached = self.entries.get(key).cloned();
        if cached.is_some() {
            #[cfg(test)]
            {
                *self.hit_paths.entry(key.0.clone()).or_insert(0) += 1;
            }
            // Refresh recency without duplicating keys in the FIFO.
            self.order.retain(|item| item != key);
            self.order.push_back(key.clone());
        }
        cached
    }

    fn insert(&mut self, key: IconHashKey, value: String) {
        if self.order.len() >= ICON_HASH_CACHE_CAPACITY
            && let Some(evicted) = self.order.pop_front()
        {
            self.entries.remove(&evicted);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
    }
}

static ICON_HASH_CACHE: LazyLock<Mutex<IconHashCache>> =
    LazyLock::new(|| Mutex::new(IconHashCache::new()));

fn icon_content_hash(path: &std::path::Path) -> Option<String> {
    // mtime + size identify an unchanged file, so only then is a cached hash
    // guaranteed to equal a fresh read. Any metadata failure falls back to the
    // original read-and-hash path.
    let key = std::fs::metadata(path).ok().and_then(|metadata| {
        metadata
            .modified()
            .ok()
            .map(|modified| (path.to_path_buf(), modified, metadata.len()))
    });

    if let Some(key) = key.as_ref()
        && let Some(cached) = ICON_HASH_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)
    {
        return Some(cached);
    }

    let hash = std::fs::read(path)
        .ok()
        .map(|bytes| compute_normalized_media_hash("image", &bytes))?;

    if let Some(key) = key {
        ICON_HASH_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, hash.clone());
    }
    Some(hash)
}

#[cfg(test)]
pub(super) fn clear_icon_hash_cache() {
    *ICON_HASH_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = IconHashCache::new();
}

#[cfg(test)]
pub(super) fn icon_hash_hits_for(path: &std::path::Path) -> u64 {
    ICON_HASH_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .hit_paths
        .get(path)
        .copied()
        .unwrap_or(0)
}

/// Resolves the canonical icon file name for a recorded application. Prefers
/// the Windows `icon_key(app).png` layout and falls back to the content-hash
/// layout used by `AppIconStore` on other platforms.
pub(super) fn app_icon_file_name(app: &str) -> String {
    let key = icon_key(app);
    if key.is_empty() {
        return format!("{}.png", compute_content_hash("icon", app, None));
    }
    format!("{key}.png")
}

pub(super) fn build_icon_cache(
    icons_dir: &std::path::Path,
    apps: Vec<(String, Option<String>)>,
) -> Vec<IconCacheEntry> {
    let mut owned_files = std::collections::HashSet::new();
    let mut entries = Vec::new();

    for (app, db_icon) in apps {
        let key_name = app_icon_file_name(&app);
        owned_files.insert(key_name.clone());

        let mut icon_name: Option<String> = None;
        let mut size_bytes: u64 = 0;
        let recorded_icon = db_icon.as_deref().and_then(|reference| {
            let name = std::path::Path::new(reference.trim())
                .file_name()
                .and_then(|name| name.to_str())?;
            let path = icons_dir.join(name);
            (path.is_file() && icon_reference_matches(reference, name, icons_dir))
                .then(|| (name.to_owned(), path))
        });
        let key_path = icons_dir.join(&key_name);
        if let Some((name, path)) = recorded_icon {
            owned_files.insert(name.clone());
            icon_name = Some(name);
            size_bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        } else if key_path.is_file() {
            icon_name = Some(key_name.clone());
            size_bytes = std::fs::metadata(&key_path).map(|m| m.len()).unwrap_or(0);
        } else {
            let hash = compute_content_hash("icon", &icon_key(&app), None);
            for ext in ICON_FILE_EXTENSIONS {
                let candidate = icons_dir.join(format!("{hash}.{ext}"));
                if candidate.is_file() {
                    let name = candidate
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string();
                    owned_files.insert(name.clone());
                    icon_name = Some(name);
                    size_bytes = std::fs::metadata(&candidate).map(|m| m.len()).unwrap_or(0);
                    break;
                }
            }
        }

        let first_char = icon_first_char(&app);
        let content_hash = icon_name
            .as_ref()
            .and_then(|name| icon_content_hash(&icons_dir.join(name)));
        entries.push(IconCacheEntry {
            app_name: Some(app.clone()),
            display_name: app,
            icon_name,
            content_hash,
            target_icon_name: key_name,
            size_bytes,
            first_char,
        });
    }

    if let Ok(dir) = std::fs::read_dir(icons_dir) {
        for entry in dir.flatten() {
            let path = entry.path();
            if !icon_extension_is_supported(&path) {
                continue;
            }
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            if owned_files.contains(&name) {
                continue;
            }
            let stem = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let first_char = icon_first_char(&stem);
            entries.push(IconCacheEntry {
                app_name: None,
                display_name: stem,
                icon_name: Some(name.clone()),
                content_hash: icon_content_hash(&path),
                target_icon_name: name,
                size_bytes: entry.metadata().map(|m| m.len()).unwrap_or(0),
                first_char,
            });
        }
    }

    entries.sort_by(|a, b| {
        b.app_name
            .is_some()
            .cmp(&a.app_name.is_some())
            .then_with(|| a.display_name.cmp(&b.display_name))
    });
    entries
}

#[tauri::command]
pub fn list_icon_cache(
    database: tauri::State<'_, Database>,
    paths: tauri::State<'_, StoragePaths>,
) -> Result<Vec<IconCacheEntry>, String> {
    let apps = database
        .list_source_applications_with_icons()
        .map_err(|e| e.to_string())?;
    Ok(build_icon_cache(&paths.storage.join("icons"), apps))
}

/// Whether a stored icon reference points at the icon file with this name.
///
/// The stored format differs per platform: Windows and Linux keep the bare
/// file name, while macOS keeps the absolute path inside the icons directory.
/// Comparing the raw strings therefore never matched on macOS, so a still
/// referenced icon was treated as an orphan and deleted. An absolute reference
/// must additionally resolve inside the managed icons directory.
pub(super) fn icon_reference_matches(
    reference: &str,
    file_name: &str,
    icons_dir: &std::path::Path,
) -> bool {
    let path = std::path::Path::new(reference.trim());
    let name_matches = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == file_name);
    if !name_matches {
        return false;
    }
    if !path.is_absolute() {
        return true;
    }
    path.canonicalize()
        .ok()
        .zip(icons_dir.canonicalize().ok())
        .is_some_and(|(resolved, root)| resolved.starts_with(root))
}

fn icon_extension_is_supported(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ICON_FILE_EXTENSIONS
                .iter()
                .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
}

#[tauri::command]
pub fn delete_icon_files(
    database: tauri::State<'_, Database>,
    paths: tauri::State<'_, StoragePaths>,
    names: Vec<String>,
) -> Result<u64, String> {
    delete_icon_files_for(&database, &paths.storage.join("icons"), names)
}

pub(super) fn delete_icon_files_for(
    database: &Database,
    icons_dir: &std::path::Path,
    names: Vec<String>,
) -> Result<u64, String> {
    let Some(publication) = database.resource_cleanup_snapshot() else {
        // A capture is publishing a resource right now, so the reference
        // snapshot below could race it; defer the user-visible delete.
        return Ok(0);
    };
    let referenced = database
        .list_storage_file_references()
        .map_err(|error| error.to_string())?;
    let mut deleted = 0u64;
    for name in &names {
        // Names arrive from the webview: strip any directory components and
        // verify the resolved file stays inside the managed icons directory
        // before deleting, so `..\..\x.svg` or absolute paths cannot remove
        // arbitrary icon files on disk.
        let Some(file_name) = std::path::Path::new(name)
            .file_name()
            .and_then(|n| n.to_str())
        else {
            continue;
        };
        let path = icons_dir.join(file_name);
        let in_icons_dir = match (path.canonicalize(), icons_dir.canonicalize()) {
            (Ok(resolved), Ok(icons_root)) => resolved.starts_with(icons_root),
            // Fail closed: if either side cannot be canonicalized we cannot
            // prove containment, so refuse the delete.
            _ => false,
        };
        if !in_icons_dir {
            continue;
        }
        if referenced
            .icon_paths
            .iter()
            .any(|reference| icon_reference_matches(reference, file_name, icons_dir))
        {
            continue;
        }
        if icon_extension_is_supported(&path) && path.exists() {
            // Serialize the unlink against an in-flight publication: a new
            // capture may have started reusing this content-addressed icon
            // since the reference snapshot was taken.
            match publication.remove_if_current(|| std::fs::remove_file(&path)) {
                Some(Ok(())) => deleted += 1,
                Some(Err(error)) => return Err(error.to_string()),
                // Publication started after the snapshot; stop instead of
                // deleting from obsolete references.
                None => break,
            }
        }
    }
    Ok(deleted)
}
