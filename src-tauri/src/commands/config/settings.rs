use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{Emitter, Manager};

use crate::commands::clipboard::SearchResultCache;
use crate::config::{AutoBackupConfig, ConfigStore, GeneralConfig, SearchIndexSyncMode};
use crate::geometry::{WindowPosition, WindowWorkArea, clamp_window_position_to_work_areas};
use crate::platform::{WindowManager, autostart::persist_autostart};
use crate::search::{SearchIndex, SearchSyncWorker};
use crate::state::CaptureState;
use crate::storage::{Database, StoragePaths};

use super::{
    ExportConfigInfo, ExportConfigUpdate, GeneralSettingsInfo, HistoryConfigInfo, WindowConfigInfo,
};
use crate::commands::lock::lock_state;

#[tauri::command]
pub fn get_general_settings(
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<GeneralSettingsInfo, String> {
    let config = lock_state(&config, "configuration lock is poisoned")?;
    Ok(GeneralSettingsInfo {
        settings: config.general_settings().clone(),
        legacy_migration_required: !config.has_general_settings(),
    })
}

#[tauri::command]
pub fn set_general_settings(
    app: tauri::AppHandle,
    config: tauri::State<'_, Mutex<ConfigStore>>,
    capture: tauri::State<'_, CaptureState>,
    search_worker: tauri::State<'_, Mutex<Option<SearchSyncWorker>>>,
    settings: Option<GeneralConfig>,
    patch: Option<serde_json::Value>,
) -> Result<GeneralConfig, String> {
    // Serialize mode transitions without holding the config lock while opening
    // a database or joining a worker. Searches inspect this same runtime state.
    let mut worker = lock_state(&search_worker, "search-sync lock is poisoned")?;
    // Baseline opacity flag comes from the current configuration; resolution
    // of the patch is deferred to the persistence closure so it runs against
    // the configuration as it is at that moment, not against this snapshot.
    let previous_opacity_affects_text = {
        let config = lock_state(&config, "configuration lock is poisoned")?;
        config.general_settings().window_opacity_affects_text
    };
    if worker.as_ref().is_some_and(|worker| !worker.is_running()) {
        *worker = None;
    }
    let (saved, max_text_capture_bytes) =
        apply_general_settings_with_worker(&mut worker, config.inner(), settings, patch, || {
            let database = Database::open(&app.state::<StoragePaths>().database)
                .map_err(|error| error.to_string())?;
            let index = app.state::<Arc<SearchIndex>>().inner().clone();
            let app_for_sync = app.clone();
            SearchSyncWorker::start(
                database,
                index,
                Duration::from_millis(500),
                Arc::new(move || {
                    app_for_sync.state::<SearchResultCache>().clear();
                    if let Err(error) = app_for_sync.emit("search-index-changed", ()) {
                        crate::log_warn!("[search] unable to announce index changes: {error}");
                    }
                }),
            )
            .map_err(|error| error.to_string())
        })?;
    capture.set_max_text_capture_bytes(max_text_capture_bytes);
    crate::logging::set_level(crate::logging::LogLevel::from_str_lossy(&saved.log_level));
    if let Err(error) = app.emit("general-settings-changed", &saved) {
        crate::log_error!("[settings] failed to emit general-settings-changed: {error}");
    }
    if let Some(percent) = native_opacity_after_change(previous_opacity_affects_text, &saved) {
        apply_window_transparency_to_main(&app, percent);
    }
    apply_window_effect_to_main(&app, &saved.window_effect, &saved);
    // Keep side effects and broadcasts in the same order as persisted writes.
    drop(worker);
    Ok(saved)
}

fn native_opacity_after_change(previous_affects_text: bool, saved: &GeneralConfig) -> Option<u8> {
    if saved.window_opacity_affects_text {
        Some(crate::platform::ui::native_opacity_percentage(
            saved.window_transparency,
            true,
        ))
    } else if previous_affects_text {
        // CSS now controls background opacity; undo the previous whole-window alpha.
        Some(100)
    } else {
        // Avoid enabling Windows' layered alpha on windows that never needed it.
        None
    }
}

#[cfg(test)]
mod opacity_tests {
    use super::native_opacity_after_change;
    use crate::config::GeneralConfig;

    #[test]
    fn disabling_text_opacity_restores_native_alpha_without_affecting_css_preference() {
        let mut saved = GeneralConfig::default();
        saved.window_transparency = 70;
        assert_eq!(native_opacity_after_change(true, &saved), Some(100));
        assert_eq!(saved.window_transparency, 70);
        assert_eq!(native_opacity_after_change(false, &saved), None);
        saved.window_opacity_affects_text = true;
        assert_eq!(native_opacity_after_change(false, &saved), Some(70));
        assert_eq!(native_opacity_after_change(true, &saved), Some(70));
        saved.window_transparency = 90;
        assert_eq!(native_opacity_after_change(true, &saved), Some(90));
    }
}

fn resolve_general_settings(
    current: &GeneralConfig,
    settings: Option<GeneralConfig>,
    patch: Option<serde_json::Value>,
) -> Result<GeneralConfig, String> {
    let mut value = match (settings, patch) {
        (Some(settings), None) => {
            serde_json::to_value(settings).map_err(|error| error.to_string())?
        }
        (None, Some(patch)) if patch.is_object() => {
            let mut value = serde_json::to_value(current).map_err(|error| error.to_string())?;
            merge_settings_patch(&mut value, patch);
            value
        }
        _ => return Err("provide either settings or an object patch".into()),
    };
    // Two windows may independently change the page size and candidate cap.
    let cap = value["searchPageSizeLimit"]
        .as_u64()
        .unwrap_or(500)
        .clamp(50, 1000);
    if let Some(page_size) = value["display"]["searchPageSize"].as_u64() {
        value["display"]["searchPageSize"] = page_size.clamp(10, 500).min(cap).into();
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

fn merge_settings_patch(target: &mut serde_json::Value, patch: serde_json::Value) {
    if let serde_json::Value::Object(fields) = patch {
        if !target.is_object() {
            *target = serde_json::json!({});
        }
        let object = target.as_object_mut().expect("object initialized above");
        for (key, value) in fields {
            if value.is_null() {
                object.remove(&key);
            } else {
                merge_settings_patch(object.entry(key).or_insert(serde_json::Value::Null), value);
            }
        }
    } else {
        *target = patch;
    }
}

#[cfg(test)]
mod settings_patch_tests {
    use super::resolve_general_settings;
    use crate::config::GeneralConfig;
    use serde_json::json;

    #[test]
    fn sequential_patches_preserve_unrelated_and_nested_fields() {
        let initial = GeneralConfig::default();
        let first = resolve_general_settings(
            &initial,
            None,
            Some(json!({"pageSizeLimit": 800, "display": {"pageSize": 200}})),
        )
        .unwrap();
        let second = resolve_general_settings(
            &first,
            None,
            Some(json!({"searchCacheSize": 1000, "display": {"maxTextLines": 6}})),
        )
        .unwrap();
        assert_eq!(second.page_size_limit, 800);
        assert_eq!(second.display.max_text_lines, 6);
        let saved = serde_json::to_value(second).unwrap();
        assert_eq!(saved["display"]["pageSize"], 200);
        assert_eq!(saved["searchCacheSize"], 1000);
    }

    #[test]
    fn patches_clear_optional_fields_and_replace_arrays() {
        let initial = serde_json::from_value(json!({
            "activePresetId": "custom", "iconColors": {"text": "#ffffff", "file": "#000000"},
            "searchSortRules": [{"field": "title", "direction": "asc"}]
        }))
        .unwrap();
        let saved = resolve_general_settings(
            &initial,
            None,
            Some(json!({
                "activePresetId": null, "iconColors": {"text": null},
                "searchSortRules": [{"field": "lastUsedAt", "direction": "desc"}]
            })),
        )
        .unwrap();
        let saved = serde_json::to_value(saved).unwrap();
        assert!(saved.get("activePresetId").is_none());
        assert_eq!(saved["iconColors"], json!({"file": "#000000"}));
        assert_eq!(
            saved["searchSortRules"],
            json!([{"field": "lastUsedAt", "direction": "desc"}])
        );
    }

    #[test]
    fn rejects_ambiguous_invalid_requests_and_clamps_cross_field_limits() {
        let initial = GeneralConfig::default();
        assert!(resolve_general_settings(&initial, None, None).is_err());
        assert!(resolve_general_settings(&initial, None, Some(json!([]))).is_err());
        assert!(
            resolve_general_settings(&initial, Some(initial.clone()), Some(json!({}))).is_err()
        );
        assert!(resolve_general_settings(&initial, None, Some(json!({"display": false}))).is_err());
        let saved =
            resolve_general_settings(&initial, None, Some(json!({"searchPageSizeLimit": 50})))
                .unwrap();
        let saved = resolve_general_settings(
            &saved,
            None,
            Some(json!({"display": {"searchPageSize": 300}})),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(saved).unwrap()["display"]["searchPageSize"],
            50
        );
    }
}

/// Prepare a replacement before persistence, then publish it only on success.
/// Dropping a worker stops and joins it, including a prepared worker on error.
fn transition_search_worker<W, T>(
    current: &mut Option<W>,
    background: bool,
    start: impl FnOnce() -> Result<W, String>,
    persist: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let prepared = if background && current.is_none() {
        Some(start()?)
    } else {
        None
    };
    let saved = persist()?;
    if !background {
        *current = None;
    } else if prepared.is_some() {
        *current = prepared;
    }
    Ok(saved)
}

fn apply_general_settings_with_worker<W>(
    current: &mut Option<W>,
    config: &Mutex<ConfigStore>,
    settings: Option<GeneralConfig>,
    patch: Option<serde_json::Value>,
    start: impl FnOnce() -> Result<W, String>,
) -> Result<(GeneralConfig, u64), String> {
    let background = {
        let config = lock_state(&config, "configuration lock is poisoned")?;
        resolve_general_settings(config.general_settings(), settings.clone(), patch.clone())?
            .search_index_sync_mode
            .parse::<SearchIndexSyncMode>()
            == Ok(SearchIndexSyncMode::Background)
    };
    transition_search_worker(current, background, start, || {
        let mut config = lock_state(&config, "configuration lock is poisoned")?;
        // Resolve again after preparation to preserve unrelated settings that
        // changed while opening the worker's database/index connection.
        let settings = resolve_general_settings(config.general_settings(), settings, patch)?;
        config
            .set_general_settings(settings)
            .map_err(|error| error.to_string())?;
        Ok((
            config.general_settings().clone(),
            config.max_text_capture_bytes(),
        ))
    })
}

#[cfg(test)]
mod search_mode_tests {
    use super::{apply_general_settings_with_worker, transition_search_worker};
    use crate::config::ConfigStore;
    use serde_json::json;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    struct TestWorker(Arc<AtomicUsize>);
    impl Drop for TestWorker {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn fixture() -> (std::path::PathBuf, Mutex<ConfigStore>) {
        let root =
            std::env::temp_dir().join(format!("clipboard-search-mode-{}", uuid::Uuid::new_v4()));
        let config = Mutex::new(ConfigStore::load(&root).unwrap());
        (root, config)
    }

    #[test]
    fn patches_start_and_stop_the_worker_using_the_merged_target_mode() {
        let (root, config) = fixture();
        let dropped = Arc::new(AtomicUsize::new(0));
        let mut worker = None;
        let (saved, _) = apply_general_settings_with_worker(
            &mut worker,
            &config,
            None,
            Some(json!({"searchIndexSyncMode": "background"})),
            || {
                // Preparing a worker must not hold the global config lock,
                // and this unrelated edit must survive the later patch save.
                let mut config = config.try_lock().unwrap();
                let mut settings = config.general_settings().clone();
                settings.theme = "light".into();
                config.set_general_settings(settings).unwrap();
                Ok(TestWorker(dropped.clone()))
            },
        )
        .unwrap();
        assert!(worker.is_some());
        assert_eq!(saved.search_index_sync_mode, "background");
        assert_eq!(saved.theme, "light");
        apply_general_settings_with_worker(
            &mut worker,
            &config,
            None,
            Some(json!({"language": "en"})),
            || -> Result<TestWorker, String> { panic!("unrelated patch must reuse the worker") },
        )
        .unwrap();
        assert!(worker.is_some());
        let (saved, _) = apply_general_settings_with_worker(
            &mut worker,
            &config,
            None,
            Some(json!({"searchIndexSyncMode": "lazy"})),
            || -> Result<TestWorker, String> { panic!("lazy must not start a worker") },
        )
        .unwrap();
        assert!(worker.is_none());
        assert_eq!(saved.search_index_sync_mode, "lazy");
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        assert_eq!(
            ConfigStore::load(&root).unwrap().search_index_sync_mode(),
            crate::config::SearchIndexSyncMode::Lazy
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn patch_spawn_and_save_failures_keep_the_previous_runtime_and_disk_mode() {
        let (root, config) = fixture();
        let dropped = Arc::new(AtomicUsize::new(0));
        let mut worker = None::<TestWorker>;
        let patch = || Some(json!({"searchIndexSyncMode": "background"}));
        assert!(
            apply_general_settings_with_worker(&mut worker, &config, None, patch(), || Err(
                "spawn".into()
            ))
            .is_err()
        );
        assert!(worker.is_none());
        assert_eq!(
            config.lock().unwrap().search_index_sync_mode(),
            crate::config::SearchIndexSyncMode::Lazy
        );
        std::fs::rename(root.join("conf"), root.join("saved-conf")).unwrap();
        assert!(
            apply_general_settings_with_worker(&mut worker, &config, None, patch(), || Ok(
                TestWorker(dropped.clone())
            ))
            .is_err()
        );
        assert!(worker.is_none());
        assert_eq!(
            dropped.load(Ordering::SeqCst),
            1,
            "failed save must drop the prepared worker"
        );
        std::fs::rename(root.join("saved-conf"), root.join("conf")).unwrap();
        apply_general_settings_with_worker(&mut worker, &config, None, patch(), || {
            Ok(TestWorker(dropped.clone()))
        })
        .unwrap();
        std::fs::rename(root.join("conf"), root.join("saved-conf")).unwrap();
        assert!(
            apply_general_settings_with_worker(
                &mut worker,
                &config,
                None,
                Some(json!({"searchIndexSyncMode": "lazy"})),
                || panic!()
            )
            .is_err()
        );
        assert!(worker.is_some());
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        assert_eq!(
            config.lock().unwrap().search_index_sync_mode(),
            crate::config::SearchIndexSyncMode::Background
        );
        std::fs::rename(root.join("saved-conf"), root.join("conf")).unwrap();
        assert_eq!(
            ConfigStore::load(&root).unwrap().search_index_sync_mode(),
            crate::config::SearchIndexSyncMode::Background
        );
        drop(worker);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn live_mode_switches_reuse_and_stop_the_worker() {
        let mut worker = None;
        transition_search_worker(&mut worker, true, || Ok(1), || Ok(())).unwrap();
        assert_eq!(worker, Some(1));
        transition_search_worker(&mut worker, true, || panic!("duplicate worker"), || Ok(()))
            .unwrap();
        transition_search_worker(
            &mut worker,
            false,
            || panic!("lazy must not start"),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(worker, None);
        transition_search_worker(&mut worker, true, || Ok(2), || Ok(())).unwrap();
        assert_eq!(worker, Some(2));
    }

    #[test]
    fn failed_transitions_preserve_the_previous_mode() {
        let mut worker = None::<u8>;
        assert!(
            transition_search_worker(
                &mut worker,
                true,
                || Err("spawn".into()),
                || -> Result<(), String> { panic!("must not save") }
            )
            .is_err()
        );
        assert_eq!(worker, None);
        assert!(
            transition_search_worker(&mut worker, true, || Ok(1), || Err::<(), _>("save".into()))
                .is_err()
        );
        assert_eq!(worker, None);
        worker = Some(2);
        assert!(
            transition_search_worker(
                &mut worker,
                false,
                || panic!(),
                || Err::<(), _>("save".into())
            )
            .is_err()
        );
        assert_eq!(worker, Some(2));
    }
}

pub fn apply_window_transparency_to_main(app: &tauri::AppHandle, percent: u8) {
    let app_for_ui = app.clone();
    if let Err(error) = app.run_on_main_thread(move || {
        let Some(window) = app_for_ui.get_webview_window("main") else {
            return;
        };
        if let Err(error) = crate::platform::ui::apply_webview_transparency(&window, percent) {
            crate::log_error!("[window] failed to apply transparency: {error}");
        }
    }) {
        crate::log_error!("[window] failed to schedule transparency: {error}");
    }
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct WindowEffectResult {
    effect: String,
    applied: bool,
    error: Option<String>,
}

pub fn apply_window_effect_to_main(app: &tauri::AppHandle, effect: &str, config: &GeneralConfig) {
    let app_for_ui = app.clone();
    let effect = effect.to_owned();
    let config = config.clone();
    if let Err(error) = app.run_on_main_thread(move || {
        let Some(window) = app_for_ui.get_webview_window("main") else {
            return;
        };
        let system_dark = matches!(window.theme(), Ok(tauri::Theme::Dark));
        let is_dark = config.theme_is_dark(system_dark);
        let outcome = crate::platform::apply_window_effect(&window, &effect, is_dark);
        if let Err(error) = &outcome {
            crate::log_error!("[window] failed to apply window effect: {error}");
        }
        let result = WindowEffectResult {
            effect: effect.clone(),
            applied: outcome.is_ok(),
            error: outcome.err(),
        };
        if let Err(error) = app_for_ui.emit("window-effect-result", result) {
            crate::log_warn!("[window] failed to announce window effect status: {error}");
        }
    }) {
        crate::log_error!("[window] failed to schedule window effect: {error}");
    }
}

#[tauri::command]
pub fn get_history_config(
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<HistoryConfigInfo, String> {
    let config = lock_state(&config, "configuration lock is poisoned")?;
    Ok(HistoryConfigInfo {
        max_items: config.max_items(),
        retention_days: config.retention_days(),
        recycle_bin_days: config.recycle_bin_days(),
    })
}

#[tauri::command]
pub fn set_history_config(
    config: tauri::State<'_, Mutex<ConfigStore>>,
    max_items: Option<u32>,
    retention_days: Option<u32>,
    recycle_bin_days: Option<u32>,
) -> Result<(), String> {
    lock_state(&config, "configuration lock is poisoned")?
        .set_history_config(max_items, retention_days, recycle_bin_days)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_export_config(
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<ExportConfigInfo, String> {
    let config = lock_state(&config, "configuration lock is poisoned")?;
    Ok(ExportConfigInfo::from_config(
        &config.auto_backup_config(),
        current_time_ms(),
    ))
}

#[tauri::command]
pub fn set_export_config(
    app: tauri::AppHandle,
    config: tauri::State<'_, Mutex<ConfigStore>>,
    update: ExportConfigUpdate,
) -> Result<ExportConfigInfo, String> {
    let now_ms = current_time_ms();
    let mut guard = lock_state(&config, "configuration lock is poisoned")?;
    let previous = guard.auto_backup_config();
    let password = match update.password {
        Some(value) if !value.is_empty() => Some(value),
        _ => previous.password,
    };
    let mut next = AutoBackupConfig::default();
    next.enabled = update.enabled;
    next.interval_hours = update.interval_hours;
    next.directory = update.directory;
    next.keep_count = update.keep_count;
    next.password = password;
    next.validate()?;
    guard
        .set_auto_backup_config(next, now_ms)
        .map_err(|error| error.to_string())?;
    let saved = guard.auto_backup_config();
    drop(guard);
    if let Err(error) = app.emit("export-config-changed", ()) {
        crate::log_warn!("[auto-backup] failed to emit export-config-changed: {error}");
    }
    Ok(ExportConfigInfo::from_config(&saved, now_ms))
}

fn current_time_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

#[tauri::command]
pub fn get_window_config(
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<WindowConfigInfo, String> {
    let config = lock_state(&config, "configuration lock is poisoned")?;
    Ok(WindowConfigInfo {
        launch_at_startup: config.launch_at_startup(),
        close_to_tray: config.close_to_tray(),
        single_instance: config.single_instance(),
    })
}

#[tauri::command]
pub fn set_window_config(
    app: tauri::AppHandle,
    config: tauri::State<'_, Mutex<ConfigStore>>,
    launch_at_startup: Option<bool>,
    close_to_tray: Option<bool>,
    single_instance: Option<bool>,
) -> Result<(), String> {
    let mut config = lock_state(&config, "configuration lock is poisoned")?;
    if let Some(v) = launch_at_startup {
        persist_autostart(&app, v, || {
            config.set_launch_at_startup(v).map_err(|e| e.to_string())
        })?;
    }
    if let Some(v) = close_to_tray {
        config.set_close_to_tray(v).map_err(|e| e.to_string())?;
    }
    if let Some(v) = single_instance {
        config.set_single_instance(v).map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// Frontend entry point for hiding the main window. Keeping this in the
/// backend ensures the WebView2 suspension follows every native hide.
#[tauri::command]
pub fn hide_main_window_command(app: tauri::AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "main window is unavailable".to_owned())?;
    crate::platform::hide_main_window(&window).map_err(|error| error.to_string())
}

/// Frontend entry point for showing the main window, shared by the float
/// panel and other windows. Resuming before `show` avoids exposing a blank
/// suspended surface.
#[tauri::command]
pub fn show_main_window_command(app: tauri::AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "main window is unavailable".to_owned())?;
    // A frontend-initiated first show is also a legitimate panel opener:
    // capture the external foreground before focusing our own window so the
    // list paste has a real previous application to return to.
    if !window.is_visible().unwrap_or(false) && !window.is_focused().unwrap_or(false) {
        crate::platform::show_main_window(&app);
        return Ok(());
    }
    crate::platform::restore_main_window(&window).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn save_window_position(
    config: tauri::State<'_, Mutex<ConfigStore>>,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let mut guard = lock_state(&config, "configuration lock is poisoned")?;
    WindowManager::save_position(&mut guard, x, y, width, height)
}

#[tauri::command]
pub fn restore_window_position(
    window: tauri::Window,
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<Option<WindowPosition>, String> {
    let mut config = lock_state(&config, "configuration lock is poisoned")?;
    let Some((x, y, width, height)) = WindowManager::restore_position(&config) else {
        return Ok(None);
    };
    let saved = WindowPosition {
        x,
        y,
        width,
        height,
    };
    let work_areas = match window.available_monitors() {
        Ok(monitors) => monitors
            .into_iter()
            .map(|monitor| {
                let area = monitor.work_area();
                WindowWorkArea {
                    x: area.position.x,
                    y: area.position.y,
                    width: area.size.width,
                    height: area.size.height,
                }
            })
            .collect::<Vec<_>>(),
        Err(error) => {
            crate::log_error!(
                "[window] failed to enumerate monitors while restoring bounds: {error}"
            );
            Vec::new()
        }
    };
    let restored = clamp_window_position_to_work_areas(saved, &work_areas);
    if restored != saved {
        WindowManager::save_position(
            &mut config,
            restored.x,
            restored.y,
            restored.width,
            restored.height,
        )?;
    }
    Ok(Some(restored))
}
