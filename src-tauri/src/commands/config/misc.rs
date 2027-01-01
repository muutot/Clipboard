use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::CaptureState;
use crate::config::ConfigStore;
use crate::keyboard::{
    HotkeyRegistrationFailure, HotkeyRegistrationStatus, KeyboardConfig, KeyboardManager,
    is_global_action,
};
use crate::platform::windows::hotkey::HotkeyManager;
use crate::platform::{self, ClipboardMonitor, RuntimeInfo};
use crate::privacy::{PauseSnapshot, PrivacyManager, now_epoch_ms};
use crate::storage::{ClipboardRepository, Database};

use super::{
    ApplicationFilterSettings, DiscoveredApplication, PasteDeliveryError, PrivacyPauseState,
    PrivacySettings, PrivacyStatus,
};
use crate::commands::lock::lock_state;

/// Timed pause durations offered by the settings panel and tray menu.
pub(crate) const TIMED_PAUSE_MINUTES: [u32; 3] = [15, 30, 60];
pub(crate) const PRIVACY_PAUSE_CHANGED_EVENT: &str = "privacy-pause-changed";

#[tauri::command]
pub fn get_runtime_info() -> RuntimeInfo {
    platform::runtime_info()
}

#[tauri::command]
pub fn get_window_effect_capabilities() -> platform::WindowEffectCapabilities {
    platform::window_effect_capabilities()
}

/// OS UI locale name for the `language: "system"` setting. The webview's
/// `navigator.language` follows the Chromium accepted-language list, which on
/// Windows can disagree with the OS display language, so the frontend prefers
/// this answer and only falls back to `navigator.language` when it is `null`.
#[tauri::command]
pub fn get_os_locale() -> Option<String> {
    platform::os_locale_name()
}

/// Opens the WebView developer console for the calling window. The tauri
/// `devtools` feature keeps this available in release builds; the About panel
/// button and the app-wide F12 handler both route here.
#[tauri::command]
pub fn open_devtools(webview: tauri::WebviewWindow) {
    webview.open_devtools();
}

#[tauri::command]
pub fn toggle_privacy_pause(
    app: tauri::AppHandle,
    config: tauri::State<'_, Mutex<ConfigStore>>,
    privacy: tauri::State<'_, Mutex<PrivacyManager>>,
) -> Result<PrivacyStatus, String> {
    // Hold the privacy lock through persistence to serialize with tray
    // toggles. On failure the settings command retains the previous state.
    let mut privacy = lock_state(&privacy, "privacy manager lock is poisoned")?;
    let mut config = lock_state(&config, "configuration lock is poisoned")?;
    let paused = !privacy.is_paused();
    config
        .set_privacy_pause(paused, None)
        .map_err(|error| error.to_string())?;
    if paused {
        privacy.pause_indefinitely();
    } else {
        privacy.resume_pause();
    }
    let status = privacy_status(&privacy, &config);
    let snapshot = privacy.pause_snapshot();
    drop(config);
    drop(privacy);

    emit_privacy_pause_changed(&app, snapshot);
    Ok(status)
}

#[tauri::command]
pub fn pause_privacy_for(
    app: tauri::AppHandle,
    config: tauri::State<'_, Mutex<ConfigStore>>,
    privacy: tauri::State<'_, Mutex<PrivacyManager>>,
    minutes: u32,
) -> Result<PrivacyStatus, String> {
    let until_ms = timed_pause_deadline_ms(minutes, now_epoch_ms())?;
    let mut privacy = lock_state(&privacy, "privacy manager lock is poisoned")?;
    let mut config = lock_state(&config, "configuration lock is poisoned")?;
    config
        .set_privacy_pause(true, Some(until_ms))
        .map_err(|error| error.to_string())?;
    privacy.pause_until(until_ms);
    let status = privacy_status(&privacy, &config);
    let snapshot = privacy.pause_snapshot();
    drop(config);
    drop(privacy);

    emit_privacy_pause_changed(&app, snapshot);
    schedule_pause_expiry(&app, until_ms);
    Ok(status)
}

#[tauri::command]
pub fn set_skip_next_capture(
    app: tauri::AppHandle,
    capture: tauri::State<'_, CaptureState>,
    enabled: bool,
) -> Result<PrivacyPauseState, String> {
    let snapshot = capture.set_skip_next_capture(enabled);
    emit_privacy_pause_changed(&app, snapshot);
    Ok(PrivacyPauseState::from(snapshot))
}

fn timed_pause_deadline_ms(minutes: u32, now_ms: u64) -> Result<u64, String> {
    if !TIMED_PAUSE_MINUTES.contains(&minutes) {
        return Err("pause duration must be 15, 30 or 60 minutes".to_owned());
    }
    Ok(now_ms + u64::from(minutes) * 60_000)
}

fn privacy_status(privacy: &PrivacyManager, config: &ConfigStore) -> PrivacyStatus {
    let snapshot = privacy.pause_snapshot();
    PrivacyStatus {
        paused: snapshot.paused,
        pause_until_ms: snapshot.pause_until_ms,
        skip_next_capture: snapshot.skip_next_capture,
        master_password_hash_set: config.privacy_master_password_hash().is_some(),
    }
}

/// Emits the pause/skip status snapshot shared by the main window and the
/// settings panel; the tray rebuilds its menu from the same event.
pub(crate) fn emit_privacy_pause_changed<R: Runtime>(app: &AppHandle<R>, snapshot: PauseSnapshot) {
    if let Err(error) = app.emit(
        PRIVACY_PAUSE_CHANGED_EVENT,
        PrivacyPauseState::from(snapshot),
    ) {
        crate::log_error!("[privacy] failed to emit pause-changed: {error}");
    }
}

/// Schedules a one-shot background wakeup for the timed pause deadline. Each
/// state change replaces the deadline, and expiry checks the exact deadline
/// before resuming, so an older timer cannot clear a newer pause.
pub(crate) fn schedule_pause_expiry<R: Runtime>(app: &AppHandle<R>, until_ms: u64) {
    let app = app.clone();
    let spawn = thread::Builder::new()
        .name("privacy-pause-expiry".to_owned())
        .spawn(move || {
            loop {
                let now = now_epoch_ms();
                if now >= until_ms {
                    break;
                }
                let remaining = until_ms - now;
                thread::sleep(Duration::from_millis(remaining.min(60_000)));
            }
            expire_timed_pause_for_app(&app, until_ms);
        });
    if let Err(error) = spawn {
        crate::log_warn!("[privacy] failed to schedule timed-pause expiry: {error}");
    }
}

pub(crate) fn schedule_pause_expiry_if_needed<R: Runtime>(app: &AppHandle<R>) {
    let Some(privacy) = app.try_state::<Mutex<PrivacyManager>>() else {
        return;
    };
    let Ok(privacy) = privacy.lock() else {
        return;
    };
    let snapshot = privacy.pause_snapshot();
    drop(privacy);
    if snapshot.paused
        && let Some(until_ms) = snapshot.pause_until_ms
    {
        schedule_pause_expiry(app, until_ms);
    }
}

