//! Naming and rotation for scheduled local encrypted backups.
//!
//! Scheduled backups use a dedicated, strictly parsed name
//! (`clipboard-auto-YYYYMMDD-HHMMSS[-N].clipbackup`) so rotation can delete
//! only files this feature created. Manual backups and any other file in the
//! chosen folder are never touched.

use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use chrono::{DateTime, Local};

pub(crate) const AUTO_BACKUP_FILE_PREFIX: &str = "clipboard-auto-";
pub(crate) const AUTO_BACKUP_FILE_SUFFIX: &str = ".clipbackup";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ParsedAutoBackupName {
    /// Fixed-width `YYYYMMDD-HHMMSS`, so lexicographic order is chronological.
    stamp: String,
    sequence: u32,
}

fn parse_auto_backup_name(name: &str) -> Option<ParsedAutoBackupName> {
    let core = name
        .strip_prefix(AUTO_BACKUP_FILE_PREFIX)?
        .strip_suffix(AUTO_BACKUP_FILE_SUFFIX)?;
    let mut parts = core.split('-');
    let date = parts.next()?;
    let time = parts.next()?;
    let sequence = match parts.next() {
        None => 1,
        Some(sequence) => sequence
            .parse::<u32>()
            .ok()
            .filter(|sequence| *sequence >= 2)?,
    };
    if parts.next().is_some()
        || date.len() != 8
        || time.len() != 6
        || !date.bytes().all(|byte| byte.is_ascii_digit())
        || !time.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some(ParsedAutoBackupName {
        stamp: format!("{date}-{time}"),
        sequence,
    })
}

/// Returns the scheduled backup file name for `now`, adding a numeric suffix
/// when a backup from the same second already exists.
pub(crate) fn auto_backup_file_name(now: DateTime<Local>, exists: impl Fn(&str) -> bool) -> String {
    let stamp = now.format("%Y%m%d-%H%M%S");
    let base = format!("{AUTO_BACKUP_FILE_PREFIX}{stamp}{AUTO_BACKUP_FILE_SUFFIX}");
    if !exists(&base) {
        return base;
    }
    for sequence in 2u32.. {
        let candidate =
            format!("{AUTO_BACKUP_FILE_PREFIX}{stamp}-{sequence}{AUTO_BACKUP_FILE_SUFFIX}");
        if !exists(&candidate) {
            return candidate;
        }
        if sequence == u32::MAX {
            break;
        }
    }
    // Unreachable in practice (billions of backups in one second); still
    // produce a unique name rather than overwriting an existing backup.
    format!(
        "{AUTO_BACKUP_FILE_PREFIX}{stamp}-{}{AUTO_BACKUP_FILE_SUFFIX}",
        uuid::Uuid::new_v4()
    )
}

/// Chooses which scheduled backup file names to remove so at most `keep`
/// remain. Newest files win; names not produced by [`auto_backup_file_name`]
/// are ignored.
pub(crate) fn auto_backups_to_prune(
    names: impl IntoIterator<Item = String>,
    keep: usize,
) -> Vec<String> {
    let keep = keep.max(1);
    let mut parsed: Vec<(ParsedAutoBackupName, String)> = names
        .into_iter()
        .filter_map(|name| parse_auto_backup_name(&name).map(|parsed| (parsed, name)))
        .collect();
    parsed.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| right.1.cmp(&left.1)));
    parsed
        .into_iter()
        .skip(keep)
        .map(|(_, name)| name)
        .collect()
}

/// Deletes the oldest scheduled backups in `directory` beyond `keep`, leaving
/// every other file untouched. Returns how many files were removed. Rotation
/// failures are logged and never turn a completed backup into a failure.
pub(crate) fn prune_auto_backups(directory: &Path, keep: usize) -> usize {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            crate::log_warn!(
                "[auto-backup] could not list the backup folder for rotation: {error}"
            );
            return 0;
        }
    };
    let names = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok());
    let mut removed = 0;
    for name in auto_backups_to_prune(names, keep) {
        match std::fs::remove_file(directory.join(&name)) {
            Ok(()) => removed += 1,
            Err(error) => {
                crate::log_warn!("[auto-backup] could not remove an old scheduled backup: {error}");
            }
        }
    }
    removed
}

