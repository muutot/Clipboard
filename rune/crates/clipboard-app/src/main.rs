//! M0 skeleton of the Rune preview build.
//!
//! What this binary proves, and nothing more (rune_adaptor.md §11, M0):
//!
//! - a `rune/` workspace builds against the pinned upstream `dev` revision;
//! - a transparent, borderless window opens and a tray icon can show/hide it and quit;
//! - one instance runs at a time, under the preview identifier so it can sit beside the
//!   released app;
//! - the released app's `conf/conf.json` is read *read-only* and its values drive the window;
//! - a log file is written under the preview's own data directory.
//!
//! History, search, capture, settings and OCR are M1+. This view deliberately labels itself a
//! skeleton rather than pretending to be the main UI.

#![forbid(unsafe_code)]

mod palette;
mod view;

use std::sync::Arc;

use clipboard_core::logging::{Level, Logger};
use clipboard_core::{Paths, PreviewConfig};
use rune::{
    App, AppHandle, AppSpec, CloseResponse, Key, KeyEvent, Tray, TrayEvent, TrayIcon, TrayItem,
    TraySpec, WindowBackdrop, WindowOptions,
};

/// Reverse-DNS identifier for the preview build (ADR-06). Also its data directory name and its
/// single-instance lock name, so a second launch finds this process instead of opening a second
/// window over the same data.
const APP_ID: &str = "com.clipboard.desktop.rune";

/// The released main window's defaults (`src-tauri/tauri.conf.json`).
const DEFAULT_WIDTH: f32 = 730.0;
const DEFAULT_HEIGHT: f32 = 700.0;
const MIN_WIDTH: f32 = 730.0;
const MIN_HEIGHT: f32 = 500.0;

/// State of the skeleton window. Everything in it is immutable after startup: there is no data
/// to respond to yet, so a whole-tree rebuild is not a concern at M0.
struct State {
    config: PreviewConfig,
    config_loaded: bool,
    config_source: String,
    log_path: Option<String>,
    data_root: String,
}

impl State {
    fn new(
        config: PreviewConfig,
        config_loaded: bool,
        config_source: String,
        log_path: Option<String>,
        data_root: String,
    ) -> Self {
        Self {
            config,
            config_loaded,
            config_source,
            log_path,
            data_root,
        }
    }
}

fn main() {
    // Rune's single-instance claim must happen before any window is opened: a later launch
    // without links reopens this process, which brings the front window forward.
    rune::set_app_id(APP_ID);
    if !rune::single_instance(APP_ID) {
        return;
    }

    let paths = Paths::for_current_executable();

    // Load before opening the log so the configured severity is applied from the first line.
    // Warnings are collected and replayed once the logger exists (the loader itself is
    // read-only and never writes).
    let source = paths.existing_config_file();
    let config_loaded = source.is_file();
    let mut startup_warnings = Vec::new();
    let config = PreviewConfig::load(&paths, |message| startup_warnings.push(message.to_owned()));

    let logger = Arc::new(
        Logger::open(&paths, Level::from_setting(&config.general.log_level))
            .unwrap_or_else(Logger::disabled),
    );
    for warning in &startup_warnings {
        logger.warn(warning);
    }
    logger.info(&format!(
        "[m0] config source={} loaded={config_loaded}",
        source.display()
    ));
    logger.info(&format!("[m0] data root={}", paths.data_root().display()));

    let (width, height) = window_size(&config);
    let spec = AppSpec::<State> {
        min_size: Some((MIN_WIDTH, MIN_HEIGHT)),
        on_key: Some(on_key),
        ..AppSpec::new(
            "Clipboard",
            (width, height),
            State::placeholder_init,
            view::view,
        )
    };

    let mut app = App::new(spec);
    let handle = app.handle();

    let mut options = WindowOptions {
        // The released main window is `decorations: false, transparent: true` and starts hidden,
        // opened by the global hotkey. M0 has no hotkey yet, so it opens visible; the tray can
        // hide it. Boundaries of the transparent window are painted by the view.
        transparent: true,
        borderless: !config.general.use_system_title_bar,
        visible: true,
        resizable: true,
        min_size: Some((MIN_WIDTH, MIN_HEIGHT)),
        always_on_top: config.general.always_on_top,
        ..WindowOptions::default()
    };
    if let (Some(x), Some(y)) = (config.window.x, config.window.y) {
        // The released build persists `outer_position()` (physical pixels), which is the same
        // coordinate space Rune's `WindowOptions::position` documents.
        options.position = Some((x, y));
    }
    app = app.window_options(options);

    if config.general.window_effect.eq_ignore_ascii_case("mica") {
        app = app.window_backdrop(WindowBackdrop::Mica);
    } else if config.general.window_effect.eq_ignore_ascii_case("acrylic") {
        app = app.window_backdrop(WindowBackdrop::Acrylic);
    }

    if config.window.close_to_tray {
        // Closing the window ends the window, not the process; the tray stays and can reopen it.
        app = app
            .keep_running()
            .on_close_request(|_, _| CloseResponse::Close);
    }

    let state = State::new(
        config.clone(),
        config_loaded,
        source.display().to_string(),
        paths.log_file().to_str().map(str::to_owned),
        paths.data_root().display().to_string(),
    );
    let init_handle = handle.clone();
    let app = app.init(move || {
        let _ = &init_handle; // the handle is kept alive by the tray; state is data-only at M0
        state
    });

    // Keep the tray alive until the event loop returns: dropping it removes the icon (Rune's
    // `Tray` docs). The closure runs on the tray thread, so it talks to the app through the
    // thread-safe `AppHandle`, never through `State` directly.
    let tray = make_tray(handle, Arc::clone(&logger));
    if tray.is_none() {
        logger.warn("[m0] no system tray available; window can still be closed from the view");
    }

    app.run();
    drop(tray);
    rune::release_instance();
}

