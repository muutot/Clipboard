//! Tray icon, its recent-items menu, and the tray action handlers.

use std::sync::Mutex;

use tauri::{
    AppHandle, Emitter, Listener, Manager, Runtime,
    menu::{CheckMenuItem, Menu, MenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use crate::commands::clipboard::{SearchResultCache, broadcast_item_usage, record_item_usage};
use crate::commands::config::{
    PRIVACY_PAUSE_CHANGED_EVENT, TIMED_PAUSE_MINUTES, emit_privacy_pause_changed,
    schedule_pause_expiry,
};
use crate::config::ConfigStore;
use crate::domain::ClipboardKind;
use crate::platform::windows::hotkey::HotkeyManager;
use crate::privacy::{PauseSnapshot, PrivacyManager, now_epoch_ms};
use crate::storage::{ClipboardRepository, Database, HistoryFilter};
use crate::{CaptureState, SelfTriggerState};

use super::window::show_main_window;

/// UI locale used for native tray labels. Mirrors the frontend
/// `localeFromName` rule so `language: "system"` resolves identically in the
/// tray and the WebView.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayLocale {
    En,
    ZhCn,
    ZhTw,
}

impl TrayLocale {
    fn from_language(language: &str, os_locale: Option<&str>) -> Self {
        match language {
            "zh-CN" => Self::ZhCn,
            "zh-TW" => Self::ZhTw,
            "en" => Self::En,
            "system" => Self::from_locale_name(os_locale),
            _ => Self::En,
        }
    }

    fn from_locale_name(name: Option<&str>) -> Self {
        let Some(name) = name else {
            return Self::En;
        };
        let normalized = name.trim().to_lowercase().replace('_', "-");
        if !normalized.starts_with("zh") {
            return Self::En;
        }
        let traditional = normalized
            .split('-')
            .any(|part| matches!(part, "tw" | "hk" | "mo" | "hant"));
        if traditional { Self::ZhTw } else { Self::ZhCn }
    }
}

/// Native tray strings live in Rust because the tray menu and its warning
/// dialog must work while the main WebView is hidden.
#[derive(Debug, Clone, Copy)]
struct TrayStrings {
    show: &'static str,
    settings: &'static str,
    float: &'static str,
    recording: &'static str,
    recording_paused: &'static str,
    recording_paused_until: &'static str,
    recording_paused_timed: &'static str,
    timed_pause: &'static str,
    pause_for: &'static str,
    skip_next: &'static str,
    recent: &'static str,
    recent_empty: &'static str,
    restart: &'static str,
    quit: &'static str,
    pause_warning_paused: &'static str,
    pause_warning_resumed: &'static str,
}

impl TrayStrings {
    const fn for_locale(locale: TrayLocale) -> Self {
        match locale {
            TrayLocale::En => Self {
                show: "Show Main Window",
                settings: "Open Settings",
                float: "Float Panel",
                recording: "Clipboard Recording",
                recording_paused: "Clipboard Recording (Paused)",
                recording_paused_until: "Clipboard Recording (Paused until {clock})",
                recording_paused_timed: "Clipboard Recording (Paused, timed)",
                timed_pause: "Timed Pause",
                pause_for: "Pause for {minutes} minutes",
                skip_next: "Skip next copy",
                recent: "Recent Copies",
                recent_empty: "No copyable text yet",
                restart: "Restart App",
                quit: "Quit",
                pause_warning_paused: "Clipboard recording is paused for this session, but the pause could not be saved. Recording may resume after a restart. Check write access to the configuration directory and make sure the pause is saved before restarting.",
                pause_warning_resumed: "Clipboard recording has resumed for this session, but the change could not be saved. Recording may be paused again after a restart. Check write access to the configuration directory.",
            },
            TrayLocale::ZhCn => Self {
                show: "显示主窗口",
                settings: "打开设置",
                float: "悬浮窗口",
                recording: "剪切板记录",
                recording_paused: "剪切板记录（已暂停）",
                recording_paused_until: "剪切板记录（已暂停至 {clock}）",
                recording_paused_timed: "剪切板记录（已暂停，定时）",
                timed_pause: "定时暂停",
                pause_for: "暂停 {minutes} 分钟",
                skip_next: "忽略下一次复制",
                recent: "最近复制",
                recent_empty: "暂无可复制的文本记录",
                restart: "重启应用",
                quit: "退出",
                pause_warning_paused: "本次运行已暂停剪贴板记录，但无法保存此状态。重启后可能恢复记录。请修复配置目录的写入权限，并在重启前确认暂停状态已保存。",
                pause_warning_resumed: "本次运行已恢复剪贴板记录，但无法保存此状态。重启后可能仍处于暂停状态。请检查配置目录的写入权限。",
            },
            TrayLocale::ZhTw => Self {
                show: "顯示主視窗",
                settings: "開啟設定",
                float: "浮動視窗",
                recording: "剪貼簿記錄",
                recording_paused: "剪貼簿記錄（已暫停）",
                recording_paused_until: "剪貼簿記錄（已暫停至 {clock}）",
                recording_paused_timed: "剪貼簿記錄（已暫停，定時）",
                timed_pause: "定時暫停",
                pause_for: "暫停 {minutes} 分鐘",
                skip_next: "忽略下一次複製",
                recent: "最近複製",
                recent_empty: "暫無可複製的文字記錄",
                restart: "重新啟動應用程式",
                quit: "結束",
                pause_warning_paused: "本次執行已暫停剪貼簿記錄，但無法儲存此狀態。重新啟動後可能恢復記錄。請修復設定目錄的寫入權限，並在重新啟動前確認暫停狀態已儲存。",
                pause_warning_resumed: "本次執行已恢復剪貼簿記錄，但無法儲存此狀態。重新啟動後可能仍處於暫停狀態。請檢查設定目錄的寫入權限。",
            },
        }
    }
}

fn tray_locale_for_app<R: Runtime>(app: &AppHandle<R>) -> TrayLocale {
    let language = app
        .try_state::<Mutex<ConfigStore>>()
        .and_then(|state| {
            state
                .lock()
                .ok()
                .map(|config| config.general_settings().language.clone())
        })
        .unwrap_or_else(|| "system".to_owned());
    TrayLocale::from_language(&language, crate::platform::os_locale_name().as_deref())
}

fn tray_locale_for_config(config: Option<&Mutex<ConfigStore>>) -> TrayLocale {
    let language = config
        .and_then(|config| config.lock().ok())
        .map(|config| config.general_settings().language.clone())
        .unwrap_or_else(|| "system".to_owned());
    TrayLocale::from_language(&language, crate::platform::os_locale_name().as_deref())
}

pub struct SystemTray;

impl SystemTray {
    const SHOW_MENU_ID: &'static str = "tray-show";
    const FLOAT_MENU_ID: &'static str = "tray-float";
    const SETTINGS_MENU_ID: &'static str = "tray-settings";
    const PAUSE_MENU_ID: &'static str = "tray-pause";
    const TIMED_PAUSE_SUBMENU_ID: &'static str = "tray-timed-pause";
    const TIMED_PAUSE_PREFIX: &'static str = "tray-pause-for:";
    const SKIP_NEXT_MENU_ID: &'static str = "tray-skip-next";
    const RESTART_MENU_ID: &'static str = "tray-restart";
    const QUIT_MENU_ID: &'static str = "tray-quit";
    const RECENT_SUBMENU_ID: &'static str = "tray-recent";
    const RECENT_EMPTY_ID: &'static str = "tray-recent-empty";

    pub fn create<R: Runtime>(app: &AppHandle<R>) -> Result<Self, String> {
        let menu = Self::build_menu(app, &[])?;
        let mut builder = TrayIconBuilder::with_id("main-tray")
            .menu(&menu)
            .tooltip("Clipboard")
            .show_menu_on_left_click(false)
            .on_menu_event(move |app, event| {
                Self::handle_menu_event(app, event.id().as_ref());
            })
            .on_tray_icon_event(|tray, event| {
                if matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                ) {
                    show_main_window(tray.app_handle());
                }
            });

        if let Some(icon) = app.default_window_icon() {
            builder = builder.icon(icon.clone());
        }

        // The menu is rebuilt from state on every refresh, so this listener
        // only triggers a rebuild instead of holding a menu-item handle that
        // would go stale after the first refresh.
        let app_for_refresh = app.clone();
        app.listen(PRIVACY_PAUSE_CHANGED_EVENT, move |_event| {
            refresh_tray_recent_menu(&app_for_refresh);
        });

        // Language changes arrive through the general settings save broadcast;
        // rebuild so the native labels follow the new UI language immediately.
        let app_for_settings_refresh = app.clone();
        app.listen("general-settings-changed", move |_event| {
            refresh_tray_recent_menu(&app_for_settings_refresh);
        });

        builder
            .build(app)
            .map_err(|error| format!("failed to create the system tray icon: {error}"))?;

        Ok(Self)
    }

    /// Builds the full tray menu. The pause checkbox always reflects the live
    /// capture state because callers rebuild (rather than mutate) the menu.
    fn build_menu<R: Runtime>(
        app: &AppHandle<R>,
        recent: &[(String, String)],
    ) -> Result<Menu<R>, String> {
        let strings = TrayStrings::for_locale(tray_locale_for_app(app));
        let show_item =
            MenuItem::with_id(app, Self::SHOW_MENU_ID, strings.show, true, None::<&str>)
                .map_err(|error| format!("failed to create the tray show item: {error}"))?;
        let settings_item = MenuItem::with_id(
            app,
            Self::SETTINGS_MENU_ID,
            strings.settings,
            true,
            None::<&str>,
        )
        .map_err(|error| format!("failed to create the tray settings item: {error}"))?;
        let float_item =
            MenuItem::with_id(app, Self::FLOAT_MENU_ID, strings.float, true, None::<&str>)
                .map_err(|error| format!("failed to create the tray float item: {error}"))?;
        let pause_snapshot = app
            .try_state::<CaptureState>()
            .map(|capture| capture.pause_snapshot())
            .unwrap_or_default();
        let recording_enabled = !pause_snapshot.paused;
        let pause_label = tray_pause_label(pause_snapshot, &strings);
        let pause_item = CheckMenuItem::with_id(
            app,
            Self::PAUSE_MENU_ID,
            pause_label,
            true,
            recording_enabled,
            None::<&str>,
        )
        .map_err(|error| format!("failed to create the tray pause item: {error}"))?;
        let timed_pause_submenu = Self::build_timed_pause_submenu(app, &strings)?;
        let skip_next_item = CheckMenuItem::with_id(
            app,
            Self::SKIP_NEXT_MENU_ID,
            strings.skip_next,
            true,
            pause_snapshot.skip_next_capture,
            None::<&str>,
        )
        .map_err(|error| format!("failed to create the tray skip-next item: {error}"))?;
        let restart_item = MenuItem::with_id(
            app,
            Self::RESTART_MENU_ID,
            strings.restart,
            true,
            None::<&str>,
        )
        .map_err(|error| format!("failed to create the tray restart item: {error}"))?;
        let quit_item =
            MenuItem::with_id(app, Self::QUIT_MENU_ID, strings.quit, true, None::<&str>)
                .map_err(|error| format!("failed to create the tray quit item: {error}"))?;
        let recent_submenu = Self::build_recent_submenu(app, recent, &strings)?;
        Menu::with_items(
            app,
            &[
                &show_item,
                &float_item,
                &settings_item,
                &pause_item,
                &timed_pause_submenu,
                &skip_next_item,
                &recent_submenu,
                &restart_item,
                &quit_item,
            ],
        )
        .map_err(|error| format!("failed to create the tray menu: {error}"))
    }

    fn build_timed_pause_submenu<R: Runtime>(
        app: &AppHandle<R>,
        strings: &TrayStrings,
    ) -> Result<Submenu<R>, String> {
        let submenu =
            Submenu::with_id(app, Self::TIMED_PAUSE_SUBMENU_ID, strings.timed_pause, true)
                .map_err(|error| format!("failed to create the timed-pause submenu: {error}"))?;
        for minutes in TIMED_PAUSE_MINUTES {
            let item = MenuItem::with_id(
                app,
                format!("{}{minutes}", Self::TIMED_PAUSE_PREFIX),
                strings.pause_for.replace("{minutes}", &minutes.to_string()),
                true,
                None::<&str>,
            )
            .map_err(|error| format!("failed to create a timed-pause item: {error}"))?;
            submenu
                .append(&item)
                .map_err(|error| format!("failed to append a timed-pause item: {error}"))?;
        }
        Ok(submenu)
    }

    /// "Recent copies" submenu: up to [`TRAY_RECENT_COUNT`] text/link entries,
    /// or a single disabled placeholder when history is empty.
    fn build_recent_submenu<R: Runtime>(
        app: &AppHandle<R>,
        recent: &[(String, String)],
        strings: &TrayStrings,
    ) -> Result<Submenu<R>, String> {
        let submenu = Submenu::with_id(app, Self::RECENT_SUBMENU_ID, strings.recent, true)
            .map_err(|error| format!("failed to create the tray recent submenu: {error}"))?;
        if recent.is_empty() {
            let placeholder = MenuItem::with_id(
                app,
                Self::RECENT_EMPTY_ID,
                strings.recent_empty,
                false,
                None::<&str>,
            )
            .map_err(|error| format!("failed to create the tray placeholder item: {error}"))?;
            submenu
                .append(&placeholder)
                .map_err(|error| format!("failed to append the tray placeholder: {error}"))?;
            return Ok(submenu);
        }
        for (item_id, title) in recent {
            let entry = MenuItem::with_id(app, recent_menu_id(item_id), title, true, None::<&str>)
                .map_err(|error| format!("failed to create a tray recent item: {error}"))?;
            submenu
                .append(&entry)
                .map_err(|error| format!("failed to append a tray recent item: {error}"))?;
        }
        Ok(submenu)
    }

    fn handle_menu_event<R: Runtime>(app: &AppHandle<R>, id: &str) {
        if id == Self::SHOW_MENU_ID {
            show_main_window(app);
        } else if id == Self::FLOAT_MENU_ID {
            // Same float-only toggle as every other entry point (the main
            // window is left alone); never depends on the
            // main window's frontend state. Window creation dispatches to
            // the event loop and blocks for the response, while this menu
            // callback itself runs on the event loop thread — building
            // inline would self-deadlock. Offload to a worker thread.
            //
            // Mirror `show_main_window`: remember the foreground window
            // first so "copy and paste" from the float panel has a window
            // to restore. Skip when the panel itself is visible and focused
            // (the toggle is about to hide it, and its own handle must not
            // become the paste target).
            {
                let own_focused = app
                    .get_webview_window(crate::commands::float::FLOAT_WINDOW_LABEL)
                    .map(|panel| {
                        let visible = panel.is_visible().unwrap_or(false);
                        let focused = panel.is_focused().unwrap_or(false);
                        visible && focused
                    })
                    .unwrap_or(false)
                    || app
                        .get_webview_window("main")
                        .map(|main| {
                            main.is_visible().unwrap_or(false) && main.is_focused().unwrap_or(false)
                        })
                        .unwrap_or(false);
                if !own_focused
                    && let Some(hm) = app.try_state::<Mutex<HotkeyManager>>()
                    && let Ok(hm) = hm.lock()
                {
                    hm.remember_foreground();
                }
            }
            let app = app.clone();
            std::thread::spawn(move || {
                if let Err(error) = crate::commands::float::toggle_float_panel(app) {
                    crate::log_error!("[tray] failed to toggle the float panel: {error}");
                }
            });
        } else if id == Self::SETTINGS_MENU_ID {
            show_main_window(app);
            if let Err(error) = app.emit("tray-open-settings", ()) {
                crate::log_error!("[tray] failed to emit open-settings: {error}");
            }
        } else if id == Self::PAUSE_MENU_ID {
            let Some(privacy) = app.try_state::<Mutex<PrivacyManager>>() else {
                return;
            };
            let capture = app.try_state::<CaptureState>();
            let config = app.try_state::<Mutex<ConfigStore>>();
            let outcome = match toggle_tray_pause(
                privacy.inner(),
                capture.as_ref().map(|state| state.inner()),
                config.as_ref().map(|state| state.inner()),
            ) {
                Ok(outcome) => outcome,
                Err(error) => {
                    crate::log_error!("[tray] pause state unchanged: {error}");
                    return;
                }
            };
            finish_tray_pause(app, outcome, config.as_ref().map(|state| state.inner()));
        } else if let Some(minutes) = timed_pause_minutes_from_menu_id(id) {
            let Some(privacy) = app.try_state::<Mutex<PrivacyManager>>() else {
                return;
            };
            let config = app.try_state::<Mutex<ConfigStore>>();
            let until_ms = now_epoch_ms() + u64::from(minutes) * 60_000;
            let outcome = match timed_tray_pause(
                privacy.inner(),
                config.as_ref().map(|state| state.inner()),
                until_ms,
            ) {
                Ok(outcome) => outcome,
                Err(error) => {
                    crate::log_error!("[tray] timed pause unchanged: {error}");
                    return;
                }
            };
            schedule_pause_expiry(app, until_ms);
            finish_tray_pause(app, outcome, config.as_ref().map(|state| state.inner()));
        } else if id == Self::SKIP_NEXT_MENU_ID {
            let Some(privacy) = app.try_state::<Mutex<PrivacyManager>>() else {
                return;
            };
            let snapshot = match privacy.lock() {
                Ok(mut privacy) => {
                    let armed = !privacy.pause_snapshot().skip_next_capture;
                    privacy.set_skip_next_capture(armed)
                }
                Err(_) => {
                    crate::log_error!("[tray] skip-next unchanged: privacy lock is poisoned");
                    return;
                }
            };
            emit_privacy_pause_changed(app, snapshot);
            refresh_tray_recent_menu(app);
        } else if id == Self::QUIT_MENU_ID {
            app.exit(0);
        } else if id == Self::RESTART_MENU_ID {
            // Same dev-mode hazard as the `restart_app` command: restarting
            // out from under `tauri dev` kills the Vite server, leaving the
            // orphaned process unable to open any new window. Refuse with
            // guidance instead of self-destructing.
            if cfg!(debug_assertions) {
                crate::log_warn!(
                    "[tray] restart refused in a debug build; restart from the terminal instead"
                );
                if let Err(error) = app.emit("tray-restart-blocked-in-dev", ()) {
                    crate::log_error!("[tray] failed to emit restart-blocked: {error}");
                }
            } else {
                app.restart();
            }
        } else if let Some(item_id) = recent_item_id(id) {
            tray_copy_item(app, item_id);
        }
    }
}

