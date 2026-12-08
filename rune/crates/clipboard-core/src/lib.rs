//! UI-independent foundation for the Rune preview build.
//!
//! Deliberately small: M0 needs the data directory, a read-only view of the settings the Tauri
//! build already persists, and a log file. Storage, search, OCR and sync move here in later
//! milestones (`rune_adaptor.md` §4.2, §11).

pub mod auto_tag;
pub mod backup;
pub mod capture_gate;
pub mod config;
pub mod content;
pub mod export_text;
pub mod file_entries;
pub mod geometry;
pub mod history;
pub mod history_write;
pub mod html;
pub mod ignored_apps;
pub mod logging;
pub mod ocr;
pub mod ocr_queue;
pub mod paths;
pub mod perf;
pub mod platform;
#[cfg(test)]
pub mod platform_matrix;
pub mod repair;
pub mod search_suggestions;
pub mod settings;
pub mod settings_inventory;
pub mod settings_registry;
pub mod settings_search;
pub mod source_map;
pub mod sync_crypto;
#[cfg(test)]
mod test_support;
pub mod tokenize;
pub mod update;

pub use config::PreviewConfig;
pub use paths::Paths;
