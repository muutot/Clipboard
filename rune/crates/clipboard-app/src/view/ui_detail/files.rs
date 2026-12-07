//! File metadata rows and the bounded text-file preview (F20).

use rune::tok::type_;
use rune::{El, ScrollSpec, col, el, row, text};

use super::meta::{format_size, truncate};
use crate::palette::Palette;

/// F20: text-only preview whitelist. Mirrors the released app's
/// `src/lib/components/detail/DetailFilePreview.svelte:19-51` extension set (a leading dot and
/// ASCII case are accepted too). Only these extensions are ever read from `originalPath`;
/// everything else stays metadata-only, so a binary capture can never be decoded into the pane.
const PREVIEW_TEXT_EXTENSIONS: &[&str] = &[
    "c", "cc", "conf", "cpp", "css", "csv", "h", "hpp", "html", "htm", "ini", "java", "js", "json",
    "jsx", "log", "md", "mjs", "py", "rs", "sh", "sql", "svg", "toml", "ts", "tsx", "txt", "vue",
    "xml", "yaml", "yml",
];

/// F20: hard caps for the preview. `PREVIEW_MAX_BYTES` bounds what is read into memory (one extra
/// byte is read to detect truncation); `PREVIEW_MAX_LINES` bounds what is rendered. A file whose
/// metadata already exceeds the byte cap is skipped without being opened at all.
const PREVIEW_MAX_BYTES: usize = 64 * 1024;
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
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            let utf8 = error.utf8_error();
            // Forgive only an incomplete multibyte sequence at the truncation boundary; real
            // binary data stays a silent "no preview" instead of becoming replacement glyphs.
            if utf8.error_len().is_some() || utf8.valid_up_to() == 0 {
                return None;
            }
            let valid = utf8.valid_up_to();
            String::from_utf8(error.into_bytes()[..valid].to_vec()).ok()?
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

        // F20: text-file content preview. Gated on the extension whitelist, the declared size and
        // the path from `metadata_json` only; every failure path is a silent metadata-only row.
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
    if !is_previewable_extension(&entry.extension) {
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
}
