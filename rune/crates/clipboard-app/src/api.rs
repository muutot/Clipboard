//! Opt-in loopback API for the Rune preview: a small, dependency-free HTTP/1.1 server.
//!
//! Enabled by `CLIPBOARD_RUNE_API_HEALTH=1`, started from `run_pre_gui_exits()` before any GUI,
//! tray, shortcut or single-instance side effect. It runs in its own process (`-> !`) and never
//! touches the OS clipboard, the UI `State`, or the released build's writable database.
//!
//! Data access: [`ApiData`] carries the preview database path and, only when the root is the
//! preview's own (ADR-06), a shared `Arc<WriteStore>` plus a `writable` gate. Every read opens a
//! fresh `HistoryReader::open_file` connection (`SQLITE_OPEN_READ_ONLY` + `query_only`), so no
//! connection is shared with the UI. Writes go only through the preview `WriteStore`; the released
//! database is never given a write handle.
//!
//! Endpoints (all `GET`/`DELETE`/`POST` except the `OPTIONS` preflight):
//! - `GET /health` — `{"status":"ok"}`; token-exempt, still Host/Origin gated.
//! - `GET /items?limit=&offset=` — live rows (`HistoryReader::list`).
//! - `GET /items/deleted?limit=&offset=` — soft-deleted rows (`HistoryReader::list_deleted`).
//! - `GET /search?q=&limit=` — text query (`HistoryReader::list(Some(q))`).
//! - `GET /export[?format=json]` — export-shaped JSON assembled from read-only rows.
//! - `DELETE /items/{id}` — `WriteStore::soft_delete` (into the preview recycle bin).
//! - `DELETE /items/{id}/permanent` — `WriteStore::delete_permanently`, recycle-bin rows only.
//! - `POST /items/{id}/restore` — `WriteStore::restore` (out of the preview recycle bin).
//!
//! The three write endpoints reuse the exact same token/Host/Origin gate, byte cap, connection
//! budget, timeouts and response writer as the reads. Without a token every non-health route is
//! a 404; with `writable = false` (the released-library shape) every write route is a 403 before
//! any id is touched. Success is `200 {"changed":true}`, matching the released API contract.
//!
//! Security surface ported from the released `cli/api/http.rs` (contract §6 item 6): loopback
//! bind, Host whitelist, Origin rejection, constant-time Bearer comparison, duplicate
//! `Authorization` rejection, 4 MiB request cap, 32 concurrent connections (503 beyond), read
//! 2s / write 30s / total-read 10s budgets, `transfer-encoding` and duplicate `content-length`
//! rejection, and `OPTIONS` 204. When no token is configured only `/health` is exposed.
//!
//! Honest boundaries: the write endpoints mutate **only the preview store** (ADR-06); they do not
//! write the released app's database and there is no UI-invalidation callback in this headless
//! process. `POST /paste` needs the privacy gate, `POST /copy/{id}` needs the UI-thread
//! clipboard writer, and `GET /stats` is outside the released 10-endpoint contract — none are
//! implemented here. The export document is a read-only reconstruction, not
//! `WriteStore::export_all()` byte-for-byte (it uses the 2048-char `preview` column in place of
//! full `text_content`).

use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use clipboard_core::history::{HistoryReader, HistoryRow};
use clipboard_core::history_write::{EXPORT_SCHEMA_VERSION, WriteError, WriteStore};
use clipboard_core::settings::SettingsStore;
use serde::Serialize;

const HEALTH_BODY: &str = "{\"status\":\"ok\"}";
const TOKEN_ENV: &str = "CLIPBOARD_RUNE_API_TOKEN";
/// Dedicated preview settings-store keys (F05/F25/F58 precedent): deliberately absent from the
/// 163-field inventory, so `SettingsInventory::validate_store` keeps them on every `load()`.
/// They live in `<preview data root>/conf/settings.json` — the same file the settings window
/// uses (`app/history.rs:109`) — never the released `conf/api.token` / `conf/api.port` files.
const TOKEN_KEY: &str = "api.token";
const PORT_KEY: &str = "api.port";
const SETTINGS_RELATIVE_PATH: &str = "conf/settings.json";
const JSON_CT: &str = "application/json; charset=utf-8";
/// Read-only reconstruction of the preview export document's `format` marker. The core constant
/// `EXPORT_FORMAT` is `pub(in crate::history_write)`, so the label is repeated here rather than
/// widening the core crate's visibility for an API-only concern.
const EXPORT_FORMAT_LABEL: &str = "clipboard-rune-preview";

const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONCURRENT_CONNECTIONS: usize = 32;
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
const READ_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_READ_DURATION: Duration = Duration::from_secs(10);
const DEFAULT_PAGE_SIZE: u32 = 100;
const PAGE_SIZE_LIMIT: u32 = 500;

/// Data-layer handle accepted by [`serve_api`]. Reads use `history_path` only; the write fields
/// are the ADR-06 capability gate. `run_pre_gui_exits` passes `None`/`false` unless the resolved
/// data root is provably the preview's own root, in which case it opens a shared `WriteStore`.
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
fn resolve_token(env_token: Option<OsString>, store_token: Option<String>) -> Option<Vec<u8>> {
    env_token
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|token| !token.trim().is_empty())
        .or(store_token)
        .map(String::into_bytes)
}

/// A parsed, minimal request line: method and raw target.
#[derive(Debug, PartialEq, Eq)]
struct RequestLine {
    method: String,
    target: String,
}

/// Parse the first line of an HTTP request (`METHOD SP target SP HTTP/1.1`).
/// Returns `None` for an empty line, a missing target or a wrong version token.
fn parse_request_line(line: &str) -> Option<RequestLine> {
    let mut parts = line.trim_end().split(' ');
    let method = parts.next()?;
    let target = parts.next()?;
    let version = parts.next()?;
    if parts.next().is_some() || method.is_empty() || target.is_empty() || version != "HTTP/1.1" {
        return None;
    }
    Some(RequestLine {
        method: method.to_owned(),
        target: target.to_owned(),
    })
}

