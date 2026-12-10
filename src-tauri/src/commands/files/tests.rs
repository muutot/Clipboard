//! Unit tests for the icon cache, replacement validation, save-as, and shell
//! commands.

use super::clipboard::{managed_source_path, save_clipboard_item_file_blocking};
use super::icons::{
    app_icon_file_name, build_icon_cache, clear_icon_hash_cache, delete_icon_files_for,
    icon_hash_hits_for, icon_reference_matches,
};
use super::replace::{REPLACE_MAX_SOURCE_BYTES, replace_icon_file_at, validate_replace_source};
use super::shell::{open_external_url, openable_scheme};

use crate::commands::clipboard::ClipboardFilesCopyError;
use crate::domain::{ClipboardItem, ClipboardKind};
use crate::item_operations::{file_metadata_entries, resolve_clipboard_file_paths};
use crate::storage::{ClipboardRepository, Database, StoragePaths};

#[test]
fn app_icon_file_name_uses_icon_key_for_windows_layout() {
    assert_eq!(app_icon_file_name("Google Chrome"), "google_chrome.png");
    assert_eq!(
        app_icon_file_name("Visual Studio Code"),
        "visual_studio_code.png"
    );
    assert_eq!(app_icon_file_name("1Password"), "1password.png");
}

#[test]
fn app_icon_file_name_falls_back_to_hash_when_key_is_empty() {
    let name = app_icon_file_name("!!!");
    assert!(name.ends_with(".png"));
    assert!(name.len() > 4);
}

fn touch(dir: &std::path::Path, name: &str, bytes: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), bytes).unwrap();
}

/// Minimal 1x1 transparent PNG used to prove the decode gate accepts real
/// raster images.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

#[test]
fn replacing_an_icon_with_itself_or_a_hard_link_preserves_the_image() {
    let directory = std::env::temp_dir().join(format!(
        "clipboard-icon-self-replace-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir(&directory).unwrap();
    let target = directory.join("icon.png");
    std::fs::write(&target, TINY_PNG).unwrap();
    replace_icon_file_at(&directory, "icon.png", &target).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), TINY_PNG);
    let alias = directory.join("alias.png");
    std::fs::hard_link(&target, &alias).unwrap();
    replace_icon_file_at(&directory, "icon.png", &alias).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), TINY_PNG);
    assert_eq!(std::fs::read(&alias).unwrap(), TINY_PNG);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn replacing_an_icon_from_a_read_only_source_keeps_source_permissions() {
    let directory =
        std::env::temp_dir().join(format!("clipboard-icon-read-only-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let source = directory.join("source.png");
    std::fs::write(&source, TINY_PNG).unwrap();
    let original_permissions = std::fs::metadata(&source).unwrap().permissions();
    let mut read_only = original_permissions.clone();
    read_only.set_readonly(true);
    std::fs::set_permissions(&source, read_only).unwrap();
    let result = replace_icon_file_at(&directory, "target.png", &source);
    let retained_read_only = std::fs::metadata(&source).unwrap().permissions().readonly();
    let target = std::fs::read(directory.join("target.png"));
    let leftovers: Vec<_> = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .contains(".tmp-")
        })
        .collect();
    // Restore the synthetic fixture's attributes even on the pre-fix failure.
    for path in &leftovers {
        std::fs::set_permissions(path, original_permissions.clone()).unwrap();
    }
    std::fs::set_permissions(&source, original_permissions).unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    assert!(
        result.is_ok(),
        "read-only image replacement failed: {result:?}"
    );
    assert!(retained_read_only);
    assert_eq!(target.unwrap(), TINY_PNG);
    assert!(leftovers.is_empty());
}