struct TrayPauseOutcome {
    paused: bool,
    snapshot: PauseSnapshot,
    persistence_error: Option<String>,
}

fn toggle_tray_pause(
    privacy: &Mutex<PrivacyManager>,
    capture: Option<&CaptureState>,
    config: Option<&Mutex<ConfigStore>>,
) -> Result<TrayPauseOutcome, String> {
    // Keep the privacy lock through persistence, serializing tray toggles
    // with the settings command. A failed write must not undo a requested
    // pause in this session; the caller reports the restart risk.
    let mut privacy = privacy
        .lock()
        .map_err(|_| "privacy manager lock is poisoned".to_owned())?;
    privacy.toggle_pause();
    let snapshot = privacy.pause_snapshot();
    if let Some(capture) = capture {
        capture.set_paused(snapshot.paused);
    }
    let persisted = config
        .ok_or_else(|| "configuration state is unavailable".to_owned())
        .and_then(|config| {
            config
                .lock()
                .map_err(|_| "configuration lock is poisoned".to_owned())?
                .set_privacy_pause(snapshot.paused, None)
                .map_err(|error| error.to_string())
        });
    Ok(TrayPauseOutcome {
        paused: snapshot.paused,
        snapshot,
        persistence_error: persisted.err(),
    })
}

fn timed_tray_pause(
    privacy: &Mutex<PrivacyManager>,
    config: Option<&Mutex<ConfigStore>>,
    until_ms: u64,
) -> Result<TrayPauseOutcome, String> {
    let mut privacy = privacy
        .lock()
        .map_err(|_| "privacy manager lock is poisoned".to_owned())?;
    privacy.pause_until(until_ms);
    let snapshot = privacy.pause_snapshot();
    let persisted = config
        .ok_or_else(|| "configuration state is unavailable".to_owned())
        .and_then(|config| {
            config
                .lock()
                .map_err(|_| "configuration lock is poisoned".to_owned())?
                .set_privacy_pause(true, Some(until_ms))
                .map_err(|error| error.to_string())
        });
    Ok(TrayPauseOutcome {
        paused: snapshot.paused,
        snapshot,
        persistence_error: persisted.err(),
    })
}

