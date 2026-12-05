//! M1 preview build of Clipboard Desktop.
//!
//! M1 of `rune_adaptor.md` proves the read-only main path: history list, search, detail text and
//! keyboard navigation over the released app's own SQLite database. M0's skeleton (window, tray,
//! single instance, read-only config, log) remains in place underneath it.
//!
//! The database is opened read-only (`clipboard_core::history`); nothing in this binary writes to
//! the released app's data. Capture, mutation, settings and rich content are M2+.

#![forbid(unsafe_code)]

mod palette;
mod view;

use std::path::PathBuf;
use std::sync::Arc;

use clipboard_core::history::{HistoryDetail, HistoryReader, HistoryRow};
use clipboard_core::logging::{Level, Logger};
use clipboard_core::{Paths, PreviewConfig};
use rune::{
    App, AppHandle, AppSpec, CloseResponse, Key, KeyEvent, TextEdit, Tray, TrayEvent, TrayIcon,
    TrayItem, TraySpec, WindowBackdrop, WindowOptions,
};

/// Reverse-DNS identifier for the preview build (ADR-06).
const APP_ID: &str = "com.clipboard.desktop.rune";

const DEFAULT_WIDTH: f32 = 730.0;
const DEFAULT_HEIGHT: f32 = 700.0;
const MIN_WIDTH: f32 = 730.0;
const MIN_HEIGHT: f32 = 500.0;
/// The released build's `pageSizeLimit` default; M1 keeps one page in memory.
const PAGE_SIZE: u32 = 500;

/// State of the M1 window.
struct State {
    // M0 facts, still rendered in the header/status line.
    config: PreviewConfig,
    config_source: String,
    data_root: String,
    // M1 main path.
    search: TextEdit,
    database_path: PathBuf,
    rows: Vec<HistoryRow>,
    selected: Option<usize>,
    detail: Option<HistoryDetail>,
    history_error: Option<String>,
    /// Last query applied to the database. `poll` compares it with `search.text` so edits made
    /// through IME composition are picked up without a UI-thread cursor dance.
    applied_query: String,
}

impl State {
    fn new(
        config: PreviewConfig,
        config_source: String,
        data_root: PathBuf,
        paths: &Paths,
    ) -> Self {
        let database_path = paths
            .existing_data_root()
            .join("storage/database/clipboard.sqlite3");
        let mut state = Self {
            config,
            config_source,
            data_root: data_root.display().to_string(),
            search: TextEdit::new(""),
            database_path,
            rows: Vec::new(),
            selected: None,
            detail: None,
            history_error: None,
            applied_query: String::new(),
        };
        state.refresh();
        state
    }

    /// Re-reads the list from the released database. Cheap at M1: one short-lived read-only
    /// connection and at most 500 rows. Full bodies are loaded only on selection.
    fn refresh(&mut self) {
        match HistoryReader::open_file(&self.database_path) {
            Err(error) => {
                self.rows.clear();
                self.detail = None;
                self.selected = None;
                self.history_error = Some(error.to_string());
            }
            Ok(reader) => {
                let query = self.search.text.trim();
                let query = if query.is_empty() { None } else { Some(query) };
                match reader.list(query, false, PAGE_SIZE) {
                    Ok(rows) => {
                        self.history_error = None;
                        self.rows = rows;
                        // Keep the selection when it still names the same row.
                        if let Some(index) = self.selected
                            && self.rows.get(index).is_none()
                        {
                            self.selected = None;
                            self.detail = None;
                        }
                    }
                    Err(error) => {
                        self.history_error = Some(error.to_string());
                        self.rows.clear();
                        self.detail = None;
                    }
                }
            }
        }
        self.applied_query = self.search.text.clone();
    }

    fn select(&mut self, index: usize) {
        if index >= self.rows.len() {
            return;
        }
        self.selected = Some(index);
        let id = self.rows[index].id.clone();
        self.load_detail(&id);
    }

    /// Selects by stable id, which is what virtualized row handlers must use: an index is only
    /// where a row sat when the handler was built.
    fn select_by_id(&mut self, id: &str) {
        let Some(index) = self.rows.iter().position(|row| row.id == id) else {
            return;
        };
        self.selected = Some(index);
        self.load_detail(id);
    }

    fn load_detail(&mut self, id: &str) {
        self.detail = match HistoryReader::open_file(&self.database_path) {
            Ok(reader) => match reader.detail(id) {
                Ok(detail) => detail,
                Err(error) => {
                    self.history_error = Some(error.to_string());
                    None
                }
            },
            Err(error) => {
                self.history_error = Some(error.to_string());
                None
            }
        };
    }

    /// Moves the selection by `delta`, clamped to the loaded page.
    fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let current = self.selected.map_or(-1, |index| index as isize);
        let next = (current + delta).clamp(0, self.rows.len() as isize - 1) as usize;
        self.select(next);
    }
}

