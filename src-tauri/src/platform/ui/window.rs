//! Main-window show/restore, saved window position, and window transparency.

use std::sync::Mutex;

use tauri::{AppHandle, Manager, Runtime, WebviewWindow};

use crate::config::ConfigStore;
use crate::platform::windows::hotkey::HotkeyManager;

/// Hides the main window.
///
/// The webview keeps its composition surface while hidden, so restoring shows
/// the last painted frame immediately. WebView2 cannot render for a hidden
/// window (`requestAnimationFrame` stalls), which is why hiding must not also
/// suspend the webview: a `TrySuspend`/`Resume` cycle re-creates the surface
/// and made the content blink to the backdrop right after the window appeared.
pub fn hide_main_window<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    window.hide()
}

/// Restores and focuses the main window. Every native show path must use this
/// instead of calling `Window::show` directly.
pub fn restore_main_window<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    window.show()?;
    // `ShowWindow(SW_RESTORE)` on an already restored window repaints it again
    // right after it became visible, which can blink the fresh content.
    if window.is_minimized().unwrap_or(false) {
        window.unminimize()?;
    }
    window.set_focus()?;
    Ok(())
}

/// Excludes the WebView2 container from the parent window's erase. Tao paints
/// the whole client rectangle with the window background on `WM_ERASEBKGND`
/// and does not set `WS_CLIPCHILDREN`, so without this a show or repaint can
/// cover the webview with the backdrop for one frame.
pub fn enable_child_clipping<R: Runtime>(window: &WebviewWindow<R>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        unsafe extern "system" {
            fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
            fn SetWindowLongW(hwnd: isize, index: i32, new_long: i32) -> i32;
        }
        const GWL_STYLE: i32 = -16;
        const WS_CLIPCHILDREN: i32 = 0x0200_0000;

        let hwnd = window.hwnd().map_err(|error| error.to_string())?.0 as isize;
        if hwnd == 0 {
            return Err("window handle is unavailable".to_owned());
        }
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            SetWindowLongW(hwnd, GWL_STYLE, style | WS_CLIPCHILDREN);
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        Ok(())
    }
}

pub fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window("main") else {
        crate::log_warn!("[tray] main window is unavailable");
        return;
    };

    let is_visible = window.is_visible().unwrap_or(false);
    let own_focused = window.is_focused().unwrap_or(false)
        || app
            .get_webview_window(crate::commands::float::FLOAT_WINDOW_LABEL)
            .map(|panel| panel.is_visible().unwrap_or(false) && panel.is_focused().unwrap_or(false))
            .unwrap_or(false);
    if !is_visible && !own_focused {
        // Remember which window was active before the clipboard is brought up,
        // so "paste to previous application" works when opened from the tray
        // (the toggle hotkey records the target inside its own loop).
        if let Some(hm) = app.try_state::<Mutex<HotkeyManager>>()
            && let Ok(hm) = hm.lock()
        {
            hm.remember_foreground();
        }
    }

    if let Err(error) = restore_main_window(&window) {
        crate::log_error!("[tray] failed to show the main window: {error}");
    }
}

pub struct WindowManager;

impl WindowManager {
    pub fn save_position(
        config: &mut ConfigStore,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        config
            .set_window_position(x, y, width, height)
            .map_err(|e| e.to_string())
    }

    pub fn restore_position(config: &ConfigStore) -> Option<(i32, i32, u32, u32)> {
        config.window_position()
    }
}

/// Maps a transparency percentage (60-100) to the Win32 layered-window alpha
/// byte. Values outside the settings range are clamped first.
pub fn window_transparency_alpha(percent: u8) -> u8 {
    let percent = percent.clamp(60, 100);
    ((u32::from(percent) * 255) / 100) as u8
}

/// Turning whole-window opacity off must restore the native surface to 100%;
/// CSS then owns background-only translucency without dimming text twice.
pub fn native_opacity_percentage(percent: u8, affects_text: bool) -> u8 {
    if affects_text {
        percent.clamp(60, 100)
    } else {
        100
    }
}

