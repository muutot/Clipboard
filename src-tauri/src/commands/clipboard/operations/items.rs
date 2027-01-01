//! Item mutations that are not deletions: favorite/tags, copy, last-used
//! stamping and batch favorite.

use super::*;

#[tauri::command]
pub fn set_clipboard_item_favorite(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    id: String,
    is_favorite: bool,
) -> Result<bool, String> {
    let updated = database
        .set_favorite(&id, is_favorite)
        .map_err(|error| error.to_string())?;
    if updated {
        broadcast_content_changed(&app, &database, std::slice::from_ref(&id));
    }
    Ok(updated)
}

#[tauri::command]
pub fn set_clipboard_item_tags(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    id: String,
    tags: Vec<String>,
) -> Result<bool, String> {
    let updated = database
        .set_tags(&id, &tags)
        .map_err(|error| error.to_string())?;
    if updated {
        broadcast_content_changed(&app, &database, std::slice::from_ref(&id));
    }
    Ok(updated)
}

#[tauri::command]
pub fn batch_add_tags(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    ids: Vec<String>,
    tags: Vec<String>,
) -> Result<bool, String> {
    let updated = database
        .add_tags_batch(&ids, &tags)
        .map_err(|error| error.to_string())?;
    if updated {
        broadcast_content_changed(&app, &database, &ids);
    }
    Ok(updated)
}

#[tauri::command]
pub fn set_item_code_language(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    id: String,
    language: Option<String>,
) -> Result<ClipboardItem, String> {
    // The value flows into `metadata_json` and back into every window, so
    // constrain it to identifier-shaped language names ("C++", "C#", "Shell").
    let validated = language
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            if value.len() > 24
                || !value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '#' | '-' | '_' | '.'))
            {
                return Err("invalid code language".to_string());
            }
            Ok(value.to_owned())
        })
        .transpose()?;
    let updated = database
        .set_code_language(&id, validated.as_deref())
        .map_err(|error| error.to_string())?;
    if updated {
        broadcast_content_changed(&app, &database, std::slice::from_ref(&id));
    }
    // The webview patches its store from the merged metadata, so hand back
    // the full record instead of a bare boolean.
    database
        .get_item(&id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "item not found".to_string())
}

#[tauri::command]
pub async fn copy_clipboard_item(
    app: AppHandle,
    id: String,
) -> Result<bool, crate::commands::clipboard::types::ClipboardFilesCopyError> {
    tauri::async_runtime::spawn_blocking(move || {
        let database = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let self_trigger = app.state::<crate::state::SelfTriggerState>();
        let search_cache = app.state::<SearchResultCache>();
        let context = crate::item_operations::CopyContext {
            paths: Some(paths.inner().clone()),
            self_trigger: Some(self_trigger.0.clone()),
        };
        let (_, updated) = match crate::item_operations::copy_item_with(&database, &id, |item| {
            context.write(&database, item)
        }) {
            // A stale window can click a card that automatic cleanup already
            // hard-deleted; answer with a dedicated kind so the UI explains the
            // cleanup instead of showing a generic copy failure.
            Err(crate::item_operations::CopyError::NotFound(message))
                if app
                    .try_state::<crate::commands::cleanup::CleanedHistoryIds>()
                    .is_some_and(|cleaned| cleaned.contains(&id)) =>
            {
                return Err(
                    crate::commands::clipboard::types::ClipboardFilesCopyError::Cleaned(message),
                );
            }
            result => result?,
        };
        if updated {
            search_cache.clear();
            broadcast_item_usage(&app, &database, [id]);
        }
        Ok(updated)
    })
    .await
    .map_err(|error| {
        crate::commands::clipboard::types::ClipboardFilesCopyError::Failed(format!(
            "copy task join failed: {error}"
        ))
    })?
}

#[tauri::command]
pub fn set_clipboard_item_last_used(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    search_cache: tauri::State<'_, SearchResultCache>,
    id: String,
) -> Result<bool, String> {
    let updated = record_item_usage(&database, &search_cache, &id)?;
    if updated {
        broadcast_item_usage(&app, &database, std::iter::once(id.as_str()));
    }
    Ok(updated)
}

#[tauri::command]
pub fn batch_set_favorite(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    ids: Vec<String>,
    is_favorite: bool,
) -> Result<bool, String> {
    let updated = database
        .set_favorite_batch(&ids, is_favorite)
        .map_err(|error| error.to_string())?;
    if updated {
        broadcast_content_changed(&app, &database, &ids);
    }
    Ok(updated)
}
