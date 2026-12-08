//! Metadata-only snapshot for the Rune preview build (matrix F61, stage A), plus the stage-B
//! byte-archive core.
//!
//! Stage A scope is deliberately narrow, matching `dsh/rune-backup-contract.md` §4: this module
//! turns the `WriteStore::export_all` document (`{version, schema_version, format, items, tags}`)
//! into a self-describing JSON snapshot and validates that snapshot before it is trusted. Both
//! functions are **pure**: no file I/O, no database access, no shared state.
//!
//! Stage B adds [`create_backup_zip`]: a self-contained ZIP containing `manifest.json`,
//! `records.jsonl` and `resources/<id>.<ext>` entries with per-entry SHA-256 and byte count. It
//! reads only the caller-supplied `export` value and writes only inside the caller-supplied preview
//! `data_root`; it never opens the released database or released data directory.
//!
//! Stage C (read-only slice) adds [`preview_backup_zip`]: a fail-closed, read-only parse of the
//! archive manifest for display. It extracts no bytes and touches no database, data root or
//! released library.
//!
//! Stage D (core write slice) adds [`restore_backup_zip`]: after the same fail-closed preview gate,
//! it verifies every entry's real bytes against the manifest, publishes resource bytes into the
//! caller-supplied **preview** `data_root`, and writes text/link rows through the public
//! [`crate::history_write::WriteStore`] API. It is deliberately **non-atomic**: each row is written
//! in its own transaction, a failed row is counted in [`RestoreReport::failed`], and already
//! published resources are removed on failure. No CLI/GUI entry is provided here.
//!
//! Honest limitations: the archive is **Rune-native**, not the released app's `.clipbackup`
//! (different hash/field shapes, no interoperability). There is no fingerprint/TOCTOU protocol,
//! no quota, no whole-batch rollback, no CLI/GUI entry, and image/file rows cannot be written back
//! by the public `WriteStore` API (their bytes are published, the rows are counted as skipped) —
//! those are later stages. The manifest validators check declared metadata; restore checks real
//! resource bytes.
//!
//! Implementation lives in two sibling modules split along their natural boundary:
//! [`manifest`] (stages A/C — metadata snapshots and read-only manifest previews) and
//! [`restore`] (stages B/D — archive creation and verified restore). Everything that was `pub`
//! before the split is re-exported here, so `clipboard_core::backup::*` is unchanged.

use std::sync::atomic::AtomicU64;

pub mod manifest;
pub mod restore;

pub use manifest::*;
pub use restore::*;

/// Marker that distinguishes a stage-A metadata snapshot from any other export document.
pub const BACKUP_KIND_METADATA_ONLY: &str = "metadata-only";

pub(super) const BACKUP_KIND_KEY: &str = "backup_kind";
pub(super) const ITEM_COUNT_KEY: &str = "item_count";
pub(super) const ITEMS_KEY: &str = "items";
pub(super) const TAGS_KEY: &str = "tags";

/// Kind marker carried by the stage-B byte archive manifest (never `metadata-only`).
pub const BACKUP_KIND_BYTES: &str = "bytes-v1";
/// Format version of the Rune-native ZIP container. Shape changes must bump this.
pub const BACKUP_ZIP_VERSION: u32 = 1;
/// Single output artifact, always written directly under the caller's preview `data_root`.
pub const BACKUP_ZIP_NAME: &str = "backup-v1.zip";
pub(super) const MANIFEST_ENTRY: &str = "manifest.json";
pub(super) const RECORDS_ENTRY: &str = "records.jsonl";
pub(super) const RESOURCE_PREFIX: &str = "resources/";
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Failures while building a Rune byte archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupError {
    InvalidExport(String),
    UnsafeResourcePath(String),
    Io(String),
    Zip(String),
    Json(String),
}

