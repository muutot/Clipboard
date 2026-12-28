//! Loopback-only HTTP API for scripts and local automation.
//!
//! The module is split by concern so a reader can jump straight to the topic:
//!
//! | File        | Owns                                                                      |
//! | ----------- | ------------------------------------------------------------------------- |
//! | `mod.rs`    | `LocalApiServer` lifecycle (construction, bind, start, stop) and limits   |
//! | `http.rs`   | Constants, accept loop, connection handler, HTTP framing, auth, responses |
//! | `routes.rs` | Endpoint dispatch plus the JSON/query/text helpers the endpoints need     |
//! | `tests.rs`  | Unit and loopback tests for every file above                              |

use std::net::TcpListener;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, RwLock, mpsc};
use std::thread::{self, JoinHandle};

use crate::item_operations::CopyContext;
use crate::state::CaptureState;
use crate::storage::Database;

use http::{ServeContext, SharedToken, serve};

mod http;
mod routes;

#[cfg(test)]
mod tests;

/// A loopback-only HTTP API for scripts and local automation.
///
/// The server starts by default from the Tauri startup path (the settings
/// panel can disable it) and never binds a public interface. It owns a
/// separate SQLite connection wrapped in `Arc`, so API requests can safely run
/// alongside the desktop UI.
///
/// Every request must present `Authorization: Bearer <token>` (the token is
/// persisted beside the config at `conf/api.token`), must target
/// `Host: 127.0.0.1:<port>` (or `localhost:<port>`), and must NOT carry an
/// `Origin` header. The last rule is what keeps browser pages — the CSRF and
/// DNS-rebinding threat model — unable to reach the clipboard history even
/// from a malicious website running on the same machine.
pub struct LocalApiServer {
    pub port: u16,
    database: Option<Arc<Database>>,
    stop_sender: Option<mpsc::Sender<()>>,
    handle: Option<JoinHandle<()>>,
    page_size_limit: u32,
    search_page_size_limit: u32,
    token: Option<SharedToken>,
    copy_context: CopyContext,
    capture: Option<CaptureState>,
    on_change: Arc<dyn Fn() + Send + Sync>,
}

impl LocalApiServer {
    pub fn new(port: u16) -> Self {
        Self {
            port,
            database: None,
            stop_sender: None,
            handle: None,
            page_size_limit: 500,
            search_page_size_limit: 500,
            token: None,
            copy_context: CopyContext::default(),
            capture: None,
            on_change: Arc::new(|| {}),
        }
    }

    pub fn with_database(port: u16, database: Arc<Database>) -> Self {
        let mut server = Self::new(port);
        server.database = Some(database);
        server
    }

    /// Installs the file/self-trigger context used when API requests write to
    /// the database. Required before start in production.
    pub fn set_copy_context(&mut self, context: CopyContext) {
        self.copy_context = context;
    }

    /// Installs the capture-policy state the paste endpoint gates through.
    /// Required before start in production: without it the paste endpoint
    /// would bypass pause, sensitive-content, and size rules.
    pub fn set_capture_state(&mut self, capture: CaptureState) {
        self.capture = Some(capture);
    }
    pub fn set_change_callback(&mut self, callback: Arc<dyn Fn() + Send + Sync>) {
        self.on_change = callback;
    }

    /// Sets or rotates the bearer token clients must present. A token is
    /// required before start; rotating while running takes effect on the next
    /// request.
    pub fn set_token(&mut self, token: String) {
        match &self.token {
            Some(shared) => {
                *shared
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Arc::new(token);
            }
            None => self.token = Some(Arc::new(RwLock::new(Arc::new(token)))),
        }
    }

    pub fn start(&mut self) -> Result<u16, String> {
        let database = self
            .database
            .clone()
            .ok_or_else(|| "local API database is not configured".to_owned())?;
        self.start_with_database(database)
    }

    pub fn start_with_database(&mut self, database: Arc<Database>) -> Result<u16, String> {
        if self.handle.is_some() {
            return Err("local API server is already running".to_owned());
        }
        let token = self
            .token
            .clone()
            .ok_or_else(|| "local API token is not configured".to_owned())?;

        let listener = TcpListener::bind(("127.0.0.1", self.port))
            .map_err(|error| format!("failed to bind local API: {error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("failed to configure local API listener: {error}"))?;
        self.port = listener
            .local_addr()
            .map_err(|error| format!("failed to inspect local API listener: {error}"))?
            .port();
        self.database = Some(database.clone());

        let (stop_sender, stop_receiver) = mpsc::channel();
        let active_connections = Arc::new(AtomicUsize::new(0));
        let context = ServeContext {
            database,
            page_size_limit: self.page_size_limit,
            search_page_size_limit: self.search_page_size_limit,
            token,
            port: self.port,
            active_connections,
            copy_context: self.copy_context.clone(),
            capture: self.capture.clone(),
            on_change: self.on_change.clone(),
        };
        let handle = thread::Builder::new()
            .name("clipboard-local-api".to_owned())
            .spawn(move || serve(listener, stop_receiver, context))
            .map_err(|error| format!("failed to start local API: {error}"))?;
        self.stop_sender = Some(stop_sender);
        self.handle = Some(handle);
        Ok(self.port)
    }

    pub fn is_running(&self) -> bool {
        self.handle.is_some()
    }

    pub fn set_port(&mut self, port: u16) -> Result<(), String> {
        if self.is_running() {
            return Err("local API server is already running".to_owned());
        }
        self.port = port;
        Ok(())
    }

    pub fn set_limits(&mut self, page_size_limit: u32, search_page_size_limit: u32) {
        self.page_size_limit = page_size_limit;
        self.search_page_size_limit = search_page_size_limit;
    }

    pub fn stop(&mut self) -> Result<(), String> {
        if let Some(sender) = self.stop_sender.take() {
            let _ = sender.send(());
        }
        if let Some(handle) = self.handle.take()
            && handle.thread().id() != thread::current().id()
        {
            handle
                .join()
                .map_err(|_| "local API thread terminated with a panic".to_owned())?;
        }
        Ok(())
    }
}

impl Drop for LocalApiServer {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
