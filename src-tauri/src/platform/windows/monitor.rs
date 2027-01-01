//! Change monitoring: the event-driven Windows listener and the
//! polling/stub fallbacks for other platforms.

use std::sync::mpsc;
use std::thread;
use std::thread::JoinHandle;
use std::time::Duration;

use super::*;
#[cfg(target_os = "windows")]
const WM_CLIPBOARDUPDATE: u32 = 0x031D;
#[cfg(target_os = "windows")]
const WM_TIMER: u32 = 0x0113;
#[cfg(target_os = "windows")]
const WM_APP_STOP: u32 = 0x8000 + 0x42;
#[cfg(target_os = "windows")]
const MONITOR_TIMER_ID: usize = 0x434C;
/// Event-driven mode still polls occasionally as a safety net for missed
/// listener notifications.
#[cfg(target_os = "windows")]
const EVENT_MODE_POLL_INTERVAL_MS: u32 = 1_000;
/// When `AddClipboardFormatListener` is unavailable, the same message loop
/// polls at the historical cadence.
#[cfg(target_os = "windows")]
const POLL_FALLBACK_INTERVAL_MS: u32 = 300;

#[cfg(target_os = "windows")]
#[allow(clashing_extern_declarations)]
#[link(name = "User32")]
unsafe extern "system" {
    fn AddClipboardFormatListener(hwnd: isize) -> i32;
    fn RemoveClipboardFormatListener(hwnd: isize) -> i32;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: isize,
        menu: isize,
        instance: isize,
        param: *const std::ffi::c_void,
    ) -> isize;
    fn DestroyWindow(hwnd: isize) -> i32;
    fn RegisterClassExW(class: *const WndClassExW) -> u16;
    fn UnregisterClassW(class_name: *const u16, instance: isize) -> i32;
    fn GetMessageW(message: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn TranslateMessage(message: *const Msg) -> i32;
    fn DispatchMessageW(message: *const Msg) -> isize;
    fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn SetTimer(
        hwnd: isize,
        id: usize,
        elapse: u32,
        timer_func: Option<unsafe extern "system" fn(isize, u32, usize, u32)>,
    ) -> usize;
    fn KillTimer(hwnd: isize, id: usize) -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "Kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> isize;
}

#[cfg(target_os = "windows")]
const HWND_MESSAGE: isize = -3;

#[cfg(target_os = "windows")]
#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct Msg {
    hwnd: isize,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: Point,
    l_private: u32,
}

#[cfg(target_os = "windows")]
impl Default for Msg {
    fn default() -> Self {
        Self {
            hwnd: 0,
            message: 0,
            wparam: 0,
            lparam: 0,
            time: 0,
            pt: Point { x: 0, y: 0 },
            l_private: 0,
        }
    }
}

#[cfg(target_os = "windows")]
type WndProc = unsafe extern "system" fn(isize, u32, usize, isize) -> isize;

#[cfg(target_os = "windows")]
#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: Option<WndProc>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    hbr_background: isize,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: isize,
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn monitor_window_proc(
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(target_os = "windows")]
struct MonitorWindow {
    hwnd: isize,
    class_name: Vec<u16>,
    instance: isize,
    listener_registered: bool,
}

