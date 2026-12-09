//! Writable-store mutations: capture, delete/restore, favorites and batch actions.
//!
//! Every write goes through `ensure_writable` (ADR-06): the released database
//! is opened read-only and is never written.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use clipboard_core::auto_tag::{MatchKind, TagRule, apply_rules_for};
use clipboard_core::capture_gate::{self, CapturePolicy, CaptureVerdict, SensitiveMatchMode};
use clipboard_core::history::HistoryReader;
use clipboard_core::history_write::WriteStore;
use clipboard_core::ignored_apps::is_ignored;

use crate::State;
use crate::app::setup::now_ms;

/// F25 fallback rule set. Used only when the user has saved no auto-tag rules: the ordered user
/// rules from `State::load_auto_tag_rules` take priority for both new captures and the Retag
/// action. Keeping this set as the empty-list fallback preserves the original preview demo
/// behaviour and its unit tests; the demo rules carry no source/type conditions (wildcards).
///
/// The first rule is a `Regex` demo (`TODO|FIXME`) that reproduces the release's
/// `regex_lite::Regex::new` matching case-sensitively; an invalid pattern is skipped fail-closed
/// by the core engine. The second stays `Contains` as a literal example, proving regex and literal
/// rules coexist in one ordered set. `Contains`/`Prefix` keep their original case-insensitive
/// literal semantics — zero regression for existing callers. A `Prefix` demo would never fire on
/// the preview's generated `"Rune preview capture ..."` text.
fn demo_auto_tag_rules() -> Vec<TagRule> {
    vec![
        TagRule::new("TODO|FIXME", "task", MatchKind::Regex),
        TagRule::new("https://", "link", MatchKind::Contains),
    ]
}

/// The rules actually applied to preview text: the user's persisted rules when present, the
/// demo set only when none were saved. Shared by `run_capture_with_source` and
/// `State::retag_existing_history` so the two paths cannot drift.
pub(crate) fn effective_auto_tag_rules(state: &State) -> Vec<TagRule> {
    let rules = state.load_auto_tag_rules();
    if rules.is_empty() {
        demo_auto_tag_rules()
    } else {
        rules
    }
}

/// Applies `rules` to `text` and attaches each tag to `id`. `add_tag` is `INSERT OR IGNORE`,
/// so a repeated capture of the same id never duplicates an association. Kept as a shared helper
/// so the production path and the F25 unit tests exercise the exact same code.
fn auto_tag_capture(
    store: &WriteStore,
    id: &str,
    text: &str,
    source_app: &str,
    content_kind: &str,
    rules: &[TagRule],
) -> Result<Vec<String>, String> {
    let tags = apply_rules_for(text, Some(source_app), Some(content_kind), rules);
    for tag in &tags {
        store.add_tag(id, tag).map_err(|error| error.to_string())?;
    }
    Ok(tags)
}

/// Deterministic demo sample text keyed by `source`, so each capture button demonstrates one
/// rule and no process-global counter is needed. "Notepad" yields a `TODO` note (`task` tag),
/// "Browser" yields a URL (`link` tag), and any other source is neutral. Adding a `State` field
/// would touch `main.rs`, which is out of scope for this preview wiring.
fn demo_capture_text(source: &str) -> String {
    let suffix = match source {
        "Notepad" => "TODO: review the preview rules",
        "Browser" => "https://example.com/rune-preview",
        _ => "plain preview text, nothing to flag",
    };
    format!("Rune preview capture {suffix} {}", now_ms())
}

/// Mirrors the released inventory keys (`settings-inventory.json:801,878,902`). The preview has no
/// policy-configuration UI yet, but the shared settings store accepts these keys, so values typed
/// into the Tauri build's settings file (or any future Rune panel) are honored on the next capture.
const MAX_TEXT_BYTES_KEY: &str = "general.max-text-capture-size";
const PAUSE_KEY: &str = "recording.pause";
const SENSITIVE_PATTERNS_KEY: &str = "capture.sensitive-patterns";

/// Reads one optional rich clipboard format via Rune's public direct API. A missing format, a
/// worker timeout, or invalid UTF-8 all degrade to `None` without affecting the plain-text capture.
fn read_rich_payload(mime: &str) -> Option<String> {
    decode_rich_payload(rune::clipboard::clipboard_read_format(mime))
}

/// Pure tail of [`read_rich_payload`], kept separate so the graceful-degradation rules can be
/// unit-tested without touching the real OS clipboard.
fn decode_rich_payload(bytes: Option<Vec<u8>>) -> Option<String> {
    let bytes = bytes?;
    let text = String::from_utf8(bytes).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

/// Per-format ceiling of Rune's clipboard read service (`offer.rs:14`, 32 MiB). Mirrored here so
/// an oversized image is rejected *before* anything is written, with the same number the core
/// store enforces defensively.
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const PNG_MIME: &str = "image/png";

/// Pure verdict for one injected `image/png` read. Kept separate from the OS call so the empty /
/// oversized degradation rules can be unit-tested headlessly. A malformed PNG is deliberately
/// *not* validated here: the read API already returns PNG bytes, and the image decoder reports a
/// bad payload as a preview error rather than rejecting an otherwise valid capture.
enum ImagePayload {
    Ready(Vec<u8>),
    Absent(&'static str),
}

fn classify_image_payload(bytes: Option<Vec<u8>>) -> ImagePayload {
    match bytes {
        None => ImagePayload::Absent("clipboard image capture: no PNG on clipboard"),
        Some(bytes) if bytes.is_empty() => {
            ImagePayload::Absent("clipboard image capture: empty PNG payload")
        }
        Some(bytes) if bytes.len() > MAX_IMAGE_BYTES => {
            ImagePayload::Absent("clipboard image capture: PNG payload exceeds 32 MiB limit")
        }
        Some(bytes) => ImagePayload::Ready(bytes),
    }
}

// ---------------------------------------------------------------------------
// F01 file payload: uri-list parsing + safe copy + files[] serialization.
//
// All helpers here are pure or filesystem-only; the OS clipboard stays behind
// the `capture_files_from_clipboard` seam at the bottom of this section so the
// rules can be unit-tested headlessly. The core `capture_files` write API
// receives only strings: every path below is derived from the preview root
// (ADR-06), and no released-database path can ever reach it.
// ---------------------------------------------------------------------------

const URI_LIST_MIME: &str = "text/uri-list";
/// Reject a whole batch above this count instead of copying an unbounded number of files
/// (release parity: one drop of hundreds of files must not exhaust preview resources).
const MAX_FILE_ENTRIES: usize = 256;
/// Default ceiling from `rune/assets/settings-inventory.json:840-849` (100 MiB). A larger source
/// is rejected outright rather than copied as an "external reference": unlike the release, this
/// preview has no UI contract for an uncopied path, so fail closed with zero writes.
const MAX_FILE_COPY_BYTES: u64 = 100 * 1024 * 1024;
const MAX_FILE_COPY_BYTES_CAP: u64 = 2 * 1024 * 1024 * 1024;
const MAX_FILE_COPY_BYTES_KEY: &str = "storage.max-file-copy-size";

/// One copied file, in the exact camelCase shape `clipboard_core::file_entries` reads back.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CopiedFile {
    name: String,
    extension: String,
    mime_type: String,
    size_bytes: u64,
    storage_path: String,
    original_path: String,
    content_hash: String,
    copied: bool,
}

/// Parses an RFC 2483 `text/uri-list` into local paths. Mirrors Rune's
/// `clipboard/uri_list.rs:35-76` (`parse` + `file_path`, `pub(crate)` upstream so it cannot be
/// called from an app crate): trailing NULs, comment/blank lines, non-`file://` schemes, foreign
/// hosts, malformed percent escapes, query/fragment suffixes and NUL-containing paths are all
/// skipped rather than inventing a wrong path. The Windows drive-path branch mirrors the
/// upstream `bytes_to_path`: `file:///C:/x` becomes `C:/x`.
fn parse_uri_list(bytes: &[u8]) -> Vec<PathBuf> {
    let mut bytes = bytes;
    while bytes.last() == Some(&0) {
        bytes = &bytes[..bytes.len() - 1];
    }
    let mut paths = Vec::new();
    for raw_line in bytes.split(|&byte| byte == b'\n') {
        let line = raw_line
            .strip_suffix(b"\r")
            .unwrap_or(raw_line)
            .trim_ascii();
        if line.is_empty() || line[0] == b'#' {
            continue;
        }
        if let Some(path) = file_uri_path(line) {
            paths.push(path);
        }
    }
    paths
}

fn file_uri_path(uri: &[u8]) -> Option<PathBuf> {
    if uri.len() < 8 || !uri[..7].eq_ignore_ascii_case(b"file://") {
        return None;
    }
    let rest = &uri[7..];
    let slash = rest.iter().position(|&byte| byte == b'/')?;
    let host = &rest[..slash];
    if !host.is_empty() && !host.eq_ignore_ascii_case(b"localhost") {
        return None;
    }
    let path = &rest[slash..];
    let end = path
        .iter()
        .position(|&byte| byte == b'?' || byte == b'#')
        .unwrap_or(path.len());
    let decoded = percent_decode(&path[..end])?;
    if decoded.is_empty() || decoded[0] != b'/' || decoded.contains(&0) {
        return None;
    }
    bytes_to_local_path(decoded)
}

fn percent_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%' {
            let hi = hex_val(*input.get(i + 1)?)?;
            let lo = hex_val(*input.get(i + 2)?)?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    Some(out)
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(windows)]
fn bytes_to_local_path(bytes: Vec<u8>) -> Option<PathBuf> {
    let mut text = String::from_utf8(bytes).ok()?;
    let raw = text.as_bytes();
    if raw.first() == Some(&b'/')
        && raw.get(1).is_some_and(u8::is_ascii_alphabetic)
        && raw.get(2) == Some(&b':')
        && matches!(raw.get(3), None | Some(b'/'))
    {
        text.remove(0);
    }
    Some(PathBuf::from(text))
}