/// Return true when `host` is exactly `127.0.0.1:<port>` or `localhost:<port>`.
fn host_is_loopback(host: &str, port: u16) -> bool {
    host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

/// Constant-time equality: iterate over `max(left, right)` bytes, folding a length difference
/// into the accumulator instead of returning early. This mirrors the released
/// `constant_time_eq` (`cli/api/http.rs:279-288`); no `subtle` dependency is needed because
/// `clipboard-app/Cargo.toml` intentionally stays dependency-light.
fn token_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    let max = a.len().max(b.len());
    for i in 0..max {
        diff |= (a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0)) as usize;
    }
    diff == 0
}

/// Parse an `Authorization` header value: returns the token after a `Bearer ` prefix.
/// The scheme match is case-insensitive; exactly one ASCII space is required after it.
/// A blank credential is never a valid token, even if the configured secret is empty.
fn bearer_token(value: &str) -> Option<&str> {
    let value = value.trim();
    // `str::get` returns None on a non-char-boundary slice, so a malicious header can never
    // panic this parser; `eq_ignore_ascii_case` keeps the scheme check case-insensitive.
    match value.get(.."Bearer ".len()) {
        Some(head) if head.eq_ignore_ascii_case("Bearer ") => {
            let token = &value["Bearer ".len()..];
            // Reject empty explicitly: `token_eq(b"", b"")` would otherwise authorize a
            // misconfigured empty secret.
            (!token.is_empty()).then_some(token)
        }
        _ => None,
    }
}

/// Serve the API on `127.0.0.1:<port>` (a fixed port when configured, otherwise OS-assigned),
/// print the bound port once, then block forever.
/// Called from `run_pre_gui_exits()` when `CLIPBOARD_RUNE_API_HEALTH=1` is present.
pub fn serve_api(data: ApiData) -> ! {
    // A configured, in-range port is honoured; `0` keeps the historical ephemeral bind.
    let bind_port = if data.port > 0 { data.port } else { 0 };
    let listener = TcpListener::bind(("127.0.0.1", bind_port)).expect("bind loopback API listener");
    let port = listener.local_addr().expect("API listener addr").port();
    // `CLIPBOARD_RUNE_API_TOKEN` still overrides the store (env first), preserving the legacy
    // contract; a blank token from either source leaves only `/health` exposed.
    let token = Arc::new(resolve_token(env::var_os(TOKEN_ENV), data.token.clone()));
    let data = Arc::new(data);
    let active = Arc::new(AtomicUsize::new(0));
    println!("clipboard-rune API listening on 127.0.0.1:{port}");
    let _ = std::io::stdout().flush();

    loop {
        match listener.accept() {
            Ok((stream, _peer)) => {
                // Reserve the slot atomically: a check-then-add could overshoot under bursts.
                if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONCURRENT_CONNECTIONS {
                    active.fetch_sub(1, Ordering::SeqCst);
                    let mut stream = stream;
                    write_response(
                        &mut stream,
                        &error_response(503, "too many concurrent connections"),
                    );
                    continue;
                }
                let counter = Arc::clone(&active);
                let data = Arc::clone(&data);
                let token = Arc::clone(&token);
                let spawned = thread::Builder::new()
                    .name("clipboard-rune-api-conn".to_owned())
                    .spawn(move || {
                        let _slot = ConnectionSlot(counter);
                        handle_connection(stream, port, data.as_ref(), token.as_ref().as_deref());
                    });
                if spawned.is_err() {
                    active.fetch_sub(1, Ordering::SeqCst);
                }
            }
            Err(_) => continue,
        }
    }
}

/// Decrements the connection counter when a worker exits (including on panic).
struct ConnectionSlot(Arc<AtomicUsize>);

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Debug)]
struct HttpRequest {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl HttpRequest {
    /// Case-insensitive lookup returning the first matching header value.
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Debug)]
struct HttpResponse {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
enum ReadError {
    TooLarge,
    Timeout,
    Malformed(&'static str),
}

impl ReadError {
    fn status(&self) -> u16 {
        match self {
            Self::TooLarge => 413,
            Self::Timeout => 408,
            Self::Malformed(_) => 400,
        }
    }

    fn message(&self) -> &str {
        match self {
            Self::TooLarge => "request is too large",
            Self::Timeout => "request read timed out",
            Self::Malformed(message) => message,
        }
    }
}

/// Read one request with a hard byte cap and an overall deadline. Socket-level read/write
/// timeouts are set separately on the `TcpStream`; this deadline also bounds a drip-feed client
/// that resets the per-read timeout on every chunk. Mirrors the released `read_request_with_deadline`.
fn read_request<R: Read>(reader: &mut R, deadline: Instant) -> Result<HttpRequest, ReadError> {
    read_request_with_limit(reader, deadline, MAX_REQUEST_BYTES)
}

fn read_request_with_limit<R: Read>(
    reader: &mut R,
    deadline: Instant,
    max_bytes: usize,
) -> Result<HttpRequest, ReadError> {
    let mut bytes = Vec::new();
    let header_end;
    loop {
        if Instant::now() >= deadline {
            return Err(ReadError::Timeout);
        }
        let mut chunk = [0u8; 4096];
        let read = reader
            .read(&mut chunk)
            .map_err(|_| ReadError::Malformed("failed to read request"))?;
        if read == 0 {
            return Err(ReadError::Malformed("client closed before sending headers"));
        }
        bytes.extend_from_slice(&chunk[..read]);
        if bytes.len() > max_bytes {
            return Err(ReadError::TooLarge);
        }
        if let Some(position) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            header_end = position + 4;
            break;
        }
    }

    let head = std::str::from_utf8(&bytes[..header_end])
        .map_err(|_| ReadError::Malformed("request headers are not UTF-8"))?;
    let mut lines = head.split("\r\n");
    let request_line = lines
        .next()
        .ok_or(ReadError::Malformed("missing request line"))?;
    let RequestLine { method, target } =
        parse_request_line(request_line).ok_or(ReadError::Malformed("invalid request line"))?;

