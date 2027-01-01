//! "Rich Text Format" reads.

use super::*;
/// The registered clipboard format name used by rich-text-capable apps
/// (Word, Outlook, browsers) to expose the RTF payload of a rich-text copy.
const CF_RTF_REGISTERED_NAME: &str = "Rich Text Format";

#[cfg(target_os = "windows")]
pub(super) fn rtf_format_id() -> Option<u32> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::OnceLock;

    unsafe extern "system" {
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }

    static FORMAT_ID: OnceLock<Option<u32>> = OnceLock::new();
    *FORMAT_ID.get_or_init(|| {
        let name = OsStr::new(CF_RTF_REGISTERED_NAME)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let format = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
        (format != 0).then_some(format)
    })
}

/// Reads raw RTF payload bytes while the clipboard is already open.
#[cfg(target_os = "windows")]
pub(super) unsafe fn read_clipboard_rtf_bytes_locked() -> Option<Vec<u8>> {
    let format = rtf_format_id()?;
    unsafe { read_global_clipboard_bytes_locked(format, MAX_NATIVE_TEXT_BYTES) }
}

/// Decodes raw RTF bytes lossily and trims surrounding whitespace. RTF is an
/// ASCII superset (`{\rtf1 ...}`), so it does not need CF_HTML's header parsing.
pub(super) fn decode_rtf_bytes(data: &[u8]) -> Option<String> {
    let rtf = String::from_utf8_lossy(data);
    let trimmed = rtf.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Reads the RTF payload of a rich-text clipboard copy, if present.
#[cfg(target_os = "windows")]
pub fn read_clipboard_rtf() -> Option<String> {
    let format = rtf_format_id()?;
    if !clipboard_format_available(format) {
        return None;
    }
    if !open_clipboard_with_retry() {
        return None;
    }
    let _guard = ClipboardGuard;
    let data = unsafe { read_clipboard_rtf_bytes_locked() }?;
    decode_rtf_bytes(&data)
}

#[cfg(not(target_os = "windows"))]
pub fn read_clipboard_rtf() -> Option<String> {
    None
}