impl State {
    /// `AppSpec::init` is a plain function pointer; the real state is injected by `App::init`,
    /// which accepts a closure. This placeholder is never called.
    fn placeholder_init() -> Self {
        Self::new(
            PreviewConfig::default(),
            false,
            String::new(),
            None,
            String::new(),
        )
    }
}

/// Window size from the released config, falling back to its `tauri.conf.json` defaults.
fn window_size(config: &PreviewConfig) -> (f32, f32) {
    if let (Some(width), Some(height)) = (config.window.width, config.window.height) {
        return (
            (width as f32).clamp(MIN_WIDTH, 4096.0),
            (height as f32).clamp(MIN_HEIGHT, 4096.0),
        );
    }
    (DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

fn make_tray(handle: AppHandle<State>, logger: Arc<Logger>) -> Option<Tray> {
    let icon = match TrayIcon::from_png_resized(
        include_bytes!("../../../../src-tauri/icons/32x32.png"),
        32,
    ) {
        Ok(icon) => icon,
        Err(error) => {
            logger.warn(&format!("[m0] invalid tray icon: {error}"));
            return None;
        }
    };

    let spec = TraySpec::new(APP_ID, "Clipboard (Rune preview)", icon)
        .tooltip("Clipboard — Rune preview (M0)")
        .menu(vec![
            TrayItem::action("show", "Show window"),
            TrayItem::action("hide", "Hide window"),
            TrayItem::Separator,
            TrayItem::action("quit", "Quit preview"),
        ]);

    let event_logger = Arc::clone(&logger);
    let error_logger = Arc::clone(&logger);
    Tray::new(spec, move |event| match event {
        TrayEvent::Activate { .. } => handle.open(),
        TrayEvent::Menu(id) => match id.as_str() {
            "show" => handle.open(),
            "hide" => handle.hide(),
            "quit" => handle.quit(),
            _ => event_logger.warn(&format!("[m0] unknown tray action: {id}")),
        },
        _ => {}
    })
    .map_err(|error| error_logger.warn(&format!("[m0] tray unavailable: {error}")))
    .ok()
}

fn on_key(_state: &mut State, event: &KeyEvent, tx: &mut rune::Tx) -> bool {
    match event.key {
        // Esc closes the window; with keep_running that hides it to the tray.
        Key::Escape => {
            tx.close_window();
            true
        }
        Key::Command('q') => {
            tx.quit();
            true
        }
        _ => false,
    }
}