fn finish_tray_pause<R: Runtime>(
    app: &AppHandle<R>,
    outcome: TrayPauseOutcome,
    config: Option<&Mutex<ConfigStore>>,
) {
    emit_privacy_pause_changed(app, outcome.snapshot);
    // Rebuild so the checkbox reflects the toggled state; the privacy listener
    // rebuilds again on the event above, which is idempotent.
    refresh_tray_recent_menu(app);
    if let Some(error) = outcome.persistence_error {
        crate::log_error!("[tray] failed to persist the pause state: {error}");
        let locale = tray_locale_for_config(config);
        // A native, non-blocking warning remains visible when the main
        // WebView is hidden. No runtime/config lock is held.
        app.dialog()
            .message(pause_persistence_warning(outcome.paused, locale))
            .title("Clipboard")
            .kind(MessageDialogKind::Warning)
            .show(|_| {});
    }
}

fn timed_pause_minutes_from_menu_id(id: &str) -> Option<u32> {
    let minutes = id
        .strip_prefix(SystemTray::TIMED_PAUSE_PREFIX)?
        .parse::<u32>()
        .ok()?;
    TIMED_PAUSE_MINUTES.contains(&minutes).then_some(minutes)
}

fn tray_pause_label(snapshot: PauseSnapshot, strings: &TrayStrings) -> String {
    if !snapshot.paused {
        return strings.recording.to_owned();
    }
    if let Some(until_ms) = snapshot.pause_until_ms {
        if let Some(clock) = format_local_clock(until_ms) {
            return strings.recording_paused_until.replace("{clock}", &clock);
        }
        return strings.recording_paused_timed.to_owned();
    }
    strings.recording_paused.to_owned()
}

