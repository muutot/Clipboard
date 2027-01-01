//! Removal and recovery: soft delete, clear, restore, permanent delete and
//! storage-kind purge.

use std::collections::HashSet;

use super::*;

use crate::platform;
use tauri::Manager;

#[tauri::command]
pub fn delete_clipboard_item(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    id: String,
) -> Result<bool, String> {
    delete_clipboard_item_record(&database, &id, |payload| emit_items_changed(&app, payload))
}

pub(super) fn delete_clipboard_item_record(
    database: &Database,
    id: &str,
    notify: impl FnOnce(ClipboardItemsChanged),
) -> Result<bool, String> {
    let removed = database
        .delete_item(id)
        .map_err(|error| error.to_string())?;
    if removed {
        notify(ClipboardItemsChanged {
            removed_ids: vec![id.to_owned()],
            ..ClipboardItemsChanged::default()
        });
    }
    Ok(removed)
}

#[tauri::command]
pub fn batch_delete_clipboard_items(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    ids: Vec<String>,
) -> Result<bool, String> {
    let updated = database
        .soft_delete_batch(&ids)
        .map_err(|error| error.to_string())?;
    if updated {
        broadcast_membership_changed(&app, &ids, &[], &[]);
    }
    Ok(updated)
}

#[tauri::command]
pub fn soft_delete_clipboard_item(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    id: String,
) -> Result<bool, String> {
    let updated = crate::item_operations::change_membership(
        &database,
        &id,
        crate::item_operations::MembershipAction::Delete,
    )?;
    if updated {
        broadcast_membership_changed(&app, std::slice::from_ref(&id), &[], &[]);
    }
    Ok(updated)
}