/// Caller dispatches to the UI thread before touching native window objects.
pub fn apply_webview_transparency<R: Runtime>(
    window: &tauri::WebviewWindow<R>,
    percent: u8,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        apply_window_transparency(
            window.hwnd().map_err(|e| e.to_string())?.0 as isize,
            percent,
        )
    }
    #[cfg(target_os = "macos")]
    {
        use crate::platform::macos::objc;
        let native = window.ns_window().map_err(|e| e.to_string())?;
        if native.is_null() {
            return Err("native window unavailable".into());
        }
        unsafe {
            objc::msgSend_void_f64(
                native.cast(),
                objc::sel_registerName(c"setAlphaValue:".as_ptr()),
                f64::from(percent.clamp(60, 100)) / 100.0,
            );
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::WidgetExt;
        window
            .gtk_window()
            .map_err(|e| e.to_string())?
            .set_opacity(f64::from(percent.clamp(60, 100)) / 100.0);
        Ok(())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = (window, percent);
        Err("window opacity unavailable".into())
    }
}

/// Applies the configured window transparency to a native window using the
/// Win32 layered-window alpha channel. A value of 100 maps to alpha byte 255
/// while the layered style is retained so per-pixel translucent pixels keep
/// compositing over the desktop (the application window is `transparent`).
#[cfg(target_os = "windows")]
pub fn apply_window_transparency(window_handle: isize, percent: u8) -> Result<(), String> {
    unsafe extern "system" {
        fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
        fn SetWindowLongW(hwnd: isize, index: i32, new_long: i32) -> i32;
        fn SetLayeredWindowAttributes(hwnd: isize, color_key: u32, alpha: u8, flags: u32) -> i32;
    }

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_LAYERED: i32 = 0x0008_0000;
    const LWA_ALPHA: u32 = 0x0000_0002;

    if window_handle == 0 {
        return Err("window handle is unavailable".to_owned());
    }

    let percent = percent.clamp(60, 100);
    unsafe {
        let ex_style = GetWindowLongW(window_handle, GWL_EXSTYLE);
        SetWindowLongW(window_handle, GWL_EXSTYLE, ex_style | WS_EX_LAYERED);
        if SetLayeredWindowAttributes(
            window_handle,
            0,
            window_transparency_alpha(percent),
            LWA_ALPHA,
        ) == 0
        {
            return Err("SetLayeredWindowAttributes failed".to_owned());
        }
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn apply_window_transparency(_window_handle: isize, _percent: u8) -> Result<(), String> {
    Err("window transparency is not supported on this platform".to_owned())
}

/// Native backdrop effects the running OS can actually apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowEffectCapabilities {
    pub acrylic: bool,
    pub mica: bool,
}

#[cfg(target_os = "windows")]
pub fn window_effect_capabilities() -> WindowEffectCapabilities {
    // Mirrors window-vibrancy's own checks: SWCA acrylic starts at Windows 10
    // 1809 (build 17763), mica needs Windows 11 (build 22000).
    let build = windows_version::OsVersion::current().build;
    WindowEffectCapabilities {
        acrylic: build >= 17_763,
        mica: build >= 22_000,
    }
}

#[cfg(target_os = "macos")]
pub fn window_effect_capabilities() -> WindowEffectCapabilities {
    WindowEffectCapabilities {
        acrylic: true,
        mica: true,
    }
}

#[cfg(target_os = "linux")]
pub fn window_effect_capabilities() -> WindowEffectCapabilities {
    let supported = !crate::platform::Platform::detect().is_wayland();
    WindowEffectCapabilities {
        acrylic: supported,
        mica: supported,
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub fn window_effect_capabilities() -> WindowEffectCapabilities {
    WindowEffectCapabilities {
        acrylic: false,
        mica: false,
    }
}

/// Tint passed to Windows 10's SWCA acrylic. Windows 11's backdrop types
/// ignore the tint and follow `DWMWA_USE_IMMERSIVE_DARK_MODE` instead.
#[cfg(target_os = "windows")]
fn acrylic_tint(is_dark: bool) -> (u8, u8, u8, u8) {
    if is_dark {
        (18, 18, 18, 125)
    } else {
        (243, 243, 243, 125)
    }
}

/// Keeps the DWM dark-mode attribute in step with the app theme. `apply_mica`
/// and `clear_mica`/`clear_acrylic` do not reset it on their own, and Windows 11
/// acrylic uses it to pick the dark or light backdrop shade.
#[cfg(target_os = "windows")]
fn set_immersive_dark_mode<R: Runtime>(
    window: &tauri::WebviewWindow<R>,
    is_dark: bool,
) -> Result<(), String> {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

    let hwnd = window.hwnd().map_err(|error| error.to_string())?.0 as isize;
    if hwnd == 0 {
        return Err("window handle is unavailable".to_owned());
    }
    let value: u32 = u32::from(is_dark);
    let result = unsafe {
        DwmSetWindowAttribute(
            hwnd as *mut core::ffi::c_void,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&value as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(format!(
            "DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE) failed: {result:#x}"
        ))
    }
}

/// Applies a frosted glass effect to the window. Supported effects are
/// `"acrylic"` (Windows 10+) and `"mica"` (Windows 11); any other value
/// clears the active effect. `is_dark` is the resolved app theme so the native
/// material and caption follow light and dark palettes instead of the system
/// default. Other platforms use their own adapters below.
#[cfg(target_os = "windows")]
pub fn apply_window_effect<R: Runtime>(
    window: &tauri::WebviewWindow<R>,
    effect: &str,
    is_dark: bool,
) -> Result<(), String> {
    match effect {
        "acrylic" => {
            set_immersive_dark_mode(window, is_dark)?;
            window_vibrancy::apply_acrylic(window, Some(acrylic_tint(is_dark)))
                .map_err(|error| error.to_string())
        }
        "mica" => {
            window_vibrancy::apply_mica(window, Some(is_dark)).map_err(|error| error.to_string())
        }
        _ => {
            let _ = window_vibrancy::clear_acrylic(window);
            let _ = window_vibrancy::clear_mica(window);
            // clear_* only sets DWMSBT_NONE; reset the dark attribute so a
            // previous mica/acrylic selection does not leave a dark caption.
            let _ = set_immersive_dark_mode(window, is_dark);
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
pub fn apply_window_effect<R: Runtime>(
    window: &tauri::WebviewWindow<R>,
    effect: &str,
    _is_dark: bool,
) -> Result<(), String> {
    use window_vibrancy::{NSVisualEffectMaterial, NSVisualEffectState};
    let material = match effect {
        "acrylic" => NSVisualEffectMaterial::Sidebar,
        "mica" => NSVisualEffectMaterial::UnderWindowBackground,
        _ => {
            return window_vibrancy::clear_vibrancy(window)
                .map(|_| ())
                .map_err(|e| e.to_string());
        }
    };
    window_vibrancy::apply_vibrancy(window, material, Some(NSVisualEffectState::Active), None)
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
pub fn apply_window_effect<R: Runtime>(
    window: &tauri::WebviewWindow<R>,
    effect: &str,
    _is_dark: bool,
) -> Result<(), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let enabled = matches!(effect, "acrylic" | "mica");
    if crate::platform::Platform::detect().is_wayland() {
        return if enabled {
            Err("Wayland backdrop blur is controlled by the compositor; window opacity remains available".into())
        } else {
            Ok(())
        };
    }
    let id = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
        RawWindowHandle::Xlib(handle) => u32::try_from(handle.window).map_err(|e| e.to_string())?,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return Err("X11 window handle unavailable".into()),
    };
    crate::platform::linux::x11::effect::set_blur(id, enabled)
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub fn apply_window_effect<R: Runtime>(
    _: &tauri::WebviewWindow<R>,
    effect: &str,
    _is_dark: bool,
) -> Result<(), String> {
    if effect == "off" {
        Ok(())
    } else {
        Err("window effects unavailable".into())
    }
}

#[cfg(test)]
mod opacity_tests {
    #[test]
    fn switching_back_to_background_only_restores_native_alpha() {
        assert_eq!(super::native_opacity_percentage(75, true), 75);
        assert_eq!(super::native_opacity_percentage(75, false), 100);
        assert_eq!(super::native_opacity_percentage(0, true), 60);
        assert_eq!(super::native_opacity_percentage(255, true), 100);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn acrylic_tint_follows_the_theme() {
        assert_eq!(super::acrylic_tint(true), (18, 18, 18, 125));
        assert_eq!(super::acrylic_tint(false), (243, 243, 243, 125));
    }
}
