//! Startup wiring and headless early-exit modes.
//!
//! Split out of `main.rs` (history/write refactor). The root keeps the
//! `AppSpec` type parameters and re-exports `run_export` for `cli.rs`; this
//! module owns the pre-GUI env/arg exits, the main event-loop assembly, and
//! the small pure helpers (`now_ms`, `window_size`) used by capture and
//! window sizing.

use std::sync::Arc;

use clipboard_core::history_write::WriteStore;
use clipboard_core::logging::{Level, Logger};
use clipboard_core::{Paths, PreviewConfig};
use rune::{
    App, AppSpec, CloseResponse, DoublePress, SharedWindowSpec, ShortcutModifier, WindowBackdrop,
    WindowOptions, WindowPlacement,
};

use crate::app::input::{
    make_tray, on_global_double_tap, on_key, on_key_capture, on_show_shortcut, poll,
};
use crate::app::settings_state::clamp_float_placement;
use crate::{
    APP_ID, DEFAULT_HEIGHT, DEFAULT_WIDTH, FLOAT_WINDOW_KEY, MIN_HEIGHT, MIN_WIDTH, State, api,
    cli, secondary, view,
};

/// F77: platform layer for the `general.launch-at-startup` preference. Re-exported here so the
/// settings UI can query/reflect the real per-user Windows Run-key value without depending on the
/// module path directly (`secondary/info.rs` will consume these). The UI consumer lives in the
/// shared `secondary/*/info.rs` files owned by the main thread, so allow-until-wired here.
#[allow(unused_imports)]
pub(crate) use crate::app::autostart::{AutostartStatus, autostart_status, set_autostart};

/// Headless export of the preview's own writable store.
///
/// `CLIPBOARD_RUNE_EXPORT=<path>` makes the process dump `WriteStore::export_all()` as pretty JSON
/// to `<path>` and `WriteStore::stats()` to a sibling `<stem>.stats.json`, then exit before any
/// window, tray, shortcut or single-instance lock is created. Errors go to stderr and end the
/// process with a non-zero status so a failed export is never mistaken for a successful one.
///
/// `data_root` is passed in so the same logic can be exercised with a temp `Paths` in a unit test;
/// `main` supplies `Paths::for_current_executable().data_root()`, the same root a normal launch
/// uses, so the export honours `CLIPBOARD_RUNE_DATA_DIR` for disposable profiles.
pub(crate) fn run_export(
    data_root: &std::path::Path,
    out_path: &std::path::Path,
) -> Result<(), String> {
    run_export_for_paths(data_root, out_path, &Paths::for_current_executable())
}

/// ADR-06 gate seam for `run_export`, parameterised by `Paths` so a UT can prove a collapsed root
/// is refused before any store is opened or file written.
fn run_export_for_paths(
    data_root: &std::path::Path,
    out_path: &std::path::Path,
    paths: &Paths,
) -> Result<(), String> {
    // ADR-06: every caller (GUI Ctrl+S / export button, CLI `export`, headless
    // `CLIPBOARD_RUNE_EXPORT`) reaches this function. Refuse an override that collapsed the
    // preview root onto the released root before any `WriteStore::open` (which runs schema DDL).
    if !paths.writable_ok() {
        return Err(
            "preview data root collapses into the released data root; refusing writes (ADR-06)"
                .to_owned(),
        );
    }
    let store = WriteStore::open(data_root).map_err(|error| error.to_string())?;
    let export = store.export_all().map_err(|error| error.to_string())?;
    let stats = store.stats().map_err(|error| error.to_string())?;
    let export_json = serde_json::to_vec_pretty(&export).map_err(|error| error.to_string())?;
    // `StoreStats` is a plain read-only count struct without a Serialize impl; build the JSON
    // from its public fields here so the core crate stays untouched.
    let stats_value = serde_json::json!({
        "total_items": stats.total_items,
        "deleted_items": stats.deleted_items,
        "favorite_items": stats.favorite_items,
        "total_bytes": stats.total_bytes,
    });
    let stats_json = serde_json::to_vec_pretty(&stats_value).map_err(|error| error.to_string())?;

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(out_path, &export_json).map_err(|error| error.to_string())?;

    let mut stats_path = out_path.to_path_buf();
    let stem = out_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("export");
    stats_path.set_file_name(format!("{stem}.stats.json"));
    std::fs::write(&stats_path, &stats_json).map_err(|error| error.to_string())?;

    println!(
        "exported {} item(s) to {} (stats: {})",
        export["items"].as_array().map_or(0, Vec::len),
        out_path.display(),
        stats_path.display()
    );
    Ok(())
}