fn format_local_clock(epoch_ms: u64) -> Option<String> {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_millis_opt(epoch_ms as i64)
        .single()
        .map(|time| time.format("%H:%M").to_string())
}

// Native tray feedback is localized in Rust because it must work without a
// visible WebView; keep all three locales and restart semantics aligned.
fn pause_persistence_warning(paused: bool, locale: TrayLocale) -> &'static str {
    let strings = TrayStrings::for_locale(locale);
    if paused {
        strings.pause_warning_paused
    } else {
        strings.pause_warning_resumed
    }
}

/// Maximum recent entries shown in the tray submenu.
const TRAY_RECENT_COUNT: usize = 10;
/// Oversampled on read so kind/text filtering still leaves a full submenu.
const TRAY_RECENT_FETCH: u32 = 20;
/// Menu-item id prefix for recent entries; the history id follows it.
const TRAY_RECENT_PREFIX: &str = "tray-recent:";
/// Title width in characters; longer text is cut at a char boundary.
const TRAY_TITLE_CHARS: usize = 40;

pub fn recent_menu_id(item_id: &str) -> String {
    format!("{TRAY_RECENT_PREFIX}{item_id}")
}

pub fn recent_item_id(menu_id: &str) -> Option<&str> {
    menu_id.strip_prefix(TRAY_RECENT_PREFIX)
}