/// Directory entries matching the scheduled-backup naming scheme, sorted
/// newest first. Shared with tests.
#[cfg(test)]
fn listed_auto_backup_paths(directory: &Path) -> Vec<PathBuf> {
    let mut names: Vec<(ParsedAutoBackupName, String)> = std::fs::read_dir(directory)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().unwrap().is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| parse_auto_backup_name(&name).map(|parsed| (parsed, name)))
        .collect();
    names.sort_by(|left, right| right.0.cmp(&left.0));
    names
        .into_iter()
        .map(|(_, name)| directory.join(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn local_time(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(year, month, day, hour, minute, second)
            .single()
            .unwrap()
    }

    #[test]
    fn names_use_local_timestamp_and_add_a_suffix_on_collision() {
        let now = local_time(2027, 1, 2, 15, 30, 45);
        assert_eq!(
            auto_backup_file_name(now, |_| false),
            "clipboard-auto-20270102-153045.clipbackup"
        );
        let base = "clipboard-auto-20270102-153045.clipbackup";
        let second = "clipboard-auto-20270102-153045-2.clipbackup";
        assert_eq!(auto_backup_file_name(now, |name| name == base), second);
        assert_eq!(
            auto_backup_file_name(now, |name| name == base || name == second),
            "clipboard-auto-20270102-153045-3.clipbackup"
        );
    }

    #[test]
    fn pruning_keeps_the_newest_files_and_ignores_other_names() {
        let names = vec![
            "clipboard-auto-20270101-090000.clipbackup".to_owned(),
            "clipboard-auto-20270102-090000.clipbackup".to_owned(),
            "clipboard-auto-20270102-090000-2.clipbackup".to_owned(),
            "clipboard-auto-20270102-090000-10.clipbackup".to_owned(),
            "clipboard.clipbackup".to_owned(),
            "clipboard-auto-manual.clipbackup".to_owned(),
            "clipboard-auto-20270102-090000.clipbackup.bak".to_owned(),
            "other.txt".to_owned(),
        ];
        assert_eq!(
            auto_backups_to_prune(names.clone(), 2),
            vec![
                "clipboard-auto-20270102-090000.clipbackup".to_owned(),
                "clipboard-auto-20270101-090000.clipbackup".to_owned(),
            ]
        );
        assert_eq!(auto_backups_to_prune(names.clone(), 3).len(), 1);
        // A zero keep still keeps the newest backup instead of deleting it.
        assert_eq!(auto_backups_to_prune(names, 0).len(), 3);
    }

    #[test]
    fn rotation_deletes_only_old_scheduled_files() {
        let directory = std::env::temp_dir().join(format!(
            "clipboard-auto-backup-rotation-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        for name in [
            "clipboard-auto-20270101-090000.clipbackup",
            "clipboard-auto-20270101-100000.clipbackup",
            "clipboard-auto-20270101-110000.clipbackup",
            "clipboard.clipbackup",
            "clipboard-auto-notes.clipbackup",
            "notes.txt",
        ] {
            std::fs::write(directory.join(name), b"fixture").unwrap();
        }
        std::fs::create_dir(directory.join("clipboard-auto-20260101-000000.clipbackup")).unwrap();

        assert_eq!(prune_auto_backups(&directory, 2), 1);
        let remaining = listed_auto_backup_paths(&directory);
        let names: Vec<String> = remaining
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec![
                "clipboard-auto-20270101-110000.clipbackup",
                "clipboard-auto-20270101-100000.clipbackup",
            ]
        );
        assert!(directory.join("clipboard.clipbackup").is_file());
        assert!(directory.join("clipboard-auto-notes.clipbackup").is_file());
        assert!(directory.join("notes.txt").is_file());
        assert!(
            directory
                .join("clipboard-auto-20260101-000000.clipbackup")
                .is_dir()
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}
