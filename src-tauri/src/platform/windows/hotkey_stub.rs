#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use tauri::Emitter as _;

use crate::keyboard::{HotkeyRegistrationFailure, Modifier, global_action_ids};
#[cfg_attr(all(test, target_os = "windows"), allow(unused_imports))]
pub use crate::platform::hotkey_common::{
    FIRST_HOTKEY_ID, FLOAT_HOTKEY_ID_BASE, HotkeyRegistration, assign_hotkey_ids,
    combined_hotkey_registrations, shortcut_bindings_to_double_modifiers,
    shortcut_bindings_to_windows_hotkeys,
};
use crate::platform::hotkey_common::{action_index_for_hotkey_id, plan_registrations};

/// OS hotkey action selected by the fired registration id. Mirrors
/// `windows/hotkey`; the native loop supplies OS events, but the routing stays
/// identical so behavior differs only in OS registration, not in dispatch.
/// `Forward` carries later registry actions as `global-hotkey` events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleMain,
    ToggleFloat,
    Forward(usize),
}

pub fn action_for_hotkey_id(id: i32) -> HotkeyAction {
    match action_index_for_hotkey_id(id) {
        None | Some(0) => HotkeyAction::ToggleMain,
        Some(1) => HotkeyAction::ToggleFloat,
        Some(index) => HotkeyAction::Forward(index),
    }
}

#[derive(Default)]
struct QuickPasteTarget {
    window_handle: Mutex<Option<crate::platform::quick_paste::Target>>,
}

impl QuickPasteTarget {
    fn remember(&self, window_handle: crate::platform::quick_paste::Target) {
        if window_handle.handle == 0 {
            return;
        }
        if let Ok(mut target) = self.window_handle.lock() {
            *target = Some(window_handle);
        }
    }

    fn take(&self) -> Option<crate::platform::quick_paste::Target> {
        self.window_handle
            .lock()
            .ok()
            .and_then(|mut target| target.take())
    }

    fn clear(&self) {
        if let Ok(mut target) = self.window_handle.lock() {
            *target = None;
        }
    }
}

static HOTKEY_STOP: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

pub fn stop_hotkey_thread() {
    if let Some(stop) = HOTKEY_STOP.lock().unwrap_or_else(|e| e.into_inner()).take() {
        stop.store(true, Ordering::SeqCst);
    }
}

fn spawn_hotkey_thread_with_registrations(
    registrations: Vec<HotkeyRegistration>,
    double_modifiers: Vec<Modifier>,
    tx: mpsc::Sender<HotkeyAction>,
    app: Option<tauri::AppHandle>,
) -> thread::JoinHandle<()> {
    let stop = Arc::new(AtomicBool::new(false));
    *HOTKEY_STOP.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&stop));
    let Some(app) = app else {
        return thread::spawn(|| {});
    };
    #[cfg(target_os = "linux")]
    if crate::platform::Platform::detect().is_wayland() {
        return crate::platform::linux::wayland::hotkeys::start(
            registrations,
            double_modifiers,
            tx,
            app,
            stop,
        );
    }
    crate::platform::native_hotkeys::start(registrations, double_modifiers, tx, app, stop)
}

pub struct HotkeyManager {
    handle: Option<thread::JoinHandle<()>>,
    dispatch_handle: Option<thread::JoinHandle<()>>,
    tracking_stop: Option<mpsc::Sender<()>>,
    tracking_handle: Option<thread::JoinHandle<()>>,
    window: Option<tauri::WebviewWindow>,
    /// Chord bindings per global action in `global_action_ids()` order.
    /// Mirrors `windows/hotkey`; a new registry row extends this vector
    /// without manager edits.
    global_chords: Vec<Vec<(u32, u32)>>,
    toggle_doubles: Vec<Modifier>,
    app: Option<tauri::AppHandle>,
    quick_paste_target: Arc<QuickPasteTarget>,
}

impl Default for HotkeyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl HotkeyManager {
    pub fn new() -> Self {
        Self {
            handle: None,
            dispatch_handle: None,
            tracking_stop: None,
            tracking_handle: None,
            window: None,
            global_chords: Vec::new(),
            toggle_doubles: Vec::new(),
            app: None,
            quick_paste_target: Arc::new(QuickPasteTarget::default()),
        }
    }