/// Collapses a clipboard text to a single-line menu title, cut at a
/// character boundary so multi-byte text is never split mid-character.
pub fn tray_recent_title(text: &str) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.chars().count() <= TRAY_TITLE_CHARS {
        return single;
    }
    let mut title: String = single.chars().take(TRAY_TITLE_CHARS - 1).collect();
    title.push('…');
    title
}

/// Rebuilds the tray menu from the current capture state and recent history.
/// Best-effort: any failure keeps the previous menu and logs the cause.
/// Called after tray creation, after each captured save, and on pause flips.
///
/// Debounced: every capture used to trigger a full rebuild — each one pages
/// through history and constructs the whole menu on the main thread — so a
/// burst of clipboard events became a storm of main-thread menu tasks. At
/// most one rebuild runs per window; a single delayed rebuild coalesces the
/// suppressed tail so the newest entry still shows up.
const TRAY_REFRESH_DEBOUNCE_MS: u64 = 400;

struct TrayRefreshDebounce {
    next_allowed: Option<std::time::Instant>,
    trailing_scheduled: bool,
}

static TRAY_REFRESH_DEBOUNCE: Mutex<TrayRefreshDebounce> = Mutex::new(TrayRefreshDebounce {
    next_allowed: None,
    trailing_scheduled: false,
});

pub fn refresh_tray_recent_menu<R: Runtime>(app: &AppHandle<R>) {
    if tray_refresh_due_now() {
        tray_refresh_now(app);
        return;
    }
    schedule_trailing_tray_refresh(app);
}

/// Leading edge: claims the window when the previous one has expired.
fn tray_refresh_due_now() -> bool {
    let now = std::time::Instant::now();
    let Ok(mut state) = TRAY_REFRESH_DEBOUNCE.lock() else {
        return true; // fail open: a stuck lock must not freeze the tray menu
    };
    if state.next_allowed.is_none_or(|deadline| now >= deadline) {
        state.next_allowed = Some(now + std::time::Duration::from_millis(TRAY_REFRESH_DEBOUNCE_MS));
        true
    } else {
        false
    }
}

/// Trailing edge: one helper thread sleeps to the window's end and refreshes
/// with the latest history, so the final event of a burst is not dropped.
fn schedule_trailing_tray_refresh<R: Runtime>(app: &AppHandle<R>) {
    let deadline = {
        let Ok(mut state) = TRAY_REFRESH_DEBOUNCE.lock() else {
            return;
        };
        if state.trailing_scheduled {
            return; // an existing helper already covers this burst
        }
        state.trailing_scheduled = true;
        state.next_allowed.unwrap_or_else(std::time::Instant::now)
    };
    let app_for_timer = app.clone();
    let spawn = std::thread::Builder::new()
        .name("tray-refresh-debounce".to_owned())
        .spawn(move || {
            let now = std::time::Instant::now();
            if deadline > now {
                std::thread::sleep(deadline - now);
            }
            if let Ok(mut state) = TRAY_REFRESH_DEBOUNCE.lock() {
                state.trailing_scheduled = false;
                state.next_allowed = None; // let the helper's refresh run
            }
            refresh_tray_recent_menu(&app_for_timer);
        });
    if let Err(error) = spawn {
        crate::log_error!("[tray] failed to spawn the refresh debounce helper: {error}");
        if let Ok(mut state) = TRAY_REFRESH_DEBOUNCE.lock() {
            state.trailing_scheduled = false;
        }
    }
}