fn expire_timed_pause_for_app<R: Runtime>(app: &AppHandle<R>, until_ms: u64) {
    let Some(privacy) = app.try_state::<Mutex<PrivacyManager>>() else {
        return;
    };
    let Some(config) = app.try_state::<Mutex<ConfigStore>>() else {
        return;
    };
    let Some((snapshot, persist_error)) = expire_timed_pause(&privacy, &config, until_ms) else {
        return;
    };
    if let Some(error) = persist_error {
        crate::log_error!("[privacy] failed to persist timed-pause expiry: {error}");
    }
    emit_privacy_pause_changed(app, snapshot);
    crate::platform::refresh_tray_recent_menu(app);
}

/// Resumes only when the runtime still holds the exact timed deadline the
/// timer was scheduled for; returns the new snapshot and any save error.
fn expire_timed_pause(
    privacy: &Mutex<PrivacyManager>,
    config: &Mutex<ConfigStore>,
    expected_until_ms: u64,
) -> Option<(PauseSnapshot, Option<String>)> {
    let mut privacy = match privacy.lock() {
        Ok(privacy) => privacy,
        Err(poisoned) => poisoned.into_inner(),
    };
    let snapshot = privacy.pause_snapshot();
    if !snapshot.paused || snapshot.pause_until_ms != Some(expected_until_ms) {
        return None;
    }
    let persist_error = match config.lock() {
        Ok(mut config) => config
            .set_privacy_pause(false, None)
            .err()
            .map(|error| error.to_string()),
        Err(_) => Some("configuration lock is poisoned".to_owned()),
    };
    privacy.resume_pause();
    Some((privacy.pause_snapshot(), persist_error))
}

#[tauri::command]
pub fn check_sensitive_content(
    privacy: tauri::State<'_, Mutex<PrivacyManager>>,
    text: String,
) -> Result<bool, String> {
    Ok(lock_state(&privacy, "privacy manager lock is poisoned")?.is_sensitive_content(&text))
}

#[tauri::command]
pub fn get_privacy_status(
    config: tauri::State<'_, Mutex<ConfigStore>>,
    privacy: tauri::State<'_, Mutex<PrivacyManager>>,
) -> Result<PrivacyStatus, String> {
    let privacy = lock_state(&privacy, "privacy manager lock is poisoned")?;
    let config = lock_state(&config, "configuration lock is poisoned")?;

    Ok(privacy_status(&privacy, &config))
}

#[tauri::command]
pub fn get_privacy_settings(
    config: tauri::State<'_, Mutex<ConfigStore>>,
    privacy: tauri::State<'_, Mutex<PrivacyManager>>,
) -> Result<PrivacySettings, String> {
    let privacy = lock_state(&privacy, "privacy manager lock is poisoned")?;
    let config = lock_state(&config, "configuration lock is poisoned")?;

    Ok(PrivacySettings {
        paused: privacy.is_paused(),
        local_only: config.privacy_local_only(),
        sensitive_patterns: config.sensitive_patterns().to_vec(),
        auto_clear_clipboard_minutes: config.auto_clear_clipboard_minutes(),
    })
}