#[test]
fn failed_icon_replacement_preserves_the_destination_and_removes_staging() {
    let directory = std::env::temp_dir().join(format!(
        "clipboard-icon-failed-replace-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir(&directory).unwrap();
    let source = directory.join("source.png");
    std::fs::write(&source, TINY_PNG).unwrap();
    let target = directory.join("target.png");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("keep"), b"preserve").unwrap();
    assert!(replace_icon_file_at(&directory, "target.png", &source).is_err());
    assert_eq!(std::fs::read(target.join("keep")).unwrap(), b"preserve");
    assert_eq!(std::fs::read(&source).unwrap(), TINY_PNG);
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
    std::fs::remove_dir_all(directory).unwrap();
}

fn replace_source_dir(label: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("icon-replace-test-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn validate_replace_source_accepts_a_decodable_png() {
    let dir = replace_source_dir("ok");
    touch(&dir, "pick.png", TINY_PNG);
    assert!(validate_replace_source(&dir.join("pick.png")).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn validate_replace_source_rejects_non_image_extension() {
    let dir = replace_source_dir("ext");
    touch(&dir, "notes.txt", b"secret");
    let err = validate_replace_source(&dir.join("notes.txt")).unwrap_err();
    assert!(err.contains("only image files"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn validate_replace_source_rejects_undecodable_raster_bytes() {
    let dir = replace_source_dir("bytes");
    touch(&dir, "fake.png", b"this is not png data");
    let err = validate_replace_source(&dir.join("fake.png")).unwrap_err();
    assert!(err.contains("not a decodable image"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn validate_replace_source_rejects_missing_and_oversized_files() {
    let dir = replace_source_dir("size");
    let missing = validate_replace_source(&dir.join("gone.png")).unwrap_err();
    assert!(missing.contains("not found"));
    let big = vec![0u8; (REPLACE_MAX_SOURCE_BYTES + 1) as usize];
    touch(&dir, "big.png", &big);
    let err = validate_replace_source(&dir.join("big.png")).unwrap_err();
    assert!(err.contains("10 MiB"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn validate_replace_source_checks_ico_magic_and_svg_prolog() {
    let dir = replace_source_dir("magic");
    // Minimal single-image ICO: reserved word, type 1, one entry.
    let mut icon = vec![0u8, 0, 1, 0, 1, 0];
    icon.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    touch(&dir, "app.ico", &icon);
    assert!(validate_replace_source(&dir.join("app.ico")).is_ok());
    touch(&dir, "fake.ico", b"MZ-binary-masquerading-as-icon");
    assert!(validate_replace_source(&dir.join("fake.ico")).is_err());

    touch(&dir, "vector.svg", b"<?xml version=\"1.0\"?><svg></svg>");
    assert!(validate_replace_source(&dir.join("vector.svg")).is_ok());
    touch(&dir, "binary.svg", &[0x89, b'P', b'N', b'G', 0, 1, 2, 3]);
    assert!(validate_replace_source(&dir.join("binary.svg")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

fn save_file_test_project(label: &str) -> std::path::PathBuf {
    let project =
        std::env::temp_dir().join(format!("save-file-test-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&project);
    project
}

#[test]
fn managed_source_path_accepts_a_file_under_the_image_root() {
    let project = save_file_test_project("ok");
    let paths = StoragePaths::initialize(project.clone()).unwrap();
    touch(&paths.images, "a.png", b"img");

    let resolved =
        managed_source_path(&paths, &paths.images.join("a.png").to_string_lossy()).unwrap();

    assert_eq!(resolved.file_name().unwrap(), "a.png");
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn managed_source_path_rejects_a_file_outside_managed_roots() {
    let project = save_file_test_project("outside");
    let paths = StoragePaths::initialize(project.clone()).unwrap();
    touch(&project, "secret.txt", b"secret");

    let err =
        managed_source_path(&paths, &project.join("secret.txt").to_string_lossy()).unwrap_err();

    assert!(err.contains("outside managed storage"), "{err}");
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn managed_source_path_rejects_a_missing_file() {
    let project = save_file_test_project("missing");
    let paths = StoragePaths::initialize(project.clone()).unwrap();

    let err = managed_source_path(&paths, "does-not-exist.png").unwrap_err();

    assert!(err.contains("not found"), "{err}");
    let _ = std::fs::remove_dir_all(&project);
}

fn save_as_fixture() -> (std::path::PathBuf, StoragePaths, Database) {
    let root = std::env::temp_dir().join(format!("clipboard-save-as-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let paths = StoragePaths::initialize(root.clone()).unwrap();
    let database = Database::open(&paths.database).unwrap();
    let source = paths.files.join("captured.bin");
    std::fs::write(&source, b"synthetic captured bytes").unwrap();
    database
        .save_item(&item(
            ClipboardKind::File,
            Some(source.to_string_lossy().into_owned()),
            None,
        ))
        .unwrap();
    (root, paths, database)
}

#[test]
fn save_file_capability_uses_record_bound_managed_authorization() {
    use super::clipboard::{SaveFileCapability, save_file_capability};
    let (root, paths, database) = save_as_fixture();
    assert_eq!(
        save_file_capability(&database, &paths, "id").unwrap(),
        SaveFileCapability::Available
    );
    assert_eq!(
        save_file_capability(&database, &paths, "absent").unwrap(),
        SaveFileCapability::Missing
    );
    let external = root.join("original.bin");
    std::fs::write(&external, b"external synthetic bytes").unwrap();
    database
        .save_item(&item(
            ClipboardKind::File,
            Some(external.to_string_lossy().into_owned()),
            None,
        ))
        .unwrap();
    assert_eq!(
        save_file_capability(&database, &paths, "id").unwrap(),
        SaveFileCapability::External
    );
    let destination = root.join("destination.bin");
    std::fs::write(&destination, b"keep destination").unwrap();
    assert!(
        save_clipboard_item_file_blocking(&database, &paths, "id", &destination.to_string_lossy())
            .is_err()
    );
    assert_eq!(std::fs::read(&destination).unwrap(), b"keep destination");
    std::fs::remove_file(external).unwrap();
    assert_eq!(
        save_file_capability(&database, &paths, "id").unwrap(),
        SaveFileCapability::Missing
    );
    drop(database);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_capability_matches_real_capture_size_and_copy_failure_fallbacks() {
    use super::clipboard::{SaveFileCapability, save_file_capability};
    use crate::commands::capture::store_captured_file_references;
    let (root, paths, database) = save_as_fixture();
    let source = root.join("synthetic-source.txt");
    std::fs::write(&source, b"synthetic file larger than the test copy limit").unwrap();
    let blocker = root.join("not-a-directory");
    std::fs::write(&blocker, b"blocks destination creation").unwrap();
    for (target, limit, expected, copied) in [
        (&paths.files, 0, SaveFileCapability::Available, true),
        (&paths.files, 1, SaveFileCapability::External, false),
        (&blocker, 0, SaveFileCapability::External, false),
    ] {
        let references =
            store_captured_file_references(&[source.to_string_lossy().into_owned()], target, limit);
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].copied, copied);
        database
            .save_item(&item(
                ClipboardKind::File,
                Some(references[0].storage_path.clone()),
                None,
            ))
            .unwrap();
        assert_eq!(
            save_file_capability(&database, &paths, "id").unwrap(),
            expected
        );
    }
    drop(database);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_clipboard_item_file_accepts_existing_source_path_spellings_without_rewriting() {
    let (root, paths, database) = save_as_fixture();
    let source = paths.files.join("captured.bin");
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let destinations = [
        source.clone(),
        paths.files.join("./captured.bin"),
        source.canonicalize().unwrap(),
    ];
    #[cfg(windows)]
    let destinations = {
        let mut destinations = destinations.to_vec();
        destinations.push(paths.files.join("CAPTURED.BIN"));
        destinations
    };
    // Collect every spelling before checking so a failed no-op still exercises
    // the canonical control and proves that the captured body stayed intact.
    let results: Vec<_> = destinations
        .iter()
        .map(|dst| {
            save_clipboard_item_file_blocking(&database, &paths, "id", &dst.to_string_lossy())
        })
        .collect();
    let bytes = std::fs::read(&source).unwrap();
    let modified = std::fs::metadata(&source).unwrap().modified().unwrap();
    drop(database);
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(bytes, b"synthetic captured bytes");
    assert_eq!(modified, old);
    assert!(
        results.iter().all(Result::is_ok),
        "self-save results: {results:?}"
    );
}

#[test]
fn save_clipboard_item_file_copies_to_new_and_existing_other_destinations() {
    let (root, paths, database) = save_as_fixture();
    let destination = root.join("saved.bin");
    save_clipboard_item_file_blocking(&database, &paths, "id", &destination.to_string_lossy())
        .unwrap();
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        b"synthetic captured bytes"
    );
    std::fs::write(&destination, b"previous destination bytes").unwrap();
    save_clipboard_item_file_blocking(&database, &paths, "id", &destination.to_string_lossy())
        .unwrap();
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        b"synthetic captured bytes"
    );
    assert_eq!(
        std::fs::read(paths.files.join("captured.bin")).unwrap(),
        b"synthetic captured bytes"
    );
    drop(database);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_clipboard_item_file_can_export_a_read_only_resource() {
    let (root, paths, database) = save_as_fixture();
    let source = paths.files.join("captured.bin");
    let destination = root.join("saved.bin");
    let original_permissions = std::fs::metadata(&source).unwrap().permissions();
    let mut read_only = original_permissions.clone();
    read_only.set_readonly(true);
    std::fs::set_permissions(&source, read_only).unwrap();
    let result =
        save_clipboard_item_file_blocking(&database, &paths, "id", &destination.to_string_lossy());
    std::fs::set_permissions(&source, original_permissions).unwrap();
    let destination_bytes = std::fs::read(&destination);
    drop(database);
    std::fs::remove_dir_all(root).unwrap();
    assert!(result.is_ok(), "read-only resource save: {result:?}");
    assert_eq!(destination_bytes.unwrap(), b"synthetic captured bytes");
}

#[test]
fn save_clipboard_item_file_preserves_a_hard_linked_source() {
    let (root, paths, database) = save_as_fixture();
    let source = paths.files.join("captured.bin");
    let alias = root.join("saved-alias.bin");
    std::fs::hard_link(&source, &alias).unwrap();
    let result =
        save_clipboard_item_file_blocking(&database, &paths, "id", &alias.to_string_lossy());
    let source_bytes = std::fs::read(&source).unwrap();
    let alias_bytes = std::fs::read(&alias).unwrap();
    drop(database);
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(source_bytes, b"synthetic captured bytes");
    assert_eq!(alias_bytes, source_bytes);
    assert!(result.is_ok(), "hard-linked self-save: {result:?}");
}

#[test]
#[cfg(windows)]
fn save_clipboard_item_file_preserves_a_locked_destination_and_removes_staging() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

    let (root, paths, database) = save_as_fixture();
    let destination = root.join("saved.bin");
    std::fs::write(&destination, b"previous destination bytes").unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&destination)
        .unwrap();
    assert!(
        save_clipboard_item_file_blocking(&database, &paths, "id", &destination.to_string_lossy())
            .is_err()
    );
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        b"previous destination bytes"
    );
    assert_eq!(
        std::fs::read(paths.files.join("captured.bin")).unwrap(),
        b"synthetic captured bytes"
    );
    assert!(!std::fs::read_dir(&root).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".tmp-")
    }));
    drop(held);
    drop(database);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_clipboard_item_file_rejects_relative_directory_and_missing_record_destinations() {
    let (root, paths, database) = save_as_fixture();
    assert!(save_clipboard_item_file_blocking(&database, &paths, "id", "relative.bin").is_err());
    assert!(
        save_clipboard_item_file_blocking(&database, &paths, "id", &root.to_string_lossy())
            .is_err()
    );
    let missing_destination = root.join("not-created.bin");
    assert!(
        save_clipboard_item_file_blocking(
            &database,
            &paths,
            "missing",
            &missing_destination.to_string_lossy()
        )
        .is_err()
    );
    assert!(!missing_destination.exists());
    assert_eq!(
        std::fs::read(paths.files.join("captured.bin")).unwrap(),
        b"synthetic captured bytes"
    );
    drop(database);
    std::fs::remove_dir_all(root).unwrap();
}

fn item(
    kind: ClipboardKind,
    resource_path: Option<String>,
    metadata_json: Option<String>,
) -> ClipboardItem {
    ClipboardItem {
        id: "id".to_string(),
        kind,
        title: "title".to_string(),
        text_content: None,
        html_content: None,
        rtf_content: None,
        resource_path,
        preview_path: None,
        content_hash: "hash".to_string(),
        source_app: None,
        icon_path: None,
        size_bytes: 0,
        created_at_ms: 0,
        last_used_at_ms: None,
        is_favorite: false,
        metadata_json,
    }
}

#[test]
fn resolve_clipboard_file_paths_accepts_an_image_resource() {
    let project = save_file_test_project("media-root");
    let paths = StoragePaths::initialize(project.clone()).unwrap();
    touch(&paths.images, "a.png", b"img");

    let resolved = resolve_clipboard_file_paths(
        &item(
            ClipboardKind::Image,
            Some(paths.images.join("a.png").to_string_lossy().to_string()),
            None,
        ),
        &paths,
        None,
    )
    .unwrap();

    assert_eq!(resolved.len(), 1);
    assert!(resolved[0].ends_with("a.png"));
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn resolve_clipboard_file_paths_prefers_metadata_storage_paths() {
    let project = save_file_test_project("file-list");
    let paths = StoragePaths::initialize(project.clone()).unwrap();
    touch(&paths.files, "a.txt", b"a");
    touch(&paths.files, "b.txt", b"b");
    let metadata = Some(
        serde_json::json!({
            "files": [
                { "storagePath": paths.files.join("a.txt").to_string_lossy().to_string() },
                { "storagePath": paths.files.join("b.txt").to_string_lossy().to_string() },
            ]
        })
        .to_string(),
    );

    let resolved =
        resolve_clipboard_file_paths(&item(ClipboardKind::File, None, metadata), &paths, None)
            .unwrap();

    assert_eq!(resolved.len(), 2);
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn resolve_clipboard_file_paths_restores_the_original_file_name() {
    let project = save_file_test_project("original-name");
    let paths = StoragePaths::initialize(project.clone()).unwrap();
    // The managed copy carries a hash-derived name...
    touch(
        &paths.files,
        "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08.txt",
        b"original content",
    );
    // ...while the user's real file still exists under its original name.
    touch(&project, "my report.txt", b"original content");
    let metadata = Some(
        serde_json::json!({
            "files": [{
                "storagePath": paths.files.join("9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08.txt").to_string_lossy().to_string(),
                "originalPath": project.join("my report.txt").to_string_lossy().to_string(),
            }]
        })
        .to_string(),
    );

    let resolved =
        resolve_clipboard_file_paths(&item(ClipboardKind::File, None, metadata), &paths, None)
            .unwrap();

    assert_eq!(resolved.len(), 1);
    assert_eq!(
        resolved[0].file_name().unwrap().to_string_lossy(),
        "my report.txt"
    );
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn legacy_original_paths_cannot_replace_a_different_managed_body() {
    let project = save_file_test_project("foreign-original");
    let paths = StoragePaths::initialize(project.clone()).unwrap();
    // Equal size plus a difference after the first comparison buffer catches
    // both a size-only identity check and an incomplete streamed comparison.
    let expected = vec![b'a'; 64 * 1024 + 7];
    let mut foreign = expected.clone();
    foreign[64 * 1024 + 1] = b'b';
    touch(&paths.files, "captured.txt", &expected);
    touch(&project, "foreign.txt", &foreign);
    let stored = paths.files.join("captured.txt");
    let original = project.join("foreign.txt");
    let row = persisted_file_item(
        "old-remote",
        "old-remote",
        1,
        stored.to_string_lossy().into_owned(),
        original.to_string_lossy().into_owned(),
    );
    let resolved = resolve_clipboard_file_paths(&row, &paths, None).unwrap();
    assert_eq!(resolved, vec![stored.clone()]);
    assert_eq!(std::fs::read(&resolved[0]).unwrap(), expected);

    // A foreign original-only entry from a skipped remote resource cannot
    // authorize copying a receiver's unrelated file or directory either.
    let mut no_body = row.clone();
    no_body.resource_path = None;
    no_body.metadata_json = Some(
        serde_json::json!({
            "files": [{"storagePath": null, "originalPath": original}]
        })
        .to_string(),
    );
    assert!(matches!(
        resolve_clipboard_file_paths(&no_body, &paths, None),
        Err(ClipboardFilesCopyError::ResourceMissing(_))
    ));
    no_body.metadata_json = Some(
        serde_json::json!({
            "files": [{"storagePath": null, "originalPath": project}]
        })
        .to_string(),
    );
    assert!(matches!(
        resolve_clipboard_file_paths(&no_body, &paths, None),
        Err(ClipboardFilesCopyError::ResourceMissing(_))
    ));
    std::fs::remove_dir_all(project).unwrap();
}

#[test]
fn latest_original_name_cannot_donate_unrelated_file_contents() {
    let project = save_file_test_project("foreign-inherited-original");
    let paths = StoragePaths::initialize(project.clone()).unwrap();
    let database = Database::open_in_memory().unwrap();
    touch(&paths.files, "captured.txt", b"captured");
    touch(&project, "foreign.txt", b"unrelated");
    let storage = paths
        .files
        .join("captured.txt")
        .to_string_lossy()
        .into_owned();
    let old = persisted_file_item(
        "old",
        "old",
        100,
        storage.clone(),
        project.join("missing.txt").to_string_lossy().into_owned(),
    );
    let newer = persisted_file_item(
        "new",
        "new",
        200,
        storage.clone(),
        project.join("foreign.txt").to_string_lossy().into_owned(),
    );
    database.save_item(&old).unwrap();
    database.save_item(&newer).unwrap();
    let resolved = resolve_clipboard_file_paths(&old, &paths, Some(&database)).unwrap();
    assert_eq!(resolved, vec![std::path::PathBuf::from(storage)]);
    std::fs::remove_dir_all(project).unwrap();
}

#[test]
fn resolve_clipboard_file_paths_falls_back_to_storage_when_original_is_gone() {
    let project = save_file_test_project("original-gone");
    let paths = StoragePaths::initialize(project.clone()).unwrap();
    touch(&paths.files, "missing-original.txt", b"content");
    let metadata = Some(
        serde_json::json!({
            "files": [{
                "storagePath": paths.files.join("missing-original.txt").to_string_lossy().to_string(),
                "originalPath": project.join("gone.txt").to_string_lossy().to_string(),
            }]
        })
        .to_string(),
    );

    let resolved =
        resolve_clipboard_file_paths(&item(ClipboardKind::File, None, metadata), &paths, None)
            .unwrap();

    assert_eq!(resolved.len(), 1);
    assert_eq!(
        resolved[0].file_name().unwrap().to_string_lossy(),
        "missing-original.txt"
    );
    let _ = std::fs::remove_dir_all(&project);
}

/// A full file record persisted via the repository, mirroring how the
/// capture pipeline stores one managed copy plus its original location.
fn persisted_file_item(
    id: &str,
    content_hash: &str,
    created_at_ms: i64,
    storage_path: String,
    original_path: String,
) -> ClipboardItem {
    let mut item = item(ClipboardKind::File, Some(storage_path.clone()), None);
    item.id = id.to_owned();
    item.content_hash = content_hash.to_owned();
    item.created_at_ms = created_at_ms;
    item.metadata_json = Some(
        serde_json::json!({
            "files": [{
                "name": original_path.rsplit(['/', '\\']).next().unwrap_or(""),
                "storagePath": storage_path,
                "originalPath": original_path,
            }]
        })
        .to_string(),
    );
    item
}

#[test]
fn resolve_clipboard_file_paths_inherits_the_latest_copied_name() {
    let project = save_file_test_project("latest-name");
    let paths = StoragePaths::initialize(project.clone()).unwrap();
    let database = Database::open_in_memory().unwrap();
    // The managed storage copy (hash-named) still exists...
    touch(&paths.files, "a1b2c3d4.txt", b"same content");
    let storage = paths
        .files
        .join("a1b2c3d4.txt")
        .to_string_lossy()
        .to_string();
    // ...but the first copy's original was renamed away afterwards.
    let stale_original = project.join("Old Name.txt").to_string_lossy().to_string();
    // The most recent copy of the same content lives under a new name.
    let latest_original = project
        .join("Current Name.txt")
        .to_string_lossy()
        .to_string();
    touch(&project, "Current Name.txt", b"same content");

    let old = persisted_file_item(
        "file-old",
        "hash-old",
        100,
        storage.clone(),
        stale_original.clone(),
    );
    let new = persisted_file_item(
        "file-new",
        "hash-new",
        200,
        storage.clone(),
        latest_original.clone(),
    );
    database.save_item(&old).unwrap();
    database.save_item(&new).unwrap();

    let resolved = resolve_clipboard_file_paths(&old, &paths, Some(&database)).unwrap();

    assert_eq!(resolved.len(), 1);
    assert_eq!(
        resolved[0].file_name().unwrap().to_string_lossy(),
        "Current Name.txt"
    );

    // Without a database the stale original falls back to the (non-existent
    // here) managed copy; here it resolves to the managed storage name.
    let fallback = resolve_clipboard_file_paths(&old, &paths, None).unwrap();
    assert_eq!(
        fallback[0].file_name().unwrap().to_string_lossy(),
        "a1b2c3d4.txt"
    );
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn resolve_clipboard_file_paths_accepts_pass_through_absolute_paths() {
    let project = save_file_test_project("passthrough");
    let paths = StoragePaths::initialize(project.clone()).unwrap();
    touch(&project, "large.bin", b"big");
    let original = project.join("large.bin").to_string_lossy().to_string();

    let resolved = resolve_clipboard_file_paths(
        &item(ClipboardKind::File, Some(original), None),
        &paths,
        None,
    )
    .unwrap();

    assert_eq!(resolved.len(), 1);
    assert!(resolved[0].ends_with("large.bin"));
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn resolve_clipboard_file_paths_rejects_text_items_and_missing_files() {
    let project = save_file_test_project("cleanup");
    let paths = StoragePaths::initialize(project.clone()).unwrap();

    assert!(matches!(
        resolve_clipboard_file_paths(&item(ClipboardKind::Text, None, None), &paths, None),
        Err(ClipboardFilesCopyError::Failed(_))
    ));
    // A record whose file vanished is the one case the frontend reports
    // differently, so the distinction has to survive resolution.
    assert!(matches!(
        resolve_clipboard_file_paths(
            &item(ClipboardKind::File, Some("gone.txt".to_string()), None),
            &paths,
            None
        ),
        Err(ClipboardFilesCopyError::ResourceMissing(_))
    ));
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn file_metadata_entries_reads_storage_and_original_path_fields() {
    let metadata = Some(
        r#"{"files":[{"storagePath":"C:\\managed\\a.txt","originalPath":"C:\\docs\\a.txt"},{"path":"C:\\orig\\b.txt"},{"name":"c.txt"}]}"#
            .to_owned(),
    );

    assert_eq!(
        file_metadata_entries(&metadata).unwrap(),
        vec![
            (
                Some("C:\\managed\\a.txt".to_owned()),
                Some("C:\\docs\\a.txt".to_owned())
            ),
            (Some("C:\\orig\\b.txt".to_owned()), None),
        ]
    );
    assert!(file_metadata_entries(&None).is_none());
    assert!(file_metadata_entries(&Some("{}".to_owned())).is_none());
}

#[test]
fn open_external_url_rejects_multibyte_text_without_panicking() {
    // 9 bytes with char boundaries at 0/3/6/9: slicing at byte 7 would
    // panic, so the scheme check must use a char-boundary-safe accessor.
    assert!(open_external_url("中中中".to_owned()).is_err());
    assert!(open_external_url("javascript:alert(1)".to_owned()).is_err());
}

#[test]
fn open_external_url_scheme_allowlist() {
    // Pure check so asserting accepted schemes never launches a handler.
    assert!(openable_scheme("https://example.com"));
    assert!(openable_scheme("HTTP://EXAMPLE.COM"));
    assert!(openable_scheme("mailto:user@example.com"));
    assert!(openable_scheme("tel:+123456789"));
    assert!(!openable_scheme("javascript:alert(1)"));
    assert!(!openable_scheme("file:///etc/passwd"));
    assert!(!openable_scheme(r"C:\Windows\notepad.exe"));
    assert!(!openable_scheme("中中中"));
}

#[test]
fn merged_entries_distinguish_apps_with_icon_orphans_and_iconless_apps() {
    let dir = std::env::temp_dir().join(format!("icon-cache-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    touch(&dir, "google_chrome.png", b"icon1");
    touch(&dir, "orphan_stray.png", b"icon2");

    let apps = vec![
        (
            "Google Chrome".to_owned(),
            Some("google_chrome.png".to_owned()),
        ),
        ("Edge".to_owned(), None),
        ("Notepad".to_owned(), None),
    ];

    let entries = build_icon_cache(&dir, apps);

    let chrome = entries
        .iter()
        .find(|e| e.display_name == "Google Chrome")
        .unwrap();
    assert_eq!(chrome.app_name.as_deref(), Some("Google Chrome"));
    assert_eq!(chrome.icon_name.as_deref(), Some("google_chrome.png"));
    assert_eq!(chrome.size_bytes, 5);
    assert_eq!(chrome.target_icon_name, "google_chrome.png");

    let edge = entries.iter().find(|e| e.display_name == "Edge").unwrap();
    assert_eq!(edge.app_name.as_deref(), Some("Edge"));
    assert_eq!(edge.icon_name, None);
    assert_eq!(edge.size_bytes, 0);
    assert_eq!(edge.first_char, "E");

    let orphan = entries.iter().find(|e| e.app_name.is_none()).unwrap();
    assert_eq!(orphan.display_name, "orphan_stray");
    assert_eq!(orphan.icon_name.as_deref(), Some("orphan_stray.png"));
    assert_eq!(orphan.size_bytes, 5);
    assert_eq!(orphan.target_icon_name, "orphan_stray.png");

    // recorded apps sort before orphan files
    assert_eq!(entries.len(), 4);
    assert_eq!(entries[0].display_name, "Edge");
    assert_eq!(entries[1].display_name, "Google Chrome");
    assert_eq!(entries[2].display_name, "Notepad");
    assert_eq!(entries[3].app_name, None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unchanged_icon_files_reuse_the_memoized_content_hash() {
    clear_icon_hash_cache();
    let dir = std::env::temp_dir().join(format!("icon-hash-memo-test-{}", uuid::Uuid::new_v4()));
    touch(&dir, "sample.png", b"icon-bytes-v1");
    let icon_path = dir.join("sample.png");
    let apps = || vec![("Sample".to_owned(), Some("sample.png".to_owned()))];

    let first = build_icon_cache(&dir, apps());
    let first_hash = first[0].content_hash.clone();
    assert!(first_hash.is_some());
    assert_eq!(icon_hash_hits_for(&icon_path), 0);

    // Same mtime and size: the second build must reuse the cached hash.
    let second = build_icon_cache(&dir, apps());
    assert_eq!(second[0].content_hash, first_hash);
    assert_eq!(icon_hash_hits_for(&icon_path), 1);

    // Different content with a different size must be re-hashed, not reused.
    touch(&dir, "sample.png", b"icon-bytes-v2-with-more-data");
    let third = build_icon_cache(&dir, apps());
    assert_ne!(third[0].content_hash, first_hash);
    assert_eq!(icon_hash_hits_for(&icon_path), 1);

    let _ = std::fs::remove_dir_all(&dir);
    clear_icon_hash_cache();
}

#[test]
fn recorded_non_png_icon_is_listed_by_its_stored_file_name() {
    let dir =
        std::env::temp_dir().join(format!("icon-cache-non-png-test-{}", uuid::Uuid::new_v4()));
    touch(&dir, "firefox.svg", b"<svg></svg>");

    let entries = build_icon_cache(
        &dir,
        vec![("Firefox".to_owned(), Some("firefox.svg".to_owned()))],
    );

    let firefox = entries
        .iter()
        .find(|entry| entry.display_name == "Firefox")
        .unwrap();
    assert_eq!(firefox.icon_name.as_deref(), Some("firefox.svg"));
    assert_eq!(firefox.size_bytes, 11);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deleting_icon_cache_removes_unreferenced_non_png_files_and_preserves_references() {
    let dir = std::env::temp_dir().join(format!(
        "icon-cache-delete-non-png-test-{}",
        uuid::Uuid::new_v4()
    ));
    touch(&dir, "firefox.svg", b"referenced");
    touch(&dir, "orphan.svg", b"orphan");
    let database = Database::open_in_memory().unwrap();
    let mut record = item(ClipboardKind::Text, None, None);
    record.icon_path = Some("firefox.svg".to_owned());
    database.save_item(&record).unwrap();

    let deleted = delete_icon_files_for(
        &database,
        &dir,
        vec!["firefox.svg".to_owned(), "orphan.svg".to_owned()],
    )
    .unwrap();

    assert_eq!(deleted, 1);
    assert!(dir.join("firefox.svg").exists());
    assert!(!dir.join("orphan.svg").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The stored icon reference format differs per platform: Windows and Linux
/// keep the bare file name, macOS the absolute path inside the icons
/// directory. A still referenced icon must be recognized in both formats, and
/// an absolute reference from outside the managed directory must not be.
#[test]
fn icon_references_match_by_name_inside_the_icons_directory() {
    let root = std::env::temp_dir().join(format!(
        "clipboard-icon-reference-{}-{:016x}",
        std::process::id(),
        rand::random::<u64>()
    ));
    let icons = root.join("icons");
    std::fs::create_dir_all(&icons).unwrap();
    let icon = icons.join("example.png");
    std::fs::write(&icon, b"png").unwrap();
    let outside = root.join("outside.png");
    std::fs::write(&outside, b"png").unwrap();

    assert!(icon_reference_matches("example.png", "example.png", &icons));
    assert!(icon_reference_matches(
        icon.to_string_lossy().as_ref(),
        "example.png",
        &icons
    ));
    assert!(!icon_reference_matches("other.png", "example.png", &icons));
    assert!(!icon_reference_matches(
        outside.to_string_lossy().as_ref(),
        "example.png",
        &icons
    ));

    let _ = std::fs::remove_dir_all(&root);
}