    let mut headers = Vec::new();
    let mut content_length = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        let (name, raw_value) = line
            .split_once(':')
            .ok_or(ReadError::Malformed("invalid request header"))?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
        {
            return Err(ReadError::Malformed("invalid request header name"));
        }
        let value = raw_value.trim();
        // Never guess a body boundary from conflicting framing: fail closed instead.
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(ReadError::Malformed("transfer-encoding is not supported"));
        }
        if name.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(ReadError::Malformed("duplicate content-length"));
            }
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(ReadError::Malformed("invalid content-length"));
            }
            content_length = Some(
                value
                    .parse::<usize>()
                    .map_err(|_| ReadError::Malformed("invalid content-length"))?,
            );
        }
        headers.push((name.to_owned(), value.to_owned()));
    }

    let content_length = content_length.unwrap_or(0);
    if content_length > max_bytes {
        return Err(ReadError::TooLarge);
    }
    // No endpoint accepts a request body; read and discard it so the byte cap still applies and
    // a small POST does not see a reset mid-send.
    while bytes.len() < header_end + content_length {
        if Instant::now() >= deadline {
            return Err(ReadError::Timeout);
        }
        let mut chunk = [0u8; 4096];
        let read = reader
            .read(&mut chunk)
            .map_err(|_| ReadError::Malformed("failed to read request body"))?;
        if read == 0 {
            return Err(ReadError::Malformed(
                "client closed before sending the body",
            ));
        }
        bytes.extend_from_slice(&chunk[..read]);
        if bytes.len() > max_bytes {
            return Err(ReadError::TooLarge);
        }
    }

    Ok(HttpRequest {
        method,
        target,
        headers,
    })
}

/// Loopback/auth gate applied before any routing. `token == None` exposes only `/health`.
fn authorize(request: &HttpRequest, token: Option<&[u8]>, port: u16) -> Option<HttpResponse> {
    if request.header("origin").is_some() {
        return Some(error_response(
            403,
            "cross-origin browser requests are not allowed",
        ));
    }
    if !request
        .header("host")
        .is_some_and(|host| host_is_loopback(host, port))
    {
        return Some(error_response(
            403,
            "host header must target the loopback API",
        ));
    }
    if route_path(&request.target) == "/health" {
        return None; // token-exempt, but still Host/Origin gated
    }
    let expected = match token {
        Some(expected) => expected,
        None => return Some(error_response(404, "endpoint not found")),
    };
    let mut authorizations = request
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("authorization"));
    let first = authorizations.next();
    if first.is_none() || authorizations.next().is_some() {
        return Some(error_response(
            401,
            "missing or duplicate Authorization header",
        ));
    }
    let authorized = first
        .and_then(|(_, value)| bearer_token(value.trim()))
        .is_some_and(|provided| token_eq(provided.as_bytes(), expected));
    if !authorized {
        return Some(error_response(401, "missing or invalid bearer token"));
    }
    None
}

fn route_path(target: &str) -> &str {
    target.split('?').next().unwrap_or("")
}

#[derive(Debug, PartialEq, Eq)]
enum Route {
    Options,
    Health,
    Items { limit: u32, offset: usize },
    Deleted { limit: u32, offset: usize },
    Search { query: String, limit: u32 },
    Export,
    SoftDelete { id: String },
    PermanentDelete { id: String },
    Restore { id: String },
    NotFound,
}

/// Pure route classification. Malformed or empty inputs fail closed with a 400 rather than
/// silently broadening a query (for example an empty `/search?q=` must not dump all history).
fn classify(request: &HttpRequest) -> Result<Route, HttpResponse> {
    if request.method == "OPTIONS" {
        return Ok(Route::Options);
    }
    let (path, raw_query) = request
        .target
        .split_once('?')
        .unwrap_or((request.target.as_str(), ""));
    let query = parse_query(raw_query).map_err(|_| error_response(400, "invalid query string"))?;

    let limit = |default: u32| -> Result<u32, HttpResponse> {
        match query.get("limit") {
            None => Ok(default),
            Some(raw) => raw
                .parse::<u32>()
                .ok()
                .filter(|value| *value > 0)
                .map(|value| value.clamp(1, PAGE_SIZE_LIMIT))
                .ok_or_else(|| error_response(400, "invalid limit parameter")),
        }
    };
    let offset = || -> Result<usize, HttpResponse> {
        match query.get("offset") {
            None => Ok(0),
            Some(raw) => raw
                .parse::<usize>()
                .map_err(|_| error_response(400, "invalid offset parameter")),
        }
    };

    match (request.method.as_str(), path) {
        ("GET", "/health") => Ok(Route::Health),
        ("GET", "/items") => Ok(Route::Items {
            limit: limit(DEFAULT_PAGE_SIZE)?,
            offset: offset()?,
        }),
        ("GET", "/items/deleted") => Ok(Route::Deleted {
            limit: limit(DEFAULT_PAGE_SIZE)?,
            offset: offset()?,
        }),
        ("GET", "/search") => {
            let search = query.get("q").cloned().unwrap_or_default();
            if search.trim().is_empty() {
                return Err(error_response(400, "query parameter q must not be empty"));
            }
            Ok(Route::Search {
                query: search,
                limit: limit(DEFAULT_PAGE_SIZE)?,
            })
        }
        ("GET", "/export") => {
            if let Some(format) = query.get("format")
                && format != "json"
            {
                return Err(error_response(
                    400,
                    "only format=json is available in the Rune preview",
                ));
            }
            Ok(Route::Export)
        }
        // Write routes keep the released API's path shape. `${id}` must be one clean segment;
        // a trailing `/permanent` or `/restore` selects the more specific action.
        ("DELETE", path) if path.starts_with("/items/") => {
            let rest = &path["/items/".len()..];
            match rest.strip_suffix("/permanent") {
                Some(id) => Ok(Route::PermanentDelete {
                    id: parse_path_id(id)?,
                }),
                None => Ok(Route::SoftDelete {
                    id: parse_path_id(rest)?,
                }),
            }
        }
        ("POST", path) if path.starts_with("/items/") => {
            let rest = &path["/items/".len()..];
            let id = rest
                .strip_suffix("/restore")
                .ok_or_else(|| error_response(404, "endpoint not found"))?;
            Ok(Route::Restore {
                id: parse_path_id(id)?,
            })
        }
        _ => Ok(Route::NotFound),
    }
}

/// Form-style query parsing: `+` is a space, `%XX` is percent-decoded, and a malformed component
/// is rejected instead of being treated as absent (matching the released `parse_query`).
fn parse_query(raw: &str) -> Result<HashMap<String, String>, ()> {
    let mut parsed = HashMap::new();
    for part in raw.split('&').filter(|part| !part.is_empty()) {
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        parsed.insert(
            decode_component(&key.replace('+', " "))?,
            decode_component(&value.replace('+', " "))?,
        );
    }
    Ok(parsed)
}