fn tray_refresh_now<R: Runtime>(app: &AppHandle<R>) {
    let entries = load_recent_entries(app);
    let app_for_task = app.clone();
    // Build and install the menu on the main thread without waiting. Calling
    // `tray.set_menu` directly from a background thread blocks until the main
    // thread runs the queued menu task, but the main thread joins the capture
    // worker during shutdown, so the two would deadlock. `run_on_main_thread`
    // only posts the task and returns.
    if let Err(error) =
        app.run_on_main_thread(
            move || match SystemTray::build_menu(&app_for_task, &entries) {
                Ok(menu) => {
                    if let Some(tray) = app_for_task.tray_by_id("main-tray")
                        && let Err(error) = tray.set_menu(Some(menu))
                    {
                        crate::log_error!("[tray] failed to refresh recent menu: {error}");
                    }
                }
                Err(error) => crate::log_error!("[tray] failed to rebuild menu: {error}"),
            },
        )
    {
        crate::log_error!("[tray] failed to schedule menu refresh: {error}");
    }
}

/// Latest text/link records with copyable text, newest first.
fn load_recent_entries<R: Runtime>(app: &AppHandle<R>) -> Vec<(String, String)> {
    let Some(database) = app.try_state::<Database>() else {
        return Vec::new();
    };
    let filter = HistoryFilter {
        kind: None,
        favorite_only: false,
        tag: None,
        source_app: None,
        date_from_ms: None,
        date_to_ms: None,
        cursor: None,
    };
    // Page through history until the submenu is full or records run out:
    // a fixed oversample window showed "no recent text" whenever the newest
    // records happened to be all images/files.
    let mut entries: Vec<(String, String)> = Vec::new();
    let mut offset: u32 = 0;
    while entries.len() < TRAY_RECENT_COUNT {
        let Ok(items) = database.list_recent(TRAY_RECENT_FETCH, offset, &filter) else {
            break;
        };
        let page_len = items.len();
        if page_len == 0 {
            break;
        }
        for item in items {
            if entries.len() >= TRAY_RECENT_COUNT {
                break;
            }
            if !matches!(item.kind, ClipboardKind::Text | ClipboardKind::Link) {
                continue;
            }
            let text = item.text_content.as_deref().unwrap_or("").trim();
            if text.is_empty() {
                continue;
            }
            entries.push((item.id.clone(), tray_recent_title(text)));
        }
        if page_len < TRAY_RECENT_FETCH as usize {
            break;
        }
        offset += page_len as u32;
    }
    entries
}

/// Copies a history entry back to the system clipboard through the same
/// self-trigger-marked path as the main UI, then records the reuse for
/// `last_used_at_ms` ordering. Text/link only; images and files stay in the
/// main window where materialization is available.
fn tray_copy_item<R: Runtime>(app: &AppHandle<R>, item_id: &str) {
    let result: Result<(), String> = (|| {
        let database = app.try_state::<Database>().ok_or("database unavailable")?;
        let item = database
            .get_item(item_id)
            .map_err(|error| error.to_string())?
            .ok_or("history item no longer exists")?;
        let text = tray_copy_text(&item)?;
        let owned = text.to_owned();
        let registration = app.try_state::<SelfTriggerState>().and_then(|guard| {
            guard
                .0
                .lock()
                .ok()
                .map(|mut guard| guard.mark_clipboard_write(&owned))
        });
        if let Err(error) =
            crate::platform::platform().write_clipboard_text_with_self_trigger(&owned)
        {
            if let (Some(guard), Some(registration)) =
                (app.try_state::<SelfTriggerState>(), registration)
                && let Ok(mut guard) = guard.0.lock()
            {
                guard.cancel_registration(&registration);
            }
            return Err(format!("failed to write clipboard: {error}"));
        }
        if let Some(cache) = app.try_state::<SearchResultCache>() {
            let _ = record_item_usage(&database, &cache, item_id);
        } else {
            let _ = database.set_last_used(item_id);
        }
        // Announced so both windows move the row up straight away, like every
        // other copy path; the tray has no view of its own to reorder.
        broadcast_item_usage(app, &database, std::iter::once(item_id));
        Ok(())
    })();
    if let Err(error) = result {
        crate::log_error!("[tray] failed to copy history item: {error}");
    }
}

