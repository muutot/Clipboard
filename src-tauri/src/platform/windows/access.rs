//! Open/close plumbing, self-trigger format registration and
//! global-memory allocation helpers shared by the read/write paths.

use super::*;

#[cfg(target_os = "windows")]
pub(super) fn clipboard_format_available(format: u32) -> bool {
    unsafe extern "system" {
        fn IsClipboardFormatAvailable(format: u32) -> i32;
    }
    unsafe { IsClipboardFormatAvailable(format) != 0 }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn clipboard_format_available(_format: u32) -> bool {
    false
}

pub(super) fn has_self_trigger_format() -> bool {
    if let Some(format) = self_trigger_format_id() {
        return clipboard_format_available(format);
    }
    false
}

#[cfg(target_os = "windows")]
pub(super) fn self_trigger_format_id() -> Option<u32> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::OnceLock;

    unsafe extern "system" {
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }

    static FORMAT_ID: OnceLock<Option<u32>> = OnceLock::new();
    *FORMAT_ID.get_or_init(|| {
        let name = OsStr::new(SELF_TRIGGER_FORMAT_NAME)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let format = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
        (format != 0).then_some(format)
    })
}

#[cfg(not(target_os = "windows"))]
pub(super) fn self_trigger_format_id() -> Option<u32> {
    None
}

/// Copies a global-memory clipboard format while the clipboard is already
/// open. Callers must hold the clipboard lock; this never opens or closes it.
#[cfg(target_os = "windows")]
pub(super) unsafe fn read_global_clipboard_bytes_locked(
    format: u32,
    max_bytes: usize,
) -> Option<Vec<u8>> {
    if !clipboard_format_available(format) {
        return None;
    }
    unsafe {
        let handle = GetClipboardData(format);
        if handle == 0 {
            return None;
        }
        let size = GlobalSize(handle);
        if !native_payload_size_allowed(size, max_bytes) {
            return None;
        }
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
        GlobalUnlock(handle);
        Some(bytes)
    }
}

/// Reads the self-trigger marker while the clipboard is already open.
#[cfg(target_os = "windows")]
pub(super) unsafe fn read_self_trigger_marker_locked() -> Option<Vec<u8>> {
    let format = self_trigger_format_id()?;
    unsafe { read_global_clipboard_bytes_locked(format, MAX_SELF_TRIGGER_BYTES) }
}

/// Reads the self-trigger marker and plain text in one clipboard open so the
/// monitor's own-write check does not race a second open or read a different
/// clipboard generation for the text.
#[cfg(target_os = "windows")]
pub(super) fn read_self_trigger_marker_and_text() -> Option<(Vec<u8>, Option<String>)> {
    let format = self_trigger_format_id()?;
    if !clipboard_format_available(format) {
        return None;
    }
    // The marker decides whether a clipboard change is the application's own
    // write. Opening the clipboard with a single attempt turned a clipboard
    // that another application holds for a moment into a false negative, so
    // the application's own copy was captured as a new history entry. Every
    // other reader in this module already uses the retrying open.
    if !open_clipboard_with_retry() {
        return None;
    }
    let _guard = ClipboardGuard;
    unsafe {
        let marker = read_self_trigger_marker_locked()?;
        let text = super::read_text::read_clipboard_text_locked();
        Some((marker, text))
    }
}

#[cfg(target_os = "windows")]
pub(super) fn read_self_trigger_marker() -> Option<Vec<u8>> {
    let format = self_trigger_format_id()?;
    if !clipboard_format_available(format) {
        return None;
    }
    if !open_clipboard_with_retry() {
        return None;
    }
    let _guard = ClipboardGuard;
    unsafe { read_self_trigger_marker_locked() }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn read_self_trigger_marker() -> Option<Vec<u8>> {
    None
}

// Owns nothing itself; `SetClipboardData` transfers ownership of successful
// allocations to the system and the guard only closes the clipboard so the
// next `EmptyClipboard` releases them.
#[cfg(target_os = "windows")]
#[link(name = "User32")]
unsafe extern "system" {
    pub(super) fn OpenClipboard(window: isize) -> i32;
    pub(super) fn CloseClipboard() -> i32;
    pub(super) fn EmptyClipboard() -> i32;
    pub(super) fn GetClipboardData(format: u32) -> isize;
    pub(super) fn SetClipboardData(format: u32, memory: isize) -> isize;
}

#[cfg(target_os = "windows")]
#[link(name = "Kernel32")]
unsafe extern "system" {
    pub(super) fn GlobalAlloc(flags: u32, bytes: usize) -> isize;
    pub(super) fn GlobalFree(memory: isize) -> isize;
    pub(super) fn GlobalLock(memory: isize) -> *const u8;
    pub(super) fn GlobalSize(handle: isize) -> usize;
    pub(super) fn GlobalUnlock(memory: isize) -> i32;
}

#[cfg(target_os = "windows")]
pub(super) struct ClipboardGuard;

#[cfg(target_os = "windows")]
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

/// Opens the clipboard with a bounded retry. Other applications can hold the
/// clipboard open for short windows (MSDN explicitly recommends retrying):
/// a single failed `OpenClipboard` would permanently miss that content on
/// the capture path and fail pastes spuriously.
#[cfg(target_os = "windows")]
pub(super) fn open_clipboard_with_retry() -> bool {
    open_clipboard_with_retry_using(|_| unsafe { OpenClipboard(0) != 0 })
}

/// The retry loop, separated from the Win32 call so the attempt behavior can
/// be covered without touching the user's clipboard.
#[cfg(target_os = "windows")]
pub(super) fn open_clipboard_with_retry_using(mut attempt: impl FnMut(u32) -> bool) -> bool {
    const ATTEMPTS: u32 = 20;
    for index in 0..ATTEMPTS {
        if attempt(index) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

#[cfg(target_os = "windows")]
pub(super) fn allocate_global_bytes(bytes: &[u8]) -> Result<isize, String> {
    const GMEM_MOVEABLE: u32 = 0x0002;
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
    if memory == 0 {
        return Err("failed to allocate clipboard memory".to_owned());
    }
    let target = unsafe { GlobalLock(memory) }.cast_mut();
    if target.is_null() {
        unsafe { GlobalFree(memory) };
        return Err("failed to lock clipboard memory".to_owned());
    }
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len()) };
    unsafe { GlobalUnlock(memory) };
    Ok(memory)
}