fn decode_component(value: &str) -> Result<String, ()> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                let (high, low) = bytes
                    .get(index + 1)
                    .copied()
                    .zip(bytes.get(index + 2).copied())
                    .ok_or(())?;
                let high = (high as char).to_digit(16).ok_or(())?;
                let low = (low as char).to_digit(16).ok_or(())?;
                decoded.push((high * 16 + low) as u8);
                index += 3;
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).map_err(|_| ())
}

/// Decode one path-segment item id. A bad percent escape, an empty id, an embedded separator or
/// a control character is a 400 — never a silently broadened match against the database.
fn parse_path_id(raw: &str) -> Result<String, HttpResponse> {
    let id = decode_component(raw).map_err(|_| error_response(400, "invalid item id encoding"))?;
    if id.is_empty() || id.contains('/') || id.chars().any(|character| character.is_control()) {
        return Err(error_response(400, "invalid item id"));
    }
    Ok(id)
}

/// Open one short-lived read-only connection and turn a query error into a 500. Never creates
/// the database: a missing file is an error, not an empty result.
fn with_reader<F>(data: &ApiData, query: F) -> HttpResponse
where
    F: FnOnce(&HistoryReader) -> Result<HttpResponse, String>,
{
    match HistoryReader::open_file(&data.history_path) {
        Ok(reader) => query(&reader).unwrap_or_else(|error| error_response(500, &error)),
        Err(error) => error_response(500, &error.to_string()),
    }
}

/// ADR-06 gate plus store lookup for the three write routes. A missing store, a closed gate, or
/// both answer 403 before the id is used — the released data root never reaches a `WriteStore`.
fn with_writer<F>(data: &ApiData, write: F) -> HttpResponse
where
    F: FnOnce(&WriteStore) -> Result<HttpResponse, WriteError>,
{
    if !data.writable {
        return error_response(403, "write endpoints are disabled for this database");
    }
    match data.store.as_deref() {
        Some(store) => write(store).unwrap_or_else(write_error_response),
        None => error_response(403, "write endpoints are disabled for this database"),
    }
}

fn write_error_response(error: WriteError) -> HttpResponse {
    match error {
        WriteError::Missing(_) => error_response(404, "item not found"),
        other => error_response(500, &other.to_string()),
    }
}

fn changed_response() -> HttpResponse {
    json_response(200, &serde_json::json!({ "changed": true }))
}

/// `DELETE /items/{id}/permanent` mirrors the released recycle-bin action: only a soft-deleted
/// row is eligible, even though the core `delete_permanently` also accepts live rows. Membership
/// is checked on a fresh read-only connection so no mutable state is shared with the UI.
/// `list_deleted` is capped at 500 rows, the same bound the read-side recycle-bin endpoint uses.
fn deleted_item_exists(data: &ApiData, id: &str) -> Result<bool, String> {
    let reader = HistoryReader::open_file(&data.history_path).map_err(|error| error.to_string())?;
    let rows = reader
        .list_deleted(None, PAGE_SIZE_LIMIT)
        .map_err(|error| error.to_string())?;
    Ok(rows.iter().any(|row| row.id == id))
}

/// Serialize history rows with only the fields `HistoryRow` exposes. Callers fetch `limit+offset`
/// rows from the reader, so skipping `offset` here yields a correct page of at most `limit` rows
/// despite Rune's list query having no native OFFSET parameter.
fn json_rows(rows: &[HistoryRow], offset: usize) -> Vec<serde_json::Value> {
    rows.iter()
        .skip(offset)
        .map(|row| {
            serde_json::json!({
                "id": row.id,
                "kind": row.kind,
                "title": row.title,
                "preview": row.preview,
                "source_app": row.source_app,
                "is_favorite": row.is_favorite,
                "created_at_ms": row.created_at_ms,
                "last_used_at_ms": row.last_used_at_ms,
                "size_bytes": row.size_bytes,
                "tags": row.tags,
            })
        })
        .collect()
}

fn dispatch(data: &ApiData, request: &HttpRequest) -> HttpResponse {
    let route = match classify(request) {
        Ok(route) => route,
        Err(response) => return response,
    };
    // Fail closed before any lookup or mutation. A token-less write request is already a 404 from
    // `authorize`, so a closed gate here is the only way to reach a write route with a bad shape.
    if matches!(
        &route,
        Route::SoftDelete { .. } | Route::PermanentDelete { .. } | Route::Restore { .. }
    ) && (!data.writable || data.store.is_none())
    {
        return error_response(403, "write endpoints are disabled for this database");
    }
    match route {
        Route::Options => response(204, "", Vec::new()),
        Route::Health => response(200, JSON_CT, HEALTH_BODY.as_bytes().to_vec()),
        Route::Items { limit, offset } => with_reader(data, |reader| {
            // Fetch limit+offset rows so `offset` skips real rows rather than shrinking the
            // page after SQL already truncated it. PAGE_SIZE_LIMIT bounds the reader query.
            let fetch = (limit as usize)
                .saturating_add(offset)
                .min(PAGE_SIZE_LIMIT as usize) as u32;
            let rows = reader
                .list(None, false, fetch)
                .map_err(|error| error.to_string())?;
            Ok(json_response(200, &json_rows(&rows, offset)))
        }),
        Route::Deleted { limit, offset } => with_reader(data, |reader| {
            let fetch = (limit as usize)
                .saturating_add(offset)
                .min(PAGE_SIZE_LIMIT as usize) as u32;
            let rows = reader
                .list_deleted(None, fetch)
                .map_err(|error| error.to_string())?;
            Ok(json_response(200, &json_rows(&rows, offset)))
        }),
        Route::Search { query, limit } => with_reader(data, |reader| {
            let rows = reader
                .list(Some(&query), false, limit)
                .map_err(|error| error.to_string())?;
            Ok(json_response(200, &json_rows(&rows, 0)))
        }),
        Route::Export => with_reader(data, |reader| {
            let rows = reader
                .list(None, false, PAGE_SIZE_LIMIT)
                .map_err(|error| error.to_string())?;
            let mut tags = serde_json::Map::new();
            for row in &rows {
                if !row.tags.is_empty() {
                    tags.insert(
                        row.id.clone(),
                        serde_json::Value::Array(
                            row.tags
                                .iter()
                                .cloned()
                                .map(serde_json::Value::String)
                                .collect(),
                        ),
                    );
                }
            }
            let document = serde_json::json!({
                "version": EXPORT_SCHEMA_VERSION,
                "format": EXPORT_FORMAT_LABEL,
                "items": json_rows(&rows, 0),
                "tags": tags,
            });
            let body = serde_json::to_vec(&document).map_err(|error| error.to_string())?;
            Ok(response(200, JSON_CT, body))
        }),
        Route::SoftDelete { id } => with_writer(data, |store| {
            store.soft_delete(&id)?;
            Ok(changed_response())
        }),
        Route::PermanentDelete { id } => {
            match deleted_item_exists(data, &id) {
                Ok(true) => {}
                Ok(false) => return error_response(404, "deleted item not found"),
                Err(error) => return error_response(500, &error),
            }
            with_writer(data, |store| {
                store.delete_permanently(&id)?;
                Ok(changed_response())
            })
        }
        Route::Restore { id } => with_writer(data, |store| {
            store.restore(&id)?;
            Ok(changed_response())
        }),
        Route::NotFound => error_response(404, "endpoint not found"),
    }
}

