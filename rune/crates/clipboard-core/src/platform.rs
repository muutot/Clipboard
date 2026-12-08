//! Platform target mapping and compile-time self-reporting for the Rune preview build.
//!
//! The released app supports Windows, macOS (Apple Silicon) and Linux (X11 + Wayland); see
//! `rune_adaptor.md` ADR-02 and `docs/PITFALLS.md`. [`Capabilities`] records what the preview
//! build actually compiles on each target instead of pretending a local Windows build covers
//! them; [`RELEASE_TARGETS`] and [`current_release_target`] are consumed by the update client
//! and must never drift from the published manifest targets.
//!
//! A compile-time capability is not proof of runtime behavior: `docs/PITFALLS.md` records a branch
//! that stayed red despite many green local Windows runs. The 13-row release capability matrix
//! and Rune readiness table are verification-only data (no production call sites) and now live
//! in `crate::platform_matrix`, which is compiled under `#[cfg(test)]`. The matching CI job is
//! the only real gate for macOS/Linux halves.

/// Platform capabilities relevant to the Rune preview shells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub name: &'static str,
    pub system_tray: bool,
    pub global_shortcut: bool,
    pub transparent_window: bool,
    pub always_on_top: bool,
}

impl Capabilities {
    pub const fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self {
                name: "windows",
                system_tray: true,
                global_shortcut: true,
                transparent_window: true,
                always_on_top: true,
            }
        }
        #[cfg(target_os = "macos")]
        {
            Self {
                name: "macos",
                system_tray: true,
                global_shortcut: true,
                transparent_window: true,
                always_on_top: true,
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            Self {
                name: "linux",
                // Rune's SNI tray requires the `dbus` feature; a Wayland session needs the
                // GlobalShortcuts portal. Capability is declared, runtime availability is not.
                system_tray: true,
                global_shortcut: true,
                transparent_window: true,
                always_on_top: true,
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
        {
            Self {
                name: "other",
                system_tray: false,
                global_shortcut: false,
                transparent_window: false,
                always_on_top: false,
            }
        }
    }

    /// A human-readable summary for the About/settings panel or logs.
    pub fn describe(self) -> String {
        format!(
            "{}: tray={}, shortcut={}, transparent={}, on-top={}",
            self.name,
            self.system_tray,
            self.global_shortcut,
            self.transparent_window,
            self.always_on_top
        )
    }
}

/// The three release targets the preview must eventually cover (ADR-11).
pub const RELEASE_TARGETS: [&str; 3] = ["windows-x86_64", "macos-aarch64", "linux-x86_64"];

/// The manifest target for the platform this binary was built for. Keeping the mapping here means
/// the update client never hand-writes a target string that can drift from `RELEASE_TARGETS`.
pub fn current_release_target() -> Option<&'static str> {
    // Only the three published (OS, arch) pairs are mapped. Other combinations (e.g. Windows
    // ARM64, Intel macOS, BSD) must not silently claim an x86_64/aarch64 asset.
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Some("windows-x86_64")
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some("macos-aarch64")
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Some("linux-x86_64")
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64"),
    )))]
    {
        None
    }
}

/// Pure LANGID → primary subtag mapping (the FFI wrapper below is the only OS-dependent part).
/// Windows LANGIDs are `primary | (sub << 10)` (winnt.h `LANGIDFROMLCID`), so masking the low ten
/// bits covers every zh/en locale variant (zh-CN 0x0804, zh-TW 0x0404, en-US 0x0409, en-GB 0x0809, …).
#[cfg(any(target_os = "windows", test))]
fn ui_language_from_langid(lang_id: u16) -> Option<&'static str> {
    const LANGID_PRIMARY_MASK: u16 = 0x03FF;
    const LANG_CHINESE: u16 = 0x0004;
    const LANG_ENGLISH: u16 = 0x0009;
    match lang_id & LANGID_PRIMARY_MASK {
        LANG_CHINESE => Some("zh"),
        LANG_ENGLISH => Some("en"),
        _ => None,
    }
}

