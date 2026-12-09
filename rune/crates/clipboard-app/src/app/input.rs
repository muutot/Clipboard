//! Event-loop input: frame polling, tray, global shortcut and main-window keys.
//!
//! Split out of `main.rs`. The `AppSpec` handler signatures (`poll`, `on_key`,
//! `on_show_shortcut`) stay exactly as declared; the tray icon is embedded at
//! compile time, so the include path is one directory deeper than in the root.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use clipboard_core::logging::Logger;
use clipboard_core::platform::{
    capture_quick_paste_target, foreground_window_handle, remember_quick_paste_target,
    restore_window_and_paste, take_quick_paste_target, window_process_id,
};
use rune::{AppHandle, Key, KeyEvent, Modifier, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};

use crate::{APP_ID, HistoryFilterKind, PAGE_SIZE, SEARCH_DEBOUNCE, State};

/// F30: record the window the user came from *before* our window takes focus. The Win32 calls and
/// the self-process guard live in `clipboard-core::platform` because this crate forbids `unsafe`.
/// The target is a no-op off Windows (`foreground_window_handle()` returns `None`). The preview's
/// own process id is obtained with `std::process::id` so the main window is never a paste target.
pub(crate) fn remember_previous_window() {
    let Some(handle) = foreground_window_handle() else {
        return;
    };
    let process_id = window_process_id(handle);
    if let Some(target) = capture_quick_paste_target(handle, process_id, std::process::id()) {
        remember_quick_paste_target(target);
    }
}

/// F30: pure mapping from a copy/paste attempt to the `last_action` text. Kept separate from the
/// Win32 callback so the honest-reporting branches are unit-testable without an OS clipboard or a
/// real foreground window. `paste` is `None` when no previous window was captured, else the
/// result of the restore-and-paste attempt.
fn quick_paste_outcome(copy_ok: bool, paste: Option<Result<(), String>>) -> String {
    if !copy_ok {
        return "error: clipboard copy failed".into();
    }
    match paste {
        None => "copied".into(),
        Some(Err(error)) => format!("copied, paste failed: {error}"),
        Some(Ok(())) => "copied and pasted to previous window".into(),
    }
}

/// Called at the start of every frame. Re-run the query only once the search text has held still
/// for `SEARCH_DEBOUNCE`; a `wake_after` keeps the event loop alive until the quiet period expires
/// even if the user stops typing, so the last edit is always applied. Non-blocking: no `sleep`,
/// no timer thread and no result cache — `refresh()` runs on exactly one frame per settled edit.
pub(crate) fn poll(state: &mut State, _seconds: f64, tx: &mut rune::Tx) -> bool {
    let now = Instant::now();
    if state.query_settled(now) {
        state.refresh();
        return true;
    }
    // Keep the loop alive until the quiet period expires, even if the user stopped typing. A
    // fresh keystroke restarts `query_changed_at`, so Rune collapses the repeated asks into the
    // latest deadline; no timer thread and no per-frame DB work.
    if let Some(changed_at) = state.query_changed_at {
        tx.wake_after(SEARCH_DEBOUNCE.saturating_sub(now.duration_since(changed_at)));
    }
    false
}

/// F78: the tray menu's pause toggle. `id` is the stable value Rune reports back in
/// `TrayEvent::Menu`; `label` is the checkmark item's visible text. The item is a `Check`, so the
/// native checkmark reflects the persisted `recording.pause` state (Rune draws `MF_CHECKED` on
/// Windows, `NSMenuItem.state` on macOS, `toggle-state` on Linux; see `rune/src/tray.rs:47-52`).
pub(crate) const PAUSE_MENU_ID: &str = "toggle-pause";
pub(crate) const PAUSE_MENU_LABEL: &str = "Pause recording";
pub(crate) const RESUME_MENU_LABEL: &str = "Resume recording";
/// F78: same store key as `app/write.rs:83` (`PAUSE_KEY`) and `cli.rs:98`. Kept as a literal here
/// because `write.rs` owns the constant privately and this file is a disjoint edit scope; UT pins
/// both spellings so a drift cannot silently break the pause contract.
pub(crate) const PAUSE_STORE_KEY: &str = "recording.pause";

/// F78: pure flip of the persisted pause value. The store carries a JSON bool; a missing key (or
/// any non-bool value) is treated as unpaused, matching `write.rs::capture_policy`'s `as_bool`
/// fallback. Kept pure for a focused UT.
pub(crate) fn toggle_pause_value(current: Option<bool>) -> bool {
    !current.unwrap_or(false)
}

/// F78: the visible label follows the paused state — "Pause recording" while capturing,
/// "Resume recording" while paused. Rune allows replacing the whole menu via `Tray::set_menu`, so
/// the label is repainted on every toggle (the stable `id` never changes, so picks keep resolving).
/// Kept pure for a focused UT.
pub(crate) fn next_pause_label(paused: bool) -> &'static str {
    if paused {
        RESUME_MENU_LABEL
    } else {
        PAUSE_MENU_LABEL
    }
}

/// F78: builds the tray menu with the pause item reflecting `paused`. Kept as a pure function so
/// the id uniqueness and the dynamic label/checkmark are unit-testable without an OS tray. Every
/// item id must be unique: Rune maps menu picks back by id (`tray/win32.rs:169-172`), so a duplicate
/// id would make the second item unreachable.
pub(crate) fn tray_menu(paused: bool) -> Vec<TrayItem> {
    vec![
        TrayItem::action("show", "Show window"),
        TrayItem::action("hide", "Hide window"),
        TrayItem::action("settings", "Settings"),
        TrayItem::action("float", "Quick panel"),
        TrayItem::check(PAUSE_MENU_ID, next_pause_label(paused), paused),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit preview"),
    ]
}

