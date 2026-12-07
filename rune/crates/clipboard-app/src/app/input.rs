//! Event-loop input: frame polling, tray, global shortcut and main-window keys.
//!
//! Split out of `main.rs`. The `AppSpec` handler signatures (`poll`, `on_key`,
//! `on_show_shortcut`) stay exactly as declared; the tray icon is embedded at
//! compile time, so the include path is one directory deeper than in the root.

use std::sync::Arc;
use std::time::Instant;

use clipboard_core::logging::Logger;
use rune::{AppHandle, Key, KeyEvent, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};

use crate::{APP_ID, HistoryFilterKind, PAGE_SIZE, SEARCH_DEBOUNCE, State};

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

pub(crate) fn make_tray(
    handle: AppHandle<State>,
    logger: Arc<Logger>,
    settings_window: rune::WindowHandle,
    float_window: rune::WindowHandle,
) -> Option<Tray> {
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
        .menu(vec![
            TrayItem::action("show", "Show window"),
            TrayItem::action("hide", "Hide window"),
            TrayItem::action("settings", "Settings"),
            TrayItem::action("float", "Quick panel"),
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
            // M4: secondary windows are opened by their retained WindowHandle. `open()` shows the
            // same tree; closing either window does not quit the app (SharedWindowSpec semantics).
            "settings" => settings_window.open(),
            "float" => float_window.open(),
            "quit" => handle.quit(),
            _ => event_logger.warn(&format!("[m4] unknown tray action: {id}")),
        },
        _ => {}
    })
    .map_err(|error| error_logger.warn(&format!("[m1] tray unavailable: {error}")))
    .ok()
}

/// Global shortcut: show/focus the main window from any application.
///
/// The released app already owns `Alt+C` (`keyboard-defaults.json`), and Rune treats a
/// registration conflict as a fatal startup error. ADR-06 requires both builds to coexist, so the
/// preview uses a distinct chord by default and allows an env override for local testing. The
/// accelerator is read once in `main`; the handler only uses the shared `AppHandle`.
pub(crate) fn on_show_shortcut(state: &mut State, _tx: &mut rune::Tx) {
    if let Some(handle) = &state.handle {
        handle.open();
    }
}

pub(crate) fn on_key(state: &mut State, event: &KeyEvent, tx: &mut rune::Tx) -> bool {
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
        // F31: Escape peels one layer at a time — detail overlay, then multi-selection, then
        // the active list filter, and only on a completely pristine main view closes the window.
        // The detail overlay's own `on_escape` (view.rs detail_overlay) also calls close_detail,
        // so both paths are idempotent (close_detail merely clears the flag).
        Key::Escape => {
            if state.detail_open {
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
        // Enter copies the selected item's detail text (USER_GUIDE:93); Ctrl+Shift+C is the
        // equivalent explicit "copy current detail" chord (USER_GUIDE:94's Ctrl+C is claimed by
        // Rune's focused-text copy command, so Shift makes this an app-level chord).
        Key::Enter => {
            if let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) {
                tx.copy_then(text, |_: &mut State, _, _| {});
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
    use crate::{HistoryFilterKind, State, test_support};
    use clipboard_core::{Paths, PreviewConfig, history::HistoryRow};
    use rune::{Key, KeyEvent};
    use std::path::PathBuf;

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
}
