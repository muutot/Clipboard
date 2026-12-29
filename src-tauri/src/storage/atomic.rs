//! Durable atomic file replacement shared by the JSON config stores.

use std::path::Path;

use super::StorageError;

/// Atomically replaces `target` with the already-written `temporary` file and
/// makes the replacement as durable as the platform allows.
///
/// On Unix the parent directory is `fsync`'d after the rename so the directory
/// entry survives a crash. On Windows the rename uses
/// `MoveFileExW(.., MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`, which
/// asks the filesystem to flush the move before returning. That flag rejects
/// with `ERROR_ACCESS_DENIED` while a reader or attribute query still holds the
/// destination open, so transient Windows sharing errors are retried briefly
/// before reporting failure. On other platforms it falls back to a plain rename.
pub fn replace_file(temporary: &Path, target: &Path) -> Result<(), StorageError> {
    #[cfg(unix)]
    {
        std::fs::rename(temporary, target)?;
        // The rename has already taken effect, so a directory-fsync failure
        // must not be reported as a write failure: callers roll back their
        // in-memory state on Err, which would fork the runtime state from
        // the (already replaced) file on disk. The fsync is a durability
        // enhancement only; degrade to ignoring the error.
        if let Some(parent) = target.parent()
            && let Ok(directory) = std::fs::File::open(parent)
        {
            let _ = directory.sync_all();
        }
        Ok(())
    }

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::time::Duration;

        const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
        const ERROR_ACCESS_DENIED: i32 = 5;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        const ERROR_LOCK_VIOLATION: i32 = 33;
        // MOVEFILE_WRITE_THROUGH reports ERROR_ACCESS_DENIED while another
        // handle keeps the destination open (including ordinary readers and
        // attribute queries such as fs::metadata, even with delete sharing).
        // Give transient scanner/reader handles a short bounded window instead
        // of failing a config or export save on the first collision.
        const RETRY_DELAYS_MS: [u64; 5] = [10, 20, 40, 80, 160];

        unsafe extern "system" {
            fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
        }

        fn wide(path: &Path) -> std::io::Result<Vec<u16>> {
            if path.as_os_str().encode_wide().any(|word| word == 0) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "replacement path contains NUL",
                ));
            }
            let name = path.file_name().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "replacement path has no file name",
                )
            })?;
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            // Canonicalize only the parent to obtain a verbatim long path.
            // Resolving the file itself would rename a symlink's referent.
            Ok(std::fs::canonicalize(parent)?
                .join(name)
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect())
        }

        let existing = wide(temporary)?;
        let new = wide(target)?;
        let mut retry_delays = RETRY_DELAYS_MS.iter();
        loop {
            let result = unsafe {
                MoveFileExW(
                    existing.as_ptr(),
                    new.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            };
            if result != 0 {
                return Ok(());
            }
            let error = std::io::Error::last_os_error();
            let transient = matches!(
                error.raw_os_error(),
                Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
            );
            if !transient {
                return Err(StorageError::Io(error));
            }
            let Some(delay) = retry_delays.next() else {
                return Err(StorageError::Io(error));
            };
            std::thread::sleep(Duration::from_millis(*delay));
        }
    }

    #[cfg(not(any(unix, windows)))]
    {
        std::fs::rename(temporary, target)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_creates_missing_targets_and_preserves_hard_link_aliases() {
        let directory =
            std::env::temp_dir().join(format!("clipboard-atomic-links-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let target = directory.join("target");
        let temporary = directory.join("staging");
        std::fs::write(&temporary, b"first").unwrap();
        replace_file(&temporary, &target).unwrap();
        let alias = directory.join("alias");
        std::fs::hard_link(&target, &alias).unwrap();
        std::fs::write(&temporary, b"second").unwrap();
        replace_file(&temporary, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"second");
        assert_eq!(std::fs::read(&alias).unwrap(), b"first");
        assert!(!temporary.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn replacement_accepts_long_paths_without_a_verbatim_prefix() {
        let directory =
            std::env::temp_dir().join(format!("clipboard-atomic-long-{}", uuid::Uuid::new_v4()));
        let parent = directory.join("a".repeat(100)).join("b".repeat(100));
        std::fs::create_dir_all(&parent).unwrap();
        let temporary = parent.join("staging");
        let target = parent.join("target");
        assert!(temporary.as_os_str().len() > 260);
        std::fs::write(&temporary, b"new").unwrap();
        std::fs::write(&target, b"old").unwrap();
        let result = replace_file(&temporary, &target);
        let bytes = std::fs::read(&target).unwrap();
        let staged = temporary.exists();
        std::fs::remove_dir_all(directory).unwrap();
        assert!(result.is_ok(), "legal long path rejected: {result:?}");
        assert_eq!(bytes, b"new");
        assert!(!staged);
    }

    #[cfg(windows)]
    #[test]
    fn replacement_rejects_nul_in_either_path_without_file_effects() {
        for invalid_source in [true, false] {
            let directory =
                std::env::temp_dir().join(format!("clipboard-atomic-nul-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&directory).unwrap();
            let temporary = directory.join("staging");
            let target = directory.join("target");
            std::fs::write(&temporary, b"new").unwrap();
            std::fs::write(&target, b"old").unwrap();
            let result = if invalid_source {
                replace_file(&directory.join("staging\0suffix"), &target)
            } else {
                replace_file(&temporary, &directory.join("target\0suffix"))
            };
            let bytes = std::fs::read(&target).unwrap();
            let staged = std::fs::read(&temporary);
            std::fs::remove_dir_all(directory).unwrap();
            assert!(result.is_err(), "NUL must not truncate either native path");
            assert_eq!(bytes, b"old");
            assert_eq!(staged.unwrap(), b"new");
        }
    }

    #[cfg(windows)]
    #[test]
    fn replacement_retries_while_a_reader_holds_the_target_open() {
        use std::sync::mpsc;
        use std::time::Duration;

        let directory =
            std::env::temp_dir().join(format!("clipboard-atomic-reader-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let target = directory.join("target");
        let temporary = directory.join("staging");
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&temporary, b"new").unwrap();

        let (opened, open_receipt) = mpsc::channel();
        let reader_path = target.clone();
        let reader = std::thread::spawn(move || {
            // MOVEFILE_WRITE_THROUGH rejects with ERROR_ACCESS_DENIED while a
            // plain reader such as a metadata poll holds the destination open.
            let handle = std::fs::File::open(&reader_path).unwrap();
            opened.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(40));
            drop(handle);
        });

        open_receipt.recv().unwrap();
        let result = replace_file(&temporary, &target);
        reader.join().unwrap();
        let bytes = std::fs::read(&target).unwrap();
        let staged = temporary.exists();
        std::fs::remove_dir_all(directory).unwrap();
        assert!(
            result.is_ok(),
            "transient reader sharing rejected replacement: {result:?}"
        );
        assert_eq!(bytes, b"new");
        assert!(!staged);
    }

    #[test]
    fn replaces_the_target_with_the_temporary_file() {
        let directory =
            std::env::temp_dir().join(format!("clipboard-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let target = directory.join("conf.json");
        let temporary = directory.join(".conf.json.tmp");
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&temporary, b"new").unwrap();

        replace_file(&temporary, &target).unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(!temporary.exists());
        let _ = std::fs::remove_dir_all(&directory);
    }
}