/// Selects the payload used for tray copying; menu title normalization is separate.
fn tray_copy_text(item: &crate::domain::ClipboardItem) -> Result<&str, String> {
    if !matches!(item.kind, ClipboardKind::Text | ClipboardKind::Link) {
        return Err("only text records can be copied from the tray".to_owned());
    }
    let text = item.text_content.as_deref().unwrap_or("");
    if text.trim().is_empty() {
        return Err("history item has no copyable text".to_owned());
    }
    Ok(text)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_copy_preserves_the_complete_text_and_link_payload() {
        let database = Database::open_in_memory().unwrap();
        for kind in [ClipboardKind::Text, ClipboardKind::Link] {
            for text in [
                "  indented line\r\n\t",
                "\n中文正文\n",
                "\u{2003}body\u{a0}",
            ] {
                let item = crate::cli::build_text_clipboard_item(text.into(), kind, "tray", "tray");
                database.save_item(&item).unwrap();
                let item = database.get_item(&item.id).unwrap().unwrap();
                let payload = tray_copy_text(&item).unwrap();
                assert_eq!(payload, text, "tray copy must preserve stored bytes");
            }
        }
    }

    #[test]
    fn tray_copy_rejects_empty_or_whitespace_only_text() {
        for text in [None, Some(""), Some(" \r\n\t\u{2003}")] {
            let mut item = crate::cli::build_text_clipboard_item(
                "placeholder".into(),
                ClipboardKind::Text,
                "tray",
                "tray",
            );
            item.text_content = text.map(str::to_owned);
            assert!(tray_copy_text(&item).is_err());
        }
    }

    #[test]
    fn tray_copy_rejects_media_even_with_a_text_field() {
        for kind in [ClipboardKind::Image, ClipboardKind::File] {
            let item = crate::cli::build_text_clipboard_item("body".into(), kind, "tray", "tray");
            assert!(tray_copy_text(&item).is_err());
        }
    }

    #[test]
    fn failed_tray_pause_save_keeps_the_session_state_and_reports_restart_risk() {
        for before in [false, true] {
            let root = std::env::temp_dir().join(format!(
                "clipboard-tray-pause-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            ));
            let mut config = ConfigStore::load(&root).unwrap();
            config.set_privacy_paused(before).unwrap();
            let mut privacy = PrivacyManager::new();
            privacy.sync_with_config(&config);
            let capture = CaptureState::new(&privacy, vec![], 1024, 1024);
            let privacy = Mutex::new(privacy);
            let config = Mutex::new(config);
            std::fs::rename(root.join("conf"), root.join("saved-conf")).unwrap();

            let outcome = toggle_tray_pause(&privacy, Some(&capture), Some(&config)).unwrap();
            assert_eq!(outcome.paused, !before);
            assert!(outcome.persistence_error.is_some());
            assert_eq!(privacy.lock().unwrap().is_paused(), !before);
            assert_eq!(capture.is_paused(), !before);
            assert_eq!(config.lock().unwrap().privacy_paused(), before);
            assert!(pause_persistence_warning(outcome.paused, TrayLocale::En).contains("restart"));

            std::fs::rename(root.join("saved-conf"), root.join("conf")).unwrap();
            assert_eq!(ConfigStore::load(&root).unwrap().privacy_paused(), before);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn successful_tray_toggles_persist_and_keep_capture_in_sync() {
        let root = std::env::temp_dir().join(format!(
            "clipboard-tray-pause-success-{}",
            uuid::Uuid::new_v4()
        ));
        let config = Mutex::new(ConfigStore::load(&root).unwrap());
        let privacy = Mutex::new(PrivacyManager::new());
        let capture = CaptureState::new(&privacy.lock().unwrap(), vec![], 1024, 1024);
        for paused in [true, false] {
            let outcome = toggle_tray_pause(&privacy, Some(&capture), Some(&config)).unwrap();
            assert_eq!(outcome.paused, paused);
            assert!(outcome.persistence_error.is_none());
            assert_eq!(capture.is_paused(), paused);
            assert_eq!(ConfigStore::load(&root).unwrap().privacy_paused(), paused);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn timed_tray_pause_persists_deadline_and_clears_it_on_resume() {
        let root = std::env::temp_dir().join(format!(
            "clipboard-tray-timed-pause-{}",
            uuid::Uuid::new_v4()
        ));
        let config = Mutex::new(ConfigStore::load(&root).unwrap());
        let privacy = Mutex::new(PrivacyManager::new());
        let capture = CaptureState::new(&privacy.lock().unwrap(), vec![], 1024, 1024);
        let until = now_epoch_ms() + 30 * 60_000;

        let outcome = timed_tray_pause(&privacy, Some(&config), until).unwrap();
        assert!(outcome.paused);
        assert_eq!(outcome.snapshot.pause_until_ms, Some(until));
        assert!(outcome.persistence_error.is_none());
        assert!(capture.is_paused());
        assert_eq!(capture.pause_snapshot().pause_until_ms, Some(until));
        let saved = ConfigStore::load(&root).unwrap();
        assert!(saved.privacy_paused());
        assert_eq!(saved.privacy_pause_until_ms(), Some(until));

        let outcome = toggle_tray_pause(&privacy, Some(&capture), Some(&config)).unwrap();
        assert!(!outcome.paused);
        assert_eq!(capture.pause_snapshot().pause_until_ms, None);
        let saved = ConfigStore::load(&root).unwrap();
        assert!(!saved.privacy_paused());
        assert_eq!(saved.privacy_pause_until_ms(), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn timed_pause_menu_ids_accept_only_supported_durations() {
        for minutes in TIMED_PAUSE_MINUTES {
            let id = format!("{}{minutes}", SystemTray::TIMED_PAUSE_PREFIX);
            assert_eq!(timed_pause_minutes_from_menu_id(&id), Some(minutes));
        }
        for id in [
            "tray-pause-for:",
            "tray-pause-for:0",
            "tray-pause-for:45",
            "tray-pause-for:abc",
            "tray-pause-for:15x",
            "tray-skip-next",
        ] {
            assert_eq!(timed_pause_minutes_from_menu_id(id), None);
        }
    }

    #[test]
    fn tray_pause_label_reflects_active_indefinite_and_timed_states() {
        let zh_cn = TrayStrings::for_locale(TrayLocale::ZhCn);
        assert_eq!(
            tray_pause_label(PauseSnapshot::default(), &zh_cn),
            "剪切板记录"
        );
        assert_eq!(
            tray_pause_label(
                PauseSnapshot {
                    paused: true,
                    pause_until_ms: None,
                    skip_next_capture: false,
                },
                &zh_cn
            ),
            "剪切板记录（已暂停）"
        );
        let until = 1_800_000_000_000;
        let clock = format_local_clock(until).unwrap();
        assert_eq!(clock.len(), 5);
        assert!(clock.contains(':'));
        assert_eq!(
            tray_pause_label(
                PauseSnapshot {
                    paused: true,
                    pause_until_ms: Some(until),
                    skip_next_capture: false,
                },
                &zh_cn
            ),
            format!("剪切板记录（已暂停至 {clock}）")
        );
    }

    #[test]
    fn tray_locale_follows_explicit_language_and_os_locale() {
        assert_eq!(
            TrayLocale::from_language("en", Some("zh-CN")),
            TrayLocale::En
        );
        assert_eq!(
            TrayLocale::from_language("zh-CN", Some("en-US")),
            TrayLocale::ZhCn
        );
        assert_eq!(
            TrayLocale::from_language("zh-TW", Some("zh-CN")),
            TrayLocale::ZhTw
        );
        assert_eq!(
            TrayLocale::from_language("system", Some("zh-HK")),
            TrayLocale::ZhTw
        );
        assert_eq!(
            TrayLocale::from_language("system", Some("zh_Hant_TW")),
            TrayLocale::ZhTw
        );
        assert_eq!(
            TrayLocale::from_language("system", Some("zh-Hans-CN")),
            TrayLocale::ZhCn
        );
        assert_eq!(
            TrayLocale::from_language("system", Some("zh_CN.UTF-8")),
            TrayLocale::ZhCn
        );
        assert_eq!(
            TrayLocale::from_language("system", Some("en-US")),
            TrayLocale::En
        );
        assert_eq!(TrayLocale::from_language("system", None), TrayLocale::En);
        assert_eq!(
            TrayLocale::from_language("fr", Some("zh-CN")),
            TrayLocale::En
        );
    }

    #[test]
    fn tray_strings_and_pause_warnings_cover_all_three_locales() {
        let en = TrayStrings::for_locale(TrayLocale::En);
        let zh_cn = TrayStrings::for_locale(TrayLocale::ZhCn);
        let zh_tw = TrayStrings::for_locale(TrayLocale::ZhTw);
        for (strings, show, settings, float, skip_next, recent, restart, quit) in [
            (
                en,
                "Show Main Window",
                "Open Settings",
                "Float Panel",
                "Skip next copy",
                "Recent Copies",
                "Restart App",
                "Quit",
            ),
            (
                zh_cn,
                "显示主窗口",
                "打开设置",
                "悬浮窗口",
                "忽略下一次复制",
                "最近复制",
                "重启应用",
                "退出",
            ),
            (
                zh_tw,
                "顯示主視窗",
                "開啟設定",
                "浮動視窗",
                "忽略下一次複製",
                "最近複製",
                "重新啟動應用程式",
                "結束",
            ),
        ] {
            assert_eq!(strings.show, show);
            assert_eq!(strings.settings, settings);
            assert_eq!(strings.float, float);
            assert_eq!(strings.skip_next, skip_next);
            assert_eq!(strings.recent, recent);
            assert_eq!(strings.restart, restart);
            assert_eq!(strings.quit, quit);
            assert!(strings.pause_for.contains("{minutes}"));
            assert!(strings.recording_paused_until.contains("{clock}"));
        }
        assert_eq!(
            en.pause_for.replace("{minutes}", "15"),
            "Pause for 15 minutes"
        );
        assert_eq!(zh_cn.pause_for.replace("{minutes}", "15"), "暂停 15 分钟");
        assert_eq!(zh_tw.pause_for.replace("{minutes}", "15"), "暫停 15 分鐘");
        assert_eq!(en.recent_empty, "No copyable text yet");
        assert_eq!(zh_cn.recent_empty, "暂无可复制的文本记录");
        assert_eq!(zh_tw.recent_empty, "暫無可複製的文字記錄");
        assert!(pause_persistence_warning(true, TrayLocale::En).contains("restart"));
        assert!(pause_persistence_warning(false, TrayLocale::En).contains("resumed"));
        assert!(pause_persistence_warning(true, TrayLocale::ZhCn).contains("重启"));
        assert!(pause_persistence_warning(false, TrayLocale::ZhCn).contains("恢复"));
        assert!(pause_persistence_warning(true, TrayLocale::ZhTw).contains("重新啟動"));
        assert!(pause_persistence_warning(false, TrayLocale::ZhTw).contains("恢復"));
    }

    #[test]
    fn recent_menu_ids_round_trip_item_ids() {
        let menu_id = recent_menu_id("abc-123");
        assert!(menu_id.starts_with(TRAY_RECENT_PREFIX));
        assert_eq!(recent_item_id(&menu_id), Some("abc-123"));
        assert_eq!(recent_item_id("tray-show"), None);
        assert_eq!(recent_item_id("tray-recent:"), Some(""));
    }

    #[test]
    fn recent_titles_collapse_whitespace_and_respect_char_boundaries() {
        assert_eq!(tray_recent_title("hello world"), "hello world");
        assert_eq!(tray_recent_title("  a\nb\tc  "), "a b c");
        let long = "x".repeat(100);
        let titled = tray_recent_title(&long);
        assert_eq!(titled.chars().count(), TRAY_TITLE_CHARS);
        assert!(titled.ends_with('…'));
        let cjk = "汉".repeat(100);
        let titled_cjk = tray_recent_title(&cjk);
        assert_eq!(titled_cjk.chars().count(), TRAY_TITLE_CHARS);
    }
}