#[tauri::command]
pub fn set_privacy_settings(
    config: tauri::State<'_, Mutex<ConfigStore>>,
    sync_cancellation: tauri::State<'_, crate::commands::sync::SyncCancellation>,
    privacy: tauri::State<'_, Mutex<PrivacyManager>>,
    capture: tauri::State<'_, CaptureState>,
    local_only: Option<bool>,
    sensitive_patterns: Option<Vec<String>>,
    auto_clear_clipboard_minutes: Option<u32>,
) -> Result<PrivacySettings, String> {
    apply_privacy_settings(
        config.inner(),
        sync_cancellation.inner(),
        privacy.inner(),
        capture.inner(),
        local_only,
        sensitive_patterns,
        auto_clear_clipboard_minutes,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_privacy_settings(
    config: &Mutex<ConfigStore>,
    sync_cancellation: &crate::commands::sync::SyncCancellation,
    privacy: &Mutex<PrivacyManager>,
    capture: &CaptureState,
    local_only: Option<bool>,
    sensitive_patterns: Option<Vec<String>>,
    auto_clear_clipboard_minutes: Option<u32>,
) -> Result<PrivacySettings, String> {
    // Validate the pattern list up front so nothing is persisted when one of
    // the regexes fails to compile.
    if let Some(patterns) = sensitive_patterns.as_ref() {
        for pattern in patterns {
            if let Err(error) = crate::privacy::SensitivePattern::compile(pattern.trim()) {
                return Err(format!("invalid sensitive pattern {pattern:?}: {error}"));
            }
        }
    }
    // Validate the auto-clear interval up front too, so an unsupported value
    // never persists alongside a valid value from the same request.
    if let Some(minutes) = auto_clear_clipboard_minutes
        && minutes != 0
        && !crate::config::AUTO_CLEAR_CLIPBOARD_MINUTES.contains(&minutes)
    {
        return Err(crate::storage::StorageError::InvalidAutoClearMinutes(minutes).to_string());
    }

    // Use the same privacy -> config order as pause/getters, and retain the
    // privacy guard through both runtime mirrors. A later save must not apply
    // before this one, and a poisoned runtime must fail before persistence.
    let mut privacy = lock_state(&privacy, "privacy manager lock is poisoned")?;
    let persisted_patterns: Option<Vec<String>> = {
        let mut config = lock_state(&config, "configuration lock is poisoned")?;
        if let Some(value) = local_only {
            config
                .set_privacy_local_only(value)
                .map_err(|error| error.to_string())?;
            if value {
                sync_cancellation.cancel_active();
            }
        }
        if let Some(minutes) = auto_clear_clipboard_minutes {
            config
                .set_auto_clear_clipboard_minutes(minutes)
                .map_err(|error| error.to_string())?;
        }
        sensitive_patterns
            .map(|patterns| {
                config
                    .set_sensitive_patterns(patterns)
                    .map_err(|error| error.to_string())
            })
            .transpose()?
    };

    // Mirror the persisted values into the runtime managers so the running
    // capture worker picks them up without a restart.
    if let Some(patterns) = persisted_patterns {
        let compiled = crate::privacy::compile_sensitive_patterns(&patterns);

        privacy.sensitive_patterns = compiled.clone();
        capture.set_sensitive_patterns(compiled);
    }

    // No event is emitted here: the command returns the fresh
    // `PrivacySettings` and the settings panel renders from that value.

    let config = lock_state(&config, "configuration lock is poisoned")?;

    Ok(PrivacySettings {
        paused: privacy.is_paused(),
        local_only: config.privacy_local_only(),
        sensitive_patterns: config.sensitive_patterns().to_vec(),
        auto_clear_clipboard_minutes: config.auto_clear_clipboard_minutes(),
    })
}

#[tauri::command]
pub fn get_auto_tag_rules(
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<Vec<crate::config::AutoTagRule>, String> {
    Ok(lock_state(&config, "configuration lock is poisoned")?
        .auto_tag_rules()
        .to_vec())
}

#[tauri::command]
pub fn set_auto_tag_rules(
    config: tauri::State<'_, Mutex<ConfigStore>>,
    capture: tauri::State<'_, CaptureState>,
    rules: Vec<crate::config::AutoTagRule>,
) -> Result<Vec<crate::config::AutoTagRule>, String> {
    apply_auto_tag_rules(config.inner(), capture.inner(), rules)
}

fn apply_auto_tag_rules(
    config: &Mutex<ConfigStore>,
    capture: &CaptureState,
    rules: Vec<crate::config::AutoTagRule>,
) -> Result<Vec<crate::config::AutoTagRule>, String> {
    crate::tags::validate_auto_tag_rules(&rules)?;

    // Retain the config guard until the running rules match this save, so an
    // older caller cannot apply after a newer caller has already persisted.
    let mut config = lock_state(&config, "configuration lock is poisoned")?;
    let persisted = config
        .set_auto_tag_rules(rules)
        .map_err(|error| error.to_string())?;

    // Mirror into the running capture worker without a restart.
    capture.set_auto_tag_rules(crate::tags::compile_auto_tag_rules(&persisted));
    drop(config);
    Ok(persisted)
}

#[tauri::command]
pub fn get_source_mapping_rules(
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<Vec<crate::config::SourceMappingRule>, String> {
    Ok(lock_state(&config, "configuration lock is poisoned")?
        .source_mapping_rules()
        .to_vec())
}

#[tauri::command]
pub fn set_source_mapping_rules(
    app: tauri::AppHandle,
    config: tauri::State<'_, Mutex<ConfigStore>>,
    rules: Vec<crate::config::SourceMappingRule>,
) -> Result<Vec<crate::config::SourceMappingRule>, String> {
    save_source_mapping_rules(config.inner(), rules, || {
        if let Err(error) = app.emit("source-mapping-rules-changed", ()) {
            crate::log_error!("[config] failed to emit source mapping rules change: {error}");
        }
    })
}

fn save_source_mapping_rules(
    config: &Mutex<ConfigStore>,
    rules: Vec<crate::config::SourceMappingRule>,
    notify: impl FnOnce(),
) -> Result<Vec<crate::config::SourceMappingRule>, String> {
    let saved = lock_state(&config, "configuration lock is poisoned")?
        .set_source_mapping_rules(rules)
        .map_err(|error| error.to_string())?;
    // A notification is an invalidation signal, not a possibly stale config
    // snapshot. Release the config lock before listeners re-read the latest rules.
    notify();
    Ok(saved)
}

fn compiled_preview_rules(
    rules: &[crate::config::AutoTagRule],
) -> Result<Vec<crate::tags::CompiledAutoTagRule>, String> {
    crate::tags::validate_auto_tag_rules(rules)?;
    Ok(crate::tags::compile_auto_tag_rules(
        &rules
            .iter()
            .map(|rule| rule.normalized())
            .collect::<Vec<_>>(),
    ))
}

#[tauri::command]
pub fn preview_auto_tag_rules(
    rules: Vec<crate::config::AutoTagRule>,
    text: String,
    source_app: String,
    kind: crate::domain::ClipboardKind,
) -> Result<Vec<String>, String> {
    if text.len() > 1_000_000 || source_app.len() > 4096 {
        return Err("sample is too large".into());
    }
    Ok(crate::tags::match_auto_tags(
        &compiled_preview_rules(&rules)?,
        &text,
        &source_app,
        kind,
    ))
}

#[tauri::command]
pub async fn preview_auto_tag_history(
    app: tauri::AppHandle,
    rules: Vec<crate::config::AutoTagRule>,
) -> Result<crate::storage::AutoTagHistoryPreview, String> {
    run_auto_tag_history(app, rules, false).await
}

#[tauri::command]
pub async fn apply_auto_tag_history(
    app: tauri::AppHandle,
    rules: Vec<crate::config::AutoTagRule>,
) -> Result<crate::storage::AutoTagHistoryPreview, String> {
    run_auto_tag_history(app, rules, true).await
}

async fn run_auto_tag_history(
    app: tauri::AppHandle,
    rules: Vec<crate::config::AutoTagRule>,
    apply: bool,
) -> Result<crate::storage::AutoTagHistoryPreview, String> {
    let compiled = compiled_preview_rules(&rules)?;
    let operation = app
        .state::<crate::background_operations::BackgroundOperations>()
        .start(
            crate::background_operations::OperationKind::Tags,
            &clipboard_sync::cancellation::CancellationToken::default(),
        )?;
    tauri::async_runtime::spawn_blocking(move || {
        let outcome = (|| {
            let result = app
                .state::<Database>()
                .auto_tag_history_with_progress(&compiled, apply, |progress| {
                    use crate::{background_operations::OperationPhase, storage::AutoTagPhase};
                    let phase = match progress.phase {
                        AutoTagPhase::Scanning => OperationPhase::Scanning,
                        AutoTagPhase::Applying => OperationPhase::Applying,
                    };
                    operation
                        .progress(phase, progress.completed, Some(progress.total))
                        .map_err(|error| {
                            crate::storage::StorageError::Io(std::io::Error::other(error))
                        })
                })
                .map_err(|error| error.to_string())?;
            if apply && result.changed_count > 0 {
                app.state::<crate::commands::clipboard::SearchResultCache>()
                    .clear();
                for event in ["clipboard-history-invalidated", "tags-changed"] {
                    if let Err(error) = app.emit(event, serde_json::json!({ "deletedIds": [] })) {
                        crate::log_warn!("[autotag] unable to broadcast {event}: {error}");
                    }
                }
            }
            Ok(result)
        })();
        operation.finish(outcome)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn get_keyboard_config(
    keyboard: tauri::State<'_, Mutex<KeyboardManager>>,
) -> Result<KeyboardConfig, String> {
    Ok(lock_state(&keyboard, "keyboard configuration lock is poisoned")?.config())
}

/// Structured keyboard failures let the WebView localize conflicts without parsing prose.
#[derive(Debug, serde::Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum KeyboardConfigCommandError {
    #[serde(rename_all = "camelCase")]
    ShortcutConflict {
        shortcut: String,
        first_action: String,
        second_action: String,
    },
    /// The OS refused one or more global chords and the backend rolled back
    /// or fell back. `config` is the effective configuration now on disk and
    /// applied, so the settings panel can replace its optimistic bindings.
    #[serde(rename_all = "camelCase")]
    RegistrationFailed {
        config: KeyboardConfig,
        failures: Vec<HotkeyRegistrationFailure>,
    },
    Failed {
        message: String,
    },
}

impl From<crate::storage::StorageError> for KeyboardConfigCommandError {
    fn from(error: crate::storage::StorageError) -> Self {
        match error {
            crate::storage::StorageError::ShortcutConflict {
                shortcut,
                first_action,
                second_action,
            } => Self::ShortcutConflict {
                shortcut,
                first_action,
                second_action,
            },
            error => Self::Failed {
                message: error.to_string(),
            },
        }
    }
}

impl From<String> for KeyboardConfigCommandError {
    fn from(message: String) -> Self {
        Self::Failed { message }
    }
}

/// Every window keeps its own copy of `conf/keyboard.json` (the main route's
/// keydown table and toolbar tooltips, the settings cards). The main window
/// only re-reads it on focus, and hovering a toolbar tab while the settings
/// window owns the focus never triggers that reload, so each persisted change
/// is broadcast like `general-settings-changed`; listeners apply the payload
/// directly instead of issuing another read.
fn announce_keyboard_config_changed(
    app: &tauri::AppHandle,
    keyboard: &Mutex<KeyboardManager>,
) -> Result<KeyboardConfig, KeyboardConfigCommandError> {
    let config = lock_state(&keyboard, "keyboard configuration lock is poisoned")?.config();
    if let Err(error) = app.emit("keyboard-config-changed", &config) {
        crate::log_warn!("[keyboard] failed to emit keyboard-config-changed: {error}");
    }
    Ok(config)
}

/// Re-registers global hotkeys after a keyboard change and maps the backend
/// outcome onto the structured command error. A refused chord leaves the
/// reconciled (rolled back or fallen back) config effective: the broadcast and
/// failure notice carry it before the command returns the error.
fn refresh_global_hotkeys_or_error(
    app: &tauri::AppHandle,
    keyboard: &tauri::State<'_, Mutex<KeyboardManager>>,
    hotkey_manager: &tauri::State<'_, Mutex<HotkeyManager>>,
    previous_config: &KeyboardConfig,
) -> Result<(), KeyboardConfigCommandError> {
    match crate::refresh_hotkey_registrations(keyboard, hotkey_manager, app, previous_config) {
        Ok(()) => {
            crate::resolve_hotkey_registration_notice(app);
            Ok(())
        }
        Err(crate::HotkeyRefreshError::Registration(failures)) => {
            let config = announce_keyboard_config_changed(app, keyboard)?;
            crate::publish_hotkey_registration_failures(app, &failures);
            Err(KeyboardConfigCommandError::RegistrationFailed { config, failures })
        }
        Err(crate::HotkeyRefreshError::Unavailable(message)) => {
            Err(KeyboardConfigCommandError::Failed { message })
        }
    }
}

#[tauri::command]
pub fn get_hotkey_registration_failures(
    status: tauri::State<'_, HotkeyRegistrationStatus>,
) -> Vec<HotkeyRegistrationFailure> {
    status.snapshot()
}

#[tauri::command]
pub fn dismiss_hotkey_registration_failures(
    app: tauri::AppHandle,
    status: tauri::State<'_, HotkeyRegistrationStatus>,
) {
    crate::clear_hotkey_registration_notice(&app, &status);
}

#[tauri::command]
pub fn configure_keyboard_shortcuts(
    app: tauri::AppHandle,
    keyboard: tauri::State<'_, Mutex<KeyboardManager>>,
    hotkey_manager: tauri::State<'_, Mutex<HotkeyManager>>,
    action: String,
    shortcuts: Vec<String>,
) -> Result<Vec<String>, KeyboardConfigCommandError> {
    let (previous_config, normalized) = {
        let mut km = lock_state(&keyboard, "keyboard configuration lock is poisoned")?;
        let previous = km.config();
        let normalized = km
            .set_action_shortcuts(action.clone(), shortcuts)
            .map_err(KeyboardConfigCommandError::from)?;
        (previous, normalized)
    };

    if is_global_action(&action) {
        refresh_global_hotkeys_or_error(&app, &keyboard, &hotkey_manager, &previous_config)?;
    }
    announce_keyboard_config_changed(&app, &keyboard)?;

    Ok(normalized)
}

#[tauri::command]
pub fn delete_keyboard_action(
    app: tauri::AppHandle,
    keyboard: tauri::State<'_, Mutex<KeyboardManager>>,
    hotkey_manager: tauri::State<'_, Mutex<HotkeyManager>>,
    action: String,
) -> Result<(), KeyboardConfigCommandError> {
    let previous_config = {
        let mut km = lock_state(&keyboard, "keyboard configuration lock is poisoned")?;
        let previous = km.config();
        km.delete_action(action.clone())
            .map_err(KeyboardConfigCommandError::from)?;
        previous
    };
    // Deleting a global binding must unregister it immediately instead of
    // leaving a stale OS hotkey until restart. The registry check keeps this
    // working for future global actions without edits here.
    if is_global_action(&action) {
        refresh_global_hotkeys_or_error(&app, &keyboard, &hotkey_manager, &previous_config)?;
    }
    announce_keyboard_config_changed(&app, &keyboard)?;
    Ok(())
}

#[tauri::command]
pub fn reset_keyboard_config(
    app: tauri::AppHandle,
    keyboard: tauri::State<'_, Mutex<KeyboardManager>>,
    hotkey_manager: tauri::State<'_, Mutex<HotkeyManager>>,
) -> Result<KeyboardConfig, KeyboardConfigCommandError> {
    let previous_config = {
        let mut km = lock_state(&keyboard, "keyboard configuration lock is poisoned")?;
        let previous = km.config();
        km.reset_to_defaults()
            .map_err(KeyboardConfigCommandError::from)?;
        previous
    };
    refresh_global_hotkeys_or_error(&app, &keyboard, &hotkey_manager, &previous_config)?;
    announce_keyboard_config_changed(&app, &keyboard)
}

#[cfg(target_os = "windows")]
fn classify_paste_failure(
    target: platform::windows::hotkey::QuickPasteHandle,
    error: String,
) -> PasteDeliveryError {
    let failure = PasteDeliveryError::from(error);
    if matches!(
        &failure,
        PasteDeliveryError::FocusLost(_) | PasteDeliveryError::Failed(_)
    ) && platform::windows::hotkey::target_is_elevated(target)
    {
        return PasteDeliveryError::elevated_target(failure.to_string());
    }
    failure
}

#[tauri::command]
pub async fn paste_to_previous_application(
    app: tauri::AppHandle,
    batch_token: Option<String>,
    hotkey_manager: tauri::State<'_, Mutex<HotkeyManager>>,
) -> Result<bool, PasteDeliveryError> {
    let target = if let Some(token) = &batch_token {
        Some(super::paste_batch::acquire(token)?)
    } else {
        super::paste_batch::refuse_single_during_batch()?;
        let target = lock_state(&hotkey_manager, "hotkey manager lock is poisoned")?
            .take_quick_paste_target();
        #[cfg(target_os = "windows")]
        if target.is_some_and(|target| !platform::windows::hotkey::is_external_paste_target(target))
        {
            crate::log_warn!("[paste] rejected non-external target for single paste");
            return Ok(false);
        }
        target
    };
    let Some(target) = target else {
        crate::dbg_log("paste_to_previous_application: no target");
        return Ok(false);
    };
    crate::dbg_log(&format!(
        "paste_to_previous_application: target=0x{target:X}"
    ));

    // Windows only lets the current foreground process hand activation to
    // another window. Do it before hiding the panel: after the first bulk item
    // hides the window, later items can no longer focus the target. The
    // activation helper is now the single authority for focus verification;
    // input is injected only after this succeeds.
    #[cfg(target_os = "windows")]
    if let Err(error) = platform::windows::hotkey::focus_quick_paste_target(target) {
        crate::log_warn!("[paste] foreground activation failed: {error}");
        crate::dbg_log(&format!(
            "paste_to_previous_application: focus error={error}"
        ));
        if let Some(token) = &batch_token {
            super::paste_batch::finish(token, false);
        }
        return Err(classify_paste_failure(
            target,
            format!("foreground activation failed: {error}"),
        ));
    }

    let main_window = app.get_webview_window("main");
    if let Some(window) = &main_window
        && let Err(error) = platform::hide_main_window(window)
    {
        crate::dbg_log(&format!(
            "paste_to_previous_application: hide window error={error}"
        ));
        if let Some(token) = &batch_token {
            super::paste_batch::finish(token, false);
        }
        return Err(PasteDeliveryError::failed(error.to_string()));
    }

    // The paste sequence sleeps and injects input; run it on the blocking
    // pool so the synchronous command does not freeze the main thread (and
    // with it every other window operation) for the whole duration.
    let paste_window = main_window.clone();
    let check_token = batch_token.clone();
    let result: Result<bool, PasteDeliveryError> =
        tauri::async_runtime::spawn_blocking(move || -> Result<bool, PasteDeliveryError> {
            thread::sleep(Duration::from_millis(40));
            if check_token
                .as_deref()
                .is_some_and(|token| !super::paste_batch::active(token))
            {
                crate::dbg_log("paste_to_previous_application: batch cancelled before injection");
                return Err(PasteDeliveryError::failed("paste batch was cancelled"));
            }
            if let Err(error) = platform::windows::hotkey::restore_window_and_paste(target) {
                crate::log_warn!("[paste] delivery failed: {error}");
                crate::dbg_log(&format!("paste_to_previous_application: error={error}"));
                if let Some(window) = &paste_window {
                    let _ = platform::restore_main_window(window);
                }
                #[cfg(target_os = "windows")]
                let failure = classify_paste_failure(target, error);
                #[cfg(not(target_os = "windows"))]
                let failure = PasteDeliveryError::from(error);
                return Err(failure);
            }
            crate::dbg_log("paste_to_previous_application: OK");
            Ok(true)
        })
        .await
        .map_err(|error| {
            PasteDeliveryError::failed(format!(
                "paste_to_previous_application task failed: {error}"
            ))
        })
        .and_then(|result| result);
    if let Some(token) = &batch_token {
        super::paste_batch::finish(token, result == Ok(true));
    }
    result
}

#[tauri::command]
pub fn get_application_filter_settings(
    database: tauri::State<'_, Database>,
    config: tauri::State<'_, Mutex<ConfigStore>>,
) -> Result<ApplicationFilterSettings, String> {
    let discovered_applications = database
        .list_source_applications()
        .map_err(|error| error.to_string())?;
    let discovered_with_icons = database
        .list_source_applications_with_icons()
        .map_err(|error| error.to_string())?;
    let ignored_applications = lock_state(&config, "configuration lock is poisoned")?
        .ignored_applications()
        .to_vec();

    Ok(ApplicationFilterSettings {
        discovered_applications,
        discovered_applications_with_icons: discovered_with_icons
            .into_iter()
            .map(|(name, icon_path)| DiscoveredApplication { name, icon_path })
            .collect(),
        ignored_applications,
    })
}

#[tauri::command]
pub fn configure_ignored_applications(
    config: tauri::State<'_, Mutex<ConfigStore>>,
    monitor: tauri::State<'_, Mutex<ClipboardMonitor>>,
    capture: tauri::State<'_, CaptureState>,
    applications: Vec<String>,
) -> Result<Vec<String>, String> {
    apply_ignored_applications(
        config.inner(),
        monitor.inner(),
        capture.inner(),
        applications,
    )
}

pub fn apply_ignored_applications(
    config: &Mutex<ConfigStore>,
    monitor: &Mutex<ClipboardMonitor>,
    capture: &CaptureState,
    applications: Vec<String>,
) -> Result<Vec<String>, String> {
    let mut monitor = lock_state(&monitor, "clipboard monitor lock is poisoned")?;
    let normalized = lock_state(&config, "configuration lock is poisoned")?
        .set_ignored_applications(applications)
        .map_err(|error| error.to_string())?;
    let normalized = capture.set_ignored_apps(normalized);
    monitor.set_ignored_apps(normalized.clone());
    Ok(normalized)
}

#[tauri::command]
pub fn set_clipboard_ignored_apps(
    config: tauri::State<'_, Mutex<ConfigStore>>,
    monitor: tauri::State<'_, Mutex<ClipboardMonitor>>,
    capture: tauri::State<'_, CaptureState>,
    apps: Vec<String>,
) -> Result<Vec<String>, String> {
    apply_ignored_applications(config.inner(), monitor.inner(), capture.inner(), apps)
}

#[cfg(test)]
mod tests {
    use super::{
        apply_auto_tag_rules, apply_ignored_applications, apply_privacy_settings,
        preview_auto_tag_rules, save_source_mapping_rules,
    };
    use crate::config::{AutoTagRule, ConfigStore, SourceMappingRule};
    use crate::domain::ClipboardKind;
    use crate::platform::ClipboardMonitor;
    use crate::privacy::PrivacyManager;
    use crate::state::CaptureState;
    use std::fs;

    #[test]
    fn keyboard_shortcut_conflicts_serialize_for_localized_feedback() {
        let root = std::env::temp_dir().join(format!(
            "clipboard-keyboard-feedback-{}",
            uuid::Uuid::new_v4()
        ));
        let mut keyboard = crate::keyboard::KeyboardManager::load(&root).unwrap();
        let before = keyboard.config();
        let error = keyboard
            .set_action_shortcuts("switchFilter1".into(), vec!["Alt+5".into()])
            .unwrap_err();
        let payload = serde_json::to_value(super::KeyboardConfigCommandError::from(error)).unwrap();
        assert_eq!(payload["kind"], "shortcut-conflict");
        assert_eq!(payload["shortcut"], "Alt+5");
        let mut actions = vec![
            payload["firstAction"].as_str().unwrap(),
            payload["secondAction"].as_str().unwrap(),
        ];
        actions.sort_unstable();
        assert_eq!(actions, vec!["switchFilter1", "switchFilter5"]);
        assert_eq!(keyboard.config().shortcuts, before.shortcuts);
        drop(keyboard);
        assert_eq!(
            crate::keyboard::KeyboardManager::load(&root)
                .unwrap()
                .config()
                .shortcuts,
            before.shortcuts
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keyboard_command_failures_retain_diagnostic_messages() {
        let error = super::KeyboardConfigCommandError::from("keyboard lock is poisoned".to_owned());
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            serde_json::json!({"kind": "failed", "message": "keyboard lock is poisoned"})
        );
    }

    #[test]
    fn keyboard_registration_failures_serialize_with_the_effective_config() {
        use std::collections::BTreeMap;

        let config = crate::keyboard::KeyboardConfig::from_shortcuts(BTreeMap::from([(
            "toggleWindow".to_owned(),
            vec!["Alt+C".to_owned()],
        )]));
        let failure = crate::keyboard::HotkeyRegistrationFailure::new(
            "toggleWindow",
            "RegisterHotKey failed for id=1",
        )
        .with_outcome(
            crate::keyboard::HotkeyRegistrationFallback::Previous,
            vec!["Alt+C".into()],
        );
        let error = super::KeyboardConfigCommandError::RegistrationFailed {
            config,
            failures: vec![failure],
        };
        let payload = serde_json::to_value(error).unwrap();
        assert_eq!(payload["kind"], "registration-failed");
        assert_eq!(
            payload["config"]["shortcuts"]["toggleWindow"],
            serde_json::json!(["Alt+C"])
        );
        assert_eq!(
            payload["failures"][0],
            serde_json::json!({
                "action": "toggleWindow",
                "error": "RegisterHotKey failed for id=1",
                "fallback": "previous",
                "restoredShortcuts": ["Alt+C"],
            })
        );
    }

    fn automatic_tag_rule(tag: &str) -> AutoTagRule {
        AutoTagRule {
            pattern: "fixture".into(),
            source_app: String::new(),
            kind: None,
            tag: tag.into(),
        }
    }

    #[test]
    fn automatic_tag_save_failure_keeps_the_running_rules() {
        let root =
            std::env::temp_dir().join(format!("clipboard-tag-policy-{}", uuid::Uuid::new_v4()));
        let config = Mutex::new(ConfigStore::load(&root).unwrap());
        let capture = CaptureState::new(&PrivacyManager::new(), vec![], 0, 100_000);
        apply_auto_tag_rules(&config, &capture, vec![automatic_tag_rule("old")]).unwrap();
        fs::rename(root.join("conf"), root.join("saved-conf")).unwrap();
        assert!(apply_auto_tag_rules(&config, &capture, vec![automatic_tag_rule("new")]).is_err());
        assert_eq!(
            crate::tags::match_auto_tags(
                &capture.policy.auto_tag_rules.read().unwrap(),
                "fixture",
                "",
                ClipboardKind::Text
            ),
            vec!["old"]
        );
        fs::rename(root.join("saved-conf"), root.join("conf")).unwrap();
        assert_eq!(
            ConfigStore::load(&root).unwrap().auto_tag_rules()[0].tag,
            "old"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_automatic_tag_saves_follow_runtime_application_order() {
        use std::sync::{Arc, mpsc};
        use std::time::{Duration, Instant};
        let root =
            std::env::temp_dir().join(format!("clipboard-tag-policy-{}", uuid::Uuid::new_v4()));
        let config = Arc::new(Mutex::new(ConfigStore::load(&root).unwrap()));
        let capture = CaptureState::new(&PrivacyManager::new(), vec![], 0, 100_000);
        let blocked_capture = capture.policy.auto_tag_rules.write().unwrap();
        let spawn_update = |tag: &str, started: Option<mpsc::Sender<()>>| {
            let config = config.clone();
            let capture = capture.clone();
            let tag = tag.to_owned();
            std::thread::spawn(move || {
                if let Some(started) = started {
                    started.send(()).unwrap();
                }
                apply_auto_tag_rules(&config, &capture, vec![automatic_tag_rule(&tag)])
            })
        };
        let initial_bytes = fs::metadata(root.join("conf/conf.json")).unwrap().len();
        let first = spawn_update("first", None);
        let deadline = Instant::now() + Duration::from_secs(3);
        let first_saved = loop {
            if fs::metadata(root.join("conf/conf.json")).unwrap().len() != initial_bytes {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let (started, receiver) = mpsc::channel();
        let first_bytes = fs::metadata(root.join("conf/conf.json")).unwrap().len();
        let second = spawn_update("second", Some(started));
        receiver.recv_timeout(Duration::from_secs(3)).unwrap();
        let deadline = Instant::now() + Duration::from_millis(200);
        let saved_ahead = loop {
            if fs::metadata(root.join("conf/conf.json")).unwrap().len() != first_bytes {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        drop(blocked_capture);
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();
        assert!(first_saved);
        assert!(
            !saved_ahead,
            "later tag rules must wait for the previous runtime update"
        );
        assert_eq!(
            crate::tags::match_auto_tags(
                &capture.policy.auto_tag_rules.read().unwrap(),
                "fixture",
                "",
                ClipboardKind::Text
            ),
            vec!["second"]
        );
        assert_eq!(
            ConfigStore::load(&root).unwrap().auto_tag_rules()[0].tag,
            "second"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unavailable_privacy_runtime_cannot_commit_a_new_capture_policy() {
        let root =
            std::env::temp_dir().join(format!("clipboard-privacy-policy-{}", uuid::Uuid::new_v4()));
        let mut store = ConfigStore::load(&root).unwrap();
        store
            .set_sensitive_patterns(vec!["old-secret".into()])
            .unwrap();
        let mut manager = PrivacyManager::new();
        manager.sync_with_config(&store);
        let capture = CaptureState::new(&manager, vec![], 0, 100_000);
        let config = Mutex::new(store);
        let privacy = std::sync::Arc::new(Mutex::new(manager));
        let poisoned = privacy.clone();
        let _ = std::thread::spawn(move || {
            let _guard = poisoned.lock().unwrap();
            panic!("simulate a failed privacy operation");
        })
        .join();
        let result = apply_privacy_settings(
            &config,
            &Default::default(),
            &privacy,
            &capture,
            None,
            Some(vec!["new-secret".into()]),
            None,
        );
        assert!(result.is_err());
        assert_eq!(config.lock().unwrap().sensitive_patterns(), &["old-secret"]);
        assert_eq!(
            ConfigStore::load(&root).unwrap().sensitive_patterns(),
            &["old-secret"]
        );
        assert!(capture.should_skip(None, Some("old-secret")));
        assert!(!capture.should_skip(None, Some("new-secret")));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn privacy_policy_updates_apply_only_after_a_successful_save() {
        let root =
            std::env::temp_dir().join(format!("clipboard-privacy-policy-{}", uuid::Uuid::new_v4()));
        let store = ConfigStore::load(&root).unwrap();
        let privacy = Mutex::new(PrivacyManager::new());
        let capture = CaptureState::new(&privacy.lock().unwrap(), vec![], 0, 100_000);
        let config = Mutex::new(store);
        let cancellation = Default::default();
        apply_privacy_settings(
            &config,
            &cancellation,
            &privacy,
            &capture,
            None,
            Some(vec!["old-secret".into()]),
            None,
        )
        .unwrap();
        fs::rename(root.join("conf"), root.join("saved-conf")).unwrap();
        assert!(
            apply_privacy_settings(
                &config,
                &cancellation,
                &privacy,
                &capture,
                None,
                Some(vec!["new-secret".into()]),
                None,
            )
            .is_err()
        );
        assert!(privacy.lock().unwrap().is_sensitive_content("old-secret"));
        assert!(capture.should_skip(None, Some("old-secret")));
        assert!(!capture.should_skip(None, Some("new-secret")));
        fs::rename(root.join("saved-conf"), root.join("conf")).unwrap();
        assert!(
            apply_privacy_settings(
                &config,
                &cancellation,
                &privacy,
                &capture,
                None,
                Some(vec!["[".into()]),
                None,
            )
            .is_err()
        );
        let saved = apply_privacy_settings(
            &config,
            &cancellation,
            &privacy,
            &capture,
            Some(true),
            Some(vec!["new-secret".into()]),
            None,
        )
        .unwrap();
        assert!(saved.local_only);
        assert_eq!(saved.sensitive_patterns, vec!["new-secret"]);
        assert!(privacy.lock().unwrap().is_sensitive_content("new-secret"));
        assert!(!capture.should_skip(None, Some("old-secret")));
        assert!(capture.should_skip(None, Some("new-secret")));
        assert_eq!(
            ConfigStore::load(&root).unwrap().sensitive_patterns(),
            &["new-secret"]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn auto_clear_interval_persists_and_rejects_unsupported_values() {
        let root =
            std::env::temp_dir().join(format!("clipboard-privacy-policy-{}", uuid::Uuid::new_v4()));
        let store = ConfigStore::load(&root).unwrap();
        assert_eq!(store.auto_clear_clipboard_minutes(), 0);
        let privacy = Mutex::new(PrivacyManager::new());
        let capture = CaptureState::new(&privacy.lock().unwrap(), vec![], 0, 100_000);
        let config = Mutex::new(store);
        let cancellation = Default::default();

        let saved = apply_privacy_settings(
            &config,
            &cancellation,
            &privacy,
            &capture,
            None,
            None,
            Some(15),
        )
        .unwrap();
        assert_eq!(saved.auto_clear_clipboard_minutes, 15);
        assert_eq!(
            ConfigStore::load(&root)
                .unwrap()
                .auto_clear_clipboard_minutes(),
            15
        );

        // Unsupported interval: rejected without touching the stored value,
        // even when a valid change arrives in the same request.
        assert!(
            apply_privacy_settings(
                &config,
                &cancellation,
                &privacy,
                &capture,
                Some(false),
                None,
                Some(7),
            )
            .is_err()
        );
        assert_eq!(
            ConfigStore::load(&root)
                .unwrap()
                .auto_clear_clipboard_minutes(),
            15
        );
        assert!(ConfigStore::load(&root).unwrap().privacy_local_only());

        let disabled = apply_privacy_settings(
            &config,
            &cancellation,
            &privacy,
            &capture,
            None,
            None,
            Some(0),
        )
        .unwrap();
        assert_eq!(disabled.auto_clear_clipboard_minutes, 0);
        assert_eq!(
            ConfigStore::load(&root)
                .unwrap()
                .auto_clear_clipboard_minutes(),
            0
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_privacy_saves_wait_for_the_previous_runtime_application() {
        use std::sync::{Arc, mpsc};
        use std::time::{Duration, Instant};
        let root =
            std::env::temp_dir().join(format!("clipboard-privacy-policy-{}", uuid::Uuid::new_v4()));
        let config = Arc::new(Mutex::new(ConfigStore::load(&root).unwrap()));
        let privacy = Arc::new(Mutex::new(PrivacyManager::new()));
        let capture = CaptureState::new(&privacy.lock().unwrap(), vec![], 0, 100_000);
        let cancellation = Arc::new(crate::commands::sync::SyncCancellation::default());
        // Block the real capture-policy application, after the first save.
        let blocked_capture = capture.policy.sensitive_patterns.write().unwrap();
        let spawn_update = |pattern: &str, started: Option<mpsc::Sender<()>>| {
            let config = config.clone();
            let privacy = privacy.clone();
            let capture = capture.clone();
            let cancellation = cancellation.clone();
            let pattern = pattern.to_owned();
            std::thread::spawn(move || {
                if let Some(started) = started {
                    started.send(()).unwrap();
                }
                apply_privacy_settings(
                    &config,
                    &cancellation,
                    &privacy,
                    &capture,
                    None,
                    Some(vec![pattern]),
                    None,
                )
            })
        };
        let first = spawn_update("first-secret", None);
        let deadline = Instant::now() + Duration::from_secs(3);
        let first_saved = loop {
            if config.lock().unwrap().sensitive_patterns() == ["first-secret"] {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let (started, receiver) = mpsc::channel();
        let second = spawn_update("second-secret", Some(started));
        receiver.recv_timeout(Duration::from_secs(3)).unwrap();
        let deadline = Instant::now() + Duration::from_millis(200);
        let saved_ahead = loop {
            if config.lock().unwrap().sensitive_patterns() == ["second-secret"] {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        drop(blocked_capture);
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();
        assert!(first_saved, "first request must reach persistence");
        assert!(
            !saved_ahead,
            "second request must not save ahead of the blocked runtime update"
        );
        assert!(capture.should_skip(None, Some("second-secret")));
        assert!(!capture.should_skip(None, Some("first-secret")));
        assert!(
            privacy
                .lock()
                .unwrap()
                .is_sensitive_content("second-secret")
        );
        assert_eq!(
            ConfigStore::load(&root).unwrap().sensitive_patterns(),
            &["second-secret"]
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn timed_pause_deadline_accepts_only_supported_durations() {
        for minutes in super::TIMED_PAUSE_MINUTES {
            assert_eq!(
                super::timed_pause_deadline_ms(minutes, 1_000).unwrap(),
                1_000 + u64::from(minutes) * 60_000
            );
        }
        for minutes in [0u32, 1, 14, 16, 45, 61, 120] {
            assert!(super::timed_pause_deadline_ms(minutes, 1_000).is_err());
        }
    }

    #[test]
    fn pause_state_payloads_serialize_in_camel_case() {
        let snapshot = crate::privacy::PauseSnapshot {
            paused: true,
            pause_until_ms: Some(42),
            skip_next_capture: true,
        };
        assert_eq!(
            serde_json::to_value(crate::commands::config::PrivacyPauseState::from(snapshot))
                .unwrap(),
            serde_json::json!({
                "paused": true,
                "pauseUntilMs": 42,
                "skipNextCapture": true,
            })
        );
        let status = crate::commands::config::PrivacyStatus {
            paused: true,
            pause_until_ms: None,
            skip_next_capture: false,
            master_password_hash_set: true,
        };
        assert_eq!(
            serde_json::to_value(status).unwrap(),
            serde_json::json!({
                "paused": true,
                "pauseUntilMs": null,
                "skipNextCapture": false,
                "masterPasswordHashSet": true,
            })
        );
    }

    #[test]
    fn expire_timed_pause_resumes_only_the_matching_deadline() {
        let root =
            std::env::temp_dir().join(format!("clipboard-timed-pause-{}", uuid::Uuid::new_v4()));
        let mut store = ConfigStore::load(&root).unwrap();
        let until = crate::privacy::now_epoch_ms() + 60_000;
        store.set_privacy_pause(true, Some(until)).unwrap();
        let mut manager = PrivacyManager::new();
        manager.sync_with_config(&store);
        let capture = CaptureState::new(&manager, vec![], 0, 100_000);
        let privacy = Mutex::new(manager);
        let config = Mutex::new(store);

        assert!(super::expire_timed_pause(&privacy, &config, until + 1).is_none());
        assert!(privacy.lock().unwrap().is_paused());
        assert!(capture.is_paused());
        assert_eq!(config.lock().unwrap().privacy_pause_until_ms(), Some(until));

        let (snapshot, persist_error) =
            super::expire_timed_pause(&privacy, &config, until).unwrap();
        assert!(persist_error.is_none());
        assert_eq!(
            snapshot,
            crate::privacy::PauseSnapshot {
                paused: false,
                pause_until_ms: None,
                skip_next_capture: false,
            }
        );
        assert!(!privacy.lock().unwrap().is_paused());
        assert!(!capture.is_paused());
        assert!(!config.lock().unwrap().privacy_paused());
        assert_eq!(config.lock().unwrap().privacy_pause_until_ms(), None);
        assert!(super::expire_timed_pause(&privacy, &config, until).is_none());

        drop(config);
        let reloaded = ConfigStore::load(&root).unwrap();
        assert!(!reloaded.privacy_paused());
        assert_eq!(reloaded.privacy_pause_until_ms(), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn timed_pause_expiry_still_resumes_when_persistence_fails() {
        let root = std::env::temp_dir().join(format!(
            "clipboard-timed-pause-failure-{}",
            uuid::Uuid::new_v4()
        ));
        let mut store = ConfigStore::load(&root).unwrap();
        let until = crate::privacy::now_epoch_ms() + 60_000;
        store.set_privacy_pause(true, Some(until)).unwrap();
        let mut manager = PrivacyManager::new();
        manager.sync_with_config(&store);
        let privacy = Mutex::new(manager);
        let config = Mutex::new(store);
        fs::rename(root.join("conf"), root.join("saved-conf")).unwrap();

        let (snapshot, persist_error) =
            super::expire_timed_pause(&privacy, &config, until).unwrap();
        assert!(!snapshot.paused);
        assert!(persist_error.is_some());
        assert!(!privacy.lock().unwrap().is_paused());
        assert!(config.lock().unwrap().privacy_paused());
        assert_eq!(config.lock().unwrap().privacy_pause_until_ms(), Some(until));

        fs::rename(root.join("saved-conf"), root.join("conf")).unwrap();
        assert!(
            config
                .lock()
                .unwrap()
                .normalize_privacy_pause(until)
                .unwrap()
        );
        assert!(!config.lock().unwrap().privacy_paused());
        assert_eq!(config.lock().unwrap().privacy_pause_until_ms(), None);
        fs::remove_dir_all(root).unwrap();
    }

    use std::path::PathBuf;
    use std::sync::Mutex;

    fn config_fixture(name: &str) -> (PathBuf, Mutex<ConfigStore>) {
        let root = std::env::temp_dir().join(format!(
            "clipboard-config-misc-{name}-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir_all(&root).unwrap();
        let store = Mutex::new(ConfigStore::load(&root).unwrap());
        (root, store)
    }

    fn rule(
        pattern: &str,
        tag: &str,
        source_app: &str,
        kind: Option<ClipboardKind>,
    ) -> AutoTagRule {
        AutoTagRule {
            pattern: pattern.to_owned(),
            tag: tag.to_owned(),
            source_app: source_app.to_owned(),
            kind,
        }
    }

    #[test]
    fn source_mapping_notifies_only_after_normalized_rules_are_persisted() {
        let (root, config) = config_fixture("source-mapping-save");
        let expected = vec![SourceMappingRule {
            domain: "example.com".into(),
            title_keyword: "Topic".into(),
            name: "Example".into(),
        }];
        let mut notified = false;
        let saved = save_source_mapping_rules(
            &config,
            vec![SourceMappingRule {
                domain: " Example.COM ".into(),
                title_keyword: " Topic ".into(),
                name: " Example ".into(),
            }],
            || {
                notified = true;
                // Both reads would expose a premature notification; taking
                // the mutex here also proves it is released before notifying.
                assert_eq!(config.lock().unwrap().source_mapping_rules(), expected);
                assert_eq!(
                    ConfigStore::load(&root).unwrap().source_mapping_rules(),
                    expected
                );
            },
        )
        .unwrap();
        assert!(notified);
        assert_eq!(saved, expected);
        drop(config);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn source_mapping_save_failure_keeps_rules_and_does_not_notify() {
        let (root, config) = config_fixture("source-mapping-failure");
        let original = vec![SourceMappingRule {
            domain: "example.com".into(),
            title_keyword: String::new(),
            name: "Original".into(),
        }];
        config
            .lock()
            .unwrap()
            .set_source_mapping_rules(original.clone())
            .unwrap();
        let path = config.lock().unwrap().path().to_owned();
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let mut notified = false;
        let result = save_source_mapping_rules(&config, Vec::new(), || notified = true);
        assert!(result.is_err());
        assert!(!notified);
        assert_eq!(config.lock().unwrap().source_mapping_rules(), original);
        drop(config);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preview_auto_tag_rules_matches_pattern_source_app_and_kind() {
        let rules = vec![
            rule("TODO|FIXME", "work", "code", None),
            rule("TODO", "from-image", "", Some(ClipboardKind::Image)),
        ];

        // Text kind: the source-app-conditional rule matches, the image-only
        // rule must not.
        let tags = preview_auto_tag_rules(
            rules.clone(),
            "TODO: fix the parser".to_owned(),
            "Visual Studio Code".to_owned(),
            ClipboardKind::Text,
        )
        .unwrap();
        assert_eq!(tags, vec!["work".to_owned()]);

        // Image kind: both rules apply (kind-free rule + image-only rule).
        let tags = preview_auto_tag_rules(
            rules.clone(),
            "TODO: fix the parser".to_owned(),
            "code.exe".to_owned(),
            ClipboardKind::Image,
        )
        .unwrap();
        assert_eq!(tags, vec!["work".to_owned(), "from-image".to_owned()]);

        // Source app outside the condition suppresses the first rule even
        // though the pattern matches.
        let tags = preview_auto_tag_rules(
            rules,
            "TODO: fix the parser".to_owned(),
            "notepad".to_owned(),
            ClipboardKind::Text,
        )
        .unwrap();
        assert!(tags.is_empty());
    }

    #[test]
    fn preview_auto_tag_rules_rejects_oversized_samples() {
        let oversized_text = "a".repeat(1_000_001);
        let error = preview_auto_tag_rules(
            Vec::new(),
            oversized_text,
            "app".to_owned(),
            ClipboardKind::Text,
        )
        .unwrap_err();
        assert_eq!(error, "sample is too large");

        let oversized_app = "a".repeat(4097);
        let error = preview_auto_tag_rules(
            Vec::new(),
            "text".to_owned(),
            oversized_app,
            ClipboardKind::Text,
        )
        .unwrap_err();
        assert_eq!(error, "sample is too large");

        // Exactly at the limits the preview still runs.
        let boundary_text = "b".repeat(1_000_000);
        let tags = preview_auto_tag_rules(
            Vec::new(),
            boundary_text,
            "a".repeat(4096),
            ClipboardKind::Text,
        )
        .unwrap();
        assert!(tags.is_empty());
    }

    #[test]
    fn preview_auto_tag_rules_rejects_invalid_rule_patterns() {
        let error = preview_auto_tag_rules(
            vec![rule("([", "broken", "", None)],
            "text".to_owned(),
            "app".to_owned(),
            ClipboardKind::Text,
        )
        .unwrap_err();
        assert!(error.contains("invalid auto-tag pattern"), "{error}");

        let error = preview_auto_tag_rules(
            vec![rule("", "empty", "", None)],
            "text".to_owned(),
            "app".to_owned(),
            ClipboardKind::Text,
        )
        .unwrap_err();
        assert!(error.contains("needs a pattern, source or type"), "{error}");
    }

    #[test]
    fn apply_ignored_applications_normalizes_and_propagates_everywhere() {
        let (root, config) = config_fixture("ignored");
        let monitor = Mutex::new(ClipboardMonitor::new());
        let privacy = PrivacyManager::new();
        let capture = CaptureState::new(&privacy, Vec::new(), 10 * 1024 * 1024, 100 * 1024);

        // Trimming, empty-entry filtering, and case-insensitive dedup all
        // happen before the value reaches config, capture, and the monitor.
        let normalized = apply_ignored_applications(
            &config,
            &monitor,
            &capture,
            vec![" Notepad ".to_owned(), "notepad".to_owned(), String::new()],
        )
        .unwrap();
        assert_eq!(normalized, vec!["Notepad".to_owned()]);
        assert_eq!(
            config.lock().unwrap().ignored_applications().to_vec(),
            vec!["Notepad".to_owned()]
        );
        assert_eq!(
            monitor.lock().unwrap().ignored_applications,
            vec!["Notepad".to_owned()]
        );
        assert_eq!(capture.ignored_apps(), vec!["Notepad".to_owned()]);

        // A follow-up call replaces the list instead of appending to it.
        let normalized =
            apply_ignored_applications(&config, &monitor, &capture, vec!["chrome.exe".to_owned()])
                .unwrap();
        assert_eq!(normalized, vec!["chrome.exe".to_owned()]);
        assert_eq!(capture.ignored_apps(), vec!["chrome.exe".to_owned()]);
        assert_eq!(
            monitor.lock().unwrap().ignored_applications,
            vec!["chrome.exe".to_owned()]
        );

        drop(config);
        let _ = fs::remove_dir_all(&root);
    }
}