impl std::fmt::Display for BackupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidExport(reason) => write!(f, "invalid backup export: {reason}"),
            Self::UnsafeResourcePath(reason) => write!(f, "unsafe backup resource path: {reason}"),
            Self::Io(reason) => write!(f, "backup I/O failed: {reason}"),
            Self::Zip(reason) => write!(f, "backup ZIP failed: {reason}"),
            Self::Json(reason) => write!(f, "backup JSON failed: {reason}"),
        }
    }
}
impl std::error::Error for BackupError {}
impl From<std::io::Error> for BackupError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}
impl From<zip::result::ZipError> for BackupError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Zip(error.to_string())
    }
}
impl From<serde_json::Error> for BackupError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // These were previously inherited from the parent's logic imports via `use super::*`; the
    // split moved those imports into the child modules, so re-declare them for the tests here.
    use serde_json::{Value, json};
    use sha2::Digest;
    use std::{
        fs,
        io::{Read, Write},
        path::{Path, PathBuf},
        sync::atomic::Ordering,
    };
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn sample_export() -> Value {
        json!({
            "version": 1,
            "schema_version": 1,
            "format": "clipboard-rune-preview",
            "items": [
                {"id": "a", "kind": "text", "text_content": "hello"},
                {"id": "b", "kind": "link", "text_content": "https://example.com"}
            ],
            "tags": {"a": ["work"], "b": []}
        })
    }

    #[test]
    fn create_snapshot_marks_kind_and_count_and_keeps_payload_verbatim() {
        let export = sample_export();
        let snapshot = create_metadata_snapshot(&export);
        assert_eq!(snapshot["backup_kind"], json!(BACKUP_KIND_METADATA_ONLY));
        assert_eq!(snapshot["item_count"], json!(2));
        assert_eq!(snapshot["items"], export["items"]);
        assert_eq!(snapshot["tags"], export["tags"]);
        assert_eq!(snapshot["format"], export["format"]);
        assert_eq!(snapshot["version"], export["version"]);
        // Pure function: the input document is untouched.
        assert_eq!(export, sample_export());
    }

    #[test]
    fn validate_accepts_a_snapshot_created_from_an_export() {
        let snapshot = create_metadata_snapshot(&sample_export());
        assert!(validate_metadata_snapshot(&snapshot).is_ok());

        let empty = json!({"items": [], "tags": {}});
        let empty_snapshot = create_metadata_snapshot(&empty);
        assert_eq!(empty_snapshot["item_count"], json!(0));
        assert!(validate_metadata_snapshot(&empty_snapshot).is_ok());
    }

    #[test]
    fn validate_rejects_item_count_mismatch() {
        let mut snapshot = create_metadata_snapshot(&sample_export());
        snapshot["item_count"] = json!(3);
        let error = validate_metadata_snapshot(&snapshot).unwrap_err();
        assert!(error.contains("item_count"), "{error}");

        snapshot["item_count"] = json!(1);
        assert!(validate_metadata_snapshot(&snapshot).is_err());
    }

    #[test]
    fn validate_rejects_missing_wrong_typed_and_wrong_kind_fields() {
        let valid = create_metadata_snapshot(&sample_export());

        let mut missing_kind = valid.clone();
        missing_kind
            .as_object_mut()
            .unwrap()
            .remove(BACKUP_KIND_KEY);
        assert!(validate_metadata_snapshot(&missing_kind).is_err());

        let mut wrong_kind = valid.clone();
        wrong_kind[BACKUP_KIND_KEY] = json!("full");
        assert!(validate_metadata_snapshot(&wrong_kind).is_err());

        let mut missing_count = valid.clone();
        missing_count
            .as_object_mut()
            .unwrap()
            .remove(ITEM_COUNT_KEY);
        assert!(validate_metadata_snapshot(&missing_count).is_err());

        let mut string_count = valid.clone();
        string_count[ITEM_COUNT_KEY] = json!("2");
        assert!(validate_metadata_snapshot(&string_count).is_err());

        let mut negative_count = valid.clone();
        negative_count[ITEM_COUNT_KEY] = json!(-1);
        assert!(validate_metadata_snapshot(&negative_count).is_err());

        let mut missing_items = valid.clone();
        missing_items.as_object_mut().unwrap().remove(ITEMS_KEY);
        assert!(validate_metadata_snapshot(&missing_items).is_err());

        let mut non_array_items = valid;
        non_array_items[ITEMS_KEY] = json!({"0": "not an array"});
        assert!(validate_metadata_snapshot(&non_array_items).is_err());
    }

    #[test]
    fn missing_items_in_export_cannot_become_a_valid_snapshot() {
        // `export_all` always emits an array; a malformed export must not be laundered into a
        // snapshot that passes validation with a zero count.
        let snapshot = create_metadata_snapshot(&json!({"version": 1}));
        assert!(validate_metadata_snapshot(&snapshot).is_err());
    }

    #[test]
    fn snapshot_summary_returns_kind_and_count_for_valid_snapshot() {
        let snapshot = create_metadata_snapshot(&sample_export());
        assert_eq!(
            snapshot_summary(&snapshot),
            Some((BACKUP_KIND_METADATA_ONLY.to_owned(), 2))
        );

        let empty = create_metadata_snapshot(&json!({"items": [], "tags": {}}));
        assert_eq!(
            snapshot_summary(&empty),
            Some((BACKUP_KIND_METADATA_ONLY.to_owned(), 0))
        );
    }

    #[test]
    fn snapshot_summary_is_none_for_invalid_or_unvalidated_metadata() {
        // A bare export document (no backup_kind) must not yield a summary.
        assert_eq!(snapshot_summary(&sample_export()), None);

        let valid = create_metadata_snapshot(&sample_export());

        let mut mismatch = valid.clone();
        mismatch[ITEM_COUNT_KEY] = json!(99);
        assert_eq!(snapshot_summary(&mismatch), None);

        let mut wrong_kind = valid.clone();
        wrong_kind[BACKUP_KIND_KEY] = json!("full");
        assert_eq!(snapshot_summary(&wrong_kind), None);

        let mut missing_kind = valid;
        missing_kind
            .as_object_mut()
            .unwrap()
            .remove(BACKUP_KIND_KEY);
        assert_eq!(snapshot_summary(&missing_kind), None);

        // Pure function: the input value is untouched.
        let original = create_metadata_snapshot(&sample_export());
        let inspected = original.clone();
        let _ = snapshot_summary(&inspected);
        assert_eq!(inspected, original);
    }

    // ---- Stage B: byte archive ----

    use std::sync::atomic::AtomicUsize;

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(tag: &str) -> Self {
            // Stay inside the Cargo target tree: sandboxed test runners may deny writes to the
            // OS temp directory even though an interactive shell can create files there.
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/backup-ut")
                .join(format!(
                    "{tag}-{}-{}",
                    std::process::id(),
                    NEXT_DIR.fetch_add(1, Ordering::Relaxed)
                ));
            fs::create_dir_all(&path).expect("create temp data root");
            // Canonicalize so test-supplied resource paths never carry their own `..`.
            Self(fs::canonicalize(&path).expect("canonicalize temp data root"))
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn export_with(items: Vec<Value>) -> Value {
        json!({
            "version": 1,
            "schema_version": 1,
            "format": "clipboard-rune-preview",
            "items": items,
            "tags": {}
        })
    }

    fn read_entry(archive: &mut zip::ZipArchive<fs::File>, name: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        archive
            .by_name(name)
            .unwrap_or_else(|error| panic!("missing ZIP entry {name}: {error}"))
            .read_to_end(&mut bytes)
            .expect("read ZIP entry");
        bytes
    }

    fn manifest_from(archive: &mut zip::ZipArchive<fs::File>) -> Value {
        serde_json::from_slice(&read_entry(archive, MANIFEST_ENTRY)).expect("parse manifest")
    }

    #[test]
    fn stage_b_round_trip_preserves_bytes_and_rewrites_resource_paths() {
        let root = TempRoot::new("round-trip");
        let image = root.path().join("pic.png");
        let payload = b"\x89PNG\r\n\x1a\nrune-stage-b-bytes";
        fs::write(&image, payload).unwrap();
        let export = export_with(vec![json!({
            "id": "img-1",
            "kind": "image",
            "resource_path": image.to_string_lossy(),
            "preview_path": "C:/released/preview.png",
            "icon_path": "C:/released/icon.png",
            "metadata_json": "{}"
        })]);

        let zip_path = create_backup_zip(&export, root.path()).unwrap();
        assert_eq!(zip_path, root.path().join(BACKUP_ZIP_NAME));

        let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().unwrap().to_string())
            .collect();
        assert!(names.contains(&MANIFEST_ENTRY.to_owned()));
        assert!(names.contains(&RECORDS_ENTRY.to_owned()));

        let resource_names: Vec<&String> = names
            .iter()
            .filter(|name| name.starts_with(RESOURCE_PREFIX))
            .collect();
        assert_eq!(resource_names.len(), 1);
        let entry_name = resource_names[0].clone();
        assert!(!entry_name.contains("pic.png"));
        assert!(!entry_name.contains(&root.path().to_string_lossy().into_owned()));
        assert_eq!(read_entry(&mut archive, &entry_name), payload.to_vec());

        let records = read_entry(&mut archive, RECORDS_ENTRY);
        let record: Value = serde_json::from_slice(&records).unwrap();
        assert_eq!(record["resource_path"], json!(entry_name));
        assert_eq!(record["preview_path"], Value::Null);
        assert_eq!(record["icon_path"], Value::Null);
    }

    #[test]
    fn stage_b_missing_resource_keeps_the_record_without_bytes() {
        let root = TempRoot::new("missing");
        let missing = root.path().join("gone.png");
        let export = export_with(vec![json!({
            "id": "gone",
            "kind": "image",
            "resource_path": missing.to_string_lossy(),
            "metadata_json": "{}"
        })]);

        let zip_path = create_backup_zip(&export, root.path()).unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(zip_path).unwrap()).unwrap();
        let has_resource = (0..archive.len()).any(|index| {
            archive
                .by_index(index)
                .unwrap()
                .name()
                .unwrap()
                .starts_with(RESOURCE_PREFIX)
        });
        assert!(!has_resource);
        let records = read_entry(&mut archive, RECORDS_ENTRY);
        assert_eq!(records.iter().filter(|byte| **byte == b'\n').count(), 1);
        let record: Value = serde_json::from_slice(&records).unwrap();
        assert_eq!(record["resource_path"], Value::Null);
        let manifest = manifest_from(&mut archive);
        assert_eq!(manifest["item_count"], json!(1));
        assert_eq!(manifest["resource_count"], json!(0));
    }

    #[test]
    fn stage_b_parent_dir_and_outside_root_paths_are_rejected() {
        let root = TempRoot::new("traversal");
        let sibling = root.path().parent().unwrap().join(format!(
            "rune-backup-outside-{}.txt",
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&sibling, b"secret").unwrap();

        for path in [
            format!("../{}", sibling.file_name().unwrap().to_string_lossy()),
            sibling.to_string_lossy().into_owned(),
        ] {
            let export = export_with(vec![json!({
                "id": "bad",
                "kind": "image",
                "resource_path": path,
                "metadata_json": "{}"
            })]);
            let error = create_backup_zip(&export, root.path()).unwrap_err();
            assert!(
                matches!(error, BackupError::UnsafeResourcePath(_)),
                "{error}"
            );
            assert!(!root.path().join(BACKUP_ZIP_NAME).exists());
        }
        fs::remove_file(&sibling).unwrap();
    }

    #[test]
    fn stage_b_symlinks_and_non_regular_sources_are_excluded() {
        let root = TempRoot::new("symlink");
        let canonical_root = fs::canonicalize(root.path()).unwrap();
        let inside = canonical_root.join("real.txt");

        // The admission gate is probed with explicit states: real symlink creation needs admin
        // rights on Windows, but the decision that drops symlinks is identical either way.
        assert_eq!(
            admit_source(
                Path::new("real.txt"),
                Some(&inside),
                &canonical_root,
                SourceState::Symlink
            ),
            Admission::Skip
        );
        assert_eq!(
            admit_source(
                Path::new("real.txt"),
                Some(&inside),
                &canonical_root,
                SourceState::Directory
            ),
            Admission::Skip
        );
        assert_eq!(
            admit_source(
                Path::new("real.txt"),
                Some(&inside),
                &canonical_root,
                SourceState::RegularFile
            ),
            Admission::Archive
        );
        assert!(matches!(
            admit_source(
                Path::new("../real.txt"),
                Some(&inside),
                &canonical_root,
                SourceState::RegularFile
            ),
            Admission::Reject(_)
        ));
        let outside = canonical_root.parent().unwrap().join("outside.txt");
        assert!(matches!(
            admit_source(
                Path::new("outside.txt"),
                Some(&outside),
                &canonical_root,
                SourceState::RegularFile
            ),
            Admission::Reject(_)
        ));

        // End-to-end: a directory is a non-regular source, so it contributes no bytes.
        let directory = root.path().join("a-directory");
        fs::create_dir(&directory).unwrap();
        let export = export_with(vec![json!({
            "id": "dir",
            "kind": "file",
            "resource_path": directory.to_string_lossy(),
            "metadata_json": "{}"
        })]);
        let zip_path = create_backup_zip(&export, root.path()).unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(zip_path).unwrap()).unwrap();
        assert!(!(0..archive.len()).any(|index| {
            archive
                .by_index(index)
                .unwrap()
                .name()
                .unwrap()
                .starts_with(RESOURCE_PREFIX)
        }));
    }

    #[test]
    fn stage_b_manifest_sha256_and_size_match_extracted_bytes() {
        let root = TempRoot::new("sha256");
        let image = root.path().join("a.png");
        let pdf = root.path().join("b.pdf");
        fs::write(&image, b"first resource payload").unwrap();
        fs::write(&pdf, b"second resource payload").unwrap();
        let export = export_with(vec![
            json!({
                "id": "img",
                "kind": "image",
                "resource_path": image.to_string_lossy(),
                "metadata_json": json!({"files":[
                    {"name": "b.pdf", "extension": "pdf", "storagePath": pdf.to_string_lossy()}
                ]}).to_string()
            }),
            json!({"id": "txt", "kind": "text", "text_content": "hello"}),
        ]);

        let zip_path = create_backup_zip(&export, root.path()).unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(zip_path).unwrap()).unwrap();
        let manifest = manifest_from(&mut archive);
        assert_eq!(manifest["backup_kind"], json!(BACKUP_KIND_BYTES));
        assert_eq!(manifest["item_count"], json!(2));
        assert_eq!(manifest["resource_count"], json!(2));

        let entries = manifest["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 3); // two resources + records.jsonl
        let mut names = std::collections::HashSet::new();
        for entry in entries {
            let name = entry["name"].as_str().unwrap();
            assert!(names.insert(name.to_owned()), "duplicate ZIP entry {name}");
            let bytes = read_entry(&mut archive, name);
            assert_eq!(entry["bytes"], json!(bytes.len() as u64));
            assert_eq!(
                entry["sha256"],
                json!(hex_encode(<sha2::Sha256 as Digest>::digest(&bytes)))
            );
        }
    }

    #[test]
    fn stage_b_malformed_export_is_rejected_before_publishing_an_archive() {
        let root = TempRoot::new("invalid");
        let error = create_backup_zip(&json!({"version": 1}), root.path()).unwrap_err();
        assert!(matches!(error, BackupError::InvalidExport(_)), "{error}");
        assert!(!root.path().join(BACKUP_ZIP_NAME).exists());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    // ---- Stage C: read-only manifest preview ----

    fn stage_c_manifest() -> Value {
        json!({
            "version": BACKUP_ZIP_VERSION,
            "backup_kind": BACKUP_KIND_BYTES,
            "item_count": 1,
            "resource_count": 0,
            "entries": [{
                "name": RECORDS_ENTRY,
                "bytes": 42,
                "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
            }]
        })
    }

    fn write_preview_zip(path: &Path, manifest: &Value) {
        let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
        let encoded = serde_json::to_vec(manifest).unwrap();
        zip.start_file(MANIFEST_ENTRY, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&encoded).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn stage_c_preview_matches_created_archive_manifest() {
        // Read-only preview of a real archive: every declared field must round-trip exactly.
        let root = crate::test_support::scratch("preview-roundtrip");
        let image = root.join("pic.png");
        fs::write(&image, b"preview payload").unwrap();
        let export = export_with(vec![json!({
            "id": "img-1",
            "kind": "image",
            "resource_path": image.to_string_lossy(),
            "metadata_json": "{}"
        })]);
        let zip_path = create_backup_zip(&export, &root).unwrap();

        let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
        let declared = manifest_from(&mut archive);
        drop(archive);

        let preview = preview_backup_zip(&zip_path).unwrap();
        assert_eq!(preview.backup_kind, BACKUP_KIND_BYTES);
        assert_eq!(preview.item_count, 1);
        assert_eq!(preview.resource_count, 1);
        assert_eq!(preview.entries.len(), 2);
        assert_eq!(declared["item_count"], json!(preview.item_count));
        assert_eq!(declared["resource_count"], json!(preview.resource_count));
        let expected: Vec<BackupEntrySummary> = declared["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| BackupEntrySummary {
                name: entry["name"].as_str().unwrap().to_owned(),
                bytes: entry["bytes"].as_u64().unwrap(),
                sha256: entry["sha256"].as_str().unwrap().to_owned(),
            })
            .collect();
        assert_eq!(preview.entries, expected);
        // A preview must not modify the archive on disk.
        assert!(zip_path.exists());
    }

    #[test]
    fn stage_c_preview_rejects_tampered_backup_kind() {
        let root = crate::test_support::scratch("preview-kind");
        let path = root.join("bad-kind.zip");
        let mut manifest = stage_c_manifest();
        manifest["backup_kind"] = json!("full");
        write_preview_zip(&path, &manifest);

        let error = preview_backup_zip(&path).unwrap_err();
        assert!(matches!(error, BackupError::InvalidExport(_)), "{error}");
        assert!(error.to_string().contains("backup_kind"));
    }

    #[test]
    fn stage_c_preview_rejects_traversal_entry_name() {
        let root = crate::test_support::scratch("preview-traversal");
        for bad_name in [
            "../evil.png",
            "/abs/evil.png",
            "resources\\evil.png",
            "C:/evil.png",
        ] {
            let path = root.join(format!(
                "traversal-{}.zip",
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            let manifest = json!({
                "version": BACKUP_ZIP_VERSION,
                "backup_kind": BACKUP_KIND_BYTES,
                "item_count": 1,
                "resource_count": 1,
                "entries": [
                    {"name": RECORDS_ENTRY, "bytes": 0,
                     "sha256": "0000000000000000000000000000000000000000000000000000000000000000"},
                    {"name": bad_name, "bytes": 0,
                     "sha256": "0000000000000000000000000000000000000000000000000000000000000000"}
                ]
            });
            write_preview_zip(&path, &manifest);
            let error = preview_backup_zip(&path).unwrap_err();
            assert!(
                matches!(error, BackupError::InvalidExport(_)),
                "{error} for {bad_name}"
            );
        }
    }

    #[test]
    fn stage_c_preview_rejects_invalid_sha256_format() {
        let root = crate::test_support::scratch("preview-sha256");
        for bad_hash in [
            "not-a-hash",
            "ABCDEF",
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0",
        ] {
            let path = root.join(format!(
                "sha-{}.zip",
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            let mut manifest = stage_c_manifest();
            manifest["entries"][0]["sha256"] = json!(bad_hash);
            write_preview_zip(&path, &manifest);
            let error = preview_backup_zip(&path).unwrap_err();
            assert!(
                matches!(error, BackupError::InvalidExport(_)),
                "{error} for {bad_hash}"
            );
            assert!(error.to_string().contains("sha256"), "{error}");
        }
    }

    #[test]
    fn stage_c_preview_rejects_non_zip_file() {
        let root = crate::test_support::scratch("preview-not-zip");
        let path = root.join("plain.txt");
        fs::write(&path, b"this is not a zip archive").unwrap();
        let error = preview_backup_zip(&path).unwrap_err();
        assert!(matches!(error, BackupError::Zip(_)), "{error}");
    }

    // ---- Stage D: core write restore ----

    /// Rebuild a ZIP in place, applying `mutate` to its manifest while keeping every other entry
    /// byte-identical. Used to simulate a tampered manifest without changing the real bytes.
    fn rebuild_zip_with_manifest(path: &Path, mut mutate: impl FnMut(&mut Value)) {
        let mut archive = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            entries.push((name, bytes));
        }
        drop(archive);

        let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
        for (name, bytes) in entries {
            let payload = if name == MANIFEST_ENTRY {
                let mut manifest: Value = serde_json::from_slice(&bytes).unwrap();
                mutate(&mut manifest);
                serde_json::to_vec(&manifest).unwrap()
            } else {
                bytes
            };
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(&payload).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn stage_d_restore_round_trip_writes_rows_tags_and_resource_bytes() {
        let source = TempRoot::new("restore-source");
        let image = source.path().join("pic.png");
        let payload = b"\x89PNG\r\n\x1a\nstage-d-restore-bytes";
        fs::write(&image, payload).unwrap();
        let export = json!({
            "version": 1,
            "schema_version": 1,
            "format": "clipboard-rune-preview",
            "items": [
                {"id": "img-1", "kind": "image", "resource_path": image.to_string_lossy(), "metadata_json": "{}"},
                {"id": "txt-1", "kind": "text", "text_content": "  hello restore  ", "source_app": "test", "metadata_json": "{}"}
            ],
            "tags": {"txt-1": ["work", "rune"]}
        });
        let zip_path = create_backup_zip(&export, source.path()).unwrap();

        let target = TempRoot::new("restore-target");
        let report = restore_backup_zip(&zip_path, target.path()).unwrap();
        assert_eq!(report.restored, 1, "{report:?}");
        assert_eq!(report.skipped, 1, "{report:?}"); // image rows have no public write API
        assert_eq!(report.failed, 0, "{report:?}");

        let store = crate::history_write::WriteStore::open(target.path()).unwrap();
        let exported = store.export_all().unwrap();
        let items = exported["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["text_content"], json!("hello restore")); // capture trims
        let id = items[0]["id"].as_str().unwrap();
        assert_eq!(exported["tags"][id], json!(["rune", "work"])); // export_all orders tags

        let resources_dir = target.path().join("resources");
        let published: Vec<PathBuf> = fs::read_dir(&resources_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(published.len(), 1);
        assert_eq!(fs::read(&published[0]).unwrap(), payload.to_vec());
    }

    #[test]
    fn stage_d_restore_rejects_tampered_sha256_with_zero_writes() {
        let source = TempRoot::new("restore-tamper-src");
        let image = source.path().join("a.png");
        fs::write(&image, b"original bytes").unwrap();
        let export = export_with(vec![
            json!({
                "id": "img",
                "kind": "image",
                "resource_path": image.to_string_lossy(),
                "metadata_json": "{}"
            }),
            json!({"id": "txt", "kind": "text", "text_content": "hello", "metadata_json": "{}"}),
        ]);
        let zip_path = create_backup_zip(&export, source.path()).unwrap();
        rebuild_zip_with_manifest(&zip_path, |manifest| {
            for entry in manifest["entries"].as_array_mut().unwrap().iter_mut() {
                if entry["name"].as_str().unwrap().starts_with(RESOURCE_PREFIX) {
                    entry["sha256"] =
                        json!("1111111111111111111111111111111111111111111111111111111111111111");
                    break;
                }
            }
        });

        let target = TempRoot::new("restore-tamper-target");
        let error = restore_backup_zip(&zip_path, target.path()).unwrap_err();
        assert!(matches!(error, BackupError::InvalidExport(_)), "{error}");
        assert!(error.to_string().contains("sha256"), "{error}");
        assert!(!target.path().join("resources").exists());
        assert!(!target.path().join("storage").exists());
    }

    #[test]
    fn stage_d_restore_rejects_traversal_entry_with_zero_writes() {
        let root = crate::test_support::scratch("restore-traversal");
        let path = root.join("evil.zip");
        let hash = "0000000000000000000000000000000000000000000000000000000000000000";
        let manifest = json!({
            "version": BACKUP_ZIP_VERSION,
            "backup_kind": BACKUP_KIND_BYTES,
            "item_count": 1,
            "resource_count": 1,
            "entries": [
                {"name": RECORDS_ENTRY, "bytes": 0, "sha256": hash},
                {"name": "../evil.png", "bytes": 0, "sha256": hash}
            ]
        });
        write_preview_zip(&path, &manifest);

        let target = TempRoot::new("restore-traversal-target");
        let error = restore_backup_zip(&path, target.path()).unwrap_err();
        assert!(matches!(error, BackupError::InvalidExport(_)), "{error}");
        assert!(!target.path().join("resources").exists());
        assert!(!target.path().join("storage").exists());
    }

    #[test]
    fn stage_d_restore_without_resources_keeps_row_and_succeeds() {
        let source = TempRoot::new("restore-missing-src");
        let missing = source.path().join("gone.png");
        let export = export_with(vec![
            json!({
                "id": "gone",
                "kind": "image",
                "resource_path": missing.to_string_lossy(),
                "metadata_json": "{}"
            }),
            json!({"id": "txt", "kind": "text", "text_content": "still here", "metadata_json": "{}"}),
        ]);
        let zip_path = create_backup_zip(&export, source.path()).unwrap();

        let target = TempRoot::new("restore-missing-target");
        let report = restore_backup_zip(&zip_path, target.path()).unwrap();
        assert_eq!(report.restored, 1, "{report:?}");
        assert_eq!(report.skipped, 1, "{report:?}");
        assert_eq!(report.failed, 0, "{report:?}");

        let resources_dir = target.path().join("resources");
        assert_eq!(fs::read_dir(&resources_dir).unwrap().count(), 0);
        let store = crate::history_write::WriteStore::open(target.path()).unwrap();
        let exported = store.export_all().unwrap();
        assert_eq!(exported["items"].as_array().unwrap().len(), 1);
        assert_eq!(exported["items"][0]["text_content"], json!("still here"));
    }
}
