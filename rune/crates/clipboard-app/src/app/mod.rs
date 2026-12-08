//! Application logic split out of `main.rs` (single-file 800-line gate).
//!
//! Type definitions (`State`, `SettingsState`, `DraftEdit`, `MediaState`,
//! `HistoryFilterKind`) and constants stay in the root `main.rs` so all
//! modules can read private fields; only `impl State` / `impl SettingsState`
//! methods and free functions live in these child modules.

pub(crate) mod autostart;
pub(crate) mod detail;
pub(crate) mod history;
pub(crate) mod input;
pub(crate) mod media;
pub(crate) mod selection;
pub(crate) mod settings_state;
pub(crate) mod setup;
pub(crate) mod source;
pub(crate) mod storage;
pub(crate) mod tags;
pub(crate) mod theme;
pub(crate) mod write;