/// F56: Windows UI language as a primary BCP-47 subtag (`"zh"` / `"en"`), or `None` when the OS
/// hint is unavailable or neither Chinese nor English. Uses `GetUserDefaultUILanguage` (user32),
/// which — unlike `LANG`/`LC_ALL` — is actually set on a stock Chinese Windows (verified on this
/// host: no locale env vars, UI culture `zh-CN`, OSLanguage 2052). FFI is confined to this crate:
/// `clipboard-app` has `#![forbid(unsafe_code)]` and calls only this safe wrapper.
#[cfg(target_os = "windows")]
pub fn ui_language_hint() -> Option<&'static str> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    ui_language_from_langid(unsafe { GetUserDefaultUILanguage() })
}

/// Non-Windows targets currently have no OS-locale probe in this preview; the caller falls back
/// to its env keys / English default.
#[cfg(not(target_os = "windows"))]
pub fn ui_language_hint() -> Option<&'static str> {
    None
}

/// F30 quick-paste target: the window that was in the foreground when the user summoned the
/// preview. Enter copies the selected detail text and, on Windows, synthesizes Ctrl+V into this
/// window so the text lands in the app the user came from. The owning process id is captured at
/// remember time because HWNDs are recycled: without it a closed target window could be reused by
/// an unrelated process before the paste runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickPasteTarget {
    pub window_handle: isize,
    pub process_id: u32,
}

/// One-shot slot for the F30 target. A global is deliberate: the app crate forbids `unsafe_code`
/// (`clipboard-app/src/main.rs:9`) so the Win32 helpers live here, and `State` lives in that crate,
/// which this crate must not depend on. The released build uses the same global-slot pattern
/// (`src-tauri/src/platform/windows/hotkey/paste_target.rs:90`).
static QUICK_PASTE_TARGET: std::sync::Mutex<Option<QuickPasteTarget>> = std::sync::Mutex::new(None);

/// Stores the target for the next Enter. A later capture overwrites an older one, so only the most
/// recent "app the user came from" can receive a paste.
pub fn remember_quick_paste_target(target: QuickPasteTarget) {
    if let Ok(mut slot) = QUICK_PASTE_TARGET.lock() {
        *slot = Some(target);
    }
}

/// Consumes the target. Enter consumes it once even when the later paste fails, so a stale window
/// is never pasted into by a second Enter.
pub fn take_quick_paste_target() -> Option<QuickPasteTarget> {
    QUICK_PASTE_TARGET
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
}

/// Pure capture decision shared by every platform. A zero handle means "no foreground window"; a
/// zero or unknown pid, or our own pid, means the target would be the preview itself and must never
/// receive a synthetic paste.
pub fn capture_quick_paste_target(
    handle: isize,
    process_id: u32,
    own_process_id: u32,
) -> Option<QuickPasteTarget> {
    if handle == 0 || process_id == 0 || process_id == own_process_id {
        return None;
    }
    Some(QuickPasteTarget {
        window_handle: handle,
        process_id,
    })
}

/// True when focus must be moved back to the target before injecting Ctrl+V. If the target is
/// already foreground (the preview did not steal focus), injection can proceed directly.
pub fn should_switch_focus(target: QuickPasteTarget, current_foreground: isize) -> bool {
    target.window_handle != 0 && current_foreground != target.window_handle
}

/// The foreground HWND, or `None` when there is no foreground window (or the platform has no such
/// concept). The OS call is confined to this crate; callers stay `unsafe_code`-free.
#[cfg(target_os = "windows")]
pub fn foreground_window_handle() -> Option<isize> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> isize;
    }
    let handle = unsafe { GetForegroundWindow() };
    (handle != 0).then_some(handle)
}

/// Non-Windows builds have no Win32 foreground window to capture.
#[cfg(not(target_os = "windows"))]
pub fn foreground_window_handle() -> Option<isize> {
    None
}

/// Owning process id of a window, or `0` when unavailable. Used both to reject self-targets at
/// capture time and to prove the HWND was not recycled before injecting input.
#[cfg(target_os = "windows")]
pub fn window_process_id(handle: isize) -> u32 {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowThreadProcessId(window: isize, process_id: *mut u32) -> u32;
    }
    let mut process_id = 0u32;
    if handle != 0 {
        unsafe {
            GetWindowThreadProcessId(handle, &mut process_id);
        }
    }
    process_id
}

#[cfg(not(target_os = "windows"))]
pub fn window_process_id(_handle: isize) -> u32 {
    0
}

