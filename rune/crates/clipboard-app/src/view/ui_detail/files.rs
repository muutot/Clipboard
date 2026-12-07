//! File metadata rows and the bounded text-file preview (F20).

use rune::tok::type_;
use rune::{El, ScrollSpec, col, el, row, text};

use super::meta::{format_size, truncate};
use crate::palette::Palette;

/// F20: text-only preview whitelist. Mirrors the released app's
/// `src/lib/components/detail/DetailFilePreview.svelte:19-51` extension set (a leading dot and
/// ASCII case are accepted too). Members here are previewed without any content sniffing, which
/// keeps the legacy path byte-for-byte; non-members can still qualify through `mime_type` or the
/// bounded head sniff in `is_preview_candidate`, but never bypass the binary checks in
/// `preview_text_file`.
/// `tsv` is the one text extension the released set omits but still decodes as text; adding it is
/// additive only. Every other whitelist member is unchanged (zero regression).
const PREVIEW_TEXT_EXTENSIONS: &[&str] = &[
    "c", "cc", "conf", "cpp", "css", "csv", "h", "hpp", "html", "htm", "ini", "java", "js", "json",
    "jsx", "log", "md", "mjs", "py", "rs", "sh", "sql", "svg", "toml", "ts", "tsx", "tsv", "txt",
    "vue", "xml", "yaml", "yml",
];

/// Released MIME gate (`DetailFilePreview.svelte:64-80`): `text/*` plus the five `application/*`
/// text types the released app treats as previewable. Keeping the same set means we do not need a
/// system MIME database or a new dependency.
const PREVIEW_TEXT_MIME_TYPES: &[&str] = &[
    "application/json",
    "application/javascript",
    "application/xml",
    "application/yaml",
    "application/toml",
];

/// UTF-8 BOM, stripped before decoding so it never renders as a phantom first character.
const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// How many leading bytes are sniffed for an unknown extension. Deliberately small: a non-text
/// capture costs one bounded prefix read, never a 512 KiB read, and the full decode gate still
/// applies in `preview_text_file`.
const SNIFF_BYTES: usize = 4 * 1024;

/// F20: hard caps for the preview. `PREVIEW_MAX_BYTES` bounds what is read into memory (one extra
/// byte is read to detect truncation); `PREVIEW_MAX_LINES` bounds what is rendered. A file whose
/// metadata already exceeds the byte cap never has its body decoded: an unknown extension may
/// still cost a 4 KiB head sniff, but the full read is skipped.
///
/// The byte cap now matches the released `FILE_PREVIEW_LIMIT = 512 * 1024`
/// (`src/lib/utils/content/file-preview.ts:1`). The line cap stays at 20: there is no headless
/// evidence in this round for rendering more lines at 520/720 px, and raising it would trade a
/// known-good layout for an unverified one. Reading is triggered by building the detail preview
/// (user opens a file item), not by a per-frame decode; the extra cap keeps the rendered body small.
const PREVIEW_MAX_BYTES: usize = 512 * 1024;
const PREVIEW_MAX_LINES: usize = 20;

/// Extension gate for F20. Case-insensitive and tolerant of a leading `.` because released rows
/// store either shape in `metadata_json.files[].extension`.
pub(super) fn is_previewable_extension(extension: &str) -> bool {
    let extension = extension
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    PREVIEW_TEXT_EXTENSIONS.contains(&extension.as_str())
}

/// MIME gate for F20, mirroring the released app's `isTextFile` check. Case/whitespace tolerant
/// because `mimeType` comes from external `metadata_json` and is not normalised on the wire.
pub(super) fn is_previewable_mime(mime_type: &str) -> bool {
    let mime = mime_type.trim().to_ascii_lowercase();
    mime.starts_with("text/") || PREVIEW_TEXT_MIME_TYPES.contains(&mime.as_str())
}

