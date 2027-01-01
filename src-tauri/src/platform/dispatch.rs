use std::path::Path;

use crate::platform::platform_info::ForegroundApp;
#[cfg(target_os = "linux")]
use crate::platform::platform_info::Platform;

#[cfg(target_os = "linux")]
use super::linux::wayland::LinuxWaylandPlatform;
#[cfg(target_os = "linux")]
use super::linux::x11::LinuxX11Platform;
#[cfg(target_os = "macos")]
use super::macos::MacPlatform;
#[cfg(target_os = "windows")]
use super::windows::WindowsPlatform;

// ---------------------------------------------------------------------------
//  PlatformClipboard trait — the per-platform clipboard contract
// ---------------------------------------------------------------------------

/// Image representation is explicit: encoded bytes can have any pixel-sized length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardImageData {
    Png(Vec<u8>),
    Rgba(Vec<u8>),
}

/// The clipboard/app contract every platform must satisfy. Each platform
/// implements it in its own adapter module and `platform()` returns the
/// adapter active for the running target.
///
/// Unsupported rich-text capture keeps the documented defaults (`None`) until
/// it is wired on a platform.
pub trait PlatformClipboard {
    fn get_foreground_app(&self) -> ForegroundApp;
    fn read_clipboard_text(&self) -> Option<String>;
    fn read_clipboard_image(&self) -> Option<(ClipboardImageData, u32, u32)>;
    fn read_clipboard_file_paths(&self) -> Vec<String>;
    fn write_clipboard_text_with_self_trigger(&self, text: &str) -> Result<(), String>;
    /// Writes file references (CF_HDROP on Windows) so paste into a file
    /// manager copies the files themselves. Non-Windows platforms fall back to
    /// the joined paths as text, matching the historical `copy` behavior.
    fn write_clipboard_files_with_self_trigger(&self, paths: &[String]) -> Result<(), String> {
        self.write_clipboard_text_with_self_trigger(&paths.join("\n"))
    }
    /// Writes an image record copy with both native image pixels and the
    /// existing file references (CF_DIB + CF_BITMAP alongside CF_HDROP on
    /// Windows). Platforms without a native image writer keep the file-only
    /// behavior.
    fn write_clipboard_image_and_files_with_self_trigger(
        &self,
        _image_bytes: &[u8],
        paths: &[String],
    ) -> Result<(), String> {
        self.write_clipboard_files_with_self_trigger(paths)
    }
    /// Writes a rich-text payload (CF_HTML + plain text + optional RTF on
    /// Windows) with the same self-trigger marker as the text writer, so a
    /// hidden WebView can stage format pastes. Unsupported platforms return
    /// an error and the frontend keeps its `navigator.clipboard.write` path.
    fn write_clipboard_html_with_self_trigger(
        &self,
        _html: &str,
        _plain_text: Option<&str>,
        _rtf: Option<&str>,
    ) -> Result<(), String> {
        Err("clipboard HTML writing is not supported on this platform".to_owned())
    }
    fn extract_app_icon(&self, icon_dir: &Path, app_name: &str, exe_path: &str) -> Option<String>;

    /// Reads every clipboard format in one consistent read. Windows overrides
    /// this to hold the clipboard lock once for all formats; the default keeps
    /// the per-format calls for other platforms and test doubles.
    fn read_clipboard_contents(&self) -> super::clipboard_snapshot::ClipboardContents {
        super::clipboard_snapshot::ClipboardContents {
            text: self.read_clipboard_text(),
            html: self.read_clipboard_html(),
            rtf: self.read_clipboard_rtf(),
            image: self.read_clipboard_image(),
            files: self.read_clipboard_file_paths(),
            source_url: self.read_clipboard_source_url(),
            read_failed: false,
        }
    }

    /// Reads the optional HTML fragment used for paste-by-format.
    /// Windows: `HTML Format`/CF_HTML; macOS: `public.html`; Linux: `text/html`.
    fn read_clipboard_html(&self) -> Option<String> {
        None
    }

    /// Reads the originating page URL recorded by Chromium browsers in the
    /// CF_HTML header of a rich-text clipboard copy. Windows-only today;
    /// other platforms return `None`.
    fn read_clipboard_source_url(&self) -> Option<String> {
        None
    }

    /// Reads the optional RTF payload used for paste-by-format.
    /// Windows: registered `Rich Text Format`; macOS: `public.rtf` NSData; Linux: `text/rtf`.
    fn read_clipboard_rtf(&self) -> Option<String> {
        None
    }

    /// Monotonic clipboard revision used to detect the clipboard being
    /// replaced while a multi-format capture read is in progress. Returns
    /// `None` on platforms without a sequence counter (checking skipped).
    fn read_clipboard_sequence(&self) -> Option<u32> {
        None
    }

    /// Clears the system clipboard unconditionally. Platforms without a
    /// native clear keep the default error so callers degrade gracefully.
    fn clear_clipboard(&self) -> Result<(), String> {
        Err("clipboard clearing is not supported on this platform".to_owned())
    }

    /// Clears the system clipboard only while its revision still equals
    /// `expected`, so content copied after the caller's decision is never
    /// erased. Returns whether the clipboard was cleared. The default checks
    /// the sequence then calls `clear_clipboard`; Windows overrides it to
    /// perform the check and the clear while holding the clipboard lock.
    fn clear_clipboard_if_sequence(&self, expected: u32) -> Result<bool, String> {
        if self.read_clipboard_sequence() != Some(expected) {
            return Ok(false);
        }
        self.clear_clipboard()?;
        Ok(true)
    }
}

// ---------------------------------------------------------------------------
//  Active platform factory
// ---------------------------------------------------------------------------

/// Returns the platform adapter for the running target. The Linux variant
/// picks the X11 or Wayland backend at runtime because the display server is
/// only known after launch.
pub fn platform() -> &'static dyn PlatformClipboard {
    #[cfg(target_os = "windows")]
    {
        &WindowsPlatform
    }
    #[cfg(target_os = "macos")]
    {
        &MacPlatform
    }
    #[cfg(target_os = "linux")]
    {
        match Platform::detect() {
            Platform::LinuxWayland => &LinuxWaylandPlatform,
            _ => &LinuxX11Platform,
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        unreachable!("unsupported target OS")
    }
}