#[cfg(target_os = "windows")]
impl MonitorWindow {
    fn create() -> Result<Self, String> {
        use std::sync::atomic::{AtomicU32, Ordering};

        static NEXT_CLASS_ID: AtomicU32 = AtomicU32::new(1);
        let class_id = NEXT_CLASS_ID.fetch_add(1, Ordering::Relaxed);
        let class_name: Vec<u16> = format!(
            "ClipboardDesktopMonitorWindow-{}-{class_id}",
            std::process::id()
        )
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        if instance == 0 {
            return Err("GetModuleHandleW failed".to_owned());
        }
        let class = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(monitor_window_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: 0,
            h_cursor: 0,
            hbr_background: 0,
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: 0,
        };
        let atom = unsafe { RegisterClassExW(&class) };
        if atom == 0 {
            return Err("RegisterClassExW failed".to_owned());
        }
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                0,
                instance,
                std::ptr::null(),
            )
        };
        if hwnd == 0 {
            unsafe {
                UnregisterClassW(class_name.as_ptr(), instance);
            }
            return Err("CreateWindowExW failed".to_owned());
        }
        Ok(Self {
            hwnd,
            class_name,
            instance,
            listener_registered: false,
        })
    }

    fn register_listener(&mut self) -> bool {
        self.listener_registered = unsafe { AddClipboardFormatListener(self.hwnd) != 0 };
        self.listener_registered
    }

    fn close(&mut self) {
        if self.listener_registered {
            unsafe {
                RemoveClipboardFormatListener(self.hwnd);
            }
            self.listener_registered = false;
        }
        if self.hwnd != 0 {
            unsafe {
                DestroyWindow(self.hwnd);
            }
            self.hwnd = 0;
        }
        if !self.class_name.is_empty() {
            unsafe {
                UnregisterClassW(self.class_name.as_ptr(), self.instance);
            }
            self.class_name.clear();
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for MonitorWindow {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(target_os = "windows")]
fn self_trigger_matches_clipboard() -> bool {
    let Some((marker, Some(text))) = read_self_trigger_marker_and_text() else {
        return false;
    };
    clipboard_change_is_self_write(&marker, &text)
}

/// Compares the current clipboard sequence with the last observed one and
/// sends a change notification unless the change is our own write.
/// Returns `false` when the capture receiver is gone.
#[cfg(target_os = "windows")]
fn poll_sequence_change(sequence: &mut u32, sender: &mpsc::Sender<ClipboardChange>) -> bool {
    let Some(current_sequence) = read_clipboard_sequence() else {
        return true;
    };
    if current_sequence == *sequence {
        return true;
    }
    *sequence = current_sequence;
    if self_trigger_matches_clipboard() {
        return true;
    }
    sender
        .send(ClipboardChange {
            sequence: current_sequence,
        })
        .is_ok()
}

#[cfg(target_os = "windows")]
fn run_monitor_message_loop(hwnd: isize, sender: mpsc::Sender<ClipboardChange>) {
    let mut sequence = 0u32;
    if !poll_sequence_change(&mut sequence, &sender) {
        return;
    }
    let mut message = Msg::default();
    loop {
        let result = unsafe { GetMessageW(&mut message, 0, 0, 0) };
        if result <= 0 {
            break;
        }
        match message.message {
            WM_APP_STOP => break,
            WM_CLIPBOARDUPDATE | WM_TIMER => {
                if !poll_sequence_change(&mut sequence, &sender) {
                    break;
                }
            }
            _ => {}
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    let _ = hwnd;
}

#[cfg(target_os = "windows")]
fn run_event_monitor_thread(
    sender: mpsc::Sender<ClipboardChange>,
    ready: mpsc::SyncSender<Result<isize, String>>,
) {
    let mut window = match MonitorWindow::create() {
        Ok(window) => window,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let listener_registered = window.register_listener();
    if !listener_registered {
        crate::log_warn!(
            "[clipboard-monitor] AddClipboardFormatListener failed; polling via message timer"
        );
    }
    let interval = if listener_registered {
        EVENT_MODE_POLL_INTERVAL_MS
    } else {
        POLL_FALLBACK_INTERVAL_MS
    };
    let timer = unsafe { SetTimer(window.hwnd, MONITOR_TIMER_ID, interval, None) };
    if timer == 0 {
        crate::log_warn!("[clipboard-monitor] SetTimer failed; falling back to polling thread");
        window.close();
        let _ = ready.send(Err("SetTimer failed".to_owned()));
        return;
    }
    let hwnd = window.hwnd;
    if ready.send(Ok(hwnd)).is_err() {
        unsafe {
            KillTimer(hwnd, MONITOR_TIMER_ID);
        }
        window.close();
        return;
    }
    run_monitor_message_loop(hwnd, sender);
    unsafe {
        KillTimer(hwnd, MONITOR_TIMER_ID);
    }
    window.close();
}

#[cfg(target_os = "windows")]
pub struct WindowsClipboardMonitor {
    running: bool,
    ignored_apps: Vec<String>,
    last_sequence: u32,
    sender: Option<mpsc::Sender<ClipboardChange>>,
    stop_sender: Option<mpsc::Sender<()>>,
    handle: Option<JoinHandle<()>>,
    /// Message-only window used to wake the event loop on stop. Zero when the
    /// polling-thread fallback is active.
    stop_hwnd: isize,
}

#[cfg(target_os = "windows")]
#[derive(Debug, Clone)]
pub struct ClipboardChange {
    pub sequence: u32,
}

#[cfg(target_os = "windows")]
impl Default for WindowsClipboardMonitor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "windows")]
impl WindowsClipboardMonitor {
    pub fn new() -> Self {
        Self {
            running: false,
            ignored_apps: vec![],
            last_sequence: 0,
            sender: None,
            stop_sender: None,
            handle: None,
            stop_hwnd: 0,
        }
    }

    pub fn start(&mut self) -> Result<mpsc::Receiver<ClipboardChange>, String> {
        if self.running {
            // The monitor thread exits silently when the capture worker's
            // receiver is dropped (worker panic or spawn failure) — nothing
            // resets this flag. Detect the dead thread so a restart is not
            // permanently blocked by "already running".
            let thread_dead = self
                .handle
                .as_ref()
                .is_some_and(|handle| handle.is_finished());
            if !thread_dead {
                return Err("clipboard monitor is already running".to_string());
            }
            self.running = false;
            self.handle = None;
        }

        let (sender, receiver) = mpsc::channel();
        let (stop_sender, stop_receiver) = mpsc::channel();
        let sender_for_thread = sender.clone();
        let sender_for_fallback = sender.clone();
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);

        let handle = thread::Builder::new()
            .name("clipboard-monitor".to_owned())
            .spawn(move || run_event_monitor_thread(sender_for_thread, ready_sender))
            .map_err(|error| format!("failed to spawn clipboard monitor: {error}"))?;

        match ready_receiver.recv() {
            Ok(Ok(hwnd)) => {
                self.sender = Some(sender);
                self.stop_sender = Some(stop_sender);
                self.handle = Some(handle);
                self.stop_hwnd = hwnd;
                self.running = true;
                Ok(receiver)
            }
            Ok(Err(error)) => {
                let _ = handle.join();
                crate::log_warn!(
                    "[clipboard-monitor] event monitor unavailable ({error}); falling back to polling"
                );
                let handle = Self::spawn_poll_monitor(sender_for_fallback, stop_receiver)?;
                self.sender = Some(sender);
                self.stop_sender = Some(stop_sender);
                self.handle = Some(handle);
                self.stop_hwnd = 0;
                self.running = true;
                Ok(receiver)
            }
            Err(_) => {
                let _ = handle.join();
                crate::log_warn!(
                    "[clipboard-monitor] event monitor exited during startup; falling back to polling"
                );
                let handle = Self::spawn_poll_monitor(sender_for_fallback, stop_receiver)?;
                self.sender = Some(sender);
                self.stop_sender = Some(stop_sender);
                self.handle = Some(handle);
                self.stop_hwnd = 0;
                self.running = true;
                Ok(receiver)
            }
        }
    }

    fn spawn_poll_monitor(
        sender: mpsc::Sender<ClipboardChange>,
        stop_receiver: mpsc::Receiver<()>,
    ) -> Result<JoinHandle<()>, String> {
        thread::Builder::new()
            .name("clipboard-monitor-poll".to_owned())
            .spawn(move || {
                let mut sequence = 0u32;
                loop {
                    match stop_receiver
                        .recv_timeout(Duration::from_millis(POLL_FALLBACK_INTERVAL_MS as u64))
                    {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    if !poll_sequence_change(&mut sequence, &sender) {
                        break;
                    }
                }
            })
            .map_err(|error| format!("failed to spawn clipboard monitor: {error}"))
    }

    pub fn stop(&mut self) {
        self.running = false;
        if let Some(sender) = self.stop_sender.take() {
            let _ = sender.send(());
        }
        if self.stop_hwnd != 0 {
            unsafe {
                PostMessageW(self.stop_hwnd, WM_APP_STOP, 0, 0);
            }
            self.stop_hwnd = 0;
        }
        self.sender = None;
        if let Some(handle) = self.handle.take()
            && handle.thread().id() != thread::current().id()
        {
            // A panicked monitor explains why captures silently stopped;
            // swallowing the payload hid that from every log.
            if let Err(panic) = handle.join() {
                crate::log_error!(
                    "[clipboard-monitor] monitor thread terminated with a panic: {panic:?}"
                );
            }
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn set_ignored_apps(&mut self, apps: Vec<String>) {
        self.ignored_apps = apps;
    }
}

#[cfg(target_os = "windows")]
impl Drop for WindowsClipboardMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "windows")]
pub(super) fn read_clipboard_sequence() -> Option<u32> {
    unsafe extern "system" {
        fn GetClipboardSequenceNumber() -> u32;
    }

    unsafe {
        let seq = GetClipboardSequenceNumber();
        if seq == 0 { None } else { Some(seq) }
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn read_clipboard_sequence() -> Option<u32> {
    None
}

// ---------------------------------------------------------------------------
//  Non-Windows stubs for WindowsClipboardMonitor and ClipboardChange
// ---------------------------------------------------------------------------

#[cfg(not(target_os = "windows"))]
pub struct WindowsClipboardMonitor {
    running: bool,
    ignored_apps: Vec<String>,
    sender: Option<mpsc::Sender<ClipboardChange>>,
    stop_sender: Option<mpsc::Sender<()>>,
    handle: Option<JoinHandle<()>>,
    /// Write end of the self-pipe that wakes an event-driven monitor
    /// (XFixes / Wayland data-control) on stop. The poll fallback uses the
    /// mpsc stop channel instead.
    #[cfg(target_os = "linux")]
    stop_writer: Option<crate::platform::linux::stop_pipe::StopPipeWriter>,
}

#[cfg(not(target_os = "windows"))]
#[derive(Debug, Clone)]
pub struct ClipboardChange {
    pub sequence: u32,
}

#[cfg(not(target_os = "windows"))]
impl Default for WindowsClipboardMonitor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_os = "windows"))]
impl WindowsClipboardMonitor {
    pub fn new() -> Self {
        Self {
            running: false,
            ignored_apps: vec![],
            sender: None,
            stop_sender: None,
            handle: None,
            #[cfg(target_os = "linux")]
            stop_writer: None,
        }
    }

    pub fn start(&mut self) -> Result<mpsc::Receiver<ClipboardChange>, String> {
        if self.running {
            // The monitor thread exits silently when the capture worker's
            // receiver is dropped (worker panic or spawn failure) — nothing
            // resets this flag. Detect the dead thread so a restart is not
            // permanently blocked by "already running".
            let thread_dead = self
                .handle
                .as_ref()
                .is_some_and(|handle| handle.is_finished());
            if !thread_dead {
                return Err("clipboard monitor is already running".to_string());
            }
            self.running = false;
            self.handle = None;
        }

        let (sender, receiver) = mpsc::channel();
        let (stop_sender, stop_receiver) = mpsc::channel();
        let sender_for_thread = sender.clone();

        // Event-driven monitors push a change notification as soon as the
        // selection owner changes. Linux tries XFixes (X11) and the
        // data-control protocols (Wayland); any failure returns None and the
        // generic 500 ms poll loop below takes over. macOS has no clipboard
        // change push API at all (`NSPasteboard` exposes only a change count),
        // so polling is the platform standard there — see Maccy/Paste.
        #[cfg(target_os = "linux")]
        let event_handle: Option<(
            JoinHandle<()>,
            crate::platform::linux::stop_pipe::StopPipeWriter,
        )> = match crate::platform::Platform::detect() {
            crate::platform::Platform::LinuxX11 => {
                crate::platform::linux::x11::try_spawn_xfixes_monitor(sender_for_thread.clone())
            }
            crate::platform::Platform::LinuxWayland => {
                crate::platform::linux::wayland::try_spawn_data_control_monitor(
                    sender_for_thread.clone(),
                )
            }
            _ => None,
        };

        #[cfg(target_os = "linux")]
        if let Some((event_thread, stop_writer)) = event_handle {
            self.sender = Some(sender);
            self.stop_sender = Some(stop_sender);
            self.handle = Some(event_thread);
            self.stop_writer = Some(stop_writer);
            self.running = true;
            return Ok(receiver);
        }

        let handle = Self::spawn_poll_monitor(sender_for_thread, stop_receiver)?;

        self.sender = Some(sender);
        self.stop_sender = Some(stop_sender);
        self.handle = Some(handle);
        self.running = true;

        Ok(receiver)
    }

    pub fn stop(&mut self) {
        self.running = false;
        if let Some(sender) = self.stop_sender.take() {
            let _ = sender.send(());
        }
        #[cfg(target_os = "linux")]
        if let Some(writer) = self.stop_writer.take() {
            // Wakes the event-driven monitor thread out of its blocking poll.
            writer.trigger();
        }
        self.sender = None;
        if let Some(handle) = self.handle.take()
            && handle.thread().id() != thread::current().id()
        {
            // A panicked monitor explains why captures silently stopped;
            // swallowing the payload hid that from every log.
            if let Err(panic) = handle.join() {
                crate::log_error!(
                    "[clipboard-monitor] monitor thread terminated with a panic: {panic:?}"
                );
            }
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn set_ignored_apps(&mut self, apps: Vec<String>) {
        self.ignored_apps = apps;
    }

    /// The generic 500 ms poll loop. This is the fallback everywhere: on Linux
    /// when XFixes / data-control are unavailable, and permanently on macOS
    /// (no clipboard change push API — `NSPasteboard` only exposes a change
    /// count, so polling is what every clipboard manager does there).
    #[cfg(not(target_os = "windows"))]
    fn spawn_poll_monitor(
        sender_for_thread: mpsc::Sender<ClipboardChange>,
        stop_receiver: mpsc::Receiver<()>,
    ) -> Result<JoinHandle<()>, String> {
        thread::Builder::new()
            .name("clipboard-monitor".to_owned())
            .spawn(move || {
                let mut poll_state = crate::platform::ClipboardPollState::new();
                let mut last_sequence: Option<u32> = None;
                let mut sequence = 0u32;

                loop {
                    match stop_receiver.recv_timeout(Duration::from_millis(500)) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }

                    let platform = crate::platform::platform();
                    // macOS exposes NSPasteboard.changeCount; Linux normally
                    // returns None and keeps the content comparison below.
                    if let Some(current) = platform.read_clipboard_sequence() {
                        if last_sequence == Some(current) {
                            continue;
                        }
                        last_sequence = Some(current);
                    }
                    let current_text = platform.read_clipboard_text();
                    // Text is the cheap signal. File and image reads only run
                    // when there is no text, so image decoding does not happen
                    // on every tick while a text selection sits on the
                    // clipboard, while image/file copies are still detected.
                    let (current_files, current_image) = if current_text.is_none() {
                        let files = platform.read_clipboard_file_paths();
                        let image = if files.is_empty() {
                            platform.read_clipboard_image()
                        } else {
                            None
                        };
                        (files, image)
                    } else {
                        (Vec::new(), None)
                    };

                    if poll_state.observe(current_text, current_files, current_image) {
                        sequence = sequence.wrapping_add(1);
                        if sender_for_thread
                            .send(ClipboardChange { sequence })
                            .is_err()
                        {
                            // Capture worker is gone; do not leave the monitor
                            // thread alive and block a restart.
                            break;
                        }
                    }
                }
            })
            .map_err(|error| format!("failed to spawn clipboard monitor: {error}"))
    }
}

#[cfg(not(target_os = "windows"))]
impl Drop for WindowsClipboardMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---------------------------------------------------------------------------
//  App-facing monitor facade: wraps the concrete monitor for the app layer
//  ---------------------------------------------------------------------------

pub struct ClipboardMonitor {
    monitor: WindowsClipboardMonitor,
    pub running: bool,
    pub last_check_at: i64,
    pub ignored_applications: Vec<String>,
    receiver: Option<std::sync::mpsc::Receiver<ClipboardChange>>,
}

impl Default for ClipboardMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardMonitor {
    pub fn new() -> Self {
        Self {
            monitor: WindowsClipboardMonitor::new(),
            running: false,
            last_check_at: 0,
            ignored_applications: Vec::new(),
            receiver: None,
        }
    }

    pub fn start(&mut self) -> Result<(), String> {
        let receiver = self.monitor.start()?;
        self.receiver = Some(receiver);
        self.running = true;
        self.last_check_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        Ok(())
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.monitor.stop();
        self.running = false;
        self.receiver = None;
        Ok(())
    }

    pub fn take_receiver(&mut self) -> Option<std::sync::mpsc::Receiver<ClipboardChange>> {
        self.receiver.take()
    }

    pub fn set_ignored_apps(&mut self, apps: Vec<String>) {
        self.monitor.set_ignored_apps(apps.clone());
        self.ignored_applications = apps;
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn message_window_registers_clipboard_listener_and_closes() {
        let mut window = MonitorWindow::create().expect("message-only monitor window");
        assert!(
            window.register_listener(),
            "AddClipboardFormatListener should succeed for a message-only window"
        );
        window.close();
    }
}