pub(crate) fn make_tray(
    handle: AppHandle<State>,
    logger: Arc<Logger>,
    settings_window: rune::WindowHandle,
    float_window: rune::WindowHandle,
    paused: bool,
) -> Option<Arc<Tray>> {
    let icon = match TrayIcon::from_png_resized(
        include_bytes!("../../../../../src-tauri/icons/32x32.png"),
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
        .menu(tray_menu(paused));

    // F78: `Tray::set_menu(&self, ...)` is thread-safe and callable from any thread (Rune keeps
    // the menu in an `Arc<Mutex<_>>` on Windows/macOS/Linux). A `Weak` slot keeps the closure from
    // owning the `Tray` it updates: `make_tray` still returns the `Tray` for `setup.rs` to drop at
    // shutdown, and the slot simply reads `None` once that `Tray` is gone.
    let tray_slot: Arc<OnceLock<Weak<Tray>>> = Arc::new(OnceLock::new());
    let menu_logger = Arc::clone(&logger);
    let menu_slot = Arc::clone(&tray_slot);
    let menu_handle = Arc::new(handle.clone());
    let menu_event_logger = Arc::clone(&logger);
    let event_logger = Arc::clone(&logger);
    let error_logger = Arc::clone(&logger);
    let tray = Tray::new(spec, move |event| match event {
        // F30: remember the foreground window before any of our windows take focus, so Enter can
        // paste back into the app the user came from. Only paths that show a window capture.
        TrayEvent::Activate { .. } => {
            remember_previous_window();
            handle.open();
        }
        TrayEvent::Menu(id) => match id.as_str() {
            "show" => {
                remember_previous_window();
                handle.open();
            }
            "hide" => handle.hide(),
            // M4: secondary windows are opened by their retained WindowHandle. `open()` shows the
            // same tree; closing either window does not quit the app (SharedWindowSpec semantics).
            "settings" => settings_window.open(),
            "float" => {
                remember_previous_window();
                float_window.open();
            }
            // F78: flip the persisted pause value on the UI thread (AppHandle::update gives the
            // closure `&mut State`, so no extra Arc<Mutex> is needed), save through the same atomic
            // settings path as every other preview setting, and redraw the checkmark from the
            // freshly computed value. No capture is triggered and no other menu item is touched.
            PAUSE_MENU_ID => {
                let next_logger = Arc::clone(&menu_event_logger);
                let slot = Arc::clone(&menu_slot);
                menu_handle.update(move |state, _tx| {
                    let stored = state
                        .settings
                        .values
                        .get(PAUSE_STORE_KEY, &serde_json::Value::Bool(false))
                        .as_bool();
                    let next = toggle_pause_value(stored);
                    state
                        .settings
                        .values
                        .set(PAUSE_STORE_KEY, serde_json::Value::Bool(next));
                    if let Err(error) = state.settings.save() {
                        next_logger.warn(&format!("[f78] pause save failed: {error}"));
                    }
                    if let Some(tray) = slot.get().and_then(Weak::upgrade) {
                        tray.set_menu(tray_menu(next));
                    }
                });
            }
            "quit" => handle.quit(),
            _ => event_logger.warn(&format!("[m4] unknown tray action: {id}")),
        },
        _ => {}
    })
    .map_err(|error| error_logger.warn(&format!("[m1] tray unavailable: {error}")))
    .ok()
    .map(Arc::new);

    if let Some(tray) = &tray {
        let _ = tray_slot.set(Arc::downgrade(tray));
        menu_logger.info("[f78] tray pause toggle installed");
    }
    tray
}

/// F34: bare-modifier double-tap state, one per event-loop thread.
///
/// `State` lives in `main.rs` (outside this file's edit scope), so the tracker is thread-local
/// instead of a `State` field. Rune runs `on_key` on the single UI thread; the hook is installed
/// only there, so a thread-local cannot drift from the window's ownership. **Debt:** if a future
/// refactor moves `on_key` off the UI thread or the app gains multiple top-level windows with
/// independent toggle semantics, this must become a `State` field.
///
/// The sequence mirrors the released `DoubleModifierTracker`
/// (`src-tauri/src/platform/windows/hotkey/double_tap.rs:30-104`): a *tap* is one clean
/// press→release with no other key in between; a second tap of the same modifier within
/// `DOUBLE_TAP_WINDOW` fires the toggle. `Ctrl` and `Alt` are counted separately, and a chord
/// (`Ctrl+C`, `Alt+V`, …) interrupts the pending sequence.
///
/// **Semantic note:** the released Win32 hook reports the toggle on the second *release*; Rune's
/// built-in `global_double_press` reports `Pressed` on the second *press*. This tracker follows
/// Rune/this task's contract and fires on the second **press** (faster, matches the window
/// shortcut counterpart). The release's second key-up carries no further action.
#[derive(Default)]
struct DoubleTapTracker {
    /// The bare modifier whose press is currently held, if any.
    armed: Option<Modifier>,
    /// Set when another key was pressed while the modifier was held; that press is not a tap.
    interrupted: bool,
    /// The currently held press already fired a double-tap; its release must not arm a new tap.
    fired: bool,
    /// Last clean bare tap of Ctrl and Alt, tracked separately so an Alt tap never completes a
    /// Ctrl sequence (and vice versa), matching the task's "Ctrl/Alt 分别计".
    ctrl_tap: Option<Instant>,
    alt_tap: Option<Instant>,
}

impl DoubleTapTracker {
    fn last_tap(&self, modifier: Modifier) -> Option<Instant> {
        match modifier {
            Modifier::ControlLeft => self.ctrl_tap,
            Modifier::AltLeft => self.alt_tap,
            _ => None,
        }
    }

    fn set_last_tap(&mut self, modifier: Modifier, at: Option<Instant>) {
        match modifier {
            Modifier::ControlLeft => self.ctrl_tap = at,
            Modifier::AltLeft => self.alt_tap = at,
            _ => {}
        }
    }
}

thread_local! {
    static DOUBLE_TAP: RefCell<DoubleTapTracker> = RefCell::new(DoubleTapTracker::default());
}

/// Matches the release's 300 ms double-tap interval (`keyboard/matcher.rs:7`).
const DOUBLE_TAP_WINDOW: Duration = Duration::from_millis(300);

/// Whether a `Key::Modifier` event is one of the two F34-tracked bare modifiers.
///
/// Left and right physical keys count as the same logical modifier, matching the release's
/// virtual-key mapping (`0x11 | 0xA2 | 0xA3 => Control`, `0x12 | 0xA4 | 0xA5 => Alt`).
fn tracked_modifier(modifier: Modifier) -> Option<Modifier> {
    match modifier {
        Modifier::ControlLeft | Modifier::ControlRight => Some(Modifier::ControlLeft),
        Modifier::AltLeft | Modifier::AltRight => Some(Modifier::AltLeft),
        _ => None,
    }
}

/// Feeds a modifier press/release into the tracker and returns `true` on a completed double tap.
/// `inferred` releases (Rune synthesized a key-up on focus loss: `Tx::key_inferred` docs) are
/// ignored as taps, so Alt+Tab leaving the window cannot arm a phantom tap.
fn track_modifier_tap(modifier: Modifier, pressed: bool, inferred: bool, now: Instant) -> bool {
    let Some(logical) = tracked_modifier(modifier) else {
        return false;
    };
    DOUBLE_TAP.with(|slot| {
        let mut tracker = slot.borrow_mut();
        if pressed {
            // A second press of the same modifier within the window completes the double tap.
            // A modifier held from a previously *fired* double tap (repeat) must not fire again.
            if tracker.armed == Some(logical) {
                tracker.interrupted = true;
                return false;
            }
            if tracker.armed.is_some() || tracker.fired {
                // Two different modifiers held together are not a bare tap; a fired press's
                // repeat is likewise ignored.
                tracker.interrupted = true;
                tracker.set_last_tap(logical, None);
                tracker.fired = false;
                return false;
            }
            let fired = tracker
                .last_tap(logical)
                .is_some_and(|at| now.duration_since(at) <= DOUBLE_TAP_WINDOW);
            if fired {
                // Consume the pending tap so a third press starts a fresh sequence.
                tracker.set_last_tap(logical, None);
                tracker.armed = Some(logical);
                tracker.interrupted = false;
                tracker.fired = true;
                return true;
            }
            tracker.armed = Some(logical);
            tracker.interrupted = false;
            return false;
        }

        if tracker.armed != Some(logical) {
            return false;
        }
        let was_fired = tracker.fired;
        tracker.armed = None;
        tracker.fired = false;
        if tracker.interrupted || inferred || was_fired {
            tracker.interrupted = false;
            return false;
        }
        // Record a clean bare tap at the release instant so a later press can complete the pair.
        tracker.set_last_tap(logical, Some(now));
        false
    })
}

/// F34: mark the currently-held bare modifier press as *interrupted* because another key was
/// pressed while it was held. A chord key (`Ctrl+C`, `Alt+V`, …) is never a bare tap, so releasing
/// the modifier after one must not record a clean tap for the double-tap matcher.
///
/// Shared by two dispatch points:
/// - [`on_modifier_double_tap`]'s non-modifier arm, for keys that reach `App::on_key`;
/// - [`on_key_capture`], which sees every non-modifier key *before* Rune's focused text field can
///   consume it. A focused editor takes edit chords (`Ctrl+C/V/A/X/Z/Y`, `keys.rs:85-139`) and
///   returns `Handled` before `app.on_key` (`keys.rs:148`), so the window-level tracker would
///   otherwise never see the chord key and would record a clean tap — a following Ctrl press inside
///   300 ms then fired a phantom window toggle. Rune's OS-global double-press hook cancels the
///   chord itself (`shortcuts/double_tap.rs`), so only this window-level path needed the seam.
///
/// Kept as a pure tracker mutation (no `State`, no `Tx`) so it is testable headlessly with the
/// chord key never entering `on_key`.
fn interrupt_double_tap_on_key() {
    DOUBLE_TAP.with(|slot| {
        let mut tracker = slot.borrow_mut();
        if tracker.armed.is_some() {
            tracker.interrupted = true;
        }
        // Any other key between two taps cancels the pending sequence, whether it reached
        // `on_key` or was consumed by a focused field. Keep the original `on_key` arm's exact
        // behaviour here so the two dispatch points cannot disagree.
        tracker.ctrl_tap = None;
        tracker.alt_tap = None;
    });
}

/// F34 capture-phase observer: sees every non-modifier key before a focused text field consumes
/// it, so an edit chord always interrupts the pending bare-modifier tap. Returns `false`
/// unconditionally — the key continues through Rune's normal routing untouched; this hook only
/// observes. Modifier keys are skipped: they are handled by [`on_modifier_double_tap`] via
/// `route_modifier`, which bypasses `on_key_capture` entirely (`runtime/input/keys.rs:13`).
pub(crate) fn on_key_capture(_state: &mut State, event: &KeyEvent, _tx: &mut rune::Tx) -> bool {
    if !matches!(event.key, Key::Modifier { .. }) {
        interrupt_double_tap_on_key();
    }
    false
}

/// Call from `on_key` for every key event: modifier presses/releases drive the F34 double-tap
/// tracker; every other key while a modifier is held interrupts the pending bare tap. Returns
/// `true` only when a double tap completes (the caller still decides whether to consume the
/// event — bare modifiers are never consumed, see `on_key`'s `Key::Modifier` branch).
pub(crate) fn on_modifier_double_tap(
    state: &mut State,
    event: &KeyEvent,
    tx: &mut rune::Tx,
) -> bool {
    match event.key {
        Key::Modifier { modifier, pressed } => {
            if track_modifier_tap(modifier, pressed, tx.key_inferred(), Instant::now()) {
                // F34 fires: toggle through the deduped path so the window-level tracker and the
                // OS-global `global_double_press` never both toggle the same physical double tap.
                toggle_main_once(state, tx);
                return true;
            }
        }
        // Any other key participates in the input between modifier taps (a chord key such as
        // the 'c' of Ctrl+C, or ordinary typing). The release's `cancel_modifier_sequence`
        // (`keyboard/matcher.rs:108-110`) drops the pending tap in that case; do the same here
        // so only a *bare* Ctrl/Alt press→release→press can toggle.
        _ => interrupt_double_tap_on_key(),
    }
    false
}

/// F34 toggle dedupe window. A single physical double tap can be observed twice: once by the
/// window-level `on_key` tracker (while our window is focused) and once by Rune's OS-global
/// `global_double_press` low-level hook. Both route through [`toggle_main_once`], which collapses
/// them within this window so they cannot cancel each other out.
const TOGGLE_DEDUPE: Duration = Duration::from_millis(150);

thread_local! {
    /// Last main-window toggle performed by either F34 path, on the single UI thread.
    static LAST_TOGGLE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Toggles the main window once per physical double tap, deduping the window-level and OS-global
/// F34 handlers. Separated from [`on_show_shortcut`] because the plain global chord
/// (`Ctrl+Alt+Shift+C`) is a distinct gesture and must always toggle unconditionally.
pub(crate) fn toggle_main_once(state: &mut State, tx: &mut rune::Tx) {
    toggle_main_once_at(state, tx, Instant::now());
}

/// Testable core of [`toggle_main_once`]: `now` is injected so dedupe timing can be asserted
/// deterministically. Returns `true` when the toggle actually ran.
fn toggle_main_once_at(state: &mut State, tx: &mut rune::Tx, now: Instant) -> bool {
    let suppressed = LAST_TOGGLE.with(|slot| {
        let recent = slot
            .get()
            .is_some_and(|at| now.duration_since(at) <= TOGGLE_DEDUPE);
        if !recent {
            slot.set(Some(now));
        }
        recent
    });
    if suppressed {
        return false;
    }
    on_show_shortcut(state, tx);
    true
}

/// OS-global F34 handler registered in `setup.rs` via `App::global_double_press`. Unlike the
/// window-level tracker this fires even while our window is hidden or unfocused, matching the
/// release's low-level keyboard hook. The 150 ms dedupe prevents a double toggle when the window
/// happens to be focused and both paths observe the same press.
pub(crate) fn on_global_double_tap(state: &mut State, tx: &mut rune::Tx) {
    toggle_main_once(state, tx);
}

/// Global shortcut: show/focus the main window from any application.
///
/// The released app already owns `Alt+C` (`keyboard-defaults.json`), and Rune treats a
/// registration conflict as a fatal startup error. ADR-06 requires both builds to coexist, so the
/// preview uses a distinct chord by default and allows an env override for local testing. The
/// accelerator is read once in `main`; the handler only uses the shared `AppHandle`.
pub(crate) fn on_show_shortcut(state: &mut State, _tx: &mut rune::Tx) {
    // F30: the global shortcut fires while another app owns the foreground; capture that app
    // before our window is shown so Enter can paste back into it.
    remember_previous_window();
    if let Some(handle) = &state.handle {
        // The release's `toggleWindow` action shows a hidden window and hides a visible one
        // (`src-tauri/src/keyboard/actions.rs:38-49`, `ToggleMain` dispatch). `is_visible()`
        // counts a minimized window as shown, so a second invocation hides instead of only
        // re-focusing. The F34 double-tap shares this exact path.
        if handle.is_visible() {
            handle.hide();
        } else {
            handle.open();
        }
    }
}

pub(crate) fn on_key(state: &mut State, event: &KeyEvent, tx: &mut rune::Tx) -> bool {
    // F34: feed every key to the bare-modifier double-tap tracker first. It only *observes* —
    // bare Ctrl/Alt presses/releases are never consumed here (the `Key::Modifier` match below
    // falls through to `false`), so existing chords (Ctrl+1..9, Ctrl+G, Alt+V, …) keep working.
    // A completed double tap toggles the main window via `on_show_shortcut`.
    on_modifier_double_tap(state, event, tx);
    match event.key {
        // F13: Ctrl/Cmd+F focuses the detail-pane find input. Guarded by `detail_open` so a closed
        // panel leaves the chord to Rune's own handlers; checked before Escape so the find key is
        // claimed even while the overlay's focus trap is active.
        _ if event.is_command('f') && state.detail_open => {
            tx.focus_when_shown("m5-detail-find-input", true);
            true
        }
        // USER_GUIDE:89 — `/` and Ctrl/Cmd+K focus the search box (`m1-search` is the text_input
        // key in view/search.rs:439). Rune consumes a bare printable `/` inside a focused
        // TextEdit before App::on_key (runtime/input/keys.rs:108-139,148), so a typed slash is
        // never stolen; the `detail_open` guard additionally keeps the modal detail overlay from
        // losing focus to the field behind it when focus sits on a non-text control. Ctrl/Cmd+K
        // is a non-printing chord (input_handles = false for Command('k')), so it is claimed
        // everywhere, including from a focused editor or the detail overlay. Same Tx API and
        // ordering as the Ctrl+F branch above (agent-255).
        _ if (matches!(&event.key, Key::Text(text) if text == "/")
            && event.mods == rune::Mods::default()
            && !state.detail_open)
            || event.is_command('k') =>
        {
            tx.focus_when_shown("m1-search", true);
            true
        }
        // USER_GUIDE:88 — Alt+V is the "open / close float window" entry. The preview retains the
        // float window's live handle in `State::float_window` (main.rs:283, populated at
        // setup.rs:267), so this opens the same window the tray "Quick panel" item opens
        // (the `"float"` arm above); `WindowHandle::open()` shows/restores/activates it. Alt+V
        // arrives as `Key::Text("v")` with only `mods.alt` set — the same shape as the
        // Alt+1..7 / Alt+←→ branches below — so the guard excludes Cmd/Ctrl/Logo chords
        // (notably AltGr = Ctrl+Alt) to avoid stealing those. Only the *show* half is bound:
        // Rune's `WindowHandle` exposes no visibility query, so a real open/close toggle needs a
        // State flag that lives in main.rs (out of this file's scope), and the global any-app
        // registration likewise lives in main.rs; this is the main-window key path only. The
        // chord is claimed unconditionally so it cannot fall through to Rune; `.open()` runs
        // whenever the handle exists (always in the built app, `None` only in bare test States).
        Key::Text(ref text)
            if text == "v"
                && event.mods.alt
                && !event.mods.cmd
                && !event.mods.ctrl
                && !event.mods.logo =>
        {
            if let Some(window) = &state.float_window {
                window.open();
            }
            true
        }
        // F18 Step ①: the fullscreen viewer is mounted LAST on the root, so it is the topmost
        // modal and its Escape must peel before detail/selection/filter/window. Mirror the view
        // gate (open flag + a live image) so a stale flag after a selection change cannot swallow
        // a normal Escape. The overlay's own `on_escape` clears the same flag — idempotent.
        Key::Escape => {
            if state.image_fullscreen && state.media.preview_image.is_some() {
                state.image_fullscreen = false;
                // F18 Step ④: this window-level bypass writes the flag directly instead of
                // calling `close_image_fullscreen`, so it must explicitly drop the hi-res handle
                // or the decoded mip pixels stay resident until the next selection change.
                state.clear_fullscreen_image();
            } else if state.detail_open {
                state.close_detail();
            } else if !state.selected_ids.is_empty() {
                state.clear_selected_ids();
            } else if state.active_filter != HistoryFilterKind::All {
                state.set_filter(HistoryFilterKind::All);
            } else {
                tx.close_window();
            }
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
        // F30: Enter copies the selected item's detail text (USER_GUIDE:93) and, on Windows, pastes
        // it into the window we came from. The Win32 work is deferred to the copy_then callback so
        // it runs only after the OS clipboard accepted the write; the target is consumed once even
        // when the paste later fails, so a stale window is never pasted into twice. Ctrl+Shift+C is
        // the equivalent explicit "copy current detail" chord but deliberately does NOT paste.
        Key::Enter => {
            // Fallback capture: if the window was already open before a shortcut could record the
            // previous window (e.g. opened by clicking the tray while another app had focus), the
            // foreground at this point may still be the target. `capture_quick_paste_target`
            // rejects our own window, so this is safe when the preview already owns focus.
            remember_previous_window();
            if let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) {
                tx.copy_then(text, |state: &mut State, result, _| {
                    let target = take_quick_paste_target();
                    let paste = target.map(restore_window_and_paste);
                    state.last_action = Some(quick_paste_outcome(result.is_ok(), paste));
                });
            }
            true
        }
        // Ctrl/Cmd+Shift+C: copy the selected detail explicitly, reusing Enter's copy_then path.
        _ if event.is_command('c') && event.mods.shift => {
            if let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) {
                tx.copy_then(text, |_: &mut State, _, _| {});
            }
            true
        }
        // Ctrl/Cmd+A checks every loaded row; the state (not a view-local copy) is the source of
        // truth, so the badge and the batch buttons act on exactly what is highlighted.
        _ if event.is_command('a') => {
            state.select_all_ids();
            true
        }
        // Delete / Backspace (USER_GUIDE:95,102). With a multi-selection, Delete batch-deletes
        // those ids while Backspace only clears the selection (the released app separates the
        // two). With no multi-selection both keep the original single-row behaviour.
        // F27 (USER_GUIDE:121): when the direct-delete switch is on AND the writable preview store
        // is active, Delete hard-deletes (skips the recycle bin) instead of soft-deleting. The
        // ADR-06 gate is honored because the hard-delete methods call `ensure_writable` themselves;
        // with the released (read-only) database active the switch is ignored and soft-delete is
        // still refused by that gate rather than silently writing anywhere.
        Key::Delete | Key::Backspace => {
            if !state.selected_ids.is_empty() && event.key == Key::Backspace {
                state.clear_selected_ids();
            } else if !state.selected_ids.is_empty() {
                if state.direct_delete && state.use_preview {
                    state.delete_permanently_selected_ids();
                } else {
                    state.delete_selected_ids();
                }
            } else {
                let result = if state.direct_delete && state.use_preview {
                    state.delete_permanently_selected()
                } else {
                    state.delete_selected()
                };
                state.report(result);
            }
            true
        }
        // Ctrl/Cmd+Home / Ctrl/Cmd+End jump to the first / last loaded row by reusing
        // move_selection's clamp: a delta larger than the page lands on the boundary.
        Key::Home | Key::End if event.mods.cmd => {
            let delta = if event.key == Key::Home {
                -(PAGE_SIZE as isize)
            } else {
                PAGE_SIZE as isize
            };
            state.move_selection(delta);
            true
        }
        _ if event.is_command('g') => {
            // Ctrl/Cmd+G toggles the favourite: batch when rows are checked, single row otherwise
            // (USER_GUIDE:59,97,120).
            if state.selected_ids.is_empty() {
                if let Err(error) = state.toggle_favorite_selected() {
                    state.last_action = Some(format!("favorite failed: {error}"));
                }
            } else {
                state.toggle_favorite_selected_ids();
            }
            true
        }
        // USER_GUIDE:99 — Space / Ctrl+E open the detail panel when a row is selected. Rune
        // delivers a bare Space as Key::Text(" ") with no modifiers; Ctrl/Cmd+E arrives as
        // Key::Command('e'). Both reuse select()'s open path (detail_open + load_detail), but do
        // NOT re-select: an already-loaded detail is left untouched. Guard Space against any
        // modifier so Alt+Space (window menu), Ctrl+Space, Shift+Space and Cmd-Space stay with
        // Rune's handlers. With no selection the chord falls through (false) to Rune.
        _ if ((matches!(&event.key, Key::Text(text) if text == " ")
            && event.mods == rune::Mods::default())
            || event.is_command('e'))
            && state.selected.is_some() =>
        {
            let id = state
                .selected
                .and_then(|index| state.rows.get(index))
                .map(|row| row.id.clone());
            if let Some(id) = id {
                state.load_detail(&id);
                state.detail_open = true;
            }
            true
        }
        // Ctrl/Cmd+1..9 quick-copy row N, the full USER_GUIDE:104 contract ("快速复制列表前 9
        // 条"): digit '1'..='9' maps to 0-based row 0..=8 with the same copy_then payload and
        // out-of-range reporting as the original 1..5 branch. Filter switching stays on Alt+1..7
        // (USER_GUIDE:92,110), so the two modifier groups never overlap.
        Key::Command(digit)
            if event.mods.cmd && !event.mods.shift && ('1'..='9').contains(&digit) =>
        {
            let index = (digit as usize) - ('1' as usize); // 0-based row index, 0..=8
            if let Some(row) = state.rows.get(index) {
                // The release copies the item's text; `preview` is the bounded text shown on the
                // list row, so that is the payload (not the title).
                let text = row.preview.clone();
                tx.copy_then(text, move |state: &mut State, result, _| {
                    if result.is_err() {
                        state.last_action = Some("error: clipboard copy failed".into());
                    } else {
                        state.last_action = Some(format!("copied row {}", index + 1));
                    }
                });
            } else {
                // Claim the chord even with no such row so it cannot fall through to another
                // branch; a silent no-op would look like a dead shortcut.
                state.last_action = Some(format!("no row {}", index + 1));
            }
            true
        }
        // Alt+1..7 switch all seven toolbar groups (USER_GUIDE:92,110: All / Text / Links /
        // Images / Files / Favorite / Recycle), closing through the existing set_filter. Rune
        // delivers Alt+digit as Key::Text with only mods.alt set (see rune-edit keys.rs:24 and
        // keys_tests.rs:167), so match that shape and keep Cmd/Ctrl/Logo chords out of the way.
        Key::Text(ref digit)
            if event.mods.alt
                && !event.mods.cmd
                && !event.mods.ctrl
                && !event.mods.logo
                && matches!(digit.as_str(), "1" | "2" | "3" | "4" | "5" | "6" | "7") =>
        {
            let filter = match digit.as_str() {
                "1" => HistoryFilterKind::All,
                "2" => HistoryFilterKind::Text,
                "3" => HistoryFilterKind::Links,
                "4" => HistoryFilterKind::Images,
                "5" => HistoryFilterKind::Files,
                "6" => HistoryFilterKind::Favorite,
                "7" => HistoryFilterKind::Recycle,
                _ => HistoryFilterKind::All, // guarded by the matches! above
            };
            state.set_filter(filter);
            true
        }
        // USER_GUIDE:91 — Alt+← / Alt+→ step the previous / next toolbar group, wrapping at the
        // ends of the same seven-filter order used by Alt+1..7 (USER_GUIDE:92,110). Reuses
        // set_filter, so selection/filter cascade and refresh behave identically to the digit
        // chords. Bare Left/Right are left unclaimed for Rune's own handlers (the ↑↓ group above
        // only claims Up/Down); the Alt guard keeps the two paths distinct.
        Key::Left | Key::Right
            if event.mods.alt && !event.mods.cmd && !event.mods.ctrl && !event.mods.logo =>
        {
            const FILTERS: [HistoryFilterKind; 7] = [
                HistoryFilterKind::All,
                HistoryFilterKind::Text,
                HistoryFilterKind::Links,
                HistoryFilterKind::Images,
                HistoryFilterKind::Files,
                HistoryFilterKind::Favorite,
                HistoryFilterKind::Recycle,
            ];
            let current = FILTERS
                .iter()
                .position(|kind| *kind == state.active_filter)
                .unwrap_or(0);
            let next = if event.key == Key::Right {
                (current + 1) % FILTERS.len()
            } else {
                (current + FILTERS.len() - 1) % FILTERS.len()
            };
            state.set_filter(FILTERS[next]);
            true
        }
        // USER_GUIDE:95 — Ctrl/Cmd+D deletes the selected row into the recycle bin (the released
        // `deleteItem` chord, keyboard-defaults.json:6). Reuses the same State delete methods as
        // the Delete/Backspace branch above, including the F27 direct-delete gate, but leaves that
        // branch untouched. The "copy / paste" reading does not match the release: the release
        // keeps `quickPaste` empty (keyboard-defaults.json:25) and has no clipboard-read path here,
        // so no copy chord is invented.
        _ if event.is_command('d') => {
            if !state.selected_ids.is_empty() {
                if state.direct_delete && state.use_preview {
                    state.delete_permanently_selected_ids();
                } else {
                    state.delete_selected_ids();
                }
            } else {
                let result = if state.direct_delete && state.use_preview {
                    state.delete_permanently_selected()
                } else {
                    state.delete_selected()
                };
                state.report(result);
            }
            true
        }
        // USER_GUIDE:98 — Ctrl/Cmd+T adds a tag to the selected row (released `addTag` chord,
        // keyboard-defaults.json:9). The app layer has no `add_tag` State wrapper, so reuse the
        // ADR-06-gated `ensure_writable()` store and the core `WriteStore::add_tag` with a fixed
        // demo tag ("marked"): a real persisted association, not a fake picker. Read-only profiles
        // report the gate error through `last_action` and still claim the chord.
        _ if event.is_command('t') => {
            let result = match state.selected_id() {
                Ok(id) => state.ensure_writable().and_then(|store| {
                    store
                        .add_tag(&id, "marked")
                        .map(|()| id)
                        .map_err(|error| error.to_string())
                }),
                Err(error) => Err(error),
            };
            match result {
                Ok(id) => state.last_action = Some(format!("tagged {id} with marked")),
                Err(error) => state.report(Err(error)),
            }
            true
        }
        // USER_GUIDE:100 — Ctrl/Cmd+S saves the in-progress detail edit when an editor is open,
        // otherwise exports the preview data (released `downloadItem` chord,
        // keyboard-defaults.json:23). `crate::run_export` is pub(crate) and already backs the GUI
        // export button (view/chrome.rs:109-127): it opens the preview store at `state.data_root`
        // only (ADR-06) and writes `<preview data root>/export.json`, so there is no path ambiguity
        // and no save-file dialog to fake.
        _ if event.is_command('s') => {
            if state.detail_draft.active_id().is_some() {
                if let Err(error) = state.save_detail_edit() {
                    state.report(Err(error));
                }
            } else {
                let root = std::path::PathBuf::from(state.data_root.as_str());
                let out_path = root.join("export.json");
                match crate::run_export(&root, &out_path) {
                    Ok(()) => {
                        state.last_action = Some(format!("Exported to {}", out_path.display()))
                    }
                    Err(error) => state.report(Err(error)),
                }
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        HistoryFilterKind, State,
        app::input::{PAUSE_MENU_ID, PAUSE_STORE_KEY},
        test_support,
    };
    use clipboard_core::{Paths, PreviewConfig, history::HistoryRow};
    use rune::{Key, KeyEvent};
    use std::path::PathBuf;

    /// F30: the honest-reporting branches are pure, so they are testable without a real clipboard
    /// or foreground window. A failed copy never claims a paste; a successful copy with no target
    /// reports only the copy; a failed paste keeps the copy success visible; success says both.
    #[test]
    fn quick_paste_outcome_reports_each_branch_honestly() {
        assert_eq!(
            quick_paste_outcome(false, Some(Ok(()))),
            "error: clipboard copy failed"
        );
        assert_eq!(
            quick_paste_outcome(false, None),
            "error: clipboard copy failed"
        );
        assert_eq!(quick_paste_outcome(true, None), "copied");
        assert_eq!(
            quick_paste_outcome(true, Some(Err("fg lock".into()))),
            "copied, paste failed: fg lock"
        );
        assert_eq!(
            quick_paste_outcome(true, Some(Ok(()))),
            "copied and pasted to previous window"
        );
    }

    /// F78: the tray menu has one pause item with a stable id (Rune resolves a pick by id, so a
    /// duplicate id would make the second item unreachable), and that item's checkmark follows the
    /// persisted pause value. All other menu items keep their original ids and order — the pause
    /// item must not disturb the existing show/hide/settings/float/quit actions.
    #[test]
    fn tray_menu_has_unique_ids_and_reflects_pause() {
        let unpaused = tray_menu(false);
        let paused = tray_menu(true);
        assert_eq!(unpaused.len(), paused.len());

        // Every non-separator id is unique in both states.
        for menu in [&unpaused, &paused] {
            let ids: Vec<&str> = menu
                .iter()
                .filter_map(|item| match item {
                    TrayItem::Action { id, .. } | TrayItem::Check { id, .. } => Some(id.as_str()),
                    TrayItem::Separator => None,
                    // `TrayItem` is `#[non_exhaustive]`; any future variant is a new menu kind that
                    // must be reviewed, so fail loudly rather than silently ignore it.
                    _ => panic!("unexpected tray item variant"),
                })
                .collect();
            let unique: std::collections::BTreeSet<&str> = ids.iter().copied().collect();
            assert_eq!(
                unique.len(),
                ids.len(),
                "tray menu ids must be unique: {ids:?}"
            );
        }

        // The original five ids survive byte-for-byte; the pause item is the only addition.
        for id in ["show", "hide", "settings", "float", "quit"] {
            assert!(
                unpaused.iter().any(|item| matches!(
                    item,
                    TrayItem::Action { id: item_id, .. } if item_id == id
                )),
                "original action {id} must remain"
            );
        }
        assert_eq!(PAUSE_MENU_ID, "toggle-pause");
        assert_eq!(PAUSE_STORE_KEY, "recording.pause");

        // Only the pause item differs between the two states (both its label and checkmark);
        // every other item is asserted identical below.
        let pause_item = |menu: &Vec<TrayItem>| {
            menu.iter()
                .find(|item| matches!(item, TrayItem::Check { id, .. } if id == PAUSE_MENU_ID))
                .cloned()
                .expect("pause check item present")
        };
        assert_eq!(
            pause_item(&unpaused),
            TrayItem::check(PAUSE_MENU_ID, PAUSE_MENU_LABEL, false)
        );
        assert_eq!(
            pause_item(&paused),
            TrayItem::check(PAUSE_MENU_ID, RESUME_MENU_LABEL, true)
        );

        // Dynamic label + checkmark support: Rune allows replacing the whole menu via
        // `Tray::set_menu`, so both the label and the checkmark are repainted after a toggle. The
        // id stays stable, so a pick always resolves to the same action, while the visible text
        // tells the user what the next click will do.
        assert_eq!(next_pause_label(false), "Pause recording");
        assert_eq!(next_pause_label(true), "Resume recording");
        let others: Vec<_> = unpaused
            .iter()
            .zip(paused.iter())
            .filter(|(a, _)| !matches!(a, TrayItem::Check { id, .. } if id == PAUSE_MENU_ID))
            .map(|(a, b)| (a.clone(), b.clone()))
            .collect();
        assert!(
            others.iter().all(|(a, b)| a == b),
            "non-pause items must be identical across pause states"
        );
    }

    /// F78: the pure flip treats a missing/non-bool value as unpaused (matching `write.rs`'s
    /// `as_bool` fallback) and always alternates. Kept pure so no settings store or OS is needed.
    #[test]
    fn toggle_pause_value_alternates_from_default() {
        assert!(
            toggle_pause_value(None),
            "missing key defaults to unpaused -> pause"
        );
        assert!(toggle_pause_value(Some(false)), "unpaused -> paused");
        assert!(!toggle_pause_value(Some(true)), "paused -> unpaused");
        // Idempotent round trip: two toggles return to the original value.
        assert!(
            !toggle_pause_value(Some(toggle_pause_value(None))),
            "two toggles restore the default"
        );
    }

    /// F78: flipping `recording.pause` writes the same key the capture policy reads and persists
    /// through `SettingsState::save`'s atomic temp-file rename, with the released config untouched
    /// (ADR-06). A fresh State reloading that store must see the flipped value — proving the tray
    /// toggle actually reaches the next capture decision, not just an in-memory field.
    #[test]
    fn pause_toggle_persists_for_capture_policy_without_touching_released_config() {
        let scratch = test_support::scratch("pause-toggle");
        let exe_dir = scratch.join("exe");
        std::fs::create_dir_all(&exe_dir).expect("create exe dir");
        let data_root = scratch.join("data");
        let paths = Paths::resolve(Some(exe_dir), Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            data_root.clone(),
            &paths,
        );
        state.settings.load();

        // Seed a released config so the "not written" assertion is meaningful.
        let released_conf = paths.existing_config_file();
        std::fs::create_dir_all(released_conf.parent().unwrap()).expect("create released conf dir");
        let released_bytes = br#"{ "general": { "theme": "dark" } }"#;
        std::fs::write(&released_conf, released_bytes).expect("write released conf");

        // Mirror the exact body of the tray closure's `PAUSE_MENU_ID` branch.
        let stored = state
            .settings
            .values
            .get(PAUSE_STORE_KEY, &serde_json::Value::Bool(false))
            .as_bool();
        let next = toggle_pause_value(stored);
        state
            .settings
            .values
            .set(PAUSE_STORE_KEY, serde_json::Value::Bool(next));
        state.settings.save().expect("atomic settings save");

        assert!(next, "first toggle pauses recording");
        assert_eq!(
            state
                .settings
                .values
                .get(PAUSE_STORE_KEY, &serde_json::Value::Bool(false)),
            serde_json::json!(true),
            "persisted under the key capture_policy reads"
        );
        let settings_path = paths.data_root().join("conf").join("settings.json");
        assert!(
            settings_path.is_file(),
            "atomic save landed under preview root"
        );
        assert!(
            !settings_path.with_extension("json.tmp").exists(),
            "no temp file left"
        );
        assert_eq!(
            std::fs::read(&released_conf).expect("read released conf"),
            released_bytes,
            "ADR-06: the released config was not written"
        );

        // A fresh State reading the validated store sees the paused value after a restart.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        assert_eq!(
            reloaded
                .settings
                .values
                .get(PAUSE_STORE_KEY, &serde_json::Value::Bool(false))
                .as_bool(),
            Some(true),
            "paused value survives a restart and reaches capture_policy"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// F30: the Enter chord still claims the key and schedules a copy even with no captured window
    /// (bare test State). Its callback's OS paste path is covered by core's pure helpers and needs
    /// a real foreground window to verify end to end.
    #[test]
    fn on_key_enter_claims_and_schedules_copy_without_target() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        let mut tx = rune::Tx::default();
        assert!(
            on_key(&mut state, &KeyEvent::from(Key::Enter), &mut tx),
            "Enter claimed even with no detail"
        );
        // No OS call is made in the handler itself; the callback is deferred to the clipboard
        // worker, so the handler must stay fast and the last_action untouched here.
        assert!(state.last_action.is_none());
    }

    /// F31: Escape peels one layer at a time — detail overlay, multi-selection, active filter —
    /// before the window-close branch. Each step is independently observable without window
    /// plumbing; the final close_window branch is covered by the existing on_key claim assertions.
    #[test]
    fn escape_cascades_detail_selection_then_filter() {
        let scratch = test_support::scratch("escape-cascade");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        let mut tx = rune::Tx::default();
        let escape = || KeyEvent::from(Key::Escape);

        // Layer 1: open detail closes first, leaving filter/selection untouched.
        state.detail_open = true;
        state.selected_ids.insert("a".into());
        state.active_filter = HistoryFilterKind::Images;
        assert!(on_key(&mut state, &escape(), &mut tx));
        assert!(!state.detail_open, "detail overlay dismissed");
        assert_eq!(
            state.selected_ids.len(),
            1,
            "selection survives detail close"
        );
        assert_eq!(state.active_filter, HistoryFilterKind::Images);

        // Layer 2: multi-selection clears next.
        assert!(on_key(&mut state, &escape(), &mut tx));
        assert!(state.selected_ids.is_empty(), "selection cleared");
        assert_eq!(
            state.active_filter,
            HistoryFilterKind::Images,
            "filter survives"
        );

        // Layer 3: non-All filter resets to All (set_filter also refreshes).
        assert!(on_key(&mut state, &escape(), &mut tx));
        assert_eq!(state.active_filter, HistoryFilterKind::All);

        // Layer 4 would call tx.close_window(); just assert the key is still claimed.
        assert!(on_key(&mut state, &escape(), &mut tx));
    }

    /// F18 Step ④: the window-level Escape bypass writes `image_fullscreen = false` directly
    /// instead of going through `close_image_fullscreen`, so it must explicitly drop the hi-res
    /// handle. Without the clear, the decoded mip pixels would stay resident until the next
    /// selection change.
    #[test]
    fn escape_fullscreen_bypass_drops_hires_handle() {
        let mut state = State::placeholder_init();
        let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
        state.media.preview_image = Some(cache.rgba(1, 1, vec![255u8; 4]));
        state.media.fullscreen_image = Some(cache.rgba(2, 2, vec![255u8; 16]));
        state.image_fullscreen = true;
        let mut tx = rune::Tx::default();

        assert!(on_key(&mut state, &KeyEvent::from(Key::Escape), &mut tx));
        assert!(!state.image_fullscreen, "bypass clears the flag");
        assert!(
            state.media.fullscreen_image.is_none(),
            "bypass must drop the hi-res handle (otherwise resident)"
        );
        // The thumbnail that services the gate/detail stays intact.
        assert!(state.media.preview_image.is_some());
    }

    /// Builds a KeyEvent the way Rune's input layer does: `Command(c)` carries the Ctrl/Cmd
    /// modifier in `mods` as well, so shortcut guards that check `event.mods` see it.
    fn command_key(character: char, shift: bool) -> KeyEvent {
        KeyEvent {
            key: Key::Command(character),
            mods: rune::Mods {
                cmd: true,
                ctrl: cfg!(not(target_os = "macos")),
                shift,
                ..rune::Mods::default()
            },
        }
    }

    #[test]
    fn on_key_routes_navigation_and_filter_chords() {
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
                tags: Vec::new(),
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
                tags: Vec::new(),
            },
        ];
        let mut tx = rune::Tx::default();

        // Ctrl+End jumps to the last loaded row; Ctrl+Home returns to the first.
        assert!(on_key(
            &mut state,
            &KeyEvent {
                key: Key::End,
                mods: rune::Mods {
                    cmd: true,
                    ctrl: cfg!(not(target_os = "macos")),
                    ..rune::Mods::default()
                },
            },
            &mut tx
        ));
        assert_eq!(state.selected, Some(1));
        assert!(on_key(
            &mut state,
            &KeyEvent {
                key: Key::Home,
                mods: rune::Mods {
                    cmd: true,
                    ctrl: cfg!(not(target_os = "macos")),
                    ..rune::Mods::default()
                },
            },
            &mut tx
        ));
        assert_eq!(state.selected, Some(0));

        // Ctrl+1..9 quick-copy row N (USER_GUIDE:104, full 9-row contract); filter stays on
        // Alt+1..7. The copy callback is deferred to a later frame, so with a bare Tx we assert
        // the chord is claimed and the filter unchanged; the out-of-range branch is observable
        // via last_action.
        let filter_before = state.active_filter;
        for digit in ['1', '2', '3', '4', '5', '6', '7', '8', '9'] {
            assert!(on_key(&mut state, &command_key(digit, false), &mut tx));
            assert_eq!(
                state.active_filter, filter_before,
                "Ctrl+{digit} must not change filter"
            );
        }
        // Rows 3..9 are absent in this fixture, so the extended digits must report the gap
        // instead of being silently unclaimed (the row 1..2 branch schedules a copy callback).
        for digit in ['3', '4', '5', '6', '7', '8', '9'] {
            assert!(on_key(&mut state, &command_key(digit, false), &mut tx));
            let expected = format!("no row {}", digit.to_digit(10).unwrap());
            assert_eq!(
                state.last_action.as_deref(),
                Some(expected.as_str()),
                "Ctrl+{digit} out-of-range report"
            );
        }
        // Ctrl+Shift+1 is a different chord and must not be claimed.
        assert!(!on_key(&mut state, &command_key('1', true), &mut tx));

        // Alt+1..7 switch all seven toolbar groups (USER_GUIDE:92,110). Rune delivers Alt+digit
        // as Key::Text with only mods.alt set (rune-edit keys.rs:24, keys_tests.rs:167).
        let alt_key = |digit: &str| KeyEvent {
            key: Key::Text(digit.into()),
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        for (digit, expected) in [
            ("1", HistoryFilterKind::All),
            ("2", HistoryFilterKind::Text),
            ("3", HistoryFilterKind::Links),
            ("4", HistoryFilterKind::Images),
            ("5", HistoryFilterKind::Files),
            ("6", HistoryFilterKind::Favorite),
            ("7", HistoryFilterKind::Recycle),
        ] {
            assert!(on_key(&mut state, &alt_key(digit), &mut tx));
            assert_eq!(state.active_filter, expected, "Alt+{digit}");
        }
        // A Cmd/Ctrl-modified digit is the Command chord path, not the Alt path; a bare digit
        // and Alt+8 (no eighth group) stay unclaimed.
        assert!(!on_key(&mut state, &alt_key("8"), &mut tx));
        assert!(!on_key(
            &mut state,
            &KeyEvent {
                key: Key::Text("1".into()),
                mods: rune::Mods::default(),
            },
            &mut tx
        ));

        // Alt+← / Alt+→ step through the same seven-filter order with wrap-around
        // (USER_GUIDE:91), reusing set_filter. The last Alt+7 left us on Recycle; ← goes to
        // Favorite, → returns to Recycle, and ← from All wraps to Recycle.
        let alt_arrow = |key: Key| KeyEvent {
            key,
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        assert!(on_key(&mut state, &alt_arrow(Key::Left), &mut tx));
        assert_eq!(state.active_filter, HistoryFilterKind::Favorite, "Alt+Left");
        assert!(on_key(&mut state, &alt_arrow(Key::Right), &mut tx));
        assert_eq!(state.active_filter, HistoryFilterKind::Recycle, "Alt+Right");
        state.set_filter(HistoryFilterKind::All);
        assert!(on_key(&mut state, &alt_arrow(Key::Left), &mut tx));
        assert_eq!(
            state.active_filter,
            HistoryFilterKind::Recycle,
            "Alt+Left wraps at All"
        );
        // A bare Right stays unclaimed (Rune's own handlers own it); it must not change filter.
        state.set_filter(HistoryFilterKind::All);
        assert!(!on_key(&mut state, &KeyEvent::from(Key::Right), &mut tx));
        assert_eq!(state.active_filter, HistoryFilterKind::All, "bare Right");

        // Unknown chords remain unclaimed so Rune's own handlers can use them.
        assert!(!on_key(&mut state, &command_key('z', false), &mut tx));
    }

    #[test]
    fn on_key_ctrl_f_routes_to_detail_find_only_while_open() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        let mut tx = rune::Tx::default();

        // A closed panel leaves Ctrl+F to Rune's own handlers.
        assert!(!on_key(&mut state, &command_key('f', false), &mut tx));

        // With the overlay open, the chord is claimed before Escape's peel layer, so detail stays
        // open. `Tx::focus_when_shown` schedules focus of the find input on the next commit.
        state.detail_open = true;
        assert!(on_key(&mut state, &command_key('f', false), &mut tx));
        assert!(
            state.detail_open,
            "Ctrl+F must not close the detail overlay"
        );
        // `Key::Command` carries a lowercase letter by contract (rune-edit/keys.rs:290-299);
        // `is_command` lowercases only its query argument, and `mods.shift` does not affect the
        // match. A shifted lowercase F still routes to the find input.
        assert!(
            on_key(&mut state, &command_key('f', true), &mut tx),
            "mods.shift does not affect is_command matching"
        );
    }

    /// USER_GUIDE:89 — `/` and Ctrl/Cmd+K are the "focus search" chords. The slash is guarded by
    /// bare modifiers and a closed detail overlay so typing in an editor (or while the modal
    /// detail panel is up with focus on a non-text control) is never stolen; Ctrl/K is
    /// non-printing and stays claimable in both places.
    #[test]
    fn on_key_focus_search_chords_claim_and_do_not_steal_typed_slash() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        let mut tx = rune::Tx::default();
        let slash = KeyEvent {
            key: Key::Text("/".into()),
            mods: rune::Mods::default(),
        };

        // Bare `/` on the main view claims the chord, as does Ctrl/Cmd+K (agent-255's Tx API).
        assert!(on_key(&mut state, &slash, &mut tx));
        assert!(on_key(&mut state, &command_key('k', false), &mut tx));

        // With the detail overlay open, `/` must not yank focus out of the modal; Ctrl+K still
        // claims because it is an explicit non-printing focus-search chord.
        state.detail_open = true;
        assert!(
            !on_key(&mut state, &slash, &mut tx),
            "slash in detail overlay"
        );
        assert!(
            on_key(&mut state, &command_key('k', false), &mut tx),
            "Ctrl+K from detail overlay"
        );
        state.detail_open = false;

        // A modified slash is somebody else's chord / IME output; a plain letter is typed text.
        let alt_slash = KeyEvent {
            key: Key::Text("/".into()),
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        let shift_slash = KeyEvent {
            key: Key::Text("/".into()),
            mods: rune::Mods {
                shift: true,
                ..rune::Mods::default()
            },
        };
        assert!(!on_key(&mut state, &alt_slash, &mut tx));
        assert!(!on_key(&mut state, &shift_slash, &mut tx));
        assert!(
            !on_key(
                &mut state,
                &KeyEvent {
                    key: Key::Text("k".into()),
                    mods: rune::Mods::default(),
                },
                &mut tx
            ),
            "typed k is not a chord"
        );
    }

    /// USER_GUIDE:88 — Alt+V is the float-window entry. The chord is claimed unconditionally
    /// (production always has `State::float_window` set at setup.rs:267; `.open()` is the same path
    /// the tray "Quick panel" item uses). Bare `v`, Ctrl/Cmd+V, AltGr (Ctrl+Alt+V) and other
    /// Alt+letters must not be captured.
    #[test]
    fn on_key_alt_v_claims_float_entry_without_stealing_other_chords() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        let mut tx = rune::Tx::default();
        let alt_v = KeyEvent {
            key: Key::Text("v".into()),
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        assert!(on_key(&mut state, &alt_v, &mut tx), "Alt+V claimed");

        // Bare v is typed text; Ctrl/Cmd+V is Rune's paste (deliberately unbound here); Ctrl+Alt
        // is AltGr and must insert; another Alt letter is not ours.
        assert!(!on_key(
            &mut state,
            &KeyEvent::from(Key::Text("v".into())),
            &mut tx
        ));
        assert!(!on_key(&mut state, &command_key('v', false), &mut tx));
        let altgr_v = KeyEvent {
            key: Key::Text("v".into()),
            mods: rune::Mods {
                alt: true,
                ctrl: true,
                ..rune::Mods::default()
            },
        };
        assert!(!on_key(&mut state, &altgr_v, &mut tx));
        let alt_w = KeyEvent {
            key: Key::Text("w".into()),
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        assert!(!on_key(&mut state, &alt_w, &mut tx));
    }

    #[test]
    fn on_key_space_and_ctrl_e_open_detail() {
        let scratch = test_support::scratch("on-key-open-detail");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        assert!(!state.rows.is_empty(), "capture produced a row");
        state.select(0);
        // select() already opens the overlay; close it so the chord's effect is observable.
        state.close_detail();
        assert!(!state.detail_open, "detail closed before chord");
        let mut tx = rune::Tx::default();

        let space = KeyEvent {
            key: Key::Text(" ".into()),
            mods: rune::Mods::default(),
        };
        assert!(on_key(&mut state, &space, &mut tx));
        assert!(state.detail_open, "Space opens the detail panel");
        assert!(state.detail.is_some(), "Space reloads the selected detail");

        state.close_detail();
        assert!(on_key(&mut state, &command_key('e', false), &mut tx));
        assert!(state.detail_open, "Ctrl+E opens the detail panel");

        // A modified Space belongs to Rune's window-menu / other chords.
        state.close_detail();
        let alt_space = KeyEvent {
            key: Key::Text(" ".into()),
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        assert!(
            !on_key(&mut state, &alt_space, &mut tx),
            "Alt+Space unclaimed"
        );
        assert!(!state.detail_open);

        // With no selection the chord falls through instead of opening an empty panel.
        state.close_detail();
        state.selected = None;
        assert!(!on_key(&mut state, &space, &mut tx));
        assert!(!state.detail_open);
    }

    /// Ctrl+V is deliberately not bound: the preview has no platform clipboard read, so a paste
    /// chord must fall through to Rune rather than pretending to capture text. The capture-gate
    /// decision layer lives in `State::run_capture_with_source`, not in this key handler.
    #[test]
    fn on_key_does_not_bind_ctrl_v() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        let mut tx = rune::Tx::default();
        assert!(!on_key(&mut state, &command_key('v', false), &mut tx));
        assert!(state.last_action.is_none(), "no fake capture status");
    }

    #[test]
    fn on_key_routes_copy_and_delete() {
        let scratch = test_support::scratch("on-key-copy-delete");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        // Give the state a selected row and a detail body to copy through the preview store.
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        assert!(!state.rows.is_empty(), "capture produced a row");
        state.select(0);
        assert!(state.detail.is_some(), "detail loaded for the captured row");
        let mut tx = rune::Tx::default();

        // Ctrl+Shift+C and Enter both claim the key and schedule the same detail copy.
        assert!(on_key(&mut state, &command_key('c', true), &mut tx));
        assert!(on_key(&mut state, &KeyEvent::from(Key::Enter), &mut tx));
        // Bare Ctrl+C is not our chord (Rune's focused-text copy owns it).
        assert!(!on_key(&mut state, &command_key('c', false), &mut tx));

        // Delete / Backspace soft-delete the selected row.
        assert!(on_key(&mut state, &KeyEvent::from(Key::Delete), &mut tx));
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("recycle bin")),
            "delete reported: {:?}",
            state.last_action
        );
        assert!(state.selected.is_none());
        assert!(state.detail.is_none());
    }

    /// USER_GUIDE:95 — Ctrl+D is the released `deleteItem` chord. Assert the chord is claimed and
    /// the captured row is actually soft-deleted through the same State path as Delete/Backspace.
    #[test]
    fn on_key_routes_ctrl_d_delete() {
        let scratch = test_support::scratch("on-key-ctrl-d");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        assert!(!state.rows.is_empty(), "capture produced a row");
        state.select(0);
        let mut tx = rune::Tx::default();

        assert!(on_key(&mut state, &command_key('d', false), &mut tx));
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("recycle bin")),
            "delete reported: {:?}",
            state.last_action
        );
        assert!(state.selected.is_none(), "selection cleared after delete");
        assert!(state.detail.is_none(), "detail cleared after delete");
    }

    /// USER_GUIDE:98 — Ctrl+T attaches the fixed demo tag "marked" through the ADR-06-gated
    /// `WriteStore::add_tag`; the app layer has no `add_tag` State wrapper to call instead.
    #[test]
    fn on_key_routes_ctrl_t_add_tag() {
        let scratch = test_support::scratch("on-key-ctrl-t");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        state.select(0);
        let id = state.selected_id().expect("selected id");
        let mut tx = rune::Tx::default();

        // Read-only view: the ADR-06 gate reports an error, but the chord is still claimed.
        state.use_preview = false;
        assert!(on_key(&mut state, &command_key('t', false), &mut tx));
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("preview database")),
            "gate reported: {:?}",
            state.last_action
        );

        // Writable preview: a real persisted "marked" association is created, and a second chord
        // is idempotent (add_tag is INSERT OR IGNORE).
        state.use_preview = true;
        assert!(on_key(&mut state, &command_key('t', false), &mut tx));
        let expected = format!("tagged {id} with marked");
        assert_eq!(state.last_action.as_deref(), Some(expected.as_str()));
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&id)
            .expect("read back item tags");
        assert!(
            tags.iter().any(|tag| tag == "marked"),
            "tag persisted: {tags:?}"
        );
        assert!(on_key(&mut state, &command_key('t', false), &mut tx));
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&id)
            .expect("read back item tags");
        assert_eq!(tags.iter().filter(|tag| *tag == "marked").count(), 1);
    }

    /// USER_GUIDE:100 — Ctrl+S exports into the preview data root with no editor open, and saves
    /// the detail draft when one is open. Both are real State/run_export paths, no fake dialog.
    #[test]
    fn on_key_routes_ctrl_s_export_or_save() {
        let scratch = test_support::scratch("on-key-ctrl-s");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        state.select(0);
        let mut tx = rune::Tx::default();

        // No editor: export.json is written under the preview data root only (ADR-06).
        let out = scratch.join("export.json");
        assert!(!out.exists(), "no export before the chord");
        assert!(on_key(&mut state, &command_key('s', false), &mut tx));
        assert!(out.exists(), "export.json written to the preview data root");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("Exported to")),
            "export reported: {:?}",
            state.last_action
        );

        // Editor open: the same chord saves the draft instead of exporting (USER_GUIDE:100).
        state.begin_detail_edit().expect("open detail editor");
        assert!(state.detail_draft.active_id().is_some());
        assert!(on_key(&mut state, &command_key('s', false), &mut tx));
        assert!(
            state.detail_draft.active_id().is_none(),
            "draft saved and closed"
        );
    }

    // ---- F34: bare Ctrl / Alt double-tap detection -----------------------------------------

    /// Reset the thread-local tracker before each F34 assertion (the UI thread runs these tests
    /// serially; no other agent touches the tracker).
    fn reset_double_tap() {
        DOUBLE_TAP.with(|slot| *slot.borrow_mut() = DoubleTapTracker::default());
    }

    /// One clean bare tap: press then release of the same modifier at time `at`.
    /// Returns the *press* result (double-tap fires on the second press, never alone).
    fn tap(modifier: Modifier, at: Instant) -> bool {
        let fired = track_modifier_tap(modifier, true, false, at);
        assert!(
            !track_modifier_tap(modifier, false, false, at),
            "a release never fires"
        );
        fired
    }

    /// Two bare Ctrl taps inside the window fire the toggle on the second press.
    #[test]
    fn f34_double_tap_ctrl_fires_second_press() {
        reset_double_tap();
        let base = Instant::now();

        assert!(!tap(Modifier::ControlLeft, base), "first tap arms only");
        // Left and right Ctrl count as the same logical modifier.
        assert!(
            track_modifier_tap(
                Modifier::ControlRight,
                true,
                false,
                base + Duration::from_millis(100)
            ),
            "second press within the window fires"
        );
        // The fired press's release must not arm a third tap.
        assert!(!track_modifier_tap(
            Modifier::ControlRight,
            false,
            false,
            base + Duration::from_millis(120)
        ));
        assert!(!tap(
            Modifier::ControlLeft,
            base + Duration::from_millis(200)
        ));
    }

    /// Two taps separated by more than the 300 ms window do not fire.
    #[test]
    fn f34_double_tap_timeout_does_not_fire() {
        reset_double_tap();
        let base = Instant::now();

        assert!(!tap(Modifier::AltLeft, base));
        // 400 ms after the first tap: no fire, but this clean tap re-arms the sequence.
        assert!(
            !tap(Modifier::AltLeft, base + Duration::from_millis(400)),
            "beyond the window must not fire"
        );
        // Another 400 ms gap: still no fire.
        assert!(!tap(Modifier::AltLeft, base + Duration::from_millis(800)));
        // 100 ms after the last tap: a fresh pair fires.
        assert!(tap(Modifier::AltLeft, base + Duration::from_millis(900)));
    }

    /// A chord key between press and release cancels the pending bare tap: Ctrl+C's Ctrl must
    /// never count toward a double-tap, which is what keeps Ctrl+1..9 / Ctrl+G etc. conflict-free.
    #[test]
    fn f34_double_tap_chord_interrupt_does_not_fire() {
        reset_double_tap();
        let base = Instant::now();

        // First press is Ctrl, then the 'c' of Ctrl+C arrives while held (via the on_key hook's
        // non-modifier arm that marks the held press interrupted).
        assert!(!track_modifier_tap(
            Modifier::ControlLeft,
            true,
            false,
            base
        ));
        DOUBLE_TAP.with(|slot| {
            let mut tracker = slot.borrow_mut();
            if tracker.armed.is_some() {
                tracker.interrupted = true;
            }
        });
        assert!(
            !track_modifier_tap(
                Modifier::ControlLeft,
                false,
                false,
                base + Duration::from_millis(20)
            ),
            "interrupted release is not a tap"
        );
        // Two subsequent clean taps: the second press completes a fresh pair.
        assert!(!tap(
            Modifier::ControlLeft,
            base + Duration::from_millis(100)
        ));
        assert!(tap(
            Modifier::ControlLeft,
            base + Duration::from_millis(150)
        ));
    }

    /// Ctrl and Alt are counted separately: an Alt tap cannot complete a Ctrl tap's sequence.
    #[test]
    fn f34_double_tap_ctrl_and_alt_are_independent() {
        reset_double_tap();
        let base = Instant::now();

        assert!(!tap(Modifier::ControlLeft, base), "Ctrl arms");
        assert!(
            !tap(Modifier::AltLeft, base + Duration::from_millis(50)),
            "Alt inside the window must not complete Ctrl"
        );
        // Consecutive Alt taps inside the window fire on the second Alt press.
        assert!(tap(Modifier::AltLeft, base + Duration::from_millis(100)));
        // Ctrl's own pending tap (from `base`) is untouched by Alt taps: a Ctrl press at
        // base+150 is within 300 ms of it and completes the Ctrl pair independently.
        assert!(tap(
            Modifier::ControlLeft,
            base + Duration::from_millis(150)
        ));
    }

    /// Regression: a chord consumed by a focused text field reaches `on_key_capture` but never
    /// reaches `on_key` (`runtime/input/keys.rs:108-139` returns `Handled` before :148). The first
    /// Ctrl press must therefore not become a clean tap, so a second Ctrl press inside 300 ms does
    /// NOT toggle the window. This is the real-dispatch scenario the old hand-set-`interrupted`
    /// UT missed; it also pins that the capture observer itself never claims the chord.
    #[test]
    fn f34_focused_text_chord_consumed_before_on_key_does_not_fire() {
        let scratch = test_support::scratch("f34-chord-consumed");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        let mut tx = rune::Tx::default();
        reset_double_tap();
        reset_toggle_dedupe();

        let ctrl_down = KeyEvent::from(Key::Modifier {
            modifier: Modifier::ControlLeft,
            pressed: true,
        });
        // Modifier presses bypass `on_key_capture` (keys.rs:13) and go straight to `on_key`.
        assert!(!on_key(&mut state, &ctrl_down, &mut tx));
        assert!(!on_key_capture(&mut state, &ctrl_down, &mut tx));

        // The 'c' of Ctrl+C arrives. A focused text field consumes it, so it is offered only to
        // the capture-phase observer and never to `on_key`. The observer must not claim it.
        let chord = KeyEvent::from(Key::Text("c".into()));
        assert!(!on_key_capture(&mut state, &chord, &mut tx));
        // Deliberately do NOT call on_key(&chord) — that is the bug's dispatch path.

        // Ctrl release: because the chord interrupted the sequence, this is not a clean tap.
        let ctrl_up = KeyEvent::from(Key::Modifier {
            modifier: Modifier::ControlLeft,
            pressed: false,
        });
        assert!(!on_key(&mut state, &ctrl_up, &mut tx));

        // A second Ctrl press 100 ms later must NOT fire the toggle.
        let second = KeyEvent::from(Key::Modifier {
            modifier: Modifier::ControlLeft,
            pressed: true,
        });
        assert!(
            !on_key(&mut state, &second, &mut tx),
            "consumed chord must break the bare-tap pair"
        );
        DOUBLE_TAP.with(|slot| {
            let tracker = slot.borrow();
            assert_eq!(tracker.armed, Some(Modifier::ControlLeft));
            assert!(!tracker.fired, "no phantom double tap fired");
        });
    }

    /// A release Rune inferred from focus loss (Alt+Tab) must not arm a phantom tap.
    #[test]
    fn f34_double_tap_inferred_release_does_not_fire() {
        reset_double_tap();
        let base = Instant::now();

        assert!(!track_modifier_tap(Modifier::AltLeft, true, false, base));
        assert!(
            !track_modifier_tap(
                Modifier::AltLeft,
                false,
                true,
                base + Duration::from_millis(20)
            ),
            "inferred release ignored"
        );
        assert!(!tap(Modifier::AltLeft, base + Duration::from_millis(100)));
        assert!(tap(Modifier::AltLeft, base + Duration::from_millis(150)));
    }

    /// Reset the toggle-dedupe clock before each assertion.
    fn reset_toggle_dedupe() {
        LAST_TOGGLE.with(|slot| slot.set(None));
    }

    /// A bare-modifier double tap must never be consumed: `on_key` still returns false for a
    /// `Key::Modifier` press, so the modifier remains free for Rune's chord matching (Ctrl+C, Alt+V, …).
    #[test]
    fn f34_bare_modifier_is_not_consumed_by_on_key() {
        let scratch = test_support::scratch("f34-bare-modifier");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        let mut tx = rune::Tx::default();
        reset_double_tap();

        let ctrl_down = KeyEvent::from(Key::Modifier {
            modifier: Modifier::ControlLeft,
            pressed: true,
        });
        assert!(
            !on_key(&mut state, &ctrl_down, &mut tx),
            "bare Ctrl press stays unclaimed"
        );
        let ctrl_up = KeyEvent::from(Key::Modifier {
            modifier: Modifier::ControlLeft,
            pressed: false,
        });
        assert!(!on_key(&mut state, &ctrl_up, &mut tx));
    }

    /// Two F34 paths observing the same physical double tap must toggle only once inside the
    /// 150 ms dedupe window (window-level tracker + OS-global hook must not cancel each other).
    #[test]
    fn f34_toggle_dedupe_within_window_fires_once() {
        let scratch = test_support::scratch("f34-dedupe-within");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        let mut tx = rune::Tx::default();
        reset_toggle_dedupe();
        let base = Instant::now();

        assert!(
            toggle_main_once_at(&mut state, &mut tx, base),
            "first F34 path toggles"
        );
        assert!(
            !toggle_main_once_at(&mut state, &mut tx, base + Duration::from_millis(50)),
            "second F34 path inside the window is suppressed"
        );
    }

    /// After the dedupe window a new double tap toggles again (the window did not latch).
    #[test]
    fn f34_toggle_dedupe_after_window_fires_again() {
        let scratch = test_support::scratch("f34-dedupe-after");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        let mut tx = rune::Tx::default();
        reset_toggle_dedupe();
        let base = Instant::now();

        assert!(toggle_main_once_at(&mut state, &mut tx, base));
        assert!(
            toggle_main_once_at(&mut state, &mut tx, base + Duration::from_millis(200)),
            "beyond the window a new toggle is allowed"
        );
    }
}