/// ADR-06 hard gate for the pre-GUI API and the `--cli` write commands. `Paths::data_root()` is the
/// preview's own root by construction (`PREVIEW_IDENTIFIER`, or the explicit `CLIPBOARD_RUNE_DATA_DIR`
/// override), while `existing_data_root()` is the released app's read-only data. Comparing the two keeps a
/// misconfigured override fail-closed. No `State` exists yet at this point, so this root check is
/// the pre-GUI equivalent of the UI's `use_preview` condition. `cli.rs` reuses the same predicate
/// before opening `WriteStore` for `get`/`delete`.
pub(crate) fn api_write_capable(paths: &Paths) -> bool {
    paths.writable_ok()
}

/// Runs the three env/arg early-exit modes that must precede every GUI side effect, in the same
/// order as before: health API, headless export, then `--cli`. Returns `true` when the mode
/// handled the launch and `main` must return; `false` means continue into the normal GUI path.
/// Failures keep their original stderr message and `process::exit(1)` — they never fall through.
fn run_pre_gui_exits() -> bool {
    // Opt-in loopback API (see api.rs). Runs before every GUI side effect and diverges (`-> !`):
    // the API owns this process, so no window, tray, shortcut or single-instance lock is created.
    if std::env::var_os("CLIPBOARD_RUNE_API_HEALTH").is_some() {
        // Same root a normal launch uses (honours CLIPBOARD_RUNE_DATA_DIR). `data_root` is the
        // preview's own store; `existing_data_root` is the released app's read-only database.
        let paths = Paths::for_current_executable();
        let data_root = paths.data_root().to_path_buf();
        let history_path = data_root
            .join("storage")
            .join("database")
            .join("clipboard.sqlite3");
        // F64: read the two dedicated keys from the preview-owned settings store before any GUI
        // side effect. `CLIPBOARD_RUNE_API_TOKEN` still overrides the token inside `serve_api`;
        // a missing/invalid port keeps the historical OS-assigned bind. ADR-06: this reads the
        // preview `<data_root>/conf/settings.json`, never the released `conf/api.token` or
        // `conf/api.port` files.
        let (token, port) = api::read_api_config(&data_root);
        if api_write_capable(&paths) {
            // ADR-06: only the preview root ever reaches `WriteStore`. It is opened once and
            // shared across the API worker threads (it owns a Mutex<Connection>).
            match WriteStore::open(&data_root) {
                Ok(store) => api::serve_api(api::ApiData::with_connection_config(
                    history_path,
                    Some(Arc::new(store)),
                    true,
                    token,
                    port,
                )),
                Err(error) => {
                    eprintln!("clipboard-rune API preview store failed: {error}");
                    std::process::exit(1);
                }
            }
        } else {
            // Defensive fail-closed branch: an override collapsing the preview root onto the
            // released root must never be handed a write handle. Reads still work; the API's
            // three write routes answer 403. The connection settings still apply to the bind.
            api::serve_api(api::ApiData::with_connection_config(
                history_path,
                None,
                false,
                token,
                port,
            ));
        }
    }

    // A headless export runs before every GUI side effect: no app id, no single-instance claim, no
    // config/logger, no window, no tray and no global shortcut. This makes the capability usable
    // from a script and verifiable on this machine without opening a window.
    if let Some(out_path) = std::env::var_os("CLIPBOARD_RUNE_EXPORT") {
        // `for_current_executable()` is the sole resolver that reads CLIPBOARD_RUNE_DATA_DIR
        // (paths.rs:39-45); `resolve(None, None)` would export from the real APPDATA instead of
        // the isolated preview root, so use the same root a normal launch uses.
        let data_root = Paths::for_current_executable().data_root().to_path_buf();
        if let Err(error) = run_export(&data_root, std::path::Path::new(&out_path)) {
            eprintln!("clipboard-rune export failed: {error}");
            std::process::exit(1);
        }
        return true;
    }

    // `--cli` runs a read-only command without touching the GUI, config or single-instance lock.
    if let Some(args) = cli::extract_cli_args() {
        if let Err(error) = cli::run(&args) {
            eprintln!("clipboard-rune cli failed: {error}");
            std::process::exit(1);
        }
        return true;
    }

    false
}