/// Handle one connection with `Connection: close`: bounded read, auth gate, route, write.
fn handle_connection(stream: TcpStream, port: u16, data: &ApiData, token: Option<&[u8]>) {
    let mut stream = stream;
    // Accepted sockets may inherit the listener's nonblocking flag on Windows.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    });
    let deadline = Instant::now() + MAX_READ_DURATION;
    let result = match read_request(&mut reader, deadline) {
        Ok(request) => match authorize(&request, token, port) {
            Some(rejection) => rejection,
            None => dispatch(data, &request),
        },
        Err(error) => error_response(error.status(), error.message()),
    };
    write_response(&mut stream, &result);
}

fn response(status: u16, content_type: &'static str, body: Vec<u8>) -> HttpResponse {
    HttpResponse {
        status,
        content_type,
        body,
    }
}

fn json_response<T: Serialize>(status: u16, value: &T) -> HttpResponse {
    match serde_json::to_vec(value) {
        Ok(body) => response(status, JSON_CT, body),
        Err(error) => error_response(500, &error.to_string()),
    }
}

fn error_response(status: u16, message: &str) -> HttpResponse {
    json_response(status, &serde_json::json!({ "error": message }))
}

fn write_response(stream: &mut TcpStream, result: &HttpResponse) {
    let reason = match result.status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Response",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        result.status,
        reason,
        result.content_type,
        result.body.len()
    );
    let _ = stream
        .write_all(head.as_bytes())
        .and_then(|_| stream.write_all(&result.body));
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(method: &str, target: &str, headers: &[(&str, &str)]) -> HttpRequest {
        HttpRequest {
            method: method.to_owned(),
            target: target.to_owned(),
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    fn seeded_data(tag: &str) -> ApiData {
        let root = crate::test_support::scratch(tag);
        let store = WriteStore::open(&root).expect("open preview store");
        store
            .capture("alpha", "test", false)
            .expect("capture alpha");
        store.capture("beta", "test", false).expect("capture beta");
        drop(store);
        ApiData::new(root.join("storage/database/clipboard.sqlite3"))
    }

    /// Seeded preview store with the ADR-06 gate open. The root is a scratch dir, never real
    /// AppData; the ids let a test drive exactly the rows the API is about to mutate.
    fn seeded_writable_data(tag: &str) -> (ApiData, String, String) {
        let root = crate::test_support::scratch(tag);
        let store = Arc::new(WriteStore::open(&root).expect("open preview store"));
        let alpha = store
            .capture("alpha", "test", false)
            .expect("capture alpha");
        let beta = store.capture("beta", "test", false).expect("capture beta");
        let data = ApiData::with_write_capability(
            root.join("storage/database/clipboard.sqlite3"),
            Some(store),
            true,
        );
        (data, alpha.id, beta.id)
    }

    fn rows(body: &[u8]) -> Vec<serde_json::Value> {
        serde_json::from_slice(body).expect("row array JSON")
    }

    #[test]
    fn parses_get_health_request_line() {
        assert_eq!(
            parse_request_line("GET /health HTTP/1.1\r\n"),
            Some(RequestLine {
                method: "GET".into(),
                target: "/health".into(),
            })
        );
    }

    #[test]
    fn rejects_malformed_request_lines() {
        assert_eq!(parse_request_line(""), None);
        assert_eq!(parse_request_line("GET /health"), None);
        assert_eq!(parse_request_line("GET /health HTTP/1.0\r\n"), None);
        assert_eq!(parse_request_line("GET  /health HTTP/1.1\r\n"), None);
    }

    #[test]
    fn host_check_accepts_only_loopback_authority() {
        assert!(host_is_loopback("127.0.0.1:8080", 8080));
        assert!(host_is_loopback("localhost:8080", 8080));
        assert!(!host_is_loopback("example.com:8080", 8080));
        assert!(!host_is_loopback("127.0.0.1:9090", 8080));
        assert!(!host_is_loopback("", 8080));
    }

    #[test]
    fn health_body_matches_contract() {
        assert_eq!(HEALTH_BODY, "{\"status\":\"ok\"}");
    }

    #[test]
    fn token_eq_is_constant_time_and_length_aware() {
        assert!(token_eq(b"secret", b"secret"));
        assert!(!token_eq(b"secret", b"secreT"));
        assert!(!token_eq(b"secret", b"secret2"));
        assert!(!token_eq(b"", b"x"));
        assert!(token_eq(b"", b""));
        assert!(!token_eq(b"abcdef", b"abcdeg"));
        assert!(!token_eq(b"same", b"same-extra"));
    }

    #[test]
    fn bearer_token_parses_scheme_case_insensitively() {
        assert_eq!(bearer_token("Bearer abc123"), Some("abc123"));
        assert_eq!(bearer_token("bearer abc123"), Some("abc123"));
        assert_eq!(bearer_token("  Bearer abc123  "), Some("abc123"));
        assert_eq!(bearer_token("Basic abc123"), None);
        assert_eq!(bearer_token("Bearer"), None);
        assert_eq!(
            bearer_token("Bearer "),
            None,
            "blank token must be rejected"
        );
        assert_eq!(
            bearer_token("Bearer    "),
            None,
            "whitespace-only token is invalid"
        );
        assert_eq!(bearer_token("Bearer  abc"), Some(" abc"));
        assert_eq!(bearer_token("Beareré abc"), None);
        assert_eq!(bearer_token("Beareréabc"), None);
    }

    #[test]
    fn authorize_exempts_only_health_and_rejects_bad_host_origin() {
        let health = request("GET", "/health", &[]);
        // No token configured: health is open (still Host/Origin gated).
        assert!(
            authorize(
                &request("GET", "/health", &[("Host", "127.0.0.1:9")]),
                None,
                9
            )
            .is_none()
        );
        assert!(
            !health
                .headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("host"))
        );
        assert_eq!(authorize(&health, None, 9).expect("host gate").status, 403);
        let spoofed = request("GET", "/health", &[("Host", "example.com:9")]);
        assert_eq!(authorize(&spoofed, None, 9).expect("host gate").status, 403);
        let cross_origin = request(
            "GET",
            "/health",
            &[("Host", "127.0.0.1:9"), ("Origin", "http://evil")],
        );
        assert_eq!(
            authorize(&cross_origin, None, 9)
                .expect("origin gate")
                .status,
            403
        );
    }

    #[test]
    fn authorize_requires_single_valid_bearer_for_data_endpoints() {
        let host = ("Host", "localhost:9");
        let items = |auth: Option<&[(&str, &str)]>| {
            let mut headers = vec![host];
            if let Some(auth) = auth {
                headers.extend(auth.iter().copied());
            }
            request("GET", "/items", &headers)
        };
        // No token configured: only /health is exposed.
        assert_eq!(
            authorize(&items(None), None, 9).expect("no token").status,
            404
        );
        let secret = b"top-secret";
        assert_eq!(
            authorize(&items(None), Some(secret), 9)
                .expect("missing auth")
                .status,
            401
        );
        assert_eq!(
            authorize(
                &items(Some(&[("Authorization", "Bearer wrong")])),
                Some(secret),
                9
            )
            .expect("wrong token")
            .status,
            401
        );
        assert!(
            authorize(
                &items(Some(&[("Authorization", "bearer top-secret")])),
                Some(secret),
                9
            )
            .is_none()
        );
        // Duplicate Authorization must never be accepted, even when one copy is correct.
        assert_eq!(
            authorize(
                &items(Some(&[
                    ("Authorization", "Bearer top-secret"),
                    ("authorization", "Bearer top-secret"),
                ])),
                Some(secret),
                9
            )
            .expect("duplicate auth")
            .status,
            401
        );
    }

    #[test]
    fn classify_routes_data_endpoints_and_fails_closed_on_bad_input() {
        assert_eq!(
            classify(&request("OPTIONS", "/items", &[])).expect("options"),
            Route::Options
        );
        assert_eq!(
            classify(&request("GET", "/health", &[])).expect("health"),
            Route::Health
        );
        assert_eq!(
            classify(&request("GET", "/items?limit=2&offset=3", &[])).expect("items"),
            Route::Items {
                limit: 2,
                offset: 3
            }
        );
        assert_eq!(
            classify(&request("GET", "/items/deleted", &[])).expect("deleted"),
            Route::Deleted {
                limit: DEFAULT_PAGE_SIZE,
                offset: 0
            }
        );
        assert_eq!(
            classify(&request("GET", "/search?q=a%20b&limit=7", &[])).expect("search"),
            Route::Search {
                query: "a b".into(),
                limit: 7
            }
        );
        assert_eq!(
            classify(&request("GET", "/export?format=json", &[])).expect("export"),
            Route::Export
        );
        assert_eq!(
            classify(&request("POST", "/items", &[])).expect("unknown"),
            Route::NotFound
        );

        // Empty / invalid input is rejected rather than broadening the query.
        for target in [
            "/search",
            "/search?q=",
            "/search?q=%20%20",
            "/items?limit=0",
            "/items?limit=abc",
            "/items?offset=abc",
            "/items?q=%ZZ",
            "/export?format=csv",
        ] {
            assert_eq!(
                classify(&request("GET", target, &[]))
                    .expect_err("should fail closed")
                    .status,
                400,
                "target {target} must be rejected"
            );
        }
        // A limit above the cap is clamped, not rejected.
        assert_eq!(
            classify(&request("GET", "/items?limit=99999", &[])).expect("clamped"),
            Route::Items {
                limit: PAGE_SIZE_LIMIT,
                offset: 0
            }
        );
    }

    #[test]
    fn read_request_enforces_cap_and_rejects_conflicting_framing() {
        let deadline = Instant::now() + Duration::from_secs(2);
        let valid = b"GET /health HTTP/1.1\r\nHost: 127.0.0.1:9\r\n\r\n";
        let parsed = read_request_with_limit(&mut &valid[..], deadline, 4096).expect("valid read");
        assert_eq!(parsed.method, "GET");
        assert_eq!(parsed.target, "/health");
        assert_eq!(parsed.header("host"), Some("127.0.0.1:9"));

        assert_eq!(
            read_request_with_limit(&mut &valid[..], deadline, 8).unwrap_err(),
            ReadError::TooLarge
        );
        let transfer =
            b"GET /items HTTP/1.1\r\nHost: 127.0.0.1:9\r\nTransfer-Encoding: chunked\r\n\r\n";
        assert_eq!(
            read_request_with_limit(&mut &transfer[..], deadline, 4096).unwrap_err(),
            ReadError::Malformed("transfer-encoding is not supported")
        );
        let duplicate = b"POST /paste HTTP/1.1\r\nHost: 127.0.0.1:9\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nx";
        assert_eq!(
            read_request_with_limit(&mut &duplicate[..], deadline, 4096).unwrap_err(),
            ReadError::Malformed("duplicate content-length")
        );
        let oversized_body =
            b"POST /paste HTTP/1.1\r\nHost: 127.0.0.1:9\r\nContent-Length: 99999\r\n\r\n";
        assert_eq!(
            read_request_with_limit(&mut &oversized_body[..], deadline, 4096).unwrap_err(),
            ReadError::TooLarge
        );
    }

    #[test]
    fn dispatch_reads_live_deleted_search_and_export_from_a_fresh_reader() {
        let data = seeded_data("api-dispatch");
        let live = dispatch(&data, &request("GET", "/items", &[]));
        assert_eq!(live.status, 200);
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&live.body).expect("live JSON");
        assert_eq!(rows.len(), 2);

        let paged = dispatch(&data, &request("GET", "/items?limit=1&offset=1", &[]));
        assert_eq!(paged.status, 200);
        let paged: Vec<serde_json::Value> =
            serde_json::from_slice(&paged.body).expect("paged JSON");
        assert_eq!(paged.len(), 1, "offset is applied after the SQL limit");

        let deleted = dispatch(&data, &request("GET", "/items/deleted", &[]));
        assert_eq!(deleted.status, 200);
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&deleted.body).expect("deleted JSON");
        assert!(rows.is_empty());

        let search = dispatch(&data, &request("GET", "/search?q=alpha", &[]));
        assert_eq!(search.status, 200);
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&search.body).expect("search JSON");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["preview"], "alpha");

        let exported = dispatch(&data, &request("GET", "/export", &[]));
        assert_eq!(exported.status, 200);
        let document: serde_json::Value =
            serde_json::from_slice(&exported.body).expect("export JSON");
        assert_eq!(document["format"], EXPORT_FORMAT_LABEL);
        assert_eq!(document["items"].as_array().expect("items").len(), 2);
        assert!(document["tags"].is_object());

        let missing =
            ApiData::new(crate::test_support::scratch("api-missing").join("nope.sqlite3"));
        assert_eq!(
            dispatch(&missing, &request("GET", "/items", &[])).status,
            500,
            "a missing database is never an empty success"
        );
    }

    #[test]
    fn classify_routes_the_three_write_endpoints() {
        assert_eq!(
            classify(&request("DELETE", "/items/text-abc", &[])).expect("soft delete"),
            Route::SoftDelete {
                id: "text-abc".into()
            }
        );
        assert_eq!(
            classify(&request("DELETE", "/items/text-abc/permanent", &[])).expect("permanent"),
            Route::PermanentDelete {
                id: "text-abc".into()
            }
        );
        assert_eq!(
            classify(&request("POST", "/items/text-abc/restore", &[])).expect("restore"),
            Route::Restore {
                id: "text-abc".into()
            }
        );
        assert_eq!(
            classify(&request("POST", "/items/a%20b/restore", &[])).expect("decoded id"),
            Route::Restore { id: "a b".into() }
        );
    }

    #[test]
    fn write_endpoints_soft_delete_restore_and_permanently_delete() {
        let (data, alpha, _beta) = seeded_writable_data("api-write-lifecycle");

        let soft = dispatch(&data, &request("DELETE", &format!("/items/{alpha}"), &[]));
        assert_eq!(soft.status, 200);
        assert_eq!(soft.body.as_slice(), b"{\"changed\":true}");
        let deleted = dispatch(&data, &request("GET", "/items/deleted", &[]));
        assert_eq!(deleted.status, 200);
        assert!(
            rows(&deleted.body).iter().any(|row| row["id"] == alpha),
            "soft-deleted row must be in the recycle bin"
        );

        let restored = dispatch(
            &data,
            &request("POST", &format!("/items/{alpha}/restore"), &[]),
        );
        assert_eq!(restored.status, 200);
        let live = dispatch(&data, &request("GET", "/items", &[]));
        assert!(
            rows(&live.body).iter().any(|row| row["id"] == alpha),
            "restored row must be live again"
        );

        // Back into the bin, then hard-delete from there.
        assert_eq!(
            dispatch(&data, &request("DELETE", &format!("/items/{alpha}"), &[])).status,
            200
        );
        let permanent = dispatch(
            &data,
            &request("DELETE", &format!("/items/{alpha}/permanent"), &[]),
        );
        assert_eq!(permanent.status, 200);
        assert_eq!(permanent.body.as_slice(), b"{\"changed\":true}");
        let deleted = dispatch(&data, &request("GET", "/items/deleted", &[]));
        assert!(
            rows(&deleted.body).iter().all(|row| row["id"] != alpha),
            "a permanently deleted row must be gone"
        );

        for (method, target) in [
            ("DELETE", "/items/no-such-id"),
            ("DELETE", "/items/no-such-id/permanent"),
            ("POST", "/items/no-such-id/restore"),
        ] {
            assert_eq!(
                dispatch(&data, &request(method, target, &[])).status,
                404,
                "{target} with a missing row must be 404"
            );
        }
    }

    #[test]
    fn permanent_delete_rejects_a_live_row() {
        let (data, alpha, _beta) = seeded_writable_data("api-write-perm-scope");
        let attempted = dispatch(
            &data,
            &request("DELETE", &format!("/items/{alpha}/permanent"), &[]),
        );
        assert_eq!(
            attempted.status, 404,
            "only recycle-bin rows are eligible for permanent delete"
        );
        let live = dispatch(&data, &request("GET", "/items", &[]));
        assert!(
            rows(&live.body).iter().any(|row| row["id"] == alpha),
            "a rejected permanent delete must leave the live row untouched"
        );
    }

    #[test]
    fn write_endpoints_require_a_bearer_token() {
        let (_data, alpha, _beta) = seeded_writable_data("api-write-auth");
        let targets = [
            ("DELETE", format!("/items/{alpha}")),
            ("DELETE", format!("/items/{alpha}/permanent")),
            ("POST", format!("/items/{alpha}/restore")),
        ];
        let secret = b"top-secret";
        for (method, target) in &targets {
            let host = ("Host", "127.0.0.1:9");
            assert_eq!(
                authorize(&request(method, target, &[host]), None, 9)
                    .expect("no token")
                    .status,
                404,
                "no token means the write route does not exist"
            );
            assert_eq!(
                authorize(
                    &request(method, target, &[host, ("Authorization", "Bearer wrong")]),
                    Some(secret),
                    9
                )
                .expect("wrong token")
                .status,
                401
            );
            assert!(
                authorize(
                    &request(
                        method,
                        target,
                        &[host, ("Authorization", "Bearer top-secret")]
                    ),
                    Some(secret),
                    9
                )
                .is_none(),
                "a valid token must reach the write route"
            );
        }
    }

    #[test]
    fn write_endpoints_fail_closed_on_a_read_only_or_missing_store() {
        let (data, alpha, _beta) = seeded_writable_data("api-write-readonly");
        let targets = [
            ("DELETE", format!("/items/{alpha}")),
            ("DELETE", format!("/items/{alpha}/permanent")),
            ("POST", format!("/items/{alpha}/restore")),
        ];
        // This is the exact shape the released data root receives: no store, gate closed.
        let released_shape = ApiData::new(data.history_path.clone());
        for (method, target) in &targets {
            assert_eq!(
                dispatch(&released_shape, &request(method, target, &[])).status,
                403,
                "released-library shape must never write"
            );
        }
        // A half-open capability (gate on, no handle) is not enough either.
        let half_open = ApiData::with_write_capability(data.history_path.clone(), None, true);
        assert_eq!(
            dispatch(
                &half_open,
                &request("DELETE", &format!("/items/{alpha}"), &[])
            )
            .status,
            403
        );
        let live = dispatch(&data, &request("GET", "/items", &[]));
        assert!(
            rows(&live.body).iter().any(|row| row["id"] == alpha),
            "no rejected request may have touched the preview store"
        );
    }

    #[test]
    fn write_endpoints_reject_bad_ids_and_unknown_routes() {
        let (data, alpha, _beta) = seeded_writable_data("api-write-ids");
        for target in ["/items/", "/items/%ZZ", "/items/a%2Fb", "/items/%00"] {
            assert_eq!(
                dispatch(&data, &request("DELETE", target, &[])).status,
                400,
                "{target} must fail closed"
            );
        }
        assert_eq!(
            dispatch(&data, &request("POST", &format!("/items/{alpha}"), &[])).status,
            404,
            "POST /items/{{id}} is not a route"
        );
        assert_eq!(
            dispatch(
                &data,
                &request("GET", &format!("/items/{alpha}/restore"), &[])
            )
            .status,
            404,
            "restore is POST-only"
        );
        assert_eq!(
            dispatch(
                &data,
                &request("DELETE", &format!("/items/{alpha}/restore"), &[])
            )
            .status,
            400,
            "a second separator is a bad id, not a delete"
        );
    }

    // ---- F64 config wiring: dedicated preview keys, env precedence, fail-closed binds ----

    fn resolved(token: Option<Vec<u8>>) -> Option<String> {
        token.map(|bytes| String::from_utf8(bytes).expect("utf8 token"))
    }

    /// A store serialized in `SettingsState::save` shape (`{"values":{...}}`) is read back from a
    /// scratch preview root; no real conf file is written.
    #[test]
    fn read_api_config_uses_dedicated_preview_settings_keys() {
        let root = crate::test_support::scratch("api-config-store");
        let mut store = SettingsStore::default();
        store.set(TOKEN_KEY, serde_json::json!("store-secret"));
        store.set(PORT_KEY, serde_json::json!(45123));
        let conf = root.join("conf");
        std::fs::create_dir_all(&conf).expect("create scratch conf");
        std::fs::write(
            conf.join("settings.json"),
            serde_json::to_vec_pretty(&store).expect("serialize store"),
        )
        .expect("write scratch settings store");

        let (token, port) = read_api_config(&root);
        assert_eq!(
            token.as_deref(),
            Some("store-secret"),
            "store token takes effect"
        );
        assert_eq!(port, 45123, "store port takes effect");
    }

    #[test]
    fn env_token_overrides_the_store_token() {
        assert_eq!(
            resolved(resolve_token(
                Some(OsString::from("env-secret")),
                Some("store-secret".to_owned())
            ))
            .as_deref(),
            Some("env-secret"),
            "env wins over the store"
        );
        assert_eq!(
            resolved(resolve_token(None, Some("store-secret".to_owned()))).as_deref(),
            Some("store-secret"),
            "store is the fallback when env is absent"
        );
        assert_eq!(
            resolved(resolve_token(
                Some(OsString::from("   ")),
                Some("store-secret".to_owned())
            ))
            .as_deref(),
            Some("store-secret"),
            "a blank env value is treated as unset, not as a credential"
        );
    }

    #[test]
    fn invalid_ports_fall_back_to_an_ephemeral_bind() {
        assert_eq!(api_port_from_value(None), 0, "missing port = dynamic");
        assert_eq!(api_port_from_value(Some(&serde_json::json!(0))), 0);
        assert_eq!(api_port_from_value(Some(&serde_json::json!(-1))), 0);
        assert_eq!(api_port_from_value(Some(&serde_json::json!(70000))), 0);
        assert_eq!(api_port_from_value(Some(&serde_json::json!("8080"))), 0);
        assert_eq!(api_port_from_value(Some(&serde_json::json!(1))), 1);
        assert_eq!(api_port_from_value(Some(&serde_json::json!(65535))), 65535);
    }

    #[test]
    fn blank_token_exposes_health_only() {
        assert_eq!(api_token_from_value(None), None);
        assert_eq!(api_token_from_value(Some(&serde_json::json!(""))), None);
        assert_eq!(api_token_from_value(Some(&serde_json::json!("   "))), None);
        assert_eq!(
            api_token_from_value(Some(&serde_json::json!("  secret  "))).as_deref(),
            Some("  secret  "),
            "a non-blank token is preserved byte-for-byte"
        );

        let token = resolve_token(None, api_token_from_value(Some(&serde_json::json!("   "))));
        assert!(token.is_none(), "a blank store token is no token at all");
        let no_token = token.as_deref();
        let health = request("GET", "/health", &[("Host", "127.0.0.1:9")]);
        assert!(
            authorize(&health, no_token, 9).is_none(),
            "health stays open"
        );
        let items = request("GET", "/items", &[("Host", "127.0.0.1:9")]);
        assert_eq!(
            authorize(&items, no_token, 9).expect("no token").status,
            404,
            "every non-health route is hidden without a token"
        );
    }
}