    fn ensure_chord_slots(&mut self) {
        let want = global_action_ids().count();
        if self.global_chords.len() < want {
            self.global_chords.resize(want, Vec::new());
        }
    }

    /// Sets chord bindings for any registry action by id and rebuilds the
    /// shared loop. This is the only method new global actions need.
    pub fn set_action_chords(&mut self, action: &str, bindings: Vec<(u32, u32)>) {
        self.ensure_chord_slots();
        if let Some(index) = global_action_ids().position(|id| id == action) {
            self.global_chords[index] = bindings;
        }
        let _ = self.restart_combined_thread();
    }

    pub fn start_with_window(&mut self, modifiers: u32, vk: u32, window: tauri::WebviewWindow) {
        self.start_with_bindings(vec![(modifiers, vk)], window);
    }

    pub fn start_with_bindings(&mut self, bindings: Vec<(u32, u32)>, window: tauri::WebviewWindow) {
        self.start_with_hotkeys(bindings, Vec::new(), window);
    }

    pub fn start_with_hotkeys(
        &mut self,
        bindings: Vec<(u32, u32)>,
        double_modifiers: Vec<Modifier>,
        window: tauri::WebviewWindow,
    ) {
        self.ensure_chord_slots();
        if let Some(slot) = self.global_chords.first_mut() {
            *slot = bindings;
        }
        self.toggle_doubles = double_modifiers;
        self.window = Some(window.clone());
        let _ = self.restart_combined_thread();
    }

    pub fn set_float_hotkeys(&mut self, bindings: Vec<(u32, u32)>, app: tauri::AppHandle) {
        self.ensure_chord_slots();
        if let Some(slot) = self.global_chords.get_mut(1) {
            *slot = bindings;
        }
        self.app = Some(app);
        let _ = self.restart_combined_thread();
    }

    /// Starts the shared loop from a full registry-ordered chord plan in one
    /// rebuild. Mirrors `windows/hotkey`; the native loop supplies OS events, but
    /// plan handling stays identical. Native async registration reports
    /// failures through `hotkey-registration-failed`, so no synchronous
    /// failures are returned here.
    pub fn start_with_plan(
        &mut self,
        chords: Vec<Vec<(u32, u32)>>,
        double_modifiers: Vec<Modifier>,
        window: tauri::WebviewWindow,
        app: tauri::AppHandle,
    ) -> Vec<HotkeyRegistrationFailure> {
        self.global_chords = chords;
        self.ensure_chord_slots();
        self.toggle_doubles = double_modifiers;
        self.window = Some(window);
        self.app = Some(app);
        self.restart_combined_thread()
    }

    /// Applies a full registry-ordered chord plan plus the app handle in one
    /// rebuild. Used by `refresh_hotkey_registrations` after any keyboard
    /// config change; without a window the loop stays stopped.
    pub fn apply_global_plan(
        &mut self,
        chords: Vec<Vec<(u32, u32)>>,
        double_modifiers: Vec<Modifier>,
        app: tauri::AppHandle,
    ) -> Vec<HotkeyRegistrationFailure> {
        self.global_chords = chords;
        self.ensure_chord_slots();
        self.toggle_doubles = double_modifiers;
        self.app = Some(app);
        self.restart_combined_thread()
    }