#[cfg(not(windows))]
fn bytes_to_local_path(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt as _;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

/// Incremental SHA-256, lowercase hex. The app crate has no `sha2` dependency and this task may
/// only touch `write.rs`, so a compact std-only implementation keeps the content-addressed name
/// stable without expanding the dependency surface. `update` consumes bounded copy chunks and
/// `finish` applies the length/padding block, so a large file is never buffered in memory.
/// Known vectors are pinned in the UT below.
struct Sha256 {
    state: [u32; 8],
    buffer: Vec<u8>,
    length: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: Vec::with_capacity(64),
            length: 0,
        }
    }

    fn update(&mut self, mut input: &[u8]) {
        self.length = self.length.wrapping_add(input.len() as u64);
        while !input.is_empty() {
            let room = 64 - self.buffer.len();
            let take = room.min(input.len());
            self.buffer.extend_from_slice(&input[..take]);
            input = &input[take..];
            if self.buffer.len() == 64 {
                let block: [u8; 64] = self.buffer[..].try_into().expect("64-byte block");
                self.compress(&block);
                self.buffer.clear();
            }
        }
    }

    fn finish(mut self) -> String {
        let bit_length = self.length.wrapping_mul(8);
        self.buffer.push(0x80);
        while self.buffer.len() % 64 != 56 {
            self.buffer.push(0);
        }
        self.buffer.extend_from_slice(&bit_length.to_be_bytes());
        let blocks = std::mem::take(&mut self.buffer);
        for block in blocks.as_chunks::<64>().0 {
            self.compress(block);
        }
        let mut hex = String::with_capacity(64);
        for word in self.state {
            hex.push_str(&format!("{word:08x}"));
        }
        hex
    }

    fn compress(&mut self, chunk: &[u8; 64]) {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut words = [0u32; 64];
        for (i, word) in words[..16].iter_mut().enumerate() {
            *word = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = words[i - 15].rotate_right(7)
                ^ words[i - 15].rotate_right(18)
                ^ (words[i - 15] >> 3);
            let s1 = words[i - 2].rotate_right(17)
                ^ words[i - 2].rotate_right(19)
                ^ (words[i - 2] >> 10);
            words[i] = words[i - 16]
                .wrapping_add(s0)
                .wrapping_add(words[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
            self.state[0],
            self.state[1],
            self.state[2],
            self.state[3],
            self.state[4],
            self.state[5],
            self.state[6],
            self.state[7],
        );
        for i in 0..64 {
            let big_sigma1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(big_sigma1)
                .wrapping_add(choose)
                .wrapping_add(K[i])
                .wrapping_add(words[i]);
            let big_sigma0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = big_sigma0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

#[cfg(test)]
fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finish()
}

/// Sanitized, lowercased extension (`txt`, `png`, …); empty when absent. Only ASCII alphanumerics
/// survive, so the value can never turn `<hash>.<ext>` into a path component escape.
fn safe_extension(path: &Path) -> String {
    let raw = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    raw.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .take(16)
        .collect()
}

fn mime_for_extension(extension: &str) -> &'static str {
    match extension {
        "txt" | "md" | "log" | "csv" => "text/plain",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// Copies one regular file into `<root>/resources/<sha256>.<ext>` with a temp+rename commit and
/// returns its `files[]` entry. Fail-closed in this order: symlink → non-regular file → oversized
/// source (checked **before** any bytes are staged) → cap exceeded mid-copy → non-regular target.
/// The hash is computed over the exact staged bytes, so the content-addressed name always
/// describes what landed on disk. A pre-existing target is reused byte-for-byte (idempotent).
fn copy_file_into(root: &Path, src: &Path, cap: u64) -> Result<CopiedFile, String> {
    use std::io::{Read, Write};

    let metadata = std::fs::symlink_metadata(src)
        .map_err(|error| format!("cannot inspect {}: {error}", src.display()))?;
    if metadata.file_type().is_symlink() {
        return Err(format!("refusing symlink source: {}", src.display()));
    }
    if !metadata.file_type().is_file() {
        return Err(format!("not a regular file: {}", src.display()));
    }
    if metadata.len() > cap {
        return Err(format!(
            "file exceeds the copy limit ({} > {cap} bytes)",
            metadata.len()
        ));
    }
    if root.as_os_str().is_empty() {
        return Err("empty preview root".to_owned());
    }
    let original_path = src.to_string_lossy().into_owned();
    let name = src
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "unnamed".to_owned());
    let extension = safe_extension(src);
    let mime_type = mime_for_extension(&extension).to_owned();

    // Stage bytes and hash the same pass. A source that grows past the cap mid-read is rejected
    // before rename, so a size race cannot fill the disk.
    let mut source = std::fs::File::open(src)
        .map_err(|error| format!("cannot open {}: {error}", src.display()))?;
    let resources = root.join("resources");
    std::fs::create_dir_all(&resources)
        .map_err(|error| format!("cannot create {}: {error}", resources.display()))?;
    let staging = resources.join(format!(
        ".staging-{}-{}.tmp",
        std::process::id(),
        STAGING_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let (size_bytes, content_hash) = {
        let result = (|| -> Result<(u64, String), String> {
            let mut target = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&staging)
                .map_err(|error| format!("cannot stage {}: {error}", staging.display()))?;
            let mut buffer = [0u8; 64 * 1024];
            let mut hasher = Sha256::new();
            let mut total = 0u64;
            loop {
                let read = source
                    .read(&mut buffer)
                    .map_err(|error| format!("cannot read {}: {error}", src.display()))?;
                if read == 0 {
                    break;
                }
                total = total
                    .checked_add(read as u64)
                    .ok_or_else(|| "file size overflow".to_owned())?;
                if total > cap {
                    return Err(format!(
                        "file exceeds the copy limit ({total} > {cap} bytes)"
                    ));
                }
                hasher.update(&buffer[..read]);
                target
                    .write_all(&buffer[..read])
                    .map_err(|error| format!("cannot stage {}: {error}", staging.display()))?;
            }
            target
                .sync_all()
                .map_err(|error| format!("cannot sync {}: {error}", staging.display()))?;
            Ok((total, hasher.finish()))
        })();
        match result {
            Ok(value) => value,
            Err(error) => {
                let _ = std::fs::remove_file(&staging);
                return Err(error);
            }
        }
    };

    let filename = if extension.is_empty() {
        content_hash.to_string()
    } else {
        format!("{content_hash}.{extension}")
    };
    let target = resources.join(filename);
    match std::fs::symlink_metadata(&target) {
        Ok(existing) if existing.file_type().is_symlink() => {
            let _ = std::fs::remove_file(&staging);
            return Err(format!("refusing symlink target: {}", target.display()));
        }
        Ok(_) => {
            // Content-addressed: a present target already holds these bytes.
            let _ = std::fs::remove_file(&staging);
        }
        Err(_) => {
            if let Err(error) = std::fs::rename(&staging, &target) {
                let _ = std::fs::remove_file(&staging);
                return Err(format!("cannot commit {}: {error}", target.display()));
            }
        }
    }
    Ok(CopiedFile {
        name,
        extension,
        mime_type,
        size_bytes,
        storage_path: target.to_string_lossy().into_owned(),
        original_path,
        content_hash,
        copied: true,
    })
}

static STAGING_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Builds the camelCase `metadata_json` blob the read side (`parse_file_entries`) already
/// accepts; no reader change is needed. `resourcePath` mirrors the release's first storage path.
fn build_files_json(files: &[CopiedFile]) -> String {
    let entries: Vec<serde_json::Value> = files
        .iter()
        .map(|file| {
            serde_json::json!({
                "name": file.name,
                "extension": file.extension,
                "mimeType": file.mime_type,
                "sizeBytes": file.size_bytes,
                "storagePath": file.storage_path,
                "originalPath": file.original_path,
                "contentHash": file.content_hash,
                "copied": file.copied,
            })
        })
        .collect();
    let total: u64 = files.iter().map(|file| file.size_bytes).sum();
    serde_json::json!({
        "schemaVersion": 1,
        "sizeBytes": total,
        "resourcePath": files.first().map(|file| file.storage_path.as_str()).unwrap_or(""),
        "files": entries,
    })
    .to_string()
}

impl State {
    /// Switches between the released read-only view (M1) and the preview's own writable store
    /// (M2). ADR-06 forbids writing the released database, so writes are only possible here.
    pub(crate) fn toggle_preview(&mut self) -> Result<(), String> {
        if self.preview_root_collapsed() {
            return Err(
                "preview data root collapses into the released data root; refusing writes (ADR-06)"
                    .into(),
            );
        }
        if self.store.is_none() {
            return Err("preview store unavailable".into());
        }
        self.use_preview = !self.use_preview;
        self.clear_selection_cascade();
        self.last_action = Some(if self.use_preview {
            "preview database (writable)".into()
        } else {
            "released database (read-only)".into()
        });
        self.refresh();
        Ok(())
    }

    /// ADR-06: whether an override collapsed the preview root onto the released root. `State::new`
    /// leaves `store = None` exactly when `paths.writable_ok()` is false, so a missing store plus
    /// identical preview/released database paths is the observable signal of a collapsed root.
    /// The read-only view still works (`HistoryReader` opens the released DB read-only); only
    /// writes are refused.
    fn preview_root_collapsed(&self) -> bool {
        self.store.is_none() && self.preview_database_path == self.database_path
    }

    /// The single ADR-06 write gate. A collapsed root is refused with an explicit reason before any
    /// store is borrowed, so no caller can mistake a refusal for a successful (fake) refresh.
    pub(crate) fn ensure_writable(&self) -> Result<&WriteStore, String> {
        if !self.use_preview {
            return Err("switch to the preview database before writing".into());
        }
        if self.preview_root_collapsed() {
            return Err(
                "preview data root collapses into the released data root; refusing writes (ADR-06)"
                    .into(),
            );
        }
        self.store
            .as_ref()
            .ok_or_else(|| "preview store unavailable".into())
    }

    /// Builds a pure [`CapturePolicy`] snapshot from the preview settings store. Missing keys fall
    /// back to the release defaults: unpaused, 500_000 UTF-8 bytes, no sensitive patterns. A
    /// malformed value is ignored rather than guessed; one pattern per line, blank lines dropped.
    /// The release's `max-text-capture-size` number is in bytes (inventory default 500000), so no
    /// unit conversion is applied here. Sensitive entries are compiled as case-sensitive
    /// `regex_lite` regexes (`SensitiveMatchMode::Regex`), matching the released build's
    /// `regex_lite::Regex::new`; an invalid pattern is skipped fail-closed by the core engine.
    fn capture_policy(&self) -> CapturePolicy {
        let values = &self.settings.values;
        // F45: the released build compiles sensitive patterns with `regex_lite::Regex::new`
        // (`state.rs:25,33,61`). Default settings-supplied patterns to regex mode so the preview
        // decodes the same values the same way; invalid patterns stay fail-closed in `evaluate`.
        let mut policy = CapturePolicy {
            sensitive_mode: SensitiveMatchMode::Regex,
            ..CapturePolicy::default()
        };
        if let Some(paused) = values
            .values
            .get(PAUSE_KEY)
            .and_then(serde_json::Value::as_bool)
        {
            policy.paused = paused;
        }
        if let Some(max) = values
            .values
            .get(MAX_TEXT_BYTES_KEY)
            .and_then(serde_json::Value::as_u64)
            .and_then(|bytes| usize::try_from(bytes).ok())
        {
            policy.max_text_bytes = max;
        }
        if let Some(patterns) = values
            .values
            .get(SENSITIVE_PATTERNS_KEY)
            .and_then(serde_json::Value::as_str)
        {
            policy.sensitive_patterns = patterns
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
        }
        policy
    }

    /// Applies one capture verdict before any store write: every rejection is a non-error status
    /// in `last_action` (matching F44's ignored-source path) and returns `Ok(())` so the demo
    /// callers do not present a rejected snapshot as a system error. `Allow` returns `None`, which
    /// lets `run_capture_with_source` continue through its original write path.
    fn reject_capture_verdict(&mut self, verdict: CaptureVerdict) -> Option<Result<(), String>> {
        let message = match verdict {
            CaptureVerdict::Allow => return None,
            CaptureVerdict::Paused => "capture rejected: recording paused".to_owned(),
            CaptureVerdict::TooLarge { bytes } => {
                format!("capture rejected: text too large ({bytes} bytes)")
            }
            CaptureVerdict::Sensitive { pattern } => {
                format!("capture rejected: sensitive pattern matched ({pattern})")
            }
        };
        self.last_action = Some(message);
        Some(Ok(()))
    }

    pub(crate) fn capture_test(&mut self) -> Result<(), String> {
        let store = self.ensure_writable()?;
        let text = format!("Rune preview capture {}", now_ms());
        let outcome = store
            .capture(&text, "rune-preview", false)
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!(
            "{} {}",
            if outcome.inserted {
                "captured"
            } else {
                "reused"
            },
            outcome.id
        ));
        self.refresh();
        self.auto_retention_after_capture();
        Ok(())
    }

    /// F44 preview gate: reuse the `capture_test` write path with a caller-supplied source name,
    /// but first check it against the ignored-application patterns, then evaluate the generated
    /// snapshot through `clipboard_core::capture_gate::evaluate` (pause / size / sensitive). This
    /// is an honest *rule-model* demo only — the preview has no OS capture thread, so nothing is
    /// intercepted at the system level; a real password-manager window can still fill the OS
    /// clipboard here, and Paused does not stop any real clipboard listener.
    ///
    /// Every rejection short-circuits with a specific `last_action` status and performs **no**
    /// database write. An allowed source goes through exactly the same `store.capture` + `refresh`
    /// as `capture_test`. `capture_test` itself is kept untouched (fixed "rune-preview" source) so
    /// existing tests and the toolbar demo keep their original behaviour. The policy comes from
    /// the shared settings store; the released DB stays read-only (ADR-06) even on an Allow verdict.
    pub(crate) fn run_capture_with_source(&mut self, source: &str) -> Result<(), String> {
        let text = demo_capture_text(source);
        self.capture_text_with_source(source, &text)
    }

    /// The gated write path shared by the demo (`run_capture_with_source`) and the real Windows
    /// clipboard capture (`capture_from_clipboard`). Takes the payload text explicitly so a real
    /// `Tx::read_clipboard` callback in the main thread can also call it, without faking demo text.
    ///
    /// The order is unchanged from the original demo body: ignored-app source check → `capture_gate`
    /// decision → ADR-06 writable gate → `store.capture` → auto-tag → `refresh`/retention. Every
    /// rejection writes nothing and reports only through `last_action`. Rich payloads are supported
    /// by the inner method; this text-only wrapper deliberately keeps the original `capture`
    /// behavior (it never clears an existing `html_content`/`rtf_content`).
    fn capture_with_source_inner(
        &mut self,
        source: &str,
        text: &str,
        html: Option<&str>,
        rtf: Option<&str>,
    ) -> Result<(), String> {
        if is_ignored(source, &self.ignored_apps) {
            self.last_action = Some(format!("ignored source: {source}"));
            return Ok(());
        }
        // F43/F45: evaluate the snapshot against the policy *before* opening the writable store,
        // so every rejection writes nothing even in preview mode. The ignored-app rule above stays
        // first: its source-only rejection is F44's separate gate.
        let policy = self.capture_policy();
        if let Some(result) = self.reject_capture_verdict(capture_gate::evaluate(text, &policy)) {
            return result;
        }
        // ADR-06: the released read-only database is never written. Report the gate like the
        // other destructive/additive paths so the status line explains the refusal.
        let store = match self.ensure_writable() {
            Ok(store) => store,
            Err(error) => {
                self.last_action = Some(format!("error: {error}"));
                return Err(error);
            }
        };
        // Text-only callers keep `capture` (which never touches the rich columns); a rich caller
        // writes all three payloads. Both share the identical gate/auto-tag/refresh path below.
        let outcome = match (html, rtf) {
            (None, None) => store
                .capture(text, source, false)
                .map_err(|error| error.to_string())?,
            _ => store
                .capture_rich(text, html, rtf, source, false)
                .map_err(|error| error.to_string())?,
        };
        let mut status = format!(
            "{} {}",
            if outcome.inserted {
                "captured"
            } else {
                "reused"
            },
            outcome.id
        );
        // F25 preview wiring: tag the captured row with the user's saved rules (demo rules only
        // as the empty-list fallback). `ensure_writable` already gates this write (ADR-06: never
        // the released database). `add_tag` is `INSERT OR IGNORE`, so a reused id keeps its
        // original associations without duplicates.
        let rules = effective_auto_tag_rules(self);
        // F25 conditions: this capture path always writes with `is_link = false`, so the stored
        // row's kind is `"text"`. `source` is the real caller-supplied source name (demo button,
        // "clipboard" for the real clipboard read). Pass both to the context-aware engine so a
        // rule with a source-app / kind condition is evaluated against the real values.
        let tags = auto_tag_capture(store, &outcome.id, text, source, "text", &rules)?;
        if tags.is_empty() {
            status.push_str("; no auto-tags");
        } else {
            status.push_str(&format!("; auto-tagged: {}", tags.join(", ")));
        }
        self.last_action = Some(status);
        self.refresh();
        self.auto_retention_after_capture();
        Ok(())
    }

    /// Text-only capture: delegates to [`Self::capture_with_source_inner`] with no rich payload,
    /// preserving the original `store.capture` path (untouched rich columns on dedup).
    pub(crate) fn capture_text_with_source(
        &mut self,
        source: &str,
        text: &str,
    ) -> Result<(), String> {
        self.capture_with_source_inner(source, text, None, None)
    }

    /// Rich capture: same gate/auto-tag/ADR-06 path as [`Self::capture_text_with_source`], but stores
    /// raw HTML/RTF payloads in the three columns via `WriteStore::capture_rich`. Callers must pass
    /// already-decoded UTF-8 strings; a missing format is simply `None`.
    pub(crate) fn capture_rich_text_with_source(
        &mut self,
        source: &str,
        text: &str,
        html: Option<&str>,
        rtf: Option<&str>,
    ) -> Result<(), String> {
        self.capture_with_source_inner(source, text, html, rtf)
    }

    /// F01/F36 (Windows, manual trigger): read the **real** OS clipboard's plain text **and** raw
    /// rich payloads through Rune's public native clipboard API and store them through the same
    /// gated `auto_tag`/ADR-06 path as the demo capture. No Win32 FFI here:
    /// `clipboard_read_format` runs on Rune's shared clipboard worker and returns UTF-8;
    /// Windows maps `text/html` to CF_HTML (unpacked to a fragment) and `text/rtf` to the registered
    /// `Rich Text Format` payload (raw bytes). RTF is read by the direct format API on purpose:
    /// `Tx::read_clipboard`'s `content.rtf()` is always `None` on Windows.
    ///
    /// This is the synchronous "direct" API Rune documents for non-UI-thread callers; it waits on
    /// the worker (5 s timeout), so the intended trigger is a deliberate user action (toolbar /
    /// hotkey), not a per-frame poll. An automatic listener must instead use `Tx::read_clipboard`
    /// from the main thread and pass the delivered text to `capture_text_with_source`.
    ///
    /// An empty read, invalid UTF-8, and empty text are non-error `last_action` statuses: clipboard
    /// content from another app is untrusted input and an empty clipboard is not a failure. The
    /// two rich formats degrade gracefully: a missing format, non-UTF-8 bytes, or an empty payload
    /// is simply stored as `None` without rejecting an otherwise valid plain-text capture. A
    /// privacy rejection is reported by the shared gate through `last_action`.
    ///
    /// PRIVACY BLIND SPOT (deliberate, not broadened here): `capture_gate::evaluate` inspects only
    /// the plain text. HTML/RTF payloads can carry content invisible to that decision. This path
    /// keeps the release's text-only policy on purpose — widening the judgment to rich bodies
    /// would change capture semantics and risk false positives. Store raw payloads; never render
    /// them (ADR §8.4 whitelist renderer is not implemented).
    pub(crate) fn capture_from_clipboard(&mut self) -> Result<(), String> {
        const PLAIN_TEXT_MIME: &str = "text/plain;charset=utf-8";
        const HTML_MIME: &str = "text/html";
        const RTF_MIME: &str = "text/rtf";
        let bytes = match rune::clipboard::clipboard_read_format(PLAIN_TEXT_MIME) {
            Some(bytes) => bytes,
            None => {
                self.last_action = Some("clipboard capture: no readable text on clipboard".into());
                return Ok(());
            }
        };
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                self.last_action = Some("clipboard capture: clipboard text is not UTF-8".into());
                return Ok(());
            }
        };
        if text.trim().is_empty() {
            self.last_action = Some("clipboard capture: clipboard text is empty".into());
            return Ok(());
        }
        // Rich formats are best-effort. A non-UTF-8 or empty payload degrades to `None` rather than
        // discarding a valid plain-text capture; each direct read is independent of the others.
        let html = read_rich_payload(HTML_MIME);
        let rtf = read_rich_payload(RTF_MIME);
        self.capture_rich_text_with_source("clipboard", &text, html.as_deref(), rtf.as_deref())
    }

    /// F01/F36 (Windows, manual trigger): stores a real PNG payload through a caller-supplied
    /// reader seam. The ADR-06 writable gate runs **first**, before the reader is even called, so
    /// a request in the released read-only view can neither read the clipboard nor write bytes.
    /// Every rejection (no image, empty, oversized) is a non-error `last_action` status and writes
    /// nothing, matching the text capture's graceful-degradation contract. Images have no text
    /// body, so auto-tag rules are intentionally skipped (no `text` to match); the row is stored
    /// through `WriteStore::capture_image` and the list is refreshed like every other write.
    ///
    /// PRIVACY BLIND SPOT: `capture_gate::evaluate` only inspects text, so no privacy verdict is
    /// applied to image bytes — the release's text-only policy is preserved on purpose.
    #[cfg(test)]
    fn capture_image_with_reader(
        &mut self,
        reader: impl FnMut(&str) -> Option<Vec<u8>>,
    ) -> Result<(), String> {
        self.capture_image_with_reader_fallback(reader, || None)
    }

    /// Same landing path as `capture_image_with_reader`, with one extra fallback reader
    /// for Windows clipboards that carry only `CF_DIB`/`CF_DIBV5` (PixPin and other screenshot
    /// tools) and no registered `PNG` format. `format_reader` reads the registered payload; when
    /// it yields nothing usable, `image_reader` supplies PNG bytes Rune already converted from
    /// the DIB (`Tx::read_clipboard` → `content.image()` → native.rs:408-409). Both readers are
    /// injected seams so tests never touch the OS clipboard. The single `store.capture_image`
    /// call below is the only image write path — no database or filesystem logic is duplicated.
    fn capture_image_with_reader_fallback(
        &mut self,
        mut format_reader: impl FnMut(&str) -> Option<Vec<u8>>,
        mut image_reader: impl FnMut() -> Option<Vec<u8>>,
    ) -> Result<(), String> {
        // ADR-06: refuse before touching either the clipboard reader or the filesystem.
        let store = match self.ensure_writable() {
            Ok(store) => store,
            Err(error) => {
                self.last_action = Some(format!("error: {error}"));
                return Err(error);
            }
        };
        let primary = format_reader(PNG_MIME);
        let primary_verdict = classify_image_payload(primary);
        let bytes = match primary_verdict {
            ImagePayload::Ready(bytes) => bytes,
            ImagePayload::Absent(status) => match classify_image_payload(image_reader()) {
                ImagePayload::Ready(bytes) => bytes,
                // Report the primary reason so an absent fallback keeps the original status.
                ImagePayload::Absent(_) => {
                    self.last_action = Some(status.to_owned());
                    return Ok(());
                }
            },
        };
        let outcome = store
            .capture_image(&bytes, "clipboard")
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!(
            "{} image {}",
            if outcome.inserted {
                "captured"
            } else {
                "reused"
            },
            outcome.id
        ));
        self.refresh();
        Ok(())
    }

    /// Real Windows clipboard entry point for the PNG payload, wired to the always-mounted
    /// `m2-capture-image` toolbar button. `clipboard_read_format` reads only the registered
    /// `PNG` format (windows.rs:500-501) and misses DIB-only clipboards, so this entry point
    /// registers a `Tx::read_clipboard` request: on the next frame Rune supplies a
    /// `ClipboardContent` whose `image()` is a PNG converted from `CF_DIB`/`CF_DIBV5`
    /// (native.rs:408-409). The writable gate runs in this handler **before** any clipboard
    /// read, and again inside the shared landing seam, so a released read-only view never
    /// reads the clipboard. The capture runs in the read callback, not on a per-frame poll.
    pub(crate) fn capture_image_from_clipboard(&mut self, tx: &mut rune::Tx) {
        // ADR-06 first: a released read-only view must not even read the clipboard.
        if let Err(error) = self.ensure_writable() {
            self.report(Err(error));
            return;
        }
        tx.read_clipboard(|state: &mut State, content, _| {
            // Preferred: the registered "PNG" payload (the original fast read path).
            // Fallback: Rune's DIB → PNG conversion, already done off the event thread.
            let result = state
                .capture_image_with_reader_fallback(rune::clipboard::clipboard_read_format, || {
                    content.image().map(|image| image.png().to_vec())
                });
            state.report(result);
        });
    }

    /// F01 (Windows, manual trigger): captures a `text/uri-list` file drop through injected seams.
    /// The ADR-06 writable gate runs **first**, before the reader or any filesystem work, so a
    /// request in the released read-only view can neither read the clipboard nor touch disk.
    ///
    /// `reader` supplies the uri-list bytes (the real path passes `clipboard_read_format`);
    /// `copier` performs the safe copy into the preview root (the real path passes
    /// [`copy_file_into`]). Both are seams so unit tests never read the OS clipboard or copy real
    /// user files. The copy root is derived from `preview_database_path` (three parents up from
    /// `<root>/storage/database/clipboard.sqlite3`), identical to the core image path, so no
    /// caller-supplied path can redirect bytes outside the preview root.
    ///
    /// Fail-closed: remote hosts / comments / malformed URIs are dropped by the parser; an empty
    /// list, over-count batch, symlink, non-regular source, oversized source, or a failed copy all
    /// produce a non-error `last_action` status with **zero** database writes. Files are staged to
    /// disk before `capture_files` is called, so a failed copy never leaves a dangling DB row.
    fn capture_files_with_seams(
        &mut self,
        mut reader: impl FnMut(&str) -> Option<Vec<u8>>,
        mut copier: impl FnMut(&Path, &Path, u64) -> Result<CopiedFile, String>,
    ) -> Result<(), String> {
        // ADR-06: refuse before touching either the clipboard reader or the filesystem.
        let store = match self.ensure_writable() {
            Ok(store) => store,
            Err(error) => {
                self.last_action = Some(format!("error: {error}"));
                return Err(error);
            }
        };
        let Some(bytes) = reader(URI_LIST_MIME) else {
            self.last_action = Some("clipboard file capture: no uri-list on clipboard".into());
            return Ok(());
        };
        let paths = parse_uri_list(&bytes);
        if paths.is_empty() {
            self.last_action = Some("clipboard file capture: no local file paths".into());
            return Ok(());
        }
        if paths.len() > MAX_FILE_ENTRIES {
            self.last_action = Some(format!(
                "clipboard file capture: too many files ({} > {MAX_FILE_ENTRIES})",
                paths.len()
            ));
            return Ok(());
        }
        let cap = self.file_copy_cap();
        let root = self
            .preview_database_path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent);
        let Some(root) = root else {
            self.last_action = Some("clipboard file capture: cannot derive preview root".into());
            return Ok(());
        };
        let mut files = Vec::with_capacity(paths.len());
        for path in &paths {
            match copier(root, path, cap) {
                Ok(file) => files.push(file),
                Err(error) => {
                    self.last_action = Some(format!("clipboard file capture: {error}"));
                    return Ok(());
                }
            }
        }
        let Some(first) = files.first() else {
            self.last_action = Some("clipboard file capture: no files copied".into());
            return Ok(());
        };
        let files_json = build_files_json(&files);
        let total: i64 = files
            .iter()
            .map(|file| i64::try_from(file.size_bytes).unwrap_or(i64::MAX))
            .sum();
        let outcome = store
            .capture_files(&files_json, &first.storage_path, total, "clipboard")
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!(
            "{} file(s) {}",
            if outcome.inserted {
                "captured"
            } else {
                "reused"
            },
            outcome.id
        ));
        self.refresh();
        Ok(())
    }

    /// Effective per-file copy ceiling: the shared settings value, clamped to the release's
    /// `[1, 2 GiB]` range and defaulting to 100 MiB when unset. The clamp prevents a cleared or
    /// malicious settings field from disabling the disk-fill guard.
    fn file_copy_cap(&self) -> u64 {
        let raw = self
            .settings
            .values
            .values
            .get(MAX_FILE_COPY_BYTES_KEY)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(MAX_FILE_COPY_BYTES);
        raw.clamp(1, MAX_FILE_COPY_BYTES_CAP)
    }

    /// Real Windows clipboard entry point for the `text/uri-list` (CF_HDROP) payload. Same
    /// deliberate-trigger contract as [`Self::capture_image_from_clipboard`]; the `m2-capture-files`
    /// toolbar button in `view/filter.rs` is the UI entry point.
    pub(crate) fn capture_files_from_clipboard(&mut self) -> Result<(), String> {
        self.capture_files_with_seams(rune::clipboard::clipboard_read_format, copy_file_into)
    }

    pub(crate) fn toggle_favorite_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let favorite = self
            .rows
            .get(self.selected.expect("selected_id checked"))
            .is_some_and(|row| row.is_favorite);
        let store = self.ensure_writable()?;
        store
            .set_favorite(&id, !favorite)
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!("favorite {} = {}", id, !favorite));
        self.refresh();
        Ok(())
    }

    pub(crate) fn delete_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let store = self.ensure_writable()?;
        store.soft_delete(&id).map_err(|error| error.to_string())?;
        self.last_action = Some(format!("moved {id} to recycle bin"));
        self.clear_selection_cascade();
        self.refresh();
        Ok(())
    }

    pub(crate) fn restore_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let store = self.ensure_writable()?;
        store.restore(&id).map_err(|error| error.to_string())?;
        self.last_action = Some(format!("restored {id}"));
        self.refresh();
        Ok(())
    }

    /// F27: hard-delete the selected row, skipping the recycle bin (发布版"直接删除") and also
    /// usable from the recycle bin view ("彻底删除"). `ensure_writable` is the ADR-06 hard gate:
    /// the released read-only database can never reach `delete_permanently`, which destroys rows.
    /// The soft-delete / restore paths above are left untouched. Reported through `last_action`
    /// and refreshed like the other write actions; the view layer owns the entry point (button /
    /// context menu) and decides whether to surface a confirmation first.
    pub(crate) fn delete_permanently_selected(&mut self) -> Result<(), String> {
        // ADR-06 gate first: even with no selection, the read-only view must refuse a destructive
        // request before any selection logic can mask the reason.
        if let Err(error) = self.ensure_writable() {
            self.report(Err(error.clone()));
            return Err(error);
        }
        let id = match self.selected_id() {
            Ok(id) => id,
            Err(error) => {
                self.report(Err(error.clone()));
                return Err(error);
            }
        };
        let result = self.ensure_writable().and_then(|store| {
            store
                .delete_permanently(&id)
                .map_err(|error| error.to_string())
        });
        match &result {
            Ok(()) => {
                self.last_action = Some(format!("permanently deleted {id} from preview"));
                self.clear_selection_cascade();
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        result
    }

    /// F27: empty the preview's recycle bin — hard-delete every `deleted = 1` row and return the
    /// number removed (发布版"清空回收站"). Same ADR-06 gate as every other destructive action:
    /// `ensure_writable` refuses while the released database is selected. Live rows (favorites
    /// included) are never touched; only the preview store's recycled rows disappear. Reported
    /// and refreshed in one place; the view layer owns the confirm button / menu entry.
    pub(crate) fn empty_recycle_bin(&mut self) -> Result<u32, String> {
        let result = self
            .ensure_writable()
            .and_then(|store| store.empty_recycle_bin().map_err(|error| error.to_string()));
        match &result {
            Ok(removed) => {
                self.last_action = Some(format!(
                    "emptied recycle bin: {removed} permanently deleted from preview"
                ));
                self.clear_selection_cascade();
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        result
    }

    /// F-multi batch operations. Each one walks the stable-id set and calls the same single-row
    /// `WriteStore` path used by the toolbar buttons, then refreshes exactly once. Failures never
    /// abort the batch: every id is attempted and the action bar reports success/failure counts.
    /// An empty selection is a no-op with an explicit message rather than a silent write.
    pub(crate) fn batch_write(
        &mut self,
        label: &str,
        mut action: impl FnMut(&WriteStore, &str) -> Result<(), String>,
    ) {
        if self.selected_ids.is_empty() {
            self.last_action = Some(format!("{label}: no rows selected"));
            return;
        }
        // Writable gate shared with the single-row paths (ADR-06: never the released DB).
        if self.ensure_writable().is_err() {
            self.report(Err("switch to the preview database before writing".into()));
            return;
        }
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        let mut ok = 0usize;
        let mut failed = 0usize;
        for id in &ids {
            // Re-borrow the store per id; `action` is an FnMut so it can capture per-row state.
            match action(self.store.as_ref().expect("writable gate checked"), id) {
                Ok(()) => ok += 1,
                Err(_) => failed += 1,
            }
        }
        self.clear_selection_cascade();
        self.refresh();
        self.last_action = Some(format!(
            "{label}: {ok} ok, {failed} failed ({} selected)",
            ids.len()
        ));
    }

    pub(crate) fn delete_selected_ids(&mut self) {
        self.batch_write("delete", |store, id| {
            store.soft_delete(id).map_err(|error| error.to_string())
        });
    }

    /// F27: batch hard-delete of the checked ids, skipping the recycle bin. Reuses `batch_write`
    /// so the same ADR-06 writable gate, per-id failure tolerance and single refresh apply; only
    /// the underlying store action differs from `delete_selected_ids`.
    pub(crate) fn delete_permanently_selected_ids(&mut self) {
        self.batch_write("permanent delete", |store, id| {
            store
                .delete_permanently(id)
                .map_err(|error| error.to_string())
        });
    }

    pub(crate) fn toggle_favorite_selected_ids(&mut self) {
        // Compute the desired state per row from the currently loaded list (a favorite toggle is
        // not idempotent, unlike delete/restore), then apply the same `set_favorite` write path.
        let targets: Vec<(String, bool)> = self
            .rows
            .iter()
            .filter(|row| self.selected_ids.contains(&row.id))
            .map(|row| (row.id.clone(), !row.is_favorite))
            .collect();
        self.batch_write("favorite", move |store, id| {
            let favorite = targets
                .iter()
                .find(|(target, _)| target == id)
                .is_none_or(|(_, favorite)| *favorite);
            store
                .set_favorite(id, favorite)
                .map_err(|error| error.to_string())
        });
    }

    pub(crate) fn restore_selected_ids(&mut self) {
        self.batch_write("restore", |store, id| {
            store.restore(id).map_err(|error| error.to_string())
        });
    }

    /// Copies the text of each checked row to one clipboard text, newest-first queue order. Rows
    /// whose detail cannot be loaded are counted as failures but do not cancel the rest. This is
    /// a read-only batch action: it uses the same database path as the single-row copy, not the
    /// writable store, so it needs no preview switch.
    pub(crate) fn copy_selected_ids(&mut self, tx: &mut rune::Tx) {
        if self.selected_ids.is_empty() {
            self.last_action = Some("copy: no rows selected".into());
            return;
        }
        let path = if self.use_preview {
            &self.preview_database_path
        } else {
            &self.database_path
        };
        let mut parts = Vec::new();
        let mut failed = 0usize;
        for id in self.selected_ids.iter() {
            match HistoryReader::open_file(path).and_then(|reader| reader.detail(id)) {
                Ok(Some(detail)) => parts.push(detail.text),
                Ok(None) => failed += 1,
                Err(_) => failed += 1,
            }
        }
        let copied = parts.len();
        if copied > 0 {
            let text = parts.join("\n");
            tx.copy_then(text, |_: &mut State, _, _| {});
        }
        self.last_action = Some(format!("copy: {copied} ok, {failed} failed"));
    }
}

#[cfg(test)]
mod tests {
    use crate::{State, test_support};
    use clipboard_core::{Paths, PreviewConfig, history::HistoryRow};
    use std::path::{Path, PathBuf};

    /// F25: the first demo capture carries `TODO`, the fixed rules emit `task`, and the tag is
    /// written to the preview row (not just reported in `last_action`).
    #[test]
    fn auto_tag_keyword_capture_writes_task_tag() {
        let scratch = test_support::scratch("auto-tag-keyword");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();

        state
            .run_capture_with_source("Notepad")
            .expect("allowed capture writes");
        let report = state.last_action.clone().expect("status");
        assert!(
            report.contains("auto-tagged: task"),
            "status reports the tag: {report}"
        );
        let row = state
            .rows
            .iter()
            .find(|row| row.title.contains("TODO"))
            .expect("the TODO capture is listed");
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&row.id)
            .expect("read tags");
        assert_eq!(tags, vec!["task"], "tag is persisted on the preview row");
    }

    /// F25: a capture with no matching keyword emits no tag and says so, leaving the row untagged.
    #[test]
    fn auto_tag_no_keyword_capture_has_no_tags() {
        let scratch = test_support::scratch("auto-tag-neutral");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();

        state
            .run_capture_with_source("Calculator")
            .expect("allowed capture writes");
        let report = state.last_action.clone().expect("status");
        assert!(
            report.contains("no auto-tags"),
            "status reports no tags: {report}"
        );
        assert_eq!(state.rows.len(), 1, "one neutral row is listed");
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&state.rows[0].id)
            .expect("read tags");
        assert!(tags.is_empty(), "no keyword means no tag is persisted");
    }

    /// F25: capturing the same text twice reuses one row and does not duplicate its tag. The
    /// preview clock can resolve to the same millisecond, so the two capture calls hash to the
    /// same id; the second takes the `reused` branch and skips the `add_tag` writes.
    #[test]
    fn auto_tag_repeated_capture_does_not_duplicate_tags() {
        let scratch = test_support::scratch("auto-tag-repeat");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        let store = state.store.as_ref().expect("preview store");
        let text = "Rune preview capture TODO: review the preview rules 12345";
        let seeded = store.capture(text, "Notepad", false).expect("seed").id;

        // Two calls through the same helper (the production path) must leave one association.
        for _ in 0..2 {
            let tags = super::auto_tag_capture(
                store,
                &seeded,
                text,
                "Notepad",
                "text",
                &super::demo_auto_tag_rules(),
            )
            .expect("tag capture");
            assert_eq!(tags, vec!["task"]);
        }
        let tags = store.tags(&seeded).expect("read tags");
        assert_eq!(tags, vec!["task"], "repeated add_tag does not duplicate");

        // A third call with the identical text resolves to the same id via `capture`, so the
        // `reused` branch also leaves the tag set unchanged.
        let reused = store.capture(text, "Notepad", false).expect("reuse");
        assert!(!reused.inserted && reused.id == seeded);
        let _ = super::auto_tag_capture(
            store,
            &reused.id,
            text,
            "Notepad",
            "text",
            &super::demo_auto_tag_rules(),
        )
        .expect("retag reused id");
        assert_eq!(store.tags(&seeded).expect("read tags"), vec!["task"]);
    }

    /// F25 + ADR-06: a capture request in the read-only released view is refused before any
    /// database write, so no auto-tag can be attached there either.
    #[test]
    fn auto_tag_read_only_view_never_writes_released_database() {
        let scratch = test_support::scratch("auto-tag-readonly");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        assert!(!state.use_preview, "starts in the released read-only view");
        // Point the read-only view at a scratch fixture, never the user's real released DB.
        let released_db = scratch.join("released.sqlite3");
        std::fs::write(&released_db, b"released fixture bytes").expect("write released fixture");
        state.database_path = released_db.clone();
        let released_before = std::fs::read(&released_db).expect("read fixture");

        let error = state
            .run_capture_with_source("Notepad")
            .expect_err("read-only view refuses capture");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("error:")),
            "refusal is reported: {:?}",
            state.last_action
        );
        let released_after = std::fs::read(&state.database_path).unwrap_or_default();
        assert_eq!(
            released_before, released_after,
            "released database is byte-for-byte untouched"
        );
        assert!(
            state
                .store
                .as_ref()
                .expect("preview store")
                .all_tags()
                .expect("preview tags")
                .is_empty(),
            "no tag was written to the preview store either"
        );
    }

    /// ADR-06: an explicit override collapsing the preview root onto the released root must fail
    /// closed for every GUI write. `State::new` sees `paths.writable_ok() == false`, leaves the
    /// store unopened (no schema DDL on the released DB), and `ensure_writable` refuses even after
    /// a would-be preview switch — with an explicit reason and no fake success refresh.
    #[test]
    fn collapsed_root_refuses_every_gui_write_and_never_opens_the_released_store() {
        let scratch = test_support::scratch("collapsed-root-gui");
        // Both roots are the same directory: the released SQLite lives here.
        let collapsed = Paths::resolve(Some(scratch.clone()), Some(scratch.clone()));
        assert!(
            !collapsed.writable_ok(),
            "roots must collapse in this fixture"
        );
        let db_path = scratch.join("storage/database/clipboard.sqlite3");
        std::fs::create_dir_all(db_path.parent().expect("db has parent")).expect("seed db dir");
        std::fs::write(&db_path, b"released fixture bytes").expect("seed released db");
        let before = std::fs::read(&db_path).expect("read fixture");

        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &collapsed,
        );
        assert!(
            state.store.is_none(),
            "no writable store is opened on a collapsed root"
        );
        // A would-be switch to the preview view must itself be refused.
        assert!(
            state
                .toggle_preview()
                .expect_err("switching on a collapsed root is refused")
                .contains("collapses into the released data root"),
            "toggle names the collapse"
        );
        state.use_preview = true; // simulate a caller forcing the flag on

        // Every representative write gate refuses with the explicit collapse reason.
        let error = state
            .run_capture_with_source("Notepad")
            .expect_err("capture refused on collapsed root");
        assert!(
            error.contains("collapses into the released data root"),
            "capture names the collapse: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("error:")),
            "refusal is reported, not a fake success: {:?}",
            state.last_action
        );
        assert!(
            state
                .delete_permanently_selected()
                .expect_err("hard delete refused")
                .contains("collapses into the released data root"),
            "hard delete names the collapse"
        );
        assert!(
            state
                .empty_recycle_bin()
                .expect_err("empty recycle bin refused")
                .contains("collapses into the released data root"),
            "empty bin names the collapse"
        );

        assert_eq!(
            std::fs::read(&db_path).expect("read fixture after"),
            before,
            "released SQLite is byte-for-byte untouched"
        );
    }

    /// Default configuration stays writable: a normal preview root is distinct from the released
    /// root, so `State::new` opens the store and captures work (zero regression).
    #[test]
    fn default_distinct_root_keeps_the_preview_store_writable() {
        let scratch = test_support::scratch("default-root-writable");
        let paths = Paths::resolve(Some(scratch.clone()), None);
        assert!(paths.writable_ok());
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(state.store.is_some(), "normal preview store is open");
        state.use_preview = true;
        state
            .run_capture_with_source("Notepad")
            .expect("default preview capture still works");
        assert_eq!(state.rows.len(), 1, "one row captured on the default root");
    }

    #[test]
    fn multi_selection_uses_stable_ids_and_select_all() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = vec![
            HistoryRow {
                id: "row-a".into(),
                kind: "text".into(),
                title: "A".into(),
                preview: "a".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 1,
                tags: Vec::new(),
            },
            HistoryRow {
                id: "row-b".into(),
                kind: "text".into(),
                title: "B".into(),
                preview: "b".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 2,
                last_used_at_ms: 2,
                size_bytes: 1,
                tags: Vec::new(),
            },
        ];
        assert!(state.selected_ids().is_empty());
        state.toggle_selected_id("row-a");
        assert!(state.is_selected_id("row-a"));
        state.toggle_selected_id("row-b");
        assert_eq!(state.selected_ids().len(), 2);
        // Toggle again removes; no duplicate ids.
        state.toggle_selected_id("row-a");
        assert!(!state.is_selected_id("row-a"));
        assert_eq!(state.selected_ids().len(), 1);
        // Ctrl+A checks every loaded row, irrespective of order.
        state.select_all_ids();
        assert_eq!(state.selected_ids().len(), 2);
        assert!(state.is_selected_id("row-a") && state.is_selected_id("row-b"));
        state.clear_selected_ids();
        assert!(state.selected_ids().is_empty());
    }

    #[test]
    fn batch_delete_walks_the_checked_ids_and_clears_them() {
        let scratch = test_support::scratch("batch-delete");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        // Seed two distinct rows directly through the store: `capture_test` stamps text with
        // milliseconds and two rapid calls can hash-collide into a single row.
        let store = state.store.as_ref().expect("preview store");
        let a = store
            .capture("batch-a", "test", false)
            .expect("capture a")
            .id;
        let b = store
            .capture("batch-b", "test", false)
            .expect("capture b")
            .id;
        state.refresh();
        let ids: Vec<String> = state.rows.iter().map(|row| row.id.clone()).collect();
        assert!(
            ids.contains(&a) && ids.contains(&b),
            "seeded rows are listed"
        );
        state.toggle_selected_id(&a);
        state.toggle_selected_id(&b);

        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("delete: 2 ok, 0 failed")),
            "batch reported: {:?}",
            state.last_action
        );
        assert!(
            state.selected_ids().is_empty(),
            "selection cleared after batch"
        );
        // The deleted rows are gone from the live list (now in the recycle bin).
        assert!(!state.rows.iter().any(|row| row.id == a));
        assert!(!state.rows.iter().any(|row| row.id == b));
    }

    #[test]
    fn batch_delete_empty_selection_is_a_noop() {
        let scratch = test_support::scratch("batch-empty");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("no rows selected")),
            "empty batch: {:?}",
            state.last_action
        );
    }

    /// The selection cascade must leave neither `selected` nor `selected_ids` populated after a
    /// failed query or a single-row delete. Both branches used to forget one field: the query
    /// failure left `selected` set, and `delete_selected` left `selected_ids` populated.
    #[test]
    fn failed_query_and_delete_clear_both_selection_fields() {
        let scratch = test_support::scratch("cascade-clear");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Seed a real row through the preview store, then select it and check a second id so both
        // selection fields are non-empty before the delete.
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        assert!(!state.rows.is_empty(), "capture produced a row");
        state.select(0);
        state.toggle_selected_id("extra-checked-id");
        assert!(state.selected.is_some());
        assert!(!state.selected_ids.is_empty());

        // Single-row delete goes through the cascade and clears both fields.
        state
            .delete_selected()
            .expect("soft-delete the selected row");
        assert!(state.selected.is_none(), "delete clears the index");
        assert!(
            state.selected_ids.is_empty(),
            "delete clears the batch id set"
        );

        // Now force the query-failure branch: a zero-byte file is a valid read-only SQLite
        // database, so `open_file` succeeds but `list_filtered` fails with "no such table".
        // Repopulate both fields, point the released-DB path at that file, and switch back.
        state.selected = Some(0);
        state.toggle_selected_id("extra-checked-id");
        state.use_preview = false;
        let broken = test_support::scratch("cascade-clear-broken-db").join("clipboard.sqlite3");
        std::fs::create_dir_all(broken.parent().expect("file has a parent"))
            .expect("create broken-db directory");
        std::fs::write(&broken, b"").expect("create empty sqlite file");
        state.database_path = broken;
        state.refresh();
        assert!(state.history_error.is_some(), "query failure is reported");
        assert!(state.selected.is_none(), "query failure clears the index");
        assert!(
            state.selected_ids.is_empty(),
            "query failure clears the batch id set"
        );
    }

    #[test]
    fn batch_delete_counts_mixed_success_and_failure() {
        let scratch = test_support::scratch("batch-mixed");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.capture_test().expect("one real row");
        let real_id = state.rows[0].id.clone();
        // One real id plus one nonexistent id: the batch attempts both and sums 1 ok / 1 failed.
        state.toggle_selected_id(&real_id);
        state.toggle_selected_id("definitely-missing-id");
        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("delete: 1 ok, 1 failed")),
            "mixed batch: {:?}",
            state.last_action
        );
        assert!(state.selected_ids().is_empty());
    }

    #[test]
    fn selection_moves_are_clamped() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = vec![
            HistoryRow {
                id: "a".into(),
                kind: "text".into(),
                title: "A".into(),
                preview: "a".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 1,
                tags: Vec::new(),
            },
            HistoryRow {
                id: "b".into(),
                kind: "text".into(),
                title: "B".into(),
                preview: "b".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 2,
                last_used_at_ms: 2,
                size_bytes: 1,
                tags: Vec::new(),
            },
        ];
        state.move_selection(1);
        assert_eq!(state.selected, Some(0));
        state.move_selection(1);
        assert_eq!(state.selected, Some(1));
        state.move_selection(1);
        assert_eq!(state.selected, Some(1), "selection stays at the last row");
        state.move_selection(-5);
        assert_eq!(state.selected, Some(0), "selection stays at the first row");
    }

    /// F44 preview gate: an ignored source sets `last_action` and writes nothing; an allowed
    /// source goes through the same write path as `capture_test`. No OS interception is implied.
    #[test]
    fn run_capture_with_source_gates_ignored_and_allows_normal() {
        let scratch = test_support::scratch("ignored-capture");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        // `State::new` loaded the released database into `rows` while still in read-only
        // view. Re-read against the freshly created (empty) preview store so the list below
        // reflects only the preview database this test writes to, not the user's real history.
        state.refresh();
        assert!(
            state.rows.is_empty(),
            "preview store starts empty: {:?}",
            state.rows
        );
        assert!(
            state.ignored_apps().iter().any(|app| app == "1Password"),
            "seeded from the release's password-manager defaults"
        );

        // A password manager is ignored: no row written, explicit status.
        state
            .run_capture_with_source("1Password")
            .expect("ignored source is not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: 1Password")
        );
        assert!(state.rows.is_empty(), "ignored capture performs no write");

        // A normal source is allowed and writes through the same path as capture_test.
        state
            .run_capture_with_source("Notepad")
            .expect("allowed source writes");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured")),
            "allowed capture reports an id: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "allowed source wrote one row");
        // Path normalization: a full path with extension is also ignored.
        state
            .run_capture_with_source(r"C:\Tools\KeePass.exe")
            .expect("ignored by normalized path");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: C:\\Tools\\KeePass.exe")
        );
        assert_eq!(state.rows.len(), 1, "second ignored capture wrote nothing");
    }

    /// F43/F45 preview gate: the generated capture text is evaluated against the settings-store
    /// policy before any database write. Each rejection reports its reason through `last_action`
    /// and leaves the preview store unchanged; an allowed capture keeps the original write path.
    #[test]
    fn capture_gate_rejects_paused_too_large_and_sensitive_but_allows_normal() {
        let scratch = test_support::scratch("capture-gate");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(state.rows.is_empty(), "preview store starts empty");

        // Paused wins over every other rule and writes nothing.
        state
            .settings
            .values
            .set(super::PAUSE_KEY, serde_json::json!(true));
        state
            .run_capture_with_source("Notepad")
            .expect("pause is a status, not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("capture rejected: recording paused")
        );
        assert!(state.rows.is_empty(), "paused capture performs no write");

        // Unpaused, but the generated text is larger than the configured byte ceiling.
        state
            .settings
            .values
            .set(super::PAUSE_KEY, serde_json::json!(false));
        state
            .settings
            .values
            .set(super::MAX_TEXT_BYTES_KEY, serde_json::json!(1));
        state
            .run_capture_with_source("Notepad")
            .expect("oversize is a status, not an error");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.starts_with("capture rejected: text too large (")
                    && s.contains(" bytes)")),
            "size rejection: {:?}",
            state.last_action
        );
        assert!(state.rows.is_empty(), "oversize capture performs no write");

        // Plain patterns are regexes now (F45); these two have no metacharacters, so the first
        // hit still reports "Rune preview" exactly as before.
        state
            .settings
            .values
            .set(super::MAX_TEXT_BYTES_KEY, serde_json::json!(500_000));
        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("Rune preview\nsecret"),
        );
        state
            .run_capture_with_source("Notepad")
            .expect("sensitive hit is a status, not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("capture rejected: sensitive pattern matched (Rune preview)")
        );
        assert!(state.rows.is_empty(), "sensitive capture performs no write");

        // Clear the policy and the same source goes through the original write path.
        state
            .settings
            .values
            .set(super::SENSITIVE_PATTERNS_KEY, serde_json::json!(""));
        state
            .run_capture_with_source("Notepad")
            .expect("allowed source writes");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured") || s.contains("reused")),
            "allowed capture reports an id: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "allowed capture wrote one row");
    }

    /// ADR-06: even an Allow verdict cannot write the released read-only database. The gate is
    /// reported through `last_action`, `rows` stays unchanged, and no preview row is created.
    #[test]
    fn capture_gate_allow_still_refuses_the_read_only_view() {
        let scratch = test_support::scratch("capture-gate-readonly");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.use_preview, "starts in the released read-only view");
        state.refresh();
        let before = state.rows.len();

        let error = state
            .run_capture_with_source("Notepad")
            .expect_err("write must be refused in the read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("error:") && s.contains("preview database")),
            "reported through last_action: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), before, "no released row was written");
    }

    /// F01/F36 (Windows): the real-clipboard write path stores the supplied payload verbatim —
    /// not demo text — and still runs the same gate, auto-tag and ADR-06 rules as the demo. Tested
    /// through `capture_text_with_source` so the OS clipboard is not touched headlessly; the thin
    /// `capture_from_clipboard` wrapper only adds the `clipboard_read_format` read.
    #[test]
    fn capture_text_with_source_stores_real_payload_and_applies_gate() {
        let scratch = test_support::scratch("real-clipboard-capture");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(state.rows.is_empty(), "preview store starts empty");

        // A real clipboard payload carries a TODO, so the shared path must store it verbatim and
        // emit the same auto-tag a demo capture would.
        let payload = "TODO: copy the release notes from the real clipboard";
        state
            .capture_text_with_source("clipboard", payload)
            .expect("real payload is stored");
        assert_eq!(state.rows.len(), 1, "one row for the real payload");
        assert!(
            state.rows[0].title.contains("TODO: copy the release notes"),
            "exact clipboard text stored: {:?}",
            state.rows[0].title
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("auto-tagged: task")),
            "shared auto-tag path ran: {:?}",
            state.last_action
        );

        // The same path still refuses a sensitive real payload with zero additional writes.
        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("release notes"),
        );
        state
            .capture_text_with_source("clipboard", "TODO: release notes are sensitive")
            .expect("sensitive payload is a status, not an error");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("sensitive pattern matched")),
            "gate ran on the real payload: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "sensitive payload wrote nothing");
    }

    /// F01/F36 (Windows): an injected PNG reader stores an image row through the shared ADR-06
    /// path. The OS clipboard is never touched headlessly; the thin `capture_image_from_clipboard`
    /// wrapper only supplies the real reader. Recapture of identical bytes reuses one row.
    #[test]
    fn capture_image_with_reader_writes_and_dedups_bytes() {
        use clipboard_core::history::HistoryReader;

        let scratch = test_support::scratch("image-capture-write");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(state.rows.is_empty(), "preview store starts empty");

        let bytes = b"\x89PNG\r\n\x1a\ninjected-png-bytes".to_vec();
        let mut reader = |_mime: &str| Some(bytes.clone());
        state
            .capture_image_with_reader(&mut reader)
            .expect("injected image stored");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.starts_with("captured image image-img_")),
            "status reports the image id: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "one image row listed after refresh");
        assert_eq!(state.rows[0].kind, "image");

        // The DB row points at a real PNG file that holds the injected bytes verbatim.
        let detail = HistoryReader::open_file(&state.preview_database_path)
            .expect("open preview store")
            .detail(&state.rows[0].id)
            .expect("read detail")
            .expect("row exists");
        assert_eq!(detail.kind, "image");
        assert!(!detail.resource_path.is_empty(), "resource path is stored");
        assert_eq!(
            std::fs::read(&detail.resource_path).expect("stored PNG exists"),
            bytes,
            "injected bytes landed on disk"
        );

        // Identical bytes reuse the same row (byte-based dedup, no auto-tagging of image bodies).
        state
            .capture_image_with_reader(&mut reader)
            .expect("recapture reuses");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.starts_with("reused image ")),
            "recapture reports reuse: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "no duplicate image row");
    }

    /// F01/F36: a missing, empty or oversized image read is a non-error status that writes
    /// nothing, and an ADR-06 read-only request short-circuits *before* the reader is called.
    #[test]
    fn capture_image_with_reader_rejects_bad_payloads_and_read_only_view() {
        let scratch = test_support::scratch("image-capture-reject");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // ADR-06 gate first: in the released read-only view the reader must never run.
        let mut called = false;
        let error = state
            .capture_image_with_reader(|_mime| {
                called = true;
                Some(b"\x89PNG\r\n\x1a\n".to_vec())
            })
            .expect_err("read-only view refuses image capture");
        assert!(
            error.contains("preview database"),
            "gate names the switch: {error}"
        );
        assert!(!called, "reader not called when the writable gate refuses");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("error:")),
            "refusal reported: {:?}",
            state.last_action
        );

        state.use_preview = true;
        state.refresh();
        // Missing / empty / oversized all degrade to status with zero writes.
        for (read, expected) in [
            (None, "no PNG on clipboard"),
            (Some(Vec::new()), "empty PNG payload"),
            (
                Some(vec![0u8; super::MAX_IMAGE_BYTES + 1]),
                "exceeds 32 MiB",
            ),
        ] {
            state
                .capture_image_with_reader(|_mime| read.clone())
                .expect("degradation is a status, not an error");
            assert!(
                state
                    .last_action
                    .as_deref()
                    .is_some_and(|s| s.contains(expected)),
                "status names the reason: {:?}",
                state.last_action
            );
        }
        assert_eq!(state.rows.len(), 0, "bad payloads wrote no rows");
        let images_dir = state
            .preview_database_path
            .parent()
            .and_then(|parent| parent.parent())
            .expect("database has storage parent")
            .join("images");
        assert!(
            !images_dir.exists(),
            "no image directory was created by rejected payloads"
        );
    }

    /// F36 DIB-only fallback: a screenshot tool (e.g. PixPin) can put CF_DIBV5 on the clipboard
    /// without a registered "PNG" format. The registered-format reader then yields nothing, but
    /// Rune's `content.image()` carries PNG bytes already converted from the DIB. The fallback
    /// must land those bytes through the SAME `capture_image` write path (one row, real file),
    /// and the whole flow is exercised with injected seams — no real OS clipboard is touched.
    #[test]
    fn capture_image_falls_back_to_content_image_when_png_format_absent() {
        use clipboard_core::history::HistoryReader;

        let scratch = test_support::scratch("image-capture-dib-fallback");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();

        let dib_png = b"\x89PNG\r\n\x1a\nconverted-from-dibv5".to_vec();
        let result = state.capture_image_with_reader_fallback(
            |_mime| None,             // no registered "PNG" format (the real bug trigger)
            || Some(dib_png.clone()), // content.image().png() from Rune's DIB→PNG path
        );
        result.expect("fallback image stored");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.starts_with("captured image image-img_")),
            "status reports the image id: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "one image row listed after fallback");
        assert_eq!(state.rows[0].kind, "image");

        let detail = HistoryReader::open_file(&state.preview_database_path)
            .expect("open preview store")
            .detail(&state.rows[0].id)
            .expect("read detail")
            .expect("row exists");
        assert_eq!(detail.kind, "image");
        assert_eq!(
            std::fs::read(&detail.resource_path).expect("stored PNG exists"),
            dib_png,
            "converted DIB bytes landed on disk through the shared write path"
        );
    }

    /// The fallback keeps the original graceful degradation: when BOTH the registered format
    /// and `content.image()` are empty/oversized, nothing is written and the primary reason is
    /// reported. ADR-06 still runs first — neither reader is called in a read-only view.
    #[test]
    fn capture_image_fallback_degrades_when_both_readers_absent_and_gates_first() {
        let scratch = test_support::scratch("image-capture-fallback-degrade");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // ADR-06 gate first: neither reader runs when the writable gate refuses.
        let mut format_called = false;
        let mut image_called = false;
        let error = state
            .capture_image_with_reader_fallback(
                |_mime| {
                    format_called = true;
                    None
                },
                || {
                    image_called = true;
                    None
                },
            )
            .expect_err("read-only view refuses image capture");
        assert!(
            error.contains("preview database"),
            "gate names the switch: {error}"
        );
        assert!(!format_called, "format reader not called in read-only view");
        assert!(!image_called, "image reader not called in read-only view");

        state.use_preview = true;
        state.refresh();
        // Both readers absent → primary status, zero writes.
        state
            .capture_image_with_reader_fallback(|_mime| None, || None)
            .expect("degradation is a status, not an error");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("no PNG on clipboard")),
            "primary reason reported: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 0, "both absent wrote no rows");
    }

    /// F27: the single-row hard delete refreshes the list, clears the selection cascade, reports
    /// through `last_action`, and is gated by ADR-06 — the released read-only DB is refused.
    #[test]
    fn delete_permanently_selected_hard_deletes_and_respects_the_writable_gate() {
        let scratch = test_support::scratch("perm-selected");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view: the gate must refuse before any row can be touched.
        let error = state
            .delete_permanently_selected()
            .expect_err("must refuse in read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );

        // Preview view: seed one row and hard-delete it through the State method.
        state.use_preview = true;
        state.capture_test().expect("capture into preview");
        assert_eq!(state.rows.len(), 1);
        state.select(0);
        state.delete_permanently_selected().expect("hard delete");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("permanently deleted")),
            "reported: {:?}",
            state.last_action
        );
        assert!(state.selected.is_none(), "selection cascade cleared");
        assert_eq!(state.rows.len(), 0, "list refreshed after hard delete");
        let stats = state
            .store
            .as_ref()
            .expect("preview store")
            .stats()
            .expect("stats");
        assert_eq!(stats.total_items, 0, "row is gone, not soft-deleted");
    }

    /// F27: emptying the recycle bin returns the count of removed rows, keeps live rows, reports
    /// and refreshes, and is gated by ADR-06 like every other destructive action.
    #[test]
    fn empty_recycle_bin_removes_only_deleted_rows_and_respects_the_writable_gate() {
        let scratch = test_support::scratch("empty-bin-state");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view: refuse before touching the store.
        let error = state
            .empty_recycle_bin()
            .expect_err("must refuse in read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );

        state.use_preview = true;
        let store = state.store.as_ref().expect("preview store");
        let live = store.capture("keep", "test", false).expect("live row").id;
        let trash = store.capture("trash", "test", false).expect("trash row").id;
        store.soft_delete(&trash).expect("soft delete trash");

        let removed = state.empty_recycle_bin().expect("empty bin");
        assert_eq!(removed, 1);
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("emptied recycle bin: 1")),
            "reported: {:?}",
            state.last_action
        );
        assert_eq!(
            state.rows.len(),
            1,
            "only the live row survives the refresh"
        );
        assert_eq!(state.rows[0].id, live);
        let stats = state
            .store
            .as_ref()
            .expect("preview store")
            .stats()
            .expect("stats");
        assert_eq!(stats.total_items, 1);
        assert_eq!(stats.deleted_items, 0);
    }

    /// A saved user rule replaces the demo set even when it triggers on the same text: only the
    /// user's tag is written, and the demo `task` tag is never added.
    #[test]
    fn user_auto_tag_rules_override_demo_on_capture() {
        let scratch = test_support::scratch("auto-tag-user-override");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(
            state.add_auto_tag_rule("TODO", "user-task", super::MatchKind::Contains),
            "user rule persisted"
        );
        assert_eq!(state.load_auto_tag_rules().len(), 1);

        state
            .run_capture_with_source("Notepad")
            .expect("allowed capture writes");
        let report = state.last_action.clone().expect("status");
        assert!(
            report.contains("auto-tagged: user-task"),
            "user tag wins: {report}"
        );
        assert!(
            !report.contains("auto-tagged: task"),
            "demo tag is not emitted: {report}"
        );
        let row = state
            .rows
            .iter()
            .find(|row| row.title.contains("TODO"))
            .expect("TODO capture is listed");
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&row.id)
            .expect("read tags");
        assert_eq!(tags, vec!["user-task"], "only the user tag is persisted");
    }

    /// No user rules saved: capture falls back to the F25 demo rules, so the pre-existing preview
    /// behaviour and its tests are preserved.
    #[test]
    fn empty_user_auto_tag_rules_fall_back_to_demo_on_capture() {
        let scratch = test_support::scratch("auto-tag-empty-fallback");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(
            state.load_auto_tag_rules().is_empty(),
            "no user rules on a fresh store"
        );

        state
            .run_capture_with_source("Notepad")
            .expect("allowed capture writes");
        let report = state.last_action.clone().expect("status");
        assert!(
            report.contains("auto-tagged: task"),
            "demo fallback still fires: {report}"
        );
        let row = state
            .rows
            .iter()
            .find(|row| row.title.contains("TODO"))
            .expect("TODO capture is listed");
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&row.id)
            .expect("read tags");
        assert_eq!(tags, vec!["task"], "demo tag is persisted on the row");
    }

    /// A user rule that does not match suppresses the demo rules completely: with user rules
    /// present, the demo set is not merged back in.
    #[test]
    fn non_matching_user_rules_disable_demo_tags() {
        let scratch = test_support::scratch("auto-tag-user-no-match");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(state.add_auto_tag_rule("never-matches", "unused", super::MatchKind::Contains));

        state
            .run_capture_with_source("Notepad")
            .expect("allowed capture writes");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|report| report.contains("no auto-tags")),
            "demo TODO rule is disabled: {:?}",
            state.last_action
        );
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&state.rows[0].id)
            .expect("read tags");
        assert!(tags.is_empty(), "no demo tag leaked onto the row");
    }

    /// F45: settings-supplied sensitive patterns are compiled as case-sensitive regexes. A regex
    /// metacharacter pattern really rejects a capture (the old Literal default could not).
    #[test]
    fn sensitive_regex_valid_pattern_rejects_capture() {
        let scratch = test_support::scratch("sensitive-regex-hit");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("Rune preview [a-z]+"),
        );
        assert_eq!(
            state.capture_policy().sensitive_mode,
            clipboard_core::capture_gate::SensitiveMatchMode::Regex,
            "settings patterns default to regex mode"
        );

        state
            .run_capture_with_source("Notepad")
            .expect("regex hit is a status, not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("capture rejected: sensitive pattern matched (Rune preview [a-z]+)")
        );
        assert!(
            state.rows.is_empty(),
            "regex-sensitive capture writes nothing"
        );
    }

    /// F45: an invalid regex never rejects (fail-closed) and does not stop later valid patterns.
    #[test]
    fn sensitive_regex_invalid_pattern_is_skipped_fail_closed() {
        let scratch = test_support::scratch("sensitive-regex-invalid");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();

        // "([" is invalid → skipped; "Rune preview" after it still rejects.
        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("([\nRune preview"),
        );
        state
            .run_capture_with_source("Notepad")
            .expect("valid pattern after invalid still rejects");
        assert_eq!(
            state.last_action.as_deref(),
            Some("capture rejected: sensitive pattern matched (Rune preview)")
        );

        // An all-invalid set allows the same capture through (no panic, no false rejection).
        state
            .settings
            .values
            .set(super::SENSITIVE_PATTERNS_KEY, serde_json::json!("([\n["));
        state
            .run_capture_with_source("Notepad")
            .expect("invalid-only set allows");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured")),
            "invalid-only set allows: {:?}",
            state.last_action
        );
    }

    /// F45: regex matching is case-sensitive (release parity). Lowercase "rune preview" misses
    /// the generated "Rune preview ..." text; an inline (?i) flag opts back in.
    #[test]
    fn sensitive_regex_is_case_sensitive() {
        let scratch = test_support::scratch("sensitive-regex-case");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();

        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("rune preview"),
        );
        state
            .run_capture_with_source("Notepad")
            .expect("case-mismatched regex misses");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured")),
            "lowercase pattern misses uppercase text: {:?}",
            state.last_action
        );

        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("(?i)rune preview"),
        );
        state
            .run_capture_with_source("Notepad")
            .expect("inline case-insensitive flag hits");
        assert_eq!(
            state.last_action.as_deref(),
            Some("capture rejected: sensitive pattern matched ((?i)rune preview)")
        );
    }

    /// F25 + F45: a saved Regex rule really tags captures on the production path, and its
    /// `MatchKind::Regex` survives a settings save/load roundtrip (preview mirror key).
    #[test]
    fn regex_auto_tag_rule_tags_capture_and_survives_reload() {
        let scratch = test_support::scratch("auto-tag-regex-roundtrip");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.use_preview = true;
        state.refresh();
        assert!(state.add_auto_tag_rule(
            "TODO|FIXME",
            "regex-task",
            clipboard_core::auto_tag::MatchKind::Regex
        ));

        state
            .run_capture_with_source("Notepad")
            .expect("allowed capture writes");
        let report = state.last_action.clone().expect("status");
        assert!(
            report.contains("auto-tagged: regex-task"),
            "regex rule fired on capture: {report}"
        );
        let row = state
            .rows
            .iter()
            .find(|row| row.title.contains("TODO"))
            .expect("TODO capture is listed");
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&row.id)
            .expect("read tags");
        assert_eq!(
            tags,
            vec!["regex-task"],
            "regex tag is persisted on the row"
        );

        // A fresh State over the same settings store reloads the rule with its Regex kind.
        let mut reloaded = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        reloaded.settings.load();
        assert_eq!(
            reloaded.load_auto_tag_rules(),
            vec![clipboard_core::auto_tag::TagRule::new(
                "TODO|FIXME",
                "regex-task",
                clipboard_core::auto_tag::MatchKind::Regex
            )],
            "regex kind survives the save/load roundtrip"
        );
        // The reloaded rule still behaves as a regex on the capture path.
        reloaded.use_preview = true;
        reloaded.refresh();
        reloaded
            .run_capture_with_source("Notepad")
            .expect("reloaded capture writes");
        let reloaded_report = reloaded.last_action.clone().expect("status");
        assert!(
            reloaded_report.contains("auto-tagged: regex-task"),
            "reloaded regex rule still fires: {reloaded_report}"
        );
    }

    // -----------------------------------------------------------------------
    // F01 file payload UTs — parsing, hashing, safe copy and gated capture.
    // No OS clipboard read and no user file is touched: the reader/copier are
    // injected and all filesystem fixtures live under `test_support::scratch`.
    // -----------------------------------------------------------------------

    /// Mirrors Rune `uri_list.rs:35-76`: comments, blank lines, trailing NULs, remote hosts,
    /// other schemes, malformed percent escapes and query/fragment suffixes are dropped; only
    /// local `file://` paths (empty host or `localhost`) survive, percent-decoded.
    #[test]
    fn uri_list_parser_accepts_only_local_file_lines() {
        let expected = vec![
            PathBuf::from("/tmp/a b.txt"),
            PathBuf::from("/tmp/report.PDF"),
            PathBuf::from("/tmp/query.txt"),
        ];

        // Build the payload at runtime so NUL bytes are explicit and edition-independent.
        // `/tmp/...` (not a drive path) parses identically on Windows and Unix.
        let mut bytes = b"# a comment\r\nfile:///tmp/a%20b.txt\r\n\n\
                          FILE://localhost/tmp/report.PDF\n\
                          file://evil.example.com/tmp/steal.txt\r\n\
                          http://host/tmp/page.html\r\n\
                          file:///tmp/bad/%ZZ.txt\r\n\
                          file:///tmp/query.txt?token=1\r\n\
                          file:///tmp/nul"
            .to_vec();
        bytes.push(0); // NUL inside a path line makes that line invalid.
        bytes.extend_from_slice(b".txt\r\n\x00"); // trailing NUL is the codec's trim case.
        let parsed = super::parse_uri_list(&bytes);
        assert_eq!(
            parsed, expected,
            "only local, well-formed file URIs survive"
        );

        // A payload with nothing usable yields an empty list (never a fabricated path).
        assert!(super::parse_uri_list(b"# only a comment\nfile://remote/x\n").is_empty());
    }

    /// The std-only SHA-256 must match the canonical vectors and be independent of chunking
    /// (the streaming copy feeds 64 KiB blocks, not one contiguous slice).
    #[test]
    fn sha256_matches_known_vectors_and_is_chunk_independent() {
        assert_eq!(
            super::sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            super::sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // 55 and 56 bytes exercise the padding boundary; streaming in odd chunks must equal
        // hashing one contiguous slice (the real copy feeds 64 KiB blocks).
        for size in [0usize, 1, 55, 56, 64, 1000] {
            let data: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
            let one_shot = super::sha256_hex(&data);
            let mut stream = super::Sha256::new();
            for chunk in data.chunks(7) {
                stream.update(chunk);
            }
            assert_eq!(
                stream.finish(),
                one_shot,
                "chunking must not change the digest ({size})"
            );
        }
    }

    /// `copy_file_into` stages bytes, names the target by content hash, and rejects unsafe
    /// sources (directory, symlink, oversized) with zero files written to the preview root.
    #[test]
    fn copy_file_into_copies_by_content_hash_and_rejects_unsafe_sources() {
        let scratch = test_support::scratch("file-copy-safe");
        let root = scratch.join("root");
        let source_dir = scratch.join("sources");
        std::fs::create_dir_all(&source_dir).expect("source fixture dir");
        let source = source_dir.join("notes.txt");
        let bytes = b"hello rune files";
        std::fs::write(&source, bytes).expect("source fixture");

        let entry = super::copy_file_into(&root, &source, 1024).expect("regular file copied");
        assert_eq!(entry.size_bytes, bytes.len() as u64);
        assert_eq!(entry.mime_type, "text/plain");
        assert_eq!(entry.extension, "txt");
        assert!(entry.copied, "managed copy recorded");
        assert!(entry.content_hash.len() == 64, "sha256 hex");
        assert_eq!(
            entry.storage_path,
            root.join("resources")
                .join(format!("{}.txt", entry.content_hash))
                .to_string_lossy(),
            "content-addressed path under the preview root"
        );
        assert_eq!(
            std::fs::read(&entry.storage_path).expect("stored bytes"),
            bytes,
            "staged bytes landed verbatim"
        );

        // A directory source is not a regular file: refused before any write.
        let before = read_dir_count(&root.join("resources"));
        let error = super::copy_file_into(&root, &source_dir, 1024).expect_err("directory refused");
        assert!(error.contains("not a regular file"), "{error}");
        assert_eq!(
            read_dir_count(&root.join("resources")),
            before,
            "zero writes"
        );

        // An oversized source is refused before staging, even when the cap is tiny.
        let error = super::copy_file_into(&root, &source, 1).expect_err("oversized refused");
        assert!(error.contains("exceeds the copy limit"), "{error}");
        assert_eq!(
            read_dir_count(&root.join("resources")),
            before,
            "zero writes"
        );

        // A symlink source is refused before staging (Windows dev-mode may disallow creation;
        // in that case the guard is still covered by the non-regular-file assertion above).
        #[cfg(windows)]
        {
            let link = source_dir.join("link.txt");
            if std::os::windows::fs::symlink_file(&source, &link).is_ok() {
                let error = super::copy_file_into(&root, &link, 1024).expect_err("symlink refused");
                assert!(error.contains("refusing symlink source"), "{error}");
                assert_eq!(
                    read_dir_count(&root.join("resources")),
                    before,
                    "zero writes"
                );
            }
        }
    }

    fn read_dir_count(path: &Path) -> usize {
        std::fs::read_dir(path)
            .map(|entries| entries.count())
            .unwrap_or(0)
    }

    /// The injected reader/copier path stores a `file` row with a camelCase `files[]` blob that
    /// `parse_file_entries` reads back unchanged, and dedups on the first storage path.
    #[test]
    fn capture_files_with_seams_writes_files_json_and_dedups() {
        use clipboard_core::file_entries::parse_file_entries;
        use clipboard_core::history::HistoryReader;

        let scratch = test_support::scratch("file-capture-write");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(state.rows.is_empty(), "preview store starts empty");

        let uri = b"file:///C:/Users/me/note.txt\r\nfile:///C:/Users/me/two.pdf\r\n";
        let mut reader = |_mime: &str| Some(uri.to_vec());
        let mut copier =
            |root: &Path, src: &Path, _cap: u64| -> Result<super::CopiedFile, String> {
                let name = src
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "unnamed".to_owned());
                let extension = name
                    .rsplit_once('.')
                    .map(|(_, extension)| extension.to_ascii_lowercase())
                    .unwrap_or_default();
                let hash = super::sha256_hex(src.to_string_lossy().as_bytes());
                let storage = root.join("resources").join(format!("{hash}.{extension}"));
                Ok(super::CopiedFile {
                    name: name.clone(),
                    extension: extension.clone(),
                    mime_type: super::mime_for_extension(&extension).to_owned(),
                    size_bytes: 12,
                    storage_path: storage.to_string_lossy().into_owned(),
                    original_path: src.to_string_lossy().into_owned(),
                    content_hash: hash,
                    copied: true,
                })
            };
        state
            .capture_files_with_seams(&mut reader, &mut copier)
            .expect("injected file set stored");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.starts_with("captured file(s) file-files_")),
            "status reports the path-group id: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "one file row listed after refresh");
        assert_eq!(state.rows[0].kind, "file");

        let detail = HistoryReader::open_file(&state.preview_database_path)
            .expect("open preview store")
            .detail(&state.rows[0].id)
            .expect("read detail")
            .expect("row exists");
        assert_eq!(detail.kind, "file");
        assert!(
            !detail.resource_path.is_empty(),
            "first storage path stored"
        );
        let metadata: serde_json::Value =
            serde_json::from_str(detail.metadata_json.as_deref().expect("metadata")).expect("json");
        assert_eq!(metadata["schemaVersion"], 1);
        assert_eq!(metadata["sizeBytes"], 24);
        assert!(
            metadata["resourcePath"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        let files = parse_file_entries(detail.metadata_json.as_deref());
        assert_eq!(files.len(), 2, "both files round-trip through the reader");
        assert_eq!(files[0].name, "note.txt");
        assert_eq!(files[0].extension, "txt");
        assert_eq!(files[0].mime_type, "text/plain");
        assert_eq!(files[0].size_bytes, 12);
        assert!(files[0].copied);
        assert_eq!(files[1].name, "two.pdf");
        assert_eq!(files[1].mime_type, "application/pdf");

        // Same first storage path reuses the row (path-group dedup, third hash namespace).
        state
            .capture_files_with_seams(&mut reader, &mut copier)
            .expect("recapture reuses");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.starts_with("reused file(s) ")),
            "recapture reports reuse: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "no duplicate file row");
    }

    /// ADR-06 gate first: in the released read-only view neither the reader nor the copier may
    /// run, and no row/resource is created. Bad uri-lists and over-count batches are non-error
    /// statuses with zero writes; `copied` failures abort the batch before the DB write.
    #[test]
    fn capture_files_with_seams_rejects_read_only_and_bad_payloads_without_writes() {
        let scratch = test_support::scratch("file-capture-reject");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view starts with rows loaded from the released DB; capture must not change
        // that snapshot, and neither the reader nor the copier may run.
        let before = state.rows.len();
        let mut called = false;
        let error = state
            .capture_files_with_seams(
                |_mime| {
                    called = true;
                    Some(b"file:///C:/x.txt".to_vec())
                },
                |_root, src: &Path, _cap| -> Result<super::CopiedFile, String> {
                    panic!("copier must not run in read-only view: {}", src.display())
                },
            )
            .expect_err("read-only view refuses file capture");
        assert!(error.contains("preview database"), "{error}");
        assert!(!called, "reader not called when the writable gate refuses");
        assert_eq!(state.rows.len(), before, "no row written in read-only view");

        // Preview view starts empty for this scratch store.
        state.use_preview = true;
        state.refresh();
        assert!(state.rows.is_empty(), "preview store starts empty");
        let mut copier =
            |root: &Path, src: &Path, _cap: u64| -> Result<super::CopiedFile, String> {
                Ok(super::CopiedFile {
                    name: "x".into(),
                    extension: "txt".into(),
                    mime_type: "text/plain".into(),
                    size_bytes: 1,
                    storage_path: root
                        .join("resources")
                        .join("x.txt")
                        .to_string_lossy()
                        .into_owned(),
                    original_path: src.to_string_lossy().into_owned(),
                    content_hash: "h".into(),
                    copied: true,
                })
            };
        for (read, expected) in [
            (None, "no uri-list on clipboard"),
            (Some(b"# only comments".to_vec()), "no local file paths"),
            (
                Some(b"file://remote.host/x".to_vec()),
                "no local file paths",
            ),
        ] {
            state
                .capture_files_with_seams(|_mime| read.clone(), &mut copier)
                .expect("degradation is a status, not an error");
            assert!(
                state
                    .last_action
                    .as_deref()
                    .is_some_and(|s| s.contains(expected)),
                "status names the reason: {:?}",
                state.last_action
            );
        }
        assert_eq!(state.rows.len(), 0, "bad payloads wrote no rows");

        // Over-count batch is refused before the copier runs.
        let many = (0..super::MAX_FILE_ENTRIES + 1)
            .map(|index| format!("file:///C:/f{index}.txt\r\n"))
            .collect::<String>();
        let mut copied = false;
        state
            .capture_files_with_seams(
                |_mime| Some(many.clone().into_bytes()),
                |root: &Path, src: &Path, _cap: u64| -> Result<super::CopiedFile, String> {
                    copied = true;
                    Ok(super::CopiedFile {
                        name: "x".into(),
                        extension: "txt".into(),
                        mime_type: "text/plain".into(),
                        size_bytes: 1,
                        storage_path: root
                            .join("resources")
                            .join("x")
                            .to_string_lossy()
                            .into_owned(),
                        original_path: src.to_string_lossy().into_owned(),
                        content_hash: "h".into(),
                        copied: true,
                    })
                },
            )
            .expect("over-count is a status");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("too many files")),
            "over-count reported: {:?}",
            state.last_action
        );
        assert!(!copied, "copier never ran for an over-count batch");

        // A copy failure aborts before any DB write.
        state
            .capture_files_with_seams(
                |_mime| Some(b"file:///C:/x.txt".to_vec()),
                |_, _, _| Err("refusing symlink source".to_owned()),
            )
            .expect("copy failure is a status");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("refusing symlink source")),
            "copy failure reported: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 0, "failed copy wrote no row");
    }
}