#[tauri::command]
pub fn clear_all_non_favorite_items(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<u64, String> {
    let (use_recycle_bin, text_limit) = {
        let config = lock_state(&config, "configuration lock is poisoned")?;
        (
            config.general_settings().use_recycle_bin,
            config.max_text_capture_bytes() as usize,
        )
    };
    clear_non_favorite_records(
        &database,
        platform::platform(),
        use_recycle_bin,
        text_limit,
        |payload| emit_items_changed(&app, payload),
    )
}

/// Clears the active history, keeping favorites.
///
/// With the recycle bin enabled the records move to the trash (`deletedIds`);
/// otherwise they are permanently removed (`removedIds`), matching what a
/// single-item delete would do. When the system clipboard still holds one of
/// the removed records it is cleared too, guarded by the clipboard revision.
pub(super) fn clear_non_favorite_records(
    database: &Database,
    platform: &dyn platform::PlatformClipboard,
    use_recycle_bin: bool,
    text_limit: usize,
    notify: impl FnOnce(ClipboardItemsChanged),
) -> Result<u64, String> {
    let removed_hashes: HashSet<String> = database
        .active_non_favorite_content_hashes()
        .map_err(|error| error.to_string())?
        .into_iter()
        .collect();
    let (ids, payload) = if use_recycle_bin {
        let ids = database
            .clear_all_non_favorite_items()
            .map_err(|error| error.to_string())?;
        let payload = ClipboardItemsChanged {
            deleted_ids: ids.clone(),
            ..ClipboardItemsChanged::default()
        };
        (ids, payload)
    } else {
        let ids = database
            .delete_all_non_favorite_items()
            .map_err(|error| error.to_string())?;
        let payload = ClipboardItemsChanged {
            removed_ids: ids.clone(),
            ..ClipboardItemsChanged::default()
        };
        (ids, payload)
    };
    let count = ids.len() as u64;
    if count > 0 {
        notify(payload);
        clear_clipboard_if_matches(platform, &removed_hashes, text_limit);
    }
    Ok(count)
}

#[tauri::command]
pub fn empty_recycle_bin(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<u64, String> {
    let text_limit =
        lock_state(&config, "configuration lock is poisoned")?.max_text_capture_bytes() as usize;
    empty_recycle_bin_records(&database, platform::platform(), text_limit, |payload| {
        emit_items_changed(&app, payload)
    })
}

/// Permanently deletes every recycled record (including recycled favorites)
/// in one commit, then clears the system clipboard when it still matches one
/// of the removed records.
pub(super) fn empty_recycle_bin_records(
    database: &Database,
    platform: &dyn platform::PlatformClipboard,
    text_limit: usize,
    notify: impl FnOnce(ClipboardItemsChanged),
) -> Result<u64, String> {
    let removed_hashes: HashSet<String> = database
        .deleted_content_hashes()
        .map_err(|error| error.to_string())?
        .into_iter()
        .collect();
    let ids = database
        .empty_recycle_bin()
        .map_err(|error| error.to_string())?;
    let count = ids.len() as u64;
    if count > 0 {
        notify(ClipboardItemsChanged {
            removed_ids: ids,
            ..ClipboardItemsChanged::default()
        });
        clear_clipboard_if_matches(platform, &removed_hashes, text_limit);
    }
    Ok(count)
}

#[tauri::command]
pub fn restore_clipboard_item(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    id: String,
) -> Result<bool, String> {
    let updated = crate::item_operations::change_membership(
        &database,
        &id,
        crate::item_operations::MembershipAction::Restore,
    )?;
    if updated {
        broadcast_membership_changed(&app, &[], std::slice::from_ref(&id), &[]);
    }
    Ok(updated)
}

#[tauri::command]
pub fn list_deleted_clipboard_items(
    database: tauri::State<'_, Database>,
    config: tauri::State<'_, Mutex<ConfigStore>>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<Vec<ClipboardListItem>, String> {
    let max_limit = lock_state(&config, "configuration lock is poisoned")?.page_size_limit();
    database
        // Recycle-bin keyword filtering is still local; retain its complete bodies.
        .list_deleted(
            limit.unwrap_or(100).clamp(1, max_limit),
            offset.unwrap_or(0),
        )
        .map(|items| {
            items
                .into_iter()
                .map(|item| ClipboardListItem {
                    item,
                    content_loaded: true,
                    search_match: None,
                })
                .collect()
        })
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn batch_restore_clipboard_items(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    ids: Vec<String>,
) -> Result<bool, String> {
    let updated = database
        .restore_deleted_batch(&ids)
        .map_err(|error| error.to_string())?;
    if updated {
        broadcast_membership_changed(&app, &[], &ids, &[]);
    }
    Ok(updated)
}

#[tauri::command]
pub fn permanently_delete_clipboard_item(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    id: String,
) -> Result<bool, String> {
    let updated = crate::item_operations::change_membership(
        &database,
        &id,
        crate::item_operations::MembershipAction::Remove,
    )?;
    if updated {
        broadcast_membership_changed(&app, &[], &[], std::slice::from_ref(&id));
    }
    Ok(updated)
}

#[tauri::command]
pub fn batch_permanently_delete_clipboard_items(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    ids: Vec<String>,
) -> Result<bool, String> {
    let updated = database
        .permanently_delete_batch(&ids)
        .map_err(|error| error.to_string())?;
    if updated {
        broadcast_membership_changed(&app, &[], &[], &ids);
    }
    Ok(updated)
}

#[tauri::command]
pub async fn permanently_delete_storage_kind(
    app: AppHandle,
    kind: ClipboardKind,
    expected: StorageKindDeleteExpectation,
) -> Result<StorageKindDeleteResult, String> {
    // The full-kind scan and its zero-grace file cleanup can run for minutes
    // on large libraries; keep them off the main thread so the event loop,
    // tray tasks, and every window stay responsive.
    tauri::async_runtime::spawn_blocking(move || {
        let capture = app.state::<CaptureState>();
        // Hold the storage maintenance lock BEFORE the ingestion guard (the
        // same order as the storage-root migration) so the zero-grace orphan
        // cleanup inside `permanently_delete_storage_kind_for` cannot run
        // concurrently with a rename's persist-then-move window: that window
        // leaves the old file briefly unreferenced, and a concurrent
        // zero-grace scan would delete it and leave the rename's rollback
        // pointing at a missing file.
        let _maintenance = lock_state(
            &capture.storage_maintenance_lock,
            "storage maintenance lock is poisoned",
        )?;
        let ingestion_guard = lock_state(
            &capture.ingestion_guard,
            "clipboard ingestion lock is poisoned",
        )?;
        let expected = KindStorageStats {
            item_count: expected.item_count,
            size_bytes: expected.size_bytes,
        };
        let text_limit = lock_state(
            &app.state::<Mutex<ConfigStore>>(),
            "configuration lock is poisoned",
        )?
        .max_text_capture_bytes() as usize;
        let removed_hashes: HashSet<String> = app
            .state::<Database>()
            .kind_content_hashes(kind, crate::STORAGE_KIND_DELETE_SCOPE)
            .map_err(|error| error.to_string())?
            .into_iter()
            .collect();
        let mut result = permanently_delete_storage_kind_for(
            app.state::<Database>().inner(),
            app.state::<StoragePaths>().inner(),
            app.state::<Arc<SearchIndex>>().inner(),
            app.state::<crate::commands::clipboard::SearchResultCache>()
                .inner(),
            kind,
            Some(expected),
        )?;
        drop(ingestion_guard);
        if result.deleted_count > 0 {
            if let Err(error) = app.emit(
                "clipboard-history-invalidated",
                ClipboardHistoryInvalidated {
                    deleted_ids: result.deleted_ids.clone(),
                },
            ) {
                result
                    .warnings
                    .push(format!("main window refresh is pending: {error}"));
            }
            clear_clipboard_if_matches(platform::platform(), &removed_hashes, text_limit);
        }
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}