/// Restores the captured window and sends Ctrl+V. Windows only: the OS decides whether this
/// process may change the foreground window, so a foreground-lock refusal returns `Err` and the
/// caller reports "copied only" instead of pretending the paste happened.
#[cfg(target_os = "windows")]
pub fn restore_window_and_paste(target: QuickPasteTarget) -> Result<(), String> {
    use std::thread;
    use std::time::{Duration, Instant};

    const SW_RESTORE: i32 = 9;
    const FOCUS_TIMEOUT: Duration = Duration::from_millis(400);
    const FOCUS_POLL: Duration = Duration::from_millis(15);
    const MODIFIER_TIMEOUT: Duration = Duration::from_millis(400);
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const VK_CONTROL: u8 = 0x11;
    const VK_V: u8 = 0x56;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsWindow(window: isize) -> i32;
        fn IsIconic(window: isize) -> i32;
        fn ShowWindow(window: isize, command: i32) -> i32;
        fn BringWindowToTop(window: isize) -> i32;
        fn SetForegroundWindow(window: isize) -> i32;
        fn GetAsyncKeyState(virtual_key: i32) -> i16;
        fn keybd_event(virtual_key: u8, scan_code: u8, flags: u32, extra_info: usize);
    }

    if target.window_handle == 0 || unsafe { IsWindow(target.window_handle) } == 0 {
        return Err("previous window is no longer available".to_owned());
    }
    if window_process_id(target.window_handle) != target.process_id {
        return Err("previous window's owner changed".to_owned());
    }

    if should_switch_focus(target, foreground_window_handle().unwrap_or(0)) {
        unsafe {
            if IsIconic(target.window_handle) != 0 {
                ShowWindow(target.window_handle, SW_RESTORE);
            }
            BringWindowToTop(target.window_handle);
            SetForegroundWindow(target.window_handle);
        }
        // Focus changes are asynchronous: poll until the target owns the foreground instead of a
        // single sleep, which both slows the common case and still races on slow transitions.
        let deadline = Instant::now() + FOCUS_TIMEOUT;
        while foreground_window_handle() != Some(target.window_handle) {
            if Instant::now() >= deadline {
                return Err("failed to restore the previous foreground window".to_owned());
            }
            thread::sleep(FOCUS_POLL);
        }
    }

    // The Enter chord may still be held with other modifiers; injecting into a held modifier can
    // produce a different character. Poll until they are released, with a bounded wait.
    const VK_SHIFT: i32 = 0x10;
    const VK_MENU: i32 = 0x12;
    const VK_LWIN: i32 = 0x5B;
    const VK_RWIN: i32 = 0x5C;
    let deadline = Instant::now() + MODIFIER_TIMEOUT;
    loop {
        let held = [VK_SHIFT, i32::from(VK_CONTROL), VK_MENU, VK_LWIN, VK_RWIN]
            .into_iter()
            .any(|key| unsafe { GetAsyncKeyState(key) as u16 & 0x8000 != 0 });
        if !held {
            break;
        }
        if Instant::now() >= deadline {
            return Err("release keys before pasting".to_owned());
        }
        thread::sleep(FOCUS_POLL);
    }

    // Recheck immediately before injection: the preview window may have stolen focus back.
    if foreground_window_handle() != Some(target.window_handle)
        || window_process_id(target.window_handle) != target.process_id
    {
        return Err("paste target lost focus or changed owner".to_owned());
    }

    // keybd_event injects a hardware-level stroke; four calls send Ctrl down, V down, V up, Ctrl
    // up. It returns void, so success is the absence of a target-lost condition rechecked above.
    unsafe {
        keybd_event(VK_CONTROL, 0, 0, 0);
        keybd_event(VK_V, 0, 0, 0);
        keybd_event(VK_V, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_CONTROL, 0, KEYEVENTF_KEYUP, 0);
    }
    Ok(())
}

