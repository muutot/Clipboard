//! Save-as and file-reference clipboard writes resolved through managed storage.

use crate::commands::clipboard::ClipboardFilesCopyError;
use crate::state::SelfTriggerState;
use crate::storage::{ClipboardRepository, Database, StoragePaths};

#[derive(Debug, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SaveFileCapability {
    Available,
    External,
    Missing,
}

pub(super) fn save_file_capability(
    database: &Database,
    paths: &StoragePaths,
    id: &str,
) -> Result<SaveFileCapability, String> {
    let Some(source) = database
        .get_item(id)
        .map_err(|error| error.to_string())?
        .and_then(|item| item.resource_path)
    else {
        return Ok(SaveFileCapability::Missing);
    };
    Ok(match managed_source_path(paths, &source) {
        Ok(_) => SaveFileCapability::Available,
        Err(error) if error.contains("outside managed storage") => SaveFileCapability::External,
        Err(_) => SaveFileCapability::Missing,
    })
}

/// Advisory preflight only. Save revalidates the record and path after the dialog.
#[tauri::command]
pub async fn get_clipboard_item_save_capability(
    id: String,
    app: tauri::AppHandle,
) -> Result<SaveFileCapability, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        save_file_capability(&app.state::<Database>(), &app.state::<StoragePaths>(), &id)
    })
    .await
    .map_err(|error| format!("save capability task join failed: {error}"))?
}

// NOTE: the former `copy_file_to` command (an unrestricted src→dst file copy
// reachable from the webview) was removed: it had no frontend caller and was
// an arbitrary-file-copy primitive. `replace_icon_file` is the constrained
// replacement for the one legitimate use case.
//
// `save_clipboard_item_file` is the constrained replacement for the "Save As"
// flow: the webview passes only the item id and a user-chosen destination, and
// the source is resolved from the stored record and required to live under an
// owned resource root.

/// Resolves a stored resource reference to an existing file that is inside an
/// owned image/file root. Absolute stored paths are canonicalized and checked
/// against both roots; relative references are resolved against them first.
pub(super) fn managed_source_path(
    paths: &StoragePaths,
    stored: &str,
) -> Result<std::path::PathBuf, String> {
    let raw = std::path::Path::new(stored);
    let resolved = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        [&paths.images, &paths.files, &paths.storage]
            .iter()
            .map(|root| root.join(raw))
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| "clipboard item resource was not found".to_string())?
    };
    let canonical = std::fs::canonicalize(&resolved)
        .map_err(|_| "clipboard item resource was not found".to_string())?;
    let inside_managed_root = [&paths.images, &paths.files].iter().any(|root| {
        std::fs::canonicalize(root)
            .map(|root| canonical.starts_with(&root))
            .unwrap_or(false)
    });
    if !inside_managed_root {
        return Err("clipboard item resource is outside managed storage".to_string());
    }
    Ok(canonical)
}

/// Async: the managed source can be arbitrarily large and the chosen
/// destination can be a slow disk or network share. The copy runs on the
/// dedicated blocking pool so the window event loop stays responsive for the
/// whole transfer; the source stays resolved from the record, never from a
/// webview-supplied path.
#[tauri::command]
pub async fn save_clipboard_item_file(
    id: String,
    dst: String,
    app: tauri::AppHandle,
) -> Result<(), String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let database = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        save_clipboard_item_file_blocking(&database, &paths, &id, &dst)
    })
    .await
    .map_err(|error| format!("save file task join failed: {error}"))?
}

pub(super) fn save_clipboard_item_file_blocking(
    database: &Database,
    paths: &StoragePaths,
    id: &str,
    dst: &str,
) -> Result<(), String> {
    let item = database
        .get_item(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "clipboard item not found".to_string())?;
    let source = item
        .resource_path
        .ok_or_else(|| "clipboard item has no file resource".to_string())?;
    let source_path = managed_source_path(paths, &source)?;
    let destination = std::path::Path::new(dst);
    if !destination.is_absolute() {
        return Err("destination must be an absolute path".to_string());
    }
    if destination.is_dir() {
        return Err("destination is a directory".to_string());
    }
    if destination
        .canonicalize()
        .is_ok_and(|canonical| canonical == source_path)
    {
        return Ok(());
    }
    // Stage before replacing: a distinct path can still hard-link the source,
    // and an interrupted copy must not truncate an existing destination.
    crate::content::file_store::copy_file_atomically(&source_path, destination)
        .map_err(|error| format!("failed to save file: {error}"))?;
    Ok(())
}

/// Copies the files behind one image/file record back to the system clipboard
/// as dropped file references (CF_HDROP on Windows). The record id is the only
/// input from the webview; the actual paths are resolved from the database, so
/// no arbitrary-path clipboard primitive is re-exposed.
///
/// Rejects with a tagged [`ClipboardFilesCopyError`] so the caller can tell a
/// vanished file from a busy clipboard.
#[tauri::command]
pub async fn copy_clipboard_item_files(
    app: tauri::AppHandle,
    id: String,
) -> Result<(), ClipboardFilesCopyError> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let database = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let self_trigger = app.state::<SelfTriggerState>();
        let item = match database.get_item(&id) {
            Ok(Some(item)) => item,
            Ok(None) => {
                let cleaned = app
                    .try_state::<crate::commands::cleanup::CleanedHistoryIds>()
                    .is_some_and(|cleaned| cleaned.contains(&id));
                return Err(if cleaned {
                    ClipboardFilesCopyError::Cleaned(
                        "clipboard item was removed by automatic cleanup".to_owned(),
                    )
                } else {
                    ClipboardFilesCopyError::NotFound("clipboard item not found".to_owned())
                });
            }
            Err(error) => return Err(ClipboardFilesCopyError::Failed(error.to_string())),
        };
        crate::item_operations::CopyContext {
            paths: Some(paths.inner().clone()),
            self_trigger: Some(self_trigger.0.clone()),
        }
        .write(&database, &item)
    })
    .await
    .map_err(|error| {
        ClipboardFilesCopyError::Failed(format!("file copy task join failed: {error}"))
    })?
}
