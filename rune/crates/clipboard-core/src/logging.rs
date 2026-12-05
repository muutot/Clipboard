//! A small file logger for the preview build.
//!
//! The Tauri build redirects the process's stderr handle into `logs/clipboard.log`
//! (`src-tauri/src/logging.rs`) because a release GUI process has no console. Rune's app is also
//! a GUI process, so the preview writes its own file directly instead of relying on a console
//! that will not be there.
//!
//! Deliberately simpler than the Tauri logger: one file under the preview root, capped by
//! truncation rather than rotation, no global state and no stderr redirection. M0 needs to answer
//! "did the shell start, and with which config?" 鈥?not to be a diagnostics channel for workers
//! that do not exist yet.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::Local;

/// Truncate once the file passes this size. Long-running tray sessions must not grow the log
/// without bound, and the preview is meant to be left running.
const MAX_LOG_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
        }
    }

    /// Parses the released build's `general.logLevel`. Unknown values become [`Level::Info`], so
    /// a stray config entry can never silence diagnostics.
    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "error" => Self::Error,
            "warn" | "warning" => Self::Warn,
            "debug" => Self::Debug,
            _ => Self::Info,
        }
    }
}

/// A log destination under the preview data directory.
///
/// `file` is `None` when the log could not be opened; the app still starts, but diagnostics go
/// nowhere. This is deliberate: a read-only portable folder must not prevent the window from
/// opening.
pub struct Logger {
    path: PathBuf,
    threshold: Level,
    /// Serializes writes: several threads (UI, tray, background work) log.
    file: Mutex<Option<std::fs::File>>,
}

impl Logger {
    /// Opens (creating) `<data_root>/logs/clipboard-rune.log`.
    ///
    /// Returns `None` when the directory or file cannot be created: a missing log file must not
    /// stop the app from starting.
    pub fn open(paths: &crate::paths::Paths, threshold: Level) -> Option<Self> {
        let path = paths.log_file();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok()?;
        }
        truncate_if_oversized(&path);
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        // The session marker is written regardless of the configured threshold: even an
        // `error`-only session must leave evidence that the preview started and when.
        if let Some(handle) = file.as_mut() {
            let now = timestamp();
            let _ = writeln!(handle, "[{now}] [INFO] session started {now}");
        }
        let logger = Self {
            path,
            threshold,
            file: Mutex::new(file),
        };
        Some(logger)
    }

    /// A logger that drops every line. Used when the log file cannot be created, so callers do
    /// not need an `Option<Logger>` threaded through startup.
    pub fn disabled() -> Self {
        Self {
            path: PathBuf::new(),
            threshold: Level::Error,
            file: Mutex::new(None),
        }
    }

    /// The active log path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn threshold(&self) -> Level {
        self.threshold
    }

    pub fn set_threshold(&mut self, threshold: Level) {
        self.threshold = threshold;
    }

    /// Writes one line when `level` is at or above the threshold.
    pub fn log(&self, level: Level, message: &str) {
        if level > self.threshold {
            return;
        }
        let line = format!("[{}] [{}] {message}\n", timestamp(), level.label());
        if let Ok(mut guard) = self.file.lock()
            && let Some(file) = guard.as_mut()
        {
            // A failed write is not worth a panic in a diagnostics path.
            let _ = file.write_all(line.as_bytes());
        }
    }

    pub fn error(&self, message: &str) {
        self.log(Level::Error, message);
    }

    pub fn warn(&self, message: &str) {
        self.log(Level::Warn, message);
    }

    pub fn info(&self, message: &str) {
        self.log(Level::Info, message);
    }

    pub fn debug(&self, message: &str) {
        self.log(Level::Debug, message);
    }
}

fn truncate_if_oversized(path: &Path) {
    let oversized = std::fs::metadata(path)
        .map(|meta| meta.len() > MAX_LOG_BYTES)
        .unwrap_or(false);
    if !oversized {
        return;
    }
    // Truncate in place: the append handle always writes at end-of-file, so after truncation
    // logging simply restarts at offset 0.
    let _ = OpenOptions::new().write(true).truncate(true).open(path);
}

fn timestamp() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::Paths;

    fn temp_dir(tag: &str) -> PathBuf {
        crate::test_support::scratch(tag)
    }

    #[test]
    fn writes_a_session_marker_and_respects_the_threshold() {
        let directory = temp_dir("threshold");
        let paths = Paths::resolve(Some(directory.clone()), None);

        let logger = Logger::open(&paths, Level::Warn).expect("open log");
        logger.debug("invisible");
        logger.info("invisible");
        logger.warn("visible warn");
        logger.error("visible error");

        let text = std::fs::read_to_string(paths.log_file()).expect("read log");
        assert!(
            text.contains("session started"),
            "the session marker is always written: {text}"
        );
        assert!(
            !text.contains("invisible"),
            "lines below the threshold are dropped: {text}"
        );
        assert!(text.contains("visible warn"));
        assert!(text.contains("visible error"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn unknown_log_levels_fall_back_to_info() {
        assert_eq!(Level::from_setting("error"), Level::Error);
        assert_eq!(Level::from_setting("WARN"), Level::Warn);
        assert_eq!(Level::from_setting(" warning "), Level::Warn);
        assert_eq!(Level::from_setting("debug"), Level::Debug);
        assert_eq!(Level::from_setting("info"), Level::Info);
        assert_eq!(Level::from_setting(""), Level::Info);
        assert_eq!(Level::from_setting("trace"), Level::Info);
    }

    #[test]
    fn an_oversized_log_is_truncated_before_the_next_session() {
        let directory = temp_dir("truncate");
        let paths = Paths::resolve(Some(directory.clone()), None);
        std::fs::create_dir_all(paths.log_file().parent().unwrap()).expect("create logs dir");
        std::fs::write(paths.log_file(), vec![b'x'; MAX_LOG_BYTES as usize + 1])
            .expect("write big log");

        let logger = Logger::open(&paths, Level::Info).expect("open log");
        logger.info("after truncation");

        let text = std::fs::read_to_string(paths.log_file()).expect("read log");
        assert!(
            text.len() < MAX_LOG_BYTES as usize,
            "the oversized log was not truncated"
        );
        assert!(text.contains("after truncation"));
        let _ = std::fs::remove_dir_all(&directory);
    }
}
