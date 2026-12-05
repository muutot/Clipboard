//! Where the preview build reads and writes.
//!
//! Two roots, deliberately different (ADR-06):
//!
//! - [`Paths::data_root`] is the preview build's own directory, named for the preview identifier
//!   `com.clipboard.desktop.rune`. The preview never writes into the released app's directory:
//!   two processes sharing one SQLite database and its WAL is how a clipboard history gets
//!   corrupted.
//! - [`Paths::existing_data_root`] is exactly the directory the released app uses, opened
//!   read-only. M0 only reads `conf/conf.json` from it, so the preview window opens at the size,
//!   theme and language the user already chose instead of at a second set of defaults.
//!
//! [`Paths::existing_data_root`] mirrors `resolve_project_directory` in `src-tauri/src/lib.rs`:
//! the executable's own directory when it is writable (a portable install keeps `conf/`, `logs/`
//! and the database beside the executable), otherwise the platform data directory. The preview
//! root differs in one respect: in the portable case it is a subdirectory of that same
//! executable directory rather than the directory itself, so the two builds cannot collide.

use std::path::{Path, PathBuf};

/// The released app's identifier; also its data directory name on every platform.
pub const RELEASE_IDENTIFIER: &str = "com.clipboard.desktop";
/// The preview build's identifier (ADR-06), used for its data directory and its single-instance
/// lock, so both builds can run side by side.
pub const PREVIEW_IDENTIFIER: &str = "com.clipboard.desktop.rune";

/// Environment override for the preview data directory. For tests and for pointing a build at a
/// disposable profile; normal runs do not need it.
pub const DATA_DIR_OVERRIDE: &str = "CLIPBOARD_RUNE_DATA_DIR";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    data_root: PathBuf,
    existing_data_root: PathBuf,
}

impl Paths {
    /// Resolves both roots from this process's own executable.
    pub fn for_current_executable() -> Self {
        let executable_directory = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf));
        let override_dir = std::env::var_os(DATA_DIR_OVERRIDE).filter(|value| !value.is_empty());
        Self::resolve(executable_directory, override_dir.map(PathBuf::from))
    }

    /// Resolves both roots from explicit inputs, so the resolution order is testable without
    /// spawning a process or mutating the environment.
    ///
    /// `executable_directory` is `current_exe().parent()`; `data_root_override` is the
    /// [`DATA_DIR_OVERRIDE`] value when set.
    pub fn resolve(
        executable_directory: Option<PathBuf>,
        data_root_override: Option<PathBuf>,
    ) -> Self {
        let portable = executable_directory
            .as_ref()
            .filter(|directory| directory_is_writable(directory))
            .cloned();

        let existing_data_root = match &portable {
            Some(directory) => directory.clone(),
            None => platform_data_directory(RELEASE_IDENTIFIER)
                .or_else(|| executable_directory.clone())
                .unwrap_or_else(|| PathBuf::from(".")),
        };
        let data_root = match data_root_override {
            Some(directory) => directory,
            None => match &portable {
                Some(directory) => directory.join(PREVIEW_IDENTIFIER),
                None => platform_data_directory(PREVIEW_IDENTIFIER)
                    .unwrap_or_else(|| existing_data_root.join(PREVIEW_IDENTIFIER)),
            },
        };
        Self {
            data_root,
            existing_data_root,
        }
    }

    /// The preview build's own data directory. Created on demand.
    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    /// The released app's data directory. Read-only for this build; may not exist.
    pub fn existing_data_root(&self) -> &Path {
        &self.existing_data_root
    }

    /// `<data_root>/conf/conf.json` 鈥?the preview's own settings file (unused until M3).
    pub fn config_file(&self) -> PathBuf {
        self.data_root.join("conf").join("conf.json")
    }

    /// `<existing_data_root>/conf/conf.json` 鈥?the settings the released build persisted.
    pub fn existing_config_file(&self) -> PathBuf {
        self.existing_data_root.join("conf").join("conf.json")
    }

    /// `<data_root>/logs/clipboard-rune.log`.
    pub fn log_file(&self) -> PathBuf {
        self.data_root.join("logs").join("clipboard-rune.log")
    }
}

/// Whether `directory` can be created and written to. A failed probe is not an error: the caller
/// falls back to the platform data directory.
fn directory_is_writable(directory: &Path) -> bool {
    if std::fs::create_dir_all(directory).is_err() {
        return false;
    }
    let probe = directory.join(format!(
        ".clipboard-rune-write-probe-{}",
        std::process::id()
    ));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn platform_data_directory(identifier: &str) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(|base| PathBuf::from(base).join(identifier))
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join(identifier))
            })
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(identifier)
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
            && !xdg.is_empty()
        {
            return Some(PathBuf::from(xdg).join(identifier));
        }
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".local/share").join(identifier))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        let _ = identifier;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        crate::test_support::scratch(tag)
    }

    #[test]
    fn a_writable_executable_directory_is_the_released_root_but_not_the_preview_root() {
        let directory = temp_dir("portable");
        std::fs::create_dir_all(&directory).expect("create temp dir");

        let paths = Paths::resolve(Some(directory.clone()), None);

        assert_eq!(
            paths.existing_data_root(),
            directory,
            "a portable install keeps its data beside the executable"
        );
        assert_eq!(paths.data_root(), directory.join(PREVIEW_IDENTIFIER));
        assert_ne!(
            paths.data_root(),
            paths.existing_data_root(),
            "the preview must never write where the released app writes"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn config_and_log_files_live_under_their_own_root() {
        let directory = temp_dir("files");
        std::fs::create_dir_all(&directory).expect("create temp dir");
        let paths = Paths::resolve(Some(directory.clone()), None);

        assert!(paths.config_file().starts_with(paths.data_root()));
        assert!(paths.log_file().starts_with(paths.data_root()));
        assert!(
            paths
                .existing_config_file()
                .starts_with(paths.existing_data_root())
        );
        assert_eq!(
            paths.existing_config_file().file_name().unwrap(),
            "conf.json"
        );
        assert_eq!(paths.log_file().file_name().unwrap(), "clipboard-rune.log");
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn the_data_root_override_replaces_only_the_preview_root() {
        let directory = temp_dir("override");
        let override_dir = temp_dir("override-target");
        std::fs::create_dir_all(&directory).expect("create temp dir");

        let paths = Paths::resolve(Some(directory.clone()), Some(override_dir.clone()));

        assert_eq!(paths.data_root(), override_dir);
        assert_eq!(
            paths.existing_data_root(),
            directory,
            "the override must not move the read-only source root"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