/// Content sniffing without a MIME database: a UTF-8 BOM or ordinary bytes with no NUL control
/// character and valid UTF-8 is text; NUL (UTF-16/32, executables, images) or invalid UTF-8 is
/// binary. An incomplete multibyte scalar at the very end is accepted — that is a truncation
/// boundary, not binary content. Pure over bytes so it is directly unit-testable.
pub(super) fn looks_like_text(bytes: &[u8]) -> bool {
    let bytes = if bytes.starts_with(UTF8_BOM) {
        &bytes[UTF8_BOM.len()..]
    } else {
        bytes
    };
    if bytes.is_empty() || bytes.contains(&0) {
        return false;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(error) => error.error_len().is_none() && error.valid_up_to() > 0,
    }
}

/// Reads only the leading `SNIFF_BYTES` of `path` to decide whether an unknown extension is text.
/// Any I/O or decode failure is a silent "not a candidate" — never an error surfaced to the user.
pub(super) fn sniff_text_prefix(path: &str) -> bool {
    if path.trim().is_empty() {
        return false;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut limited = std::io::Read::take(file, SNIFF_BYTES as u64);
    let mut bytes = Vec::with_capacity(512);
    if std::io::Read::read_to_end(&mut limited, &mut bytes).is_err() {
        return false;
    }
    looks_like_text(&bytes)
}

/// Single gate used by the preview row: the legacy extension whitelist (zero regression), the
/// captured MIME type, or a text-looking head of the file. Binary content is still rejected by
/// `preview_text_file`, so this gate can never turn a binary capture into a rendered preview.
pub(super) fn is_preview_candidate(entry: &clipboard_core::file_entries::FileEntry) -> bool {
    is_previewable_extension(&entry.extension)
        || is_previewable_mime(&entry.mime_type)
        || sniff_text_prefix(&entry.original_path)
}

/// F20: reads at most `max_lines` lines of a text file, capped at `max_bytes` bytes.
///
/// `None` means "no preview" — missing/unreadable path, empty file, or invalid UTF-8 (binary).
/// Callers degrade to metadata only and never surface an error to the user. The function is pure
/// in its inputs: the same path and caps always yield the same text, which makes the truncation
/// and whitelist behaviour unit-testable without a UI harness. I/O is fully qualified so the
/// import block stays owned by the detail-find work.
pub(super) fn preview_text_file(path: &str, max_bytes: usize, max_lines: usize) -> Option<String> {
    if path.trim().is_empty() || max_bytes == 0 || max_lines == 0 {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut limited = std::io::Read::take(file, max_bytes as u64 + 1);
    let mut bytes = Vec::with_capacity(max_bytes.min(4096));
    std::io::Read::read_to_end(&mut limited, &mut bytes).ok()?;
    if bytes.len() > max_bytes {
        bytes.truncate(max_bytes);
    }
    let bytes = if bytes.starts_with(UTF8_BOM) {
        &bytes[UTF8_BOM.len()..]
    } else {
        &bytes[..]
    };
    // A NUL byte means binary even when every byte happens to be valid UTF-8 (UTF-16/32,
    // executables, images). Never decode it into replacement glyphs.
    if bytes.is_empty() || bytes.contains(&0) {
        return None;
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(error) => {
            // Forgive only an incomplete multibyte sequence at the truncation boundary; real
            // binary data stays a silent "no preview" instead of becoming replacement glyphs.
            if error.error_len().is_some() || error.valid_up_to() == 0 {
                return None;
            }
            let valid = error.valid_up_to();
            std::str::from_utf8(&bytes[..valid])
                .expect("valid UTF-8 prefix")
                .to_owned()
        }
    };
    if text.is_empty() {
        return None;
    }
    let mut preview = String::new();
    let mut shown = 0;
    let mut more = false;
    for line in text.lines() {
        if shown == max_lines {
            more = true;
            break;
        }
        if shown > 0 {
            preview.push('\n');
        }
        preview.push_str(line);
        shown += 1;
    }
    if shown == 0 {
        return None;
    }
    if more {
        preview.push_str("\n…");
    }
    Some(preview)
}

pub(super) fn file_list(
    entries: &[clipboard_core::file_entries::FileEntry],
    palette: Palette,
) -> El {
    if entries.is_empty() {
        return text("No file metadata available")
            .key("m5-files-empty")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .wrap();
    }

    const MAX_FILES: usize = 24;
    let mut children = Vec::with_capacity(entries.len().min(MAX_FILES) + 1);
    for (index, entry) in entries.iter().take(MAX_FILES).enumerate() {
        let size = format_size(entry.size_bytes);
        let trailing = if entry.extension.is_empty() {
            size
        } else {
            format!("{} · {}", entry.extension, size)
        };
        // Keep the existing metadata row byte-for-byte: same key, labels, height and layout.
        children.push(
            row()
                .key(format!("m5-file-{index}"))
                .role("listitem")
                .label(format!("{}, {}", entry.name, trailing))
                .w_full()
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(palette.surface_bg)
                .border(1.0, palette.border_subtle)
                .hover_fill(palette.hover_bg)
                .hover_border(palette.border_color)
                .child(
                    text(truncate(&entry.name, 32))
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(text(trailing).font(type_::LABEL).color(palette.text_muted)),
        );

        // F20: text-file content preview. Gated on the extension whitelist / captured MIME type /
        // text-looking head bytes, the declared size and the path from `metadata_json` only; every
        // failure path is a silent metadata-only row.
        children.push(file_content_preview(entry, index, palette));
    }
    if entries.len() > MAX_FILES {
        children.push(
            text(format!("+{} more", entries.len() - MAX_FILES))
                .key("m5-files-more")
                .font(type_::LABEL)
                .color(palette.text_faint),
        );
    }
    col()
        .key("m5-file-list")
        .role("list")
        .label("Captured files")
        .w_full()
        .min_w(0.0)
        .gap(5.0)
        .children(children)
}

/// F20: renders the bounded text preview under one file row, or an empty `El` when the capture is
/// not previewable. Kept separate so `file_list`'s metadata loop stays readable and its existing
/// keys/layout remain unchanged.
pub(super) fn file_content_preview(
    entry: &clipboard_core::file_entries::FileEntry,
    index: usize,
    palette: Palette,
) -> El {
    let key = format!("m5-file-{index}-preview");
    if !is_preview_candidate(entry) {
        return el().key(format!("{key}-hidden"));
    }
    if entry.size_bytes as usize > PREVIEW_MAX_BYTES {
        return text(format!(
            "Content preview unavailable — file is larger than {} KiB",
            PREVIEW_MAX_BYTES / 1024
        ))
        .key(format!("{key}-too-large"))
        .font(type_::LABEL)
        .color(palette.text_faint)
        .wrap();
    }
    let Some(body) = preview_text_file(&entry.original_path, PREVIEW_MAX_BYTES, PREVIEW_MAX_LINES)
    else {
        return text("Content preview unavailable")
            .key(format!("{key}-unavailable"))
            .font(type_::LABEL)
            .color(palette.text_faint)
            .wrap();
    };
    col()
        .key(key.clone())
        .role("code")
        .label(format!("{} preview", entry.name))
        .w_full()
        .min_w(0.0)
        .max_h(180.0)
        .gap(3.0)
        .px(8.0)
        .py(6.0)
        .radius(6.0)
        .fill(palette.input_bg)
        .border(1.0, palette.border_subtle)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            text(body)
                .key(format!("{key}-body"))
                .font(type_::MONO_CAPTION.mono())
                .color(palette.text_secondary)
                .wrap_anywhere()
                .selectable(true),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_extension_whitelist_matches_the_released_app() {
        for extension in ["txt", "md", "json", "rs", "py", "toml", "yaml", "yml"] {
            assert!(is_previewable_extension(extension), "{extension}");
        }
        // Case and a leading dot are tolerated; binary/executable types stay out.
        assert!(is_previewable_extension(".TXT"));
        assert!(!is_previewable_extension("png"));
        assert!(!is_previewable_extension("exe"));
        assert!(!is_previewable_extension(""));
    }

    #[test]
    fn preview_text_file_reads_and_truncates_lines() {
        let dir = crate::test_support::scratch("f20-preview");
        let path = dir.join("sample.txt");
        std::fs::write(&path, "line 1\nline 2\nline 3\nline 4\n").expect("write fixture");
        let path = path.to_string_lossy().into_owned();

        assert_eq!(
            preview_text_file(&path, 1024, 2),
            Some("line 1\nline 2\n…".into())
        );
        assert_eq!(
            preview_text_file(&path, 1024, 10),
            Some("line 1\nline 2\nline 3\nline 4".into())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_text_file_caps_bytes_at_a_utf8_boundary() {
        let dir = crate::test_support::scratch("f20-preview-bytes");
        let path = dir.join("bytes.txt");
        std::fs::write(&path, "abcdefghij").expect("write fixture");
        let path = path.to_string_lossy().into_owned();

        assert_eq!(preview_text_file(&path, 4, 20), Some("abcd".into()));
        assert_eq!(preview_text_file(&path, 0, 20), None);
        assert_eq!(preview_text_file(&path, 4, 0), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_text_file_degrades_silently_on_bad_inputs() {
        let dir = crate::test_support::scratch("f20-preview-bad");
        let binary = dir.join("binary.txt");
        // Invalid UTF-8 outside a boundary means "binary" — no preview, never replacement glyphs.
        std::fs::write(&binary, [0xff, 0xfe, 0x00, b'a']).expect("write fixture");
        let empty = dir.join("empty.txt");
        std::fs::write(&empty, "").expect("write fixture");
        let missing = dir.join("missing.txt");

        assert_eq!(preview_text_file("", 1024, 20), None);
        assert_eq!(
            preview_text_file(&missing.to_string_lossy(), 1024, 20),
            None
        );
        assert_eq!(preview_text_file(&binary.to_string_lossy(), 1024, 20), None);
        assert_eq!(preview_text_file(&empty.to_string_lossy(), 1024, 20), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_extension_whitelist_keeps_the_released_set_and_adds_tsv() {
        for extension in [
            "txt", "md", "json", "rs", "py", "toml", "yaml", "yml", "log", "conf", "ini", "csv",
            "tsv",
        ] {
            assert!(is_previewable_extension(extension), "{extension}");
        }
        assert!(is_previewable_extension(".TXT"));
        assert!(!is_previewable_extension("png"));
        assert!(!is_previewable_extension("exe"));
        assert!(!is_previewable_extension(""));
    }

    #[test]
    fn preview_mime_gate_matches_the_released_app() {
        for mime in [
            "text/plain",
            "TEXT/MARKDOWN",
            " text/csv ",
            "application/json",
            "application/javascript",
            "application/xml",
            "application/yaml",
            "application/toml",
        ] {
            assert!(is_previewable_mime(mime), "{mime}");
        }
        for mime in [
            "",
            "image/png",
            "application/octet-stream",
            "application/pdf",
            "application/x-yaml",
        ] {
            assert!(!is_previewable_mime(mime), "{mime}");
        }
    }

    #[test]
    fn content_sniff_distinguishes_text_from_binary() {
        assert!(looks_like_text(b"plain text\nsecond line"));
        assert!(looks_like_text(&[
            0xEF, 0xBB, 0xBF, b'h', b'e', b'l', b'l', b'o'
        ]));
        // A BOM-only file has no content; a scalar cut at the sniff boundary is still text.
        assert!(!looks_like_text(UTF8_BOM));
        assert!(!looks_like_text(b""));
        assert!(looks_like_text(&[b'a', 0xC3]));
        // NUL or invalid UTF-8 means binary, even for a whitelisted extension.
        assert!(!looks_like_text(&[b'a', 0x00, b'b']));
        assert!(!looks_like_text(&[0xff, 0xfe, 0x00, b'a']));
        assert!(!looks_like_text(&[0xff, 0xfe, 0x41, 0x00]));
        assert!(!looks_like_text(&[0xff]));
    }

    #[test]
    fn sniff_text_prefix_is_bounded_and_silent_on_failures() {
        let dir = crate::test_support::scratch("f20-preview-sniff");
        let text_head = dir.join("head.dat");
        let mut payload = vec![b'a'; SNIFF_BYTES];
        payload.extend_from_slice(&[0x00, 0xff]); // binary after the sniff window
        std::fs::write(&text_head, &payload).expect("write fixture");
        assert!(sniff_text_prefix(&text_head.to_string_lossy()));

        let binary_head = dir.join("binary.dat");
        std::fs::write(&binary_head, [0xff, 0xfe, 0x00, b'a']).expect("write fixture");
        assert!(!sniff_text_prefix(&binary_head.to_string_lossy()));
        assert!(!sniff_text_prefix(""));
        assert!(!sniff_text_prefix(
            &dir.join("missing.dat").to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_candidate_uses_extension_mime_or_content_sniff() {
        let dir = crate::test_support::scratch("f20-preview-candidate");
        let text = dir.join("payload.dat");
        std::fs::write(&text, "header=1\nvalue=2").expect("write fixture");
        let binary = dir.join("payload.bin");
        std::fs::write(&binary, [0x00, 0x01, 0x02, 0xff]).expect("write fixture");

        let make = |path: &std::path::Path, extension: &str, mime: &str| {
            clipboard_core::file_entries::FileEntry {
                name: "payload".into(),
                extension: extension.into(),
                mime_type: mime.into(),
                size_bytes: 16,
                storage_path: String::new(),
                original_path: path.to_string_lossy().into_owned(),
                content_hash: String::new(),
                copied: false,
            }
        };

        assert!(is_preview_candidate(&make(&text, "txt", ""))); // whitelist path, no I/O needed
        assert!(is_preview_candidate(&make(
            &dir.join("missing.txt"),
            "txt",
            ""
        ))); // zero regression: whitelist does not require a live path
        assert!(is_preview_candidate(&make(&text, "dat", "text/plain"))); // MIME path
        assert!(is_preview_candidate(&make(&text, "dat", ""))); // sniff fallback
        assert!(!is_preview_candidate(&make(&binary, "bin", "")));
        assert!(!is_preview_candidate(&make(&binary, "bin", "image/png")));
        assert!(!is_preview_candidate(&make(
            &dir.join("missing.dat"),
            "dat",
            ""
        )));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_text_file_strips_bom_and_rejects_nul() {
        let dir = crate::test_support::scratch("f20-preview-bom");
        let bom = dir.join("bom.txt");
        std::fs::write(&bom, [0xEF, 0xBB, 0xBF, b'h', b'e', b'l', b'l', b'o'])
            .expect("write fixture");
        assert_eq!(
            preview_text_file(&bom.to_string_lossy(), 1024, 20),
            Some("hello".into())
        );
        let nul = dir.join("nul.txt");
        std::fs::write(&nul, [b'a', 0x00, b'b']).expect("write fixture");
        assert_eq!(preview_text_file(&nul.to_string_lossy(), 1024, 20), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_caps_match_the_released_512_kib_limit() {
        assert_eq!(PREVIEW_MAX_BYTES, 512 * 1024);
        assert_eq!(PREVIEW_MAX_LINES, 20);
        let dir = crate::test_support::scratch("f20-preview-cap");
        let path = dir.join("large.txt");
        std::fs::write(&path, vec![b'x'; PREVIEW_MAX_BYTES + 128]).expect("write fixture");
        let preview = preview_text_file(
            &path.to_string_lossy(),
            PREVIEW_MAX_BYTES,
            PREVIEW_MAX_LINES,
        )
        .expect("preview");
        assert_eq!(preview.len(), PREVIEW_MAX_BYTES);
        assert!(!preview.contains('…'));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_line_cap_stays_at_twenty() {
        let dir = crate::test_support::scratch("f20-preview-lines");
        let path = dir.join("lines.txt");
        let body = (1..=25)
            .map(|number| format!("line {number}"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, body).expect("write fixture");
        let preview = preview_text_file(
            &path.to_string_lossy(),
            PREVIEW_MAX_BYTES,
            PREVIEW_MAX_LINES,
        )
        .expect("preview");
        assert!(preview.ends_with("\n…"));
        assert_eq!(preview.lines().count(), PREVIEW_MAX_LINES + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
