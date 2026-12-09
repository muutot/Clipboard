//! Data-layer configuration for the Rune preview API, split out of `api.rs` to keep that
//! module under its size budget. This file holds the persisted connection settings, their
//! decoders, [`ApiData`] and the env/store token resolution. The HTTP parsing, Host/Origin
//! and Bearer gates, byte caps and dispatch logic stay in the parent `api` module.
use std::ffi::OsString;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use clipboard_core::history_write::WriteStore;
use clipboard_core::settings::SettingsStore;

/// Dedicated preview settings-store keys (F05/F25/F58 precedent): deliberately absent from the
/// 163-field inventory, so `SettingsInventory::validate_store` keeps them on every `load()`.
/// They live in `<preview data root>/conf/settings.json` — the same file the settings window
/// uses (`app/history.rs:109`) — never the released `conf/api.token` / `conf/api.port` files.
pub(crate) const TOKEN_KEY: &str = "api.token";
pub(crate) const PORT_KEY: &str = "api.port";
pub(crate) const SETTINGS_RELATIVE_PATH: &str = "conf/settings.json";

/// Data-layer handle accepted by [`super::serve_api`]. Reads use `history_path` only; the write
/// fields are the ADR-06 capability gate. `run_pre_gui_exits` passes `None`/`false` unless the
/// resolved data root is provably the preview's own root, in which case it opens a shared
/// `WriteStore`.
pub struct ApiData {
    pub(crate) history_path: PathBuf,
    /// Shared preview store. `WriteStore` owns a `Mutex<Connection>` that recovers from poisoning,
    /// so `Arc<WriteStore>` is safe to share across the per-connection worker threads.
    pub(crate) store: Option<Arc<WriteStore>>,
    /// ADR-06 gate: write routes answer 403 unless this is `true` **and** `store` is `Some`.
    pub(crate) writable: bool,
    /// Bearer token loaded from the preview settings store. `CLIPBOARD_RUNE_API_TOKEN` still
    /// overrides it at serve time (env first). `None` means only `/health` is exposed.
    pub(crate) token: Option<String>,
    /// Fixed loopback port loaded from the preview settings store. `0` means OS-assigned
    /// (the historical behaviour); `api_port_from_value` guarantees any nonzero value is in 1..=65535.
    pub(crate) port: u16,
}

impl ApiData {
    /// Preview-only, read-only configuration: no writable store is opened and the write gate
    /// stays closed. This is the shape used for the released data root. Kept as a convenience
    /// constructor for callers/tests that do not read persisted connection settings.
    #[allow(dead_code)]
    pub(crate) fn new(history_path: PathBuf) -> Self {
        Self::with_write_capability(history_path, None, false)
    }

    /// Full scheme-A shape. Only the preview root may pass `Some(store)` together with
    /// `writable = true`; any other combination fails closed at dispatch time. Callers that do
    /// not read settings keep the historical token-less, ephemeral-port behaviour.
    #[allow(dead_code)]
    pub(crate) fn with_write_capability(
        history_path: PathBuf,
        store: Option<Arc<WriteStore>>,
        writable: bool,
    ) -> Self {
        Self::with_connection_config(history_path, store, writable, None, 0)
    }

    /// Full shape used by `run_pre_gui_exits`: adds the two persisted connection settings read
    /// from the preview-owned settings store. The write capability stays a separate ADR-06 gate.
    pub(crate) fn with_connection_config(
        history_path: PathBuf,
        store: Option<Arc<WriteStore>>,
        writable: bool,
        token: Option<String>,
        port: u16,
    ) -> Self {
        Self {
            history_path,
            store,
            writable,
            token,
            port,
        }
    }
}

/// Decode a persisted token: only a non-blank string counts. Kept byte-for-byte (no trimming) so
/// a deliberately spaced secret still matches what `bearer_token` extracts from the header.
pub(crate) fn api_token_from_value(value: Option<&serde_json::Value>) -> Option<String> {
    value
        .and_then(serde_json::Value::as_str)
        .filter(|token| !token.trim().is_empty())
        .map(str::to_owned)
}

/// Decode a persisted port: only `1..=65535` is a fixed bind. Everything else (missing,
/// non-numeric, zero, negative, oversized) falls back to `0` = OS-assigned ephemeral, preserving
/// the historical behaviour of a hand-edited or first-run settings store.
pub(crate) fn api_port_from_value(value: Option<&serde_json::Value>) -> u16 {
    value
        .and_then(serde_json::Value::as_u64)
        .filter(|port| *port > 0 && *port <= u16::MAX as u64)
        .map(|port| port as u16)
        .unwrap_or(0)
}

/// Read the two dedicated preview settings keys from `<data_root>/conf/settings.json`. A missing
/// or unreadable file is normal and yields `(None, 0)`. ADR-06: this is the preview's own store;
/// the released `conf/api.token` and `conf/api.port` files are never read or written here.
pub(crate) fn read_api_config(data_root: &Path) -> (Option<String>, u16) {
    let Ok(bytes) = std::fs::read(data_root.join(SETTINGS_RELATIVE_PATH)) else {
        return (None, 0);
    };
    let Ok(store) = serde_json::from_slice::<SettingsStore>(&bytes) else {
        return (None, 0);
    };
    (
        api_token_from_value(store.values.get(TOKEN_KEY)),
        api_port_from_value(store.values.get(PORT_KEY)),
    )
}

/// Env wins over the store; a blank env value is treated as unset so "empty token means /health
/// only" holds for both sources. The resulting bytes are what `token_eq` compares with the Bearer
/// credential.
pub(crate) fn resolve_token(
    env_token: Option<OsString>,
    store_token: Option<String>,
) -> Option<Vec<u8>> {
    env_token
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|token| !token.trim().is_empty())
        .or(store_token)
        .map(String::into_bytes)
}