/// Non-Windows builds never synthesize a paste. `last_action` still reports the copy.
#[cfg(not(target_os = "windows"))]
pub fn restore_window_and_paste(_target: QuickPasteTarget) -> Result<(), String> {
    Err("quick paste is only implemented on Windows".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F56: real Windows LANGID values map to the primary subtag; unrelated languages stay
    /// `None` so the app falls back to its env keys / English.
    #[test]
    fn ui_language_from_langid_maps_zh_en_variants_and_rejects_others() {
        for lang_id in [0x0004, 0x0804, 0x0404, 0x0C04] {
            assert_eq!(ui_language_from_langid(lang_id), Some("zh"), "{lang_id:#x}");
        }
        for lang_id in [0x0009, 0x0409, 0x0809, 0x0C09] {
            assert_eq!(ui_language_from_langid(lang_id), Some("en"), "{lang_id:#x}");
        }
        for lang_id in [0x0000, 0x0007, 0x0407, 0x0411] {
            assert_eq!(ui_language_from_langid(lang_id), None, "{lang_id:#x}");
        }
        // The wrapper agrees with the pure mapping on the actual host when there is a hint.
        if let Some(hint) = ui_language_hint() {
            assert!(matches!(hint, "zh" | "en"));
        }
    }

    #[test]
    fn current_platform_declares_all_core_capabilities() {
        let capabilities = Capabilities::current();
        assert!(capabilities.system_tray);
        assert!(capabilities.global_shortcut);
        assert!(capabilities.describe().contains(capabilities.name));
    }

    /// F30: a target is only valid when a real window, owned by a known non-self process, is in
    /// the foreground. Zero handle, zero pid and the preview's own pid are all rejected.
    #[test]
    fn capture_quick_paste_target_rejects_empty_and_self_windows() {
        assert_eq!(capture_quick_paste_target(0, 4242, 100), None, "no window");
        assert_eq!(
            capture_quick_paste_target(0x1234, 0, 100),
            None,
            "unknown owner"
        );
        assert_eq!(
            capture_quick_paste_target(0x1234, 100, 100),
            None,
            "self window"
        );
        let target = capture_quick_paste_target(0x1234, 4242, 100);
        assert_eq!(
            target,
            Some(QuickPasteTarget {
                window_handle: 0x1234,
                process_id: 4242
            })
        );
    }

    /// F30: the slot is one-shot — a later capture overwrites an older target, and a consume
    /// empties it so a stale window is never pasted into twice.
    #[test]
    fn quick_paste_target_slot_is_one_shot_and_latest_wins() {
        // Parallel tests share the global slot, so seed a deterministic starting value.
        let first = QuickPasteTarget {
            window_handle: 0x1,
            process_id: 11,
        };
        let second = QuickPasteTarget {
            window_handle: 0x2,
            process_id: 22,
        };
        remember_quick_paste_target(first);
        remember_quick_paste_target(second);
        assert_eq!(take_quick_paste_target(), Some(second), "latest wins");
        assert_eq!(take_quick_paste_target(), None, "consumed once");
    }

    /// F30: focus restoration is only necessary when another window currently owns the
    /// foreground. When the target is already foreground, sending Ctrl+V directly avoids the
    /// Win32 foreground lock and a wasted focus poll.
    #[test]
    fn should_switch_focus_only_when_target_is_not_foreground() {
        let target = QuickPasteTarget {
            window_handle: 0x1234,
            process_id: 4242,
        };
        assert!(should_switch_focus(target, 0));
        assert!(should_switch_focus(target, 0x9999));
        assert!(!should_switch_focus(target, 0x1234));
    }

    #[test]
    fn release_targets_match_the_existing_matrix() {
        assert_eq!(
            RELEASE_TARGETS,
            ["windows-x86_64", "macos-aarch64", "linux-x86_64"]
        );
    }

    #[test]
    fn current_target_is_one_of_the_published_targets() {
        if let Some(target) = current_release_target() {
            assert!(
                RELEASE_TARGETS.contains(&target),
                "unpublished target: {target}"
            );
        }
        // On an unsupported OS the function returns None rather than guessing a target.
    }

    #[test]
    fn current_target_matches_the_supported_os_arch_pair() {
        // Only three (OS, arch) pairs are published. Unsupported combinations (Windows ARM64,
        // Intel macOS, BSD, ...) cannot be triggered on this host and are compiled out by
        // #[cfg]; they are covered by the `None` fallback arm in current_release_target().
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        assert_eq!(current_release_target(), Some("windows-x86_64"));
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        assert_eq!(current_release_target(), Some("macos-aarch64"));
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        assert_eq!(current_release_target(), Some("linux-x86_64"));
        #[cfg(not(any(
            all(target_os = "windows", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "linux", target_arch = "x86_64"),
        )))]
        assert_eq!(current_release_target(), None);
    }
}
