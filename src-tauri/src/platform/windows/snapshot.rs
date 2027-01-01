//! Single-lock multi-format clipboard reads for Windows.
//!
//! Opening the clipboard once for every format prevents a fast second copy
//! from replacing individual formats between separate opens. Only raw copies
//! happen while the lock is held; HTML/RTF decoding and image PNG encoding
//! run after `CloseClipboard` so large payloads do not keep the system
//! clipboard locked.

use super::*;

#[cfg(target_os = "windows")]
struct RawClipboardContents {
    text: Option<String>,
    html_raw: Option<Vec<u8>>,
    rtf_raw: Option<Vec<u8>>,
    image_dib: Option<Vec<u8>>,
    files: Vec<String>,
}

#[cfg(target_os = "windows")]
fn read_raw_clipboard_contents() -> Option<RawClipboardContents> {
    if !open_clipboard_with_retry() {
        return None;
    }
    let _guard = ClipboardGuard;
    Some(unsafe {
        RawClipboardContents {
            text: super::read_text::read_clipboard_text_locked(),
            html_raw: super::html::read_cf_html_raw_locked(),
            rtf_raw: super::rtf::read_clipboard_rtf_bytes_locked(),
            image_dib: super::bitmap::read_clipboard_image_dib_locked(),
            files: super::files::read_clipboard_file_paths_locked(),
        }
    })
}

#[cfg(target_os = "windows")]
pub(super) fn read_clipboard_contents() -> crate::platform::clipboard_snapshot::ClipboardContents {
    let Some(raw) = read_raw_clipboard_contents() else {
        return crate::platform::clipboard_snapshot::ClipboardContents {
            read_failed: true,
            ..Default::default()
        };
    };

    let html = raw.html_raw.as_deref().and_then(super::html::parse_cf_html);
    let source_url = raw
        .html_raw
        .as_deref()
        .and_then(super::html::parse_cf_html_source_url);
    let rtf = raw
        .rtf_raw
        .as_deref()
        .and_then(super::rtf::decode_rtf_bytes);
    let image = raw
        .image_dib
        .and_then(|dib| super::bitmap::dib_to_png(&dib))
        .map(|(png, width, height)| (crate::platform::ClipboardImageData::Png(png), width, height));

    crate::platform::clipboard_snapshot::ClipboardContents {
        text: raw.text,
        html,
        rtf,
        image,
        files: raw.files,
        source_url,
        read_failed: false,
    }
}