pub fn run() {
    if run_pre_gui_exits() {
        return;
    }

    rune::set_app_id(APP_ID);
    // Headless verification (`--snap` / `--tree`) must be able to run alongside a real preview or
    // the released app; claiming the single-instance lock would make those gates fail for the
    // wrong reason. The env switch is explicit so a normal launch keeps the one-instance rule.
    let headless = std::env::var_os("CLIPBOARD_RUNE_HEADLESS").is_some();
    if !headless && !rune::single_instance(APP_ID) {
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
        setup: Some(State::setup),
        on_key: Some(on_key),
        poll: Some(poll),
        ..AppSpec::new(
            "Clipboard",
            (width, height),
            State::placeholder_init,
            view::view,
        )
    };

    let accelerator =
        std::env::var("CLIPBOARD_RUNE_SHORTCUT").unwrap_or_else(|_| "Ctrl+Alt+Shift+C".to_owned());
    // F34: opt into lone modifier key events so `on_key` can detect a bare Ctrl/Alt double tap.
    // Rune delivers them as `Key::Modifier { modifier, pressed }` only when enabled
    // (rune-edit/keys.rs:305-312, app/options.rs:249-258); without this the double-tap tracker
    // never sees the presses/releases and F34 stays missing. Chord matching is unaffected —
    // Rune's built-in shortcut handling ignores such events.
    let mut app = App::new(spec)
        // F34: see every non-modifier key in the capture phase, before a focused text field can
        // consume an edit chord and keep it from `on_key`, so Ctrl+C/V/A/X/Z/Y always interrupts
        // the pending bare-modifier tap (the observer returns false and changes no dispatch).
        .on_key_capture(on_key_capture)
        .modifier_keys()
        .global_shortcut_named(
            &accelerator,
            "com.clipboard.desktop.rune.show",
            "Show Clipboard preview",
            on_show_shortcut,
        )
        // F34: OS-global bare Ctrl / Alt double tap, matching the release's low-level keyboard
        // hook (`src-tauri/src/platform/windows/hotkey/double_tap.rs`). This fires even while our
        // window is hidden or unfocused, so the same gesture shows it again. Rune registers a
        // `WH_KEYBOARD_LL` hook for these (shortcuts/windows.rs:44-76,240-247); on Wayland it
        // reports `ShortcutError::Unsupported` via `take_shortcut_errors`, which the on_ready
        // logger below surfaces. Both handlers share a 150 ms dedupe with the window-level
        // tracker so one physical double tap toggles exactly once.
        .global_double_press(
            DoublePress::new(ShortcutModifier::Ctrl),
            on_global_double_tap,
        )
        .global_double_press(
            DoublePress::new(ShortcutModifier::Alt),
            on_global_double_tap,
        );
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
    if let Some(rect) = clipboard_core::geometry::WindowRect::from_config(
        config.window.x,
        config.window.y,
        config.window.width,
        config.window.height,
    ) {
        // The released build persists `outer_position()` (physical pixels), the same space Rune's
        // `WindowOptions::position` documents. Clamp to the current displays so a saved window
        // cannot land off-screen after a monitor change (M4).
        let areas: Vec<clipboard_core::geometry::WorkArea> = rune::displays()
            .iter()
            .map(|display| clipboard_core::geometry::WorkArea {
                x: display.position.0,
                y: display.position.1,
                width: display.size.0,
                height: display.size.1,
            })
            .collect();
        let restored = rect.clamped_to(&areas);
        options.position = Some((restored.x, restored.y));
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

    let (settings_window, float_window) = build_secondary_windows(
        &mut app,
        headless,
        &paths.data_root().join("conf/settings.json"),
    );

    let mut state = State::new(
        config.clone(),
        source.display().to_string(),
        paths.data_root().to_path_buf(),
        &paths,
    );
    state.settings.load();
    // G4: restore the toolbar theme toggle's persisted base theme after validation has cleaned
    // the store. A separate key keeps it out of the 163-field inventory and ADR-06 keeps the
    // write in the preview data root, never the released config.
    state.load_base_theme();
    // F50: restore numeric theme tokens written by the appearance font sliders after the store
    // has been validated. The same key is a plain settings-store value, so validation keeps it.
    state.load_number_tokens();
    // F05: hydrate the source-mapping rules from the settings store after validation has cleaned
    // it. Uses a separate key from `capture.sourceMapping` so the inventory's read-only validation
    // cannot drop the persisted rules.
    state.load_source_rules();
    // F27: hydrate the direct-delete switch from the same validated settings store.
    state.load_direct_delete();
    state.load_detail_display_mode();
    // Evidence that M1's read-only path actually reached the released database; a missing
    // database is recorded as an error on the status bar, not silently rendered as "no rows".
    logger.info(&format!(
        "[m1] history rows={} error={:?}",
        state.rows.len(),
        state.history_error
    ));
    let init_handle = handle.clone();
    // F78: snapshot the persisted pause value before `state` moves into `init`, so the tray's
    // checkmark starts from the same key the capture policy reads (`write.rs::PAUSE_KEY`). The
    // tray closure flips and saves it later via `AppHandle::update`, so no extra lock handle is
    // passed into `make_tray`.
    let initial_pause = state
        .settings
        .values
        .get("recording.pause", &serde_json::Value::Bool(false))
        .as_bool()
        .unwrap_or(false);
    // `State::new` runs before the secondary handles exist (it needs only the data root), so seed
    // the retained handles here, inside `init`, where the state actually enters the app. The
    // originals are cloned because the tray below also needs them.
    let init_settings_window = settings_window.clone();
    let init_float_window = float_window.clone();
    let app = app.init(move || {
        let mut state = state;
        state.handle = Some(init_handle.clone());
        state.settings_window = Some(init_settings_window.clone());
        state.float_window = Some(init_float_window.clone());
        state
    });

    let ready_handle = handle.clone();
    let ready_logger = Arc::clone(&logger);
    let app = app.on_ready(move |_| {
        let errors = ready_handle.take_shortcut_errors();
        if errors.is_empty() {
            ready_logger.info("[m4] global shortcut registered");
            return;
        }
        let summary = errors
            .iter()
            .map(|error| error.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        ready_logger.warn(&format!("[m4] global shortcut failed: {summary}"));
        ready_handle.update(move |state, _| {
            state.shortcut_status = Some(summary.clone());
        });
    });

    let tray = if headless {
        None
    } else {
        let tray = make_tray(
            handle,
            Arc::clone(&logger),
            settings_window.clone(),
            float_window.clone(),
            initial_pause,
        );
        if tray.is_none() {
            logger.warn("[m1] no system tray available; window can still be closed from the view");
        }
        tray
    };

    app.run();
    drop(tray);
    rune::release_instance();
}

/// Registers the two M4 secondary windows that share `State` with the main window. Rune keeps
/// them live-synced, and closing either leaves the app and the other windows alive (three windows
/// coexist). Both are hidden on a normal launch; headless gates need them visible so `--script`
/// can address their controls by key. Returns the settings and float handles in that order.
fn build_secondary_windows(
    app: &mut App<State>,
    headless: bool,
    settings_path: &std::path::Path,
) -> (rune::WindowHandle, rune::WindowHandle) {
    let settings = SharedWindowSpec::new(
        "settings",
        "Clipboard — Settings",
        (720.0, 560.0),
        secondary::settings_view,
    )
    .min_size((520.0, 400.0))
    .on_key(secondary::secondary_key)
    .keep_running()
    .options(WindowOptions {
        // Headless gates must be able to reach settings controls by key; Rune's `--script` only
        // addresses visible windows (`tooling/headless/windows/target.rs:50`). A normal launch
        // still starts with just the main window.
        visible: headless,
        borderless: false,
        ..WindowOptions::default()
    });
    let settings_window = app.shared_window(settings);

    let float_panel = SharedWindowSpec::new(
        FLOAT_WINDOW_KEY,
        "Clipboard — Quick",
        (320.0, 180.0),
        secondary::float_view,
    )
    .on_key(secondary::secondary_key)
    .keep_running()
    .options(WindowOptions {
        // Match the settings window: headless gates can address both secondary windows by key.
        visible: headless,
        borderless: true,
        always_on_top: true,
        min_size: Some((240.0, 120.0)),
        ..WindowOptions::default()
    });
    let float_panel = if headless {
        // Headless tooling uses virtual desktops and never produces native placement events; a
        // restored physical position would be meaningless there. Keep the default placement.
        float_panel
    } else if let Some(saved) =
        crate::app::settings_state::remembered_float_placement(settings_path)
    {
        // Clamp to the current work areas before restoring, so a window saved on a monitor that
        // was since disconnected cannot land off-screen (M4/multi-monitor rule). The size is kept
        // from the saved placement; `window_placement` restores physical pixels on Windows/X11.
        let areas: Vec<clipboard_core::geometry::WorkArea> = rune::displays()
            .iter()
            .map(|display| clipboard_core::geometry::WorkArea {
                x: display.position.0,
                y: display.position.1,
                width: display.size.0,
                height: display.size.1,
            })
            .collect();
        let (x, y) = clamp_float_placement(&saved, &areas);
        float_panel.window_placement(WindowPlacement {
            position: (x, y),
            ..saved
        })
    } else {
        float_panel
    };
    // Persist a real drag when "Remember Window Position" is enabled. The handler is registered
    // on this shared window only, and `on_float_placement` re-checks `Tx::window_key()` so a
    // placement from the main/settings windows cannot overwrite the float's saved position.
    let float_panel = float_panel.on_placement(State::on_float_placement);
    let float_window = app.shared_window(float_panel);

    (settings_window, float_window)
}

pub(crate) fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use clipboard_core::{Paths, history_write::WriteStore};

    /// Headless export is pure file logic: no Rune runtime, window or event loop. It writes the
    /// snapshot and a sibling stats file from the preview store, and both must describe the rows
    /// that were actually captured (items/tags/version in the export, counts in the stats).
    #[test]
    fn headless_export_writes_snapshot_and_sibling_stats() {
        let scratch = test_support::scratch("headless-export");
        let data_root = scratch.join("data-root");
        let paths = Paths::resolve(None, Some(data_root.clone()));
        let store = WriteStore::open(paths.data_root()).expect("open preview store");
        let first = store
            .capture("alpha", "test", false)
            .expect("capture alpha");
        store.capture("beta", "test", true).expect("capture beta");
        store.add_tag(&first.id, "work").expect("tag alpha");

        let out_path = scratch.join("nested").join("export.json");
        run_export(paths.data_root(), &out_path).expect("headless export");

        let export_bytes = std::fs::read(&out_path).expect("export file exists");
        let export: serde_json::Value =
            serde_json::from_slice(&export_bytes).expect("export is JSON");
        assert_eq!(export["version"], 1, "export carries a format version");
        assert!(
            export.get("tags").is_some_and(serde_json::Value::is_object),
            "export carries a tags object"
        );
        let items = export["items"].as_array().expect("export carries items");
        assert_eq!(items.len(), 2, "both captured rows are exported");
        assert!(
            items.iter().any(|item| item["text_content"] == "alpha"),
            "first row present in export"
        );

        let stats_path = scratch.join("nested").join("export.stats.json");
        let stats_bytes = std::fs::read(&stats_path).expect("stats file exists");
        let stats: serde_json::Value = serde_json::from_slice(&stats_bytes).expect("stats is JSON");
        assert_eq!(stats["total_items"], 2);
        assert_eq!(stats["deleted_items"], 0);
    }

    /// ADR-06: a collapsed root refuses headless export before any store open or file write.
    #[test]
    fn headless_export_refuses_collapsed_root_without_writing() {
        let scratch = test_support::scratch("headless-export-collapsed");
        let collapsed = Paths::resolve(Some(scratch.clone()), Some(scratch.clone()));
        assert!(!collapsed.writable_ok());
        let out_path = scratch.join("export.json");
        let err = run_export_for_paths(collapsed.data_root(), &out_path, &collapsed)
            .expect_err("collapsed root refused");
        assert!(
            err.contains("collapses into the released data root"),
            "{err}"
        );
        assert!(!out_path.exists(), "no export file was written");
    }

    /// ADR-06 gate evidence: the write handle is armed for the preview root and withheld the
    /// moment an override makes the preview root collapse onto the released app's root.
    #[test]
    fn api_write_capability_is_preview_only_and_fails_closed() {
        let scratch = test_support::scratch("api-write-gate");
        let preview = Paths::resolve(Some(scratch.clone()), None);
        assert_ne!(preview.data_root(), preview.existing_data_root());
        assert!(api_write_capable(&preview));

        let collapsed = Paths::resolve(Some(scratch.clone()), Some(scratch));
        assert_eq!(collapsed.data_root(), collapsed.existing_data_root());
        assert!(!api_write_capable(&collapsed));
    }
}