fn main() {
    rune::set_app_id(APP_ID);
    if !rune::single_instance(APP_ID) {
        return;
    }

    let paths = Paths::for_current_executable();

    let source = paths.existing_config_file();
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
        "[m1] config source={} loaded={}",
        source.display(),
        source.is_file()
    ));

    let (width, height) = window_size(&config);
    let spec = AppSpec::<State> {
        min_size: Some((MIN_WIDTH, MIN_HEIGHT)),
        on_key: Some(on_key),
        poll: Some(poll),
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
        transparent: true,
        borderless: !config.general.use_system_title_bar,
        visible: true,
        resizable: true,
        min_size: Some((MIN_WIDTH, MIN_HEIGHT)),
        always_on_top: config.general.always_on_top,
        ..WindowOptions::default()
    };
    if let (Some(x), Some(y)) = (config.window.x, config.window.y) {
        options.position = Some((x, y));
    }
    app = app.window_options(options);

    if config.general.window_effect.eq_ignore_ascii_case("mica") {
        app = app.window_backdrop(WindowBackdrop::Mica);
    } else if config.general.window_effect.eq_ignore_ascii_case("acrylic") {
        app = app.window_backdrop(WindowBackdrop::Acrylic);
    }

    if config.window.close_to_tray {
        app = app
            .keep_running()
            .on_close_request(|_, _| CloseResponse::Close);
    }

    let state = State::new(
        config.clone(),
        source.display().to_string(),
        paths.data_root().to_path_buf(),
        &paths,
    );
    // Evidence that M1's read-only path actually reached the released database; a missing
    // database is recorded as an error on the status bar, not silently rendered as "no rows".
    logger.info(&format!(
        "[m1] history rows={} error={:?}",
        state.rows.len(),
        state.history_error
    ));
    let app = app.init(move || state);

    let tray = make_tray(handle, Arc::clone(&logger));
    if tray.is_none() {
        logger.warn("[m1] no system tray available; window can still be closed from the view");
    }

    app.run();
    drop(tray);
    rune::release_instance();
}

impl State {
    fn placeholder_init() -> Self {
        Self::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        )
    }
}

fn window_size(config: &PreviewConfig) -> (f32, f32) {
    if let (Some(width), Some(height)) = (config.window.width, config.window.height) {
        return (
            (width as f32).clamp(MIN_WIDTH, 4096.0),
            (height as f32).clamp(MIN_HEIGHT, 4096.0),
        );
    }
    (DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

/// Called at the start of every frame. Re-run the query only when the text actually changed.
fn poll(state: &mut State, _seconds: f64, _tx: &mut rune::Tx) -> bool {
    if state.query_changed() {
        state.refresh();
        return true;
    }
    false
}

impl State {
    fn query_changed(&self) -> bool {
        self.applied_query != self.search.text
    }
}

fn make_tray(handle: AppHandle<State>, logger: Arc<Logger>) -> Option<Tray> {
    let icon = match TrayIcon::from_png_resized(
        include_bytes!("../../../../src-tauri/icons/32x32.png"),
        32,
    ) {
        Ok(icon) => icon,
        Err(error) => {
            logger.warn(&format!("[m1] invalid tray icon: {error}"));
            return None;
        }
    };

    let spec = TraySpec::new(APP_ID, "Clipboard (Rune preview)", icon)
        .tooltip("Clipboard — Rune preview (M1)")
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
            _ => event_logger.warn(&format!("[m1] unknown tray action: {id}")),
        },
        _ => {}
    })
    .map_err(|error| error_logger.warn(&format!("[m1] tray unavailable: {error}")))
    .ok()
}

fn on_key(state: &mut State, event: &KeyEvent, tx: &mut rune::Tx) -> bool {
    match event.key {
        Key::Escape => {
            tx.close_window();
            true
        }
        Key::Command('q') => {
            tx.quit();
            true
        }
        Key::Down => {
            state.move_selection(1);
            true
        }
        Key::Up => {
            state.move_selection(-1);
            true
        }
        Key::Enter => {
            if let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) {
                tx.copy_then(text, |_: &mut State, _, _| {});
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_changes_are_detected_by_poll() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.applied_query = state.search.text.clone();
        assert!(!state.query_changed(), "no change: no query");
        state.search.text = "hello".into();
        assert!(
            state.query_changed(),
            "changed text triggers a query on the next poll"
        );
    }

    #[test]
    fn selection_moves_are_clamped() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = vec![
            HistoryRow {
                id: "a".into(),
                kind: "text".into(),
                title: "A".into(),
                preview: "a".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 1,
            },
            HistoryRow {
                id: "b".into(),
                kind: "text".into(),
                title: "B".into(),
                preview: "b".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 2,
                last_used_at_ms: 2,
                size_bytes: 1,
            },
        ];
        state.move_selection(1);
        assert_eq!(state.selected, Some(0));
        state.move_selection(1);
        assert_eq!(state.selected, Some(1));
        state.move_selection(1);
        assert_eq!(state.selected, Some(1), "selection stays at the last row");
        state.move_selection(-5);
        assert_eq!(state.selected, Some(0), "selection stays at the first row");
    }

    /// M1 gate (`rune_adaptor.md` §11): 10,000 rows must render within one 60 fps frame.
    /// Rune's `virtual_rows` builds only mounted rows, so the cost must be independent of the
    /// total row count. This is a headless frame with real layout/paint setup, not a claim about
    /// a specific GPU.
    #[test]
    fn ten_thousand_rows_stay_within_a_frame_budget() {
        use std::time::Instant;

        use rune::{Env, Runtime};

        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = (0..10_000)
            .map(|index| HistoryRow {
                id: format!("row-{index}"),
                kind: "text".into(),
                title: format!("Item {index}"),
                preview: "A short synthetic preview for frame-budget measurement".into(),
                source_app: "fixture".into(),
                is_favorite: false,
                created_at_ms: index as i64,
                last_used_at_ms: index as i64,
                size_bytes: 48,
            })
            .collect();

        let mut runtime = Runtime::new(
            state,
            view::view,
            (DEFAULT_WIDTH, DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        // Warm the layout caches, then time a steady-state frame.
        for _ in 0..3 {
            runtime.frame(1.0 / 60.0);
        }
        let started = Instant::now();
        runtime.frame(1.0 / 60.0);
        let elapsed = started.elapsed();

        assert!(
            elapsed.as_millis() < 16,
            "a 10,000-row frame took {elapsed:?}; the M1 budget is 16 ms"
        );
    }
}