    fn restart_combined_thread(&mut self) -> Vec<HotkeyRegistrationFailure> {
        self.stop();
        let Some(window) = self.window.clone() else {
            return Vec::new();
        };
        let (tracking_tx, tracking_rx) = mpsc::channel();
        let tracked = Arc::clone(&self.quick_paste_target);
        self.tracking_stop = Some(tracking_tx);
        self.tracking_handle = Some(thread::spawn(move || {
            while matches!(
                tracking_rx.recv_timeout(std::time::Duration::from_millis(150)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                if let Some(target) = crate::platform::quick_paste::current() {
                    tracked.remember(target);
                }
            }
        }));
        self.ensure_chord_slots();
        let slices: Vec<&[(u32, u32)]> = self.global_chords.iter().map(Vec::as_slice).collect();
        let plan = plan_registrations(&slices);
        if plan.is_empty() && self.toggle_doubles.is_empty() {
            return Vec::new();
        }
        let registrations: Vec<HotkeyRegistration> = plan
            .iter()
            .map(|registration| {
                (
                    registration.id,
                    registration.modifiers,
                    registration.virtual_key,
                )
            })
            .collect();
        let (tx, rx) = mpsc::channel::<HotkeyAction>();
        let handle = spawn_hotkey_thread_with_registrations(
            registrations,
            self.toggle_doubles.clone(),
            tx,
            self.app.clone(),
        );
        let quick_paste_target = Arc::clone(&self.quick_paste_target);
        let dispatch_generation = HOTKEY_STOP
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let app = self.app.clone();

        self.dispatch_handle = Some(thread::spawn(move || {
            while let Ok(action) = rx.recv() {
                let Some(app_handle) = app.as_ref() else {
                    continue;
                };
                let window = window.clone();
                let app = app.clone();
                if let Some(target) = crate::platform::quick_paste::current() {
                    quick_paste_target.remember(target);
                }
                let generation = dispatch_generation.clone();
                // Dispatch never waits for UI work; stop() can safely join it.
                let _ = app_handle.run_on_main_thread(move || {
                    if generation
                        .as_ref()
                        .is_some_and(|stop| stop.load(Ordering::SeqCst))
                    {
                        return;
                    }
                    match action {
                        HotkeyAction::ToggleMain => {
                            let is_visible = window.is_visible().unwrap_or(false);
                            let is_focused = window.is_focused().unwrap_or(false);
                            if is_visible && is_focused {
                                let _ = crate::platform::hide_main_window(&window);
                            } else {
                                let _ = crate::platform::restore_main_window(&window);
                            }
                        }
                        HotkeyAction::ToggleFloat => {
                            if let Some(app) = app.as_ref() {
                                let app = app.clone();
                                // First-use window creation waits for the event loop.
                                // Keep that one-shot task off both the UI thread and
                                // the dispatch thread that stop() joins on the UI.
                                let _task = tauri::async_runtime::spawn_blocking(move || {
                                    if generation
                                        .as_ref()
                                        .is_some_and(|stop| stop.load(Ordering::SeqCst))
                                    {
                                        return;
                                    }
                                    if let Err(error) =
                                        crate::commands::float::toggle_float_panel(app)
                                    {
                                        crate::log_error!(
                                            "[hotkey] failed to toggle the float panel: {error}"
                                        );
                                    }
                                });
                            }
                        }
                        HotkeyAction::Forward(index) => {
                            // Future global actions without a native handler are
                            // forwarded as events; listeners need no manager code.
                            let action_id = global_action_ids().nth(index).unwrap_or("unknown");
                            if let Some(app) = app.as_ref() {
                                if let Err(error) = app.emit("global-hotkey", action_id) {
                                    crate::log_error!(
                                        "[hotkey] failed to emit global-hotkey {action_id}: {error}"
                                    );
                                }
                            } else {
                                crate::log_warn!(
                                    "[hotkey] no app handle to forward global action {action_id}"
                                );
                            }
                        }
                    }
                });
            }
        }));

        self.handle = Some(handle);
        Vec::new()
    }

    pub fn restart_with_hotkeys(
        &mut self,
        bindings: Vec<(u32, u32)>,
        double_modifiers: Vec<Modifier>,
    ) {
        if let Some(window) = self.window.clone() {
            self.start_with_hotkeys(bindings, double_modifiers, window);
        }
    }

    pub fn take_quick_paste_target(&self) -> Option<crate::platform::quick_paste::Target> {
        self.quick_paste_target.take()
    }

    /// Records the current foreground window as the quick-paste target so the
    /// main window can restore it when it is shown from the tray or another
    /// entry point (the toggle hotkey path records it inside its own loop).
    pub fn remember_foreground(&self) {
        if let Some(window_handle) = foreground_window_handle() {
            self.quick_paste_target.remember(window_handle);
        }
    }

    pub fn stop(&mut self) {
        if let Some(stop) = self.tracking_stop.take() {
            let _ = stop.send(());
        }
        if let Some(handle) = self.tracking_handle.take() {
            let _ = handle.join();
        }
        stop_hotkey_thread();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.dispatch_handle.take() {
            let _ = handle.join();
        }
        self.quick_paste_target.clear();
    }
}

fn foreground_window_handle() -> Option<crate::platform::quick_paste::Target> {
    crate::platform::quick_paste::current()
}

pub fn restore_window_and_paste(
    target: crate::platform::quick_paste::Target,
) -> Result<(), String> {
    crate::platform::quick_paste::paste(target)
}
