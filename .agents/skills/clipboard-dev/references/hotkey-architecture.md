# Hotkey Architecture

Single reference for every shortcut in the app: OS-global hotkeys (Windows
`RegisterHotKey`, macOS/X11 native registration, Wayland portal) and in-window shortcuts (main-route keydown table).
Both sides are driven by action registries, so a new shortcut is a few rows
of data plus its dispatch branch — never a new manager, loop, or settings
panel.

## Layer map

```text
keyboard-defaults.json            canonical defaults (single source; Rust embeds
                                  via include_str!, frontend reads via
                                  src/lib/keyboard-defaults.ts)
        │
        ├─ backend ──────────────────────────────┼─ frontend ───────────────
        │                                        │
conf/keyboard.json                conf/keyboard.json (same file)
KeyboardConfigStore               services/keyboard.ts (invoke wrappers)
        │                                        │
keyboard::GLOBAL_HOTKEY_ACTIONS   src/lib/keyboard-registry.ts::HOTKEY_ACTIONS
(keyboard/actions.rs)             (scope/category/icon/i18n metadata)
        │                                        │
resolve_global_hotkey_plan        resolveAllBindings / resolveGlobalBindings
(lib.rs: one plan per action,     (utils/keyboard/shortcut-bindings.ts; absent →
 registry order)                  default, empty → disabled)
        │                                        │
HotkeyManager::apply_global_plan  keyboard-actions.ts::resolveKeyAction
/ start_with_plan (single         (pure decision table)
shared loop, per-action id        │
ranges via hotkey_common)         +page.svelte::executeKeyAction (handlers)
        │
native handler (toggle main /     future global actions without a native
float panel) or `global-hotkey`   handler: listen for the `global-hotkey`
event forward (anything else)     event with the action id payload
```

## Backend ownership

| Module                            | Responsibility                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| --------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `keyboard/actions.rs`             | **The** global-action registry: `GLOBAL_HOTKEY_ACTIONS` (`toggleWindow` with `allow_double_tap`, `toggleFloatPanel` without), `is_global_action`, `global_action_ids`, per-action `action_bindings` (skips invalid chords so one bad binding never breaks the plan).                                                                                                                                                                                            |
| `keyboard/config.rs`              | `conf/keyboard.json` schema, canonical normalization, cross-action conflict rejection on the resolved OS chord identity, unsupported-key rejection on save, durable atomic save, corrupt-file quarantine.                                                                                                                                                                                                                                                       |
| `keyboard/matcher.rs`             | In-memory chord + double-tap matcher (used by tests and non-OS paths).                                                                                                                                                                                                                                                                                                                                                                                          |
| `keyboard/manager.rs`             | Config store + matcher composition; no OS code. `restore_config` replaces and persists the active config after a registration rollback and rebuilds the matcher.                                                                                                                                                                                                                                                                                                |
| `keyboard/registration.rs`        | Shared registration-failure contract: `HotkeyRegistrationFailure` payload (action, error, optional `fallback` + `restoredShortcuts`), `reconcile_registration` (runtime rollback to the previous config, then bundled-default or explicit-disabled fallback; startup default/disabled fallback), and the process-wide `HotkeyRegistrationStatus` snapshot served to windows that mount later.                                                                   |
| `platform/hotkey_common.rs`       | Shared pure logic for both OS backends: per-action id ranges (`action_id_base` / `action_index_for_hotkey_id`, stride 1000, legacy `1..` / `1000..` layout preserved), `plan_registrations`, Win32 key mapping, binding conversion.                                                                                                                                                                                                                             |
| `platform/windows/hotkey/`        | Real `RegisterHotKey` message loop + low-level double-modifier hook + quick-paste tracking; split into `message_loop.rs`, `double_tap.rs`, `paste_target.rs`, `manager.rs`. The readiness handshake returns refused chords as `HotkeyRegistrationFailure`s while keeping every other chord registered.                                                                                                                                                          |
| `platform/windows/hotkey_stub.rs` | Non-Windows manager: native_hotkeys / wayland_hotkeys registration, joined dispatch thread, UI work posted to main. Mirrors the failure-returning signatures (returns empty vectors; non-Windows reports failures asynchronously).                                                                                                                                                                                                                              |
| `lib.rs`                          | `resolve_global_hotkey_plan` (registry → chords/doubles) + `refresh_hotkey_registrations` (single rebuild, calls `reconcile_registration` to roll back a refused runtime change or fall back to default/disabled at startup and persists the effective config) + startup wiring with bundled-default toggle fallback; publishes failures to `HotkeyRegistrationStatus` and emits events.                                                                        |
| `commands/config/misc.rs`         | `get/configure/delete/reset_keyboard_config`; configure/delete refresh the OS loop only when `is_global_action(&action)`. A refused registration returns a `registration-failed` command error carrying the effective (rolled-back) config + failures after emitting `hotkey-registration-failed`; every successful save/delete/reset emits `keyboard-config-changed`. Also owns `get_hotkey_registration_failures` and `dismiss_hotkey_registration_failures`. |

`HotkeyManager` stores chords per registry action (`global_chords` parallel to
`global_action_ids()` order) plus the toggle-only `toggle_doubles`. Its
dispatch loop handles `ToggleMain` (window show/hide + quick-paste target
remember when neither our main nor float window is focused, so its own
handle can never become the paste target) and `ToggleFloat` (panel toggle +
quick-paste target remember under the same own-window guard, so
mouse-toggle-away never records our own handle) natively, and its
message-loop thread additionally
hosts a continuous `EVENT_SYSTEM_FOREGROUND` watcher
(`WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS`) that keeps the
take-once quick-paste target pointed at the last external foreground window.
The watcher is what makes "copy and paste" work when the float panel was
opened without a hotkey (resident panel clicked with the mouse, tray toggle
without a stored target): by the time the click lands the panel already owns
the focus, so only continuous tracking knows where the user came from. A
stale handle degrades to the historical copy-only toast. Any later registry
action arrives as
`Forward(index)` and is emitted as a `global-hotkey` event carrying the
action id — listeners need no manager changes.

## Frontend ownership

| Module                                                     | Responsibility                                                                                                                                                                                                                                                                                          |
| ---------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/lib/keyboard-registry.ts`                             | **The** frontend registry: every action's id, scope (`global` must mirror the backend order 1:1), category, icon, i18n keys, and settings-search id. `GLOBAL_ACTION_IDS`, `isGlobalAction`, `actionsByCategory`.                                                                                        |
| `src/lib/utils/keyboard/shortcut-bindings.ts`              | `resolveAllBindings` (every registry action), `resolveGlobalBindings` (global only), plus the legacy per-group resolvers (filter position, navigation, single action). Rule everywhere: absent → canonical default, explicitly empty → disabled.                                                        |
| <br />                                                     | <br />                                                                                                                                                                                                                                                                                                  |
| `src/lib/utils/keyboard/keyboard.ts`                       | Target guards (`isEditableKeyboardTarget`, `isActivatableKeyboardTarget`), `findItemElement`, and `shortcutMatchesEvent` (exact modifier set, canonical format).                                                                                                                                        |
| `src/lib/utils/keyboard/keyboard-actions.ts`               | Pure `resolveKeyAction` decision table (branch order is load-bearing; unit-tested), ending in the type-to-search fallback.                                                                                                                                                                              |
| `src/routes/+page.svelte`                                  | `executeKeyAction` handler switch; loads `keyboardShortcuts` on mount and window focus, applies `keyboard-config-changed` broadcasts, and renders the persistent `HotkeyNotice` strip (startup fetch + `hotkey-registration-failed`/`hotkey-registration-cleared` events) stacked with `CaptureNotice`. |
| `src/lib/services/hotkey-notice.ts`                        | Event-name constants, `HotkeyRegistrationFailure` parsing, upsert/dedupe, action label lookup and localized notice messages (rolled back to previous binding, default restored, disabled, plain conflict).                                                                                              |
| `src/lib/components/common/HotkeyNotice.svelte`            | Persistent warning strip: one message per refused action, settings button (opens the `keyboard_system` section) and dismiss button (clears the backend status).                                                                                                                                         |
| `src/lib/components/settings/KeyboardSettingsPanel.svelte` | Renders cards from `HOTKEY_ACTIONS` (no per-action markup); recording, add/remove binding, reset. Applies the effective config from a `registration-failed` rejection, listens for registration events, fetches the current failures on mount and shows them in its single feedback element.            |

## Add a shortcut

Global (OS-wide, works unfocused):

1. Append the default binding to `keyboard-defaults.json`.
2. Append one row to `keyboard::GLOBAL_HOTKEY_ACTIONS` (`actions.rs`).
3. Append one row to `HOTKEY_ACTIONS` with `scope: "global"` **at the same
   position** (`keyboard-registry.ts`).
4. Add i18n `keyboard.*` label/desc keys (`en.ts`, `zh-CN.ts`, `zh-TW.ts`, `types.ts`).
5. If it needs a native handler, add one match arm in both `HotkeyManager`
   dispatch loops; otherwise just listen for `global-hotkey` — no backend
   edits needed at all. Pin the new default in `keyboard/config.rs` tests
   and `keyboard-registry.test.ts` (parity is asserted automatically).

Window-only (main window focused):

1. Same defaults + registry steps with `scope: "window"`.
2. Same i18n step when user-facing.
3. One `KeyAction` variant + one `resolveKeyAction` branch +
   one `executeKeyAction` case. The settings card, fallback, and disable
   behavior come from the registry for free.

## High-availability constraints

- Binding-save conflicts cross IPC as a tagged `shortcut-conflict` payload with
  the chord and both action ids. `KeyboardSettingsPanel` localizes that sentence
  and the registry labels; never display or parse the backend's English error
  prose as conflict feedback. Other failures retain localized retry feedback.

- Registration failures (Windows, synchronous): the message-loop readiness
  handshake returns the refused chords as `HotkeyRegistrationFailure`s and the
  rest of the plan stays registered. `reconcile_registration` then:
  - for a runtime change (`attempted != previous`), persists and re-applies the
    previous config (rollback) and returns it as the effective config; if that
    rollback itself has failures, the failure list carries both the refused
    actions and the previous binding's actions;
  - for startup or an unusable rollback, falls back per refused action to the
    bundled default binding (only when it differs, is non-empty and validates)
    or to an explicit empty list (disabled), persists the effective config and
    reports the outcome (`fallback: "previous" | "default" | "disabled"` plus
    `restoredShortcuts`);
  - if persisting the rollback fails, the attempted config is kept and the raw
    failure is reported.
    `configure_keyboard_shortcuts`/`delete_keyboard_action`/`reset_keyboard_config`
    return the effective config + failures as the `registration-failed` command
    error, update `HotkeyRegistrationStatus`, and emit
    `hotkey-registration-failed`; `+page.svelte` and `KeyboardSettingsPanel`
    listen for it, fetch `get_hotkey_registration_failures` on mount (so startup
    failures survive a window that mounts later), and show the persistent
    `HotkeyNotice`/panel feedback until a later successful global-action rebuild or
    `dismiss_hotkey_registration_failures` clears `HotkeyRegistrationStatus` and
    emits `hotkey-registration-cleared` (window-action saves leave the notice
    untouched). The notice is never cleared by `keyboard-config-changed`. Non-Windows `native_hotkeys.rs` reports failures
    asynchronously into the same status/event contract (no rollback there).
    Startup fallback runs the same reconciliation for persisted configs that
    cannot be registered after a restart.

- Each window keeps its own copy of the config, and the main window only
  re-reads it on focus — hovering a toolbar tab while the settings window owns
  the focus never triggers that reload. Every persisted save/delete/reset
  therefore broadcasts `keyboard-config-changed` with the full `KeyboardConfig`
  (same shape as `general-settings-changed`). `+page.svelte::applyKeyboardConfig`
  replaces the binding table from the payload and bumps the read generation so
  a focus-time `get_keyboard_config` still in flight cannot overwrite it; the
  toolbar tab hint shows only the first binding of a multi-chord action.
  `main-keyboard-sync.test.ts` pins the live update, the empty-list disable,
  the stale-read guard (the test fails when the guard is removed) and listener
  teardown.

- `KeyboardConfigStore` restores the previous complete config when binding
  save/delete/reset fails. `KeyboardManager` rebuilds its matcher only after
  persistence succeeds, so rejected edits cannot leak into reads or a later
  unrelated save. The manager regressions use real isolated config files and
  a failed atomic replacement, then verify a later save and reopened matcher.

- Keyboard creation, quarantine, default merging and saves hold an exclusive
  OS lock on `keyboard.json.lock`. A store records the SHA-256 revision of bytes
  loaded or successfully saved; `save` compares it while holding the lock and
  rejects a stale instance before replacing the file. Save/delete/reset retain
  their config and matcher rollback and request a restart before retrying.
  Rejected saves do not adopt another instance's runtime bindings. The lock also
  serializes participating Clipboard processes. Each write exclusively creates
  a short UUID temporary sibling before writing and flushing it; a preexisting
  `.keyboard.json.tmp` entry or its external hard-link alias stays untouched.
  Creation failure authorizes no cleanup, and replacement failure removes only
  owned staging while preserving disk/config/matcher state. External editors
  that bypass the lock remain outside the revision protocol. UTs use real
  independent stores/managers, concurrent creation, one-winner saves and Windows
  sharing failures with retry.

- One shared message loop for all global actions; `stop()` before every
  rebuild tears down the previous message window so re-registration never
  leaks hotkeys. Startup and refresh both go through a single plan apply
  (`start_with_plan` / `apply_global_plan`), never one restart per action.
- Readiness handshake: the loop thread signals after publishing its hwnd with
  the refused-chord list (or an early setup error); `stop()+join` before that
  point cannot block forever.
- Per-action fault isolation: invalid chords are skipped per action; a
  `RegisterHotKey` failure for one binding must not silently drop the rest
  (log the failing chord with its action id and return a
  `HotkeyRegistrationFailure`). Rollback/fallback runs only after a failed
  apply, so a fully successful apply leaves the requested config untouched.
- Config semantics are load-bearing: absent action → canonical default,
  explicitly empty → disabled, conflict across actions → reject with
  `ShortcutConflict`. Never merge keyboard config into `conf.json`.
  `KeyboardConfigStore::load` backfills bundled defaults for actions absent
  from an existing file (upgraders receive `toggleFloatPanel` etc.) and
  persists the merge; a default that would collide with a binding the user
  already owns is skipped, leaving that action unbound. Deleting an action
  stores an explicit empty list (not a removed key) so the merge cannot
  resurrect it on the next launch.
- Conflict detection compares the resolved OS chord
  (`hotkey_common::hotkey_registration_identity`: canonical modifiers + the
  shared virtual key), not the canonical spelling, so aliases that register
  the same chord (`Ctrl+Esc` vs `Ctrl+Escape`) are rejected. `set_action_shortcuts`
  also rejects a key with no global-hotkey mapping instead of persisting it
  and dropping it silently at registration; a config that cannot be parsed or
  validated is quarantined to a unique `keyboard.json.corrupt-<uuid>` before
  defaults are written. If the move fails, loading returns an error and
  preserves the original instead of deleting it or reporting default recovery
  success. Regression UTs retain every damaged generation and use a real
  Windows read-sharing lock to verify the failure path.
- Canonical shortcut format is the contract between layers (modifier order
  Ctrl/Alt/Shift/Meta, single-char upper-cased, multi-char first-upper
  rest-lower); both `ShortcutBinding::canonical` and
  `shortcutMatchesEvent` implement it — keep them in lock-step.
- Double-modifier taps stay toggle-only by design (`RegisterHotKey` cannot
  express them); `allow_double_tap` marks the single action that owns the
  hook. Other keys pressed mid-tap cancel the pending sequence, and a
  foreground change also cancels it (`paste_target.rs` foreground hook) so a
  mouse-only window switch between two taps cannot misfire the toggle.
- Non-Windows registration is real: `native_hotkeys.rs` owns macOS/X11
  `global-hotkey` managers on the main thread and a stoppable event worker;
  `modifier_input.rs` samples keys every 10 ms for bare modifier double taps.
  Samples shorter than that can be missed; macOS requires Input Monitoring.
  X11 sampling uses x11rb and disables monitoring with a logged/UI failure on
  disconnect. `report_registration_failure` logs both registration errors and
  failures to emit their UI notification.
  `linux/wayland/hotkeys.rs` owns a GlobalShortcuts portal session, closes outstanding
  requests on stop and the session on drop; no bare modifier tap support.
- `platform_info.rs::capabilities_for` reports native chord backends only for
  the running platform; Wayland reports true only after portal binding succeeds.
  Quick paste uses `quick_paste.rs` on macOS/X11 and `linux/wayland/paste.rs` for
  Sway/Hyprland with wtype. The non-Windows manager retains a 150 ms foreground
  tracker even when global bindings are empty. Targets include both native id
  and pid; restored focus/ownership is checked before key injection. Mac/X11
  wait for held keys/modifiers to release. Wayland subprocesses have bounded
  output/time and unsupported desktops return explicit errors.
- Both native registration/destruction and UI dispatch stay on the main thread.
  Workers must never wait for UI work while stop joins them. Generation checks
  prevent an old native cleanup from unregistering a replacement manager.
  Float-window creation is the exception: the UI callback schedules a
  generation-checked one-shot blocking task on Tauri's runtime, since its builder
  waits for the event loop. Never build it inside the UI callback or the joined
  dispatch worker.
- Frontend and backend registries must stay in parity: `global_action_ids()`
  order == `GLOBAL_ACTION_IDS` order (id ranges derive from position).
  `keyboard-registry.test.ts` fails the build if defaults and registry drift.
- The frontend decision table ignores every keydown with `event.isComposing`
  or `keyCode === 229`: while an IME composition is active the keys belong to
  the IME, and cancelling a composition with Escape must not also hide the
  window. The search input's `resolveSearchInputAction` applies the same guard
  (Enter that confirms a composition never commits the query), and
  `SearchHeader` withholds intermediate composition text from `query`/`oninput`
  until `compositionend`. Keep this guard on top of `resolveKeyAction` when
  extending it.
- Plain Escape resolves entirely inside `resolveKeyAction` (the route has no
  capture-phase keydown listener): an already-prevented press, inline editing,
  image fullscreen, the tag edit/saved-search/bulk-tag dialog, or an open card context
  menu owns the key; then a detail-panel editor keeps it; then a bulk
  selection is cleared (`clear-selection`, the same handler as the Backspace
  binding, exempt while focus sits in an editable surface such as the search
  box); then `DetailPanel` closes itself; then an active tag filter is toggled
  off; then the window hides. The bulk-selection branch must outrank
  `escape-hide-window` and `escape-toggle-tag` — a capture-phase clear that let
  the same keystroke reach the hide branch made one press both exit
  multi-select and hide the window.
- `addTag` (default `Ctrl+T`) resolves to `bulk-tag` with `prevent: true` whenever
  `selectedCount > 0`, matching the other bulk-selection variants; with no bulk
  selection it resolves to the existing single-item `tag-add` signal. The route's
  `bulk-tag` case opens `BulkTagDialog` only while the loaded selection is non-empty
  and entirely active (the same `canBulkTag` gate as the BulkBar button).
  `hasTagDialog` includes `bulkTagDialogOpen`, so Escape yields while it is open.
- `findInDetail` (default Ctrl+F, window scope) is claimed unconditionally
  (`prevent: true`) in `resolveKeyAction` whenever its binding exists — even
  with no detail panel open and inside editable targets via its modifier
  chord — so the WebView2 native find bar can never appear; the route turns
  the action into a no-op when no text-like preview is shown. Clearing the
  binding in settings releases Ctrl+F back to the browser. The branch sits
  above the editable-target return, so Ctrl+F keeps working inside fields.
- Editable targets keep every item-action chord for themselves: the
  `resolveKeyAction` early return after the window-level chords (`focus-search`,
  `find-in-detail`, `toggle-float`, a modifier `quick-paste`, filter switching)
  yields `none` for the search box, the detail code editor, dialogs and inline
  editors. Ctrl+C therefore copies the selected text natively, and
  Ctrl+D/G/E/T/S never delete/favorite/tag/open/save a history row while typing
  (the former `isItemActionShortcut` punch-through letter list and helper were
  removed). Item shortcuts operate on the card after arrow navigation moves
  focus out of the input, or outside editables; custom item chords follow the
  same rule.
- `quickPaste` (default `Enter`) pastes the selected entry to the previous
  window; `copyItem` is `Ctrl+C` only. The plain Enter chord is guarded like a
  typing key: inside editable targets (search box, detail editor, dialogs) and
  on native activatable controls (`isActivatableKeyboardTarget`) the branch
  falls through so Enter keeps its native and IME-commit behavior; only a
  custom chord carrying Ctrl/Alt/⌘ still fires from a field. A multi-selection
  resolves to `bulk-paste` (the route runs the single-payload bulk paste)
  instead of pasting only the anchor row. A config that explicitly keeps Enter
  on `copyItem` (with `quickPaste` cleared) still resolves through the
  Enter/copyItem fallback branch below the editable guards.
- `plainPaste` (default `Ctrl+Shift+V`, window scope) is a non-editable item
  action that mirrors `quickPaste`'s selection healing (stale selection falls
  back to the first visible row) and dispatches to the route's existing
  `plainPaste` path (`pasteClipboardItem(item, "plain")`), keeping plain paste's
  write-failure toast and copied fallback. Its branch sits after the
  editable-target early return, so `Ctrl+Shift+V` inside inputs,
  textareas and contenteditable hosts stays native plain-text paste; an empty
  binding disables it and custom chords follow the same non-editable rule.
- Legacy default migrations run inside `load_and_validate` **before** the
  default backfill: `migrate_legacy_favorite_default` rewrites a favoriteItem
  still equal to the old Ctrl+F default to Ctrl+G (only when Ctrl+G is not
  taken by another action) so `merge_missing_default_actions` can then
  backfill the new `findInDetail` action; a customized favorite binding is
  left untouched and findInDetail stays unbound.
  `migrate_legacy_enter_paste_default` rewrites a `copyItem` still equal to the
  old `Ctrl+C, Enter` default (with `quickPaste` absent or empty) to
  `copyItem: [Ctrl+C]`, `quickPaste: [Enter]`; customized copy or quickPaste
  bindings stay untouched.
- Type-to-search is the final `resolveKeyAction` fallback (`focus-search-type`):
  a printable single character typed outside every editable surface focuses the
  search box and appends the character. Because it sits after all bound chords
  a custom single-letter binding still wins; active Ctrl/Alt/⌘ modifiers,
  multi-char keys, Space, and modal surfaces (`hasEditing`, `hasFullscreen`,
  `hasTagDialog`, `hasContextMenu`, `detailOverlayOpen`) opt out. The route
  updates `query`, opens suggestions, focuses the input and moves the caret to
  the end.
- A dedicated binding whose chord has no Ctrl/Alt/⌘ modifier must not hijack
  typing: the `toggleFloatBindings` check applies the same
  `(!editableTarget || ctrlKey || metaKey || altKey)` guard as focus-search, so
  the shipped Alt+V still works from a field while a custom bare key only fires
  outside editables.
- Filter cycling defaults to `Alt+ArrowRight` / `Alt+ArrowLeft`; `Tab` and
  `Shift+Tab` stay unbound so WebView focus navigation and modal focus traps
  keep working outside editable fields.

## Verification

- `cargo test --lib keyboard` — config/parse/matcher/registry rules and
  `keyboard::registration` rollback/fallback/status contracts.
- `cargo test --lib platform::windows::hotkey::tests` — id ranges, routing
  (`Forward` for new actions), conversion, double-tap tracker, quick-paste
  target, and refused-chord reporting.
- `npx vitest run src/lib/services/hotkey-notice.test.ts
src/lib/components/common/HotkeyNotice.test.ts
src/routes/main-hotkey-notice.test.ts` — failure payload parsing, notice
  rendering, rollback/open-settings/dismiss flows.
- `npx vitest run src/lib/keyboard-registry.test.ts
src/lib/utils/keyboard/shortcut-bindings.test.ts
src/lib/utils/keyboard/keyboard-actions.test.ts` — registry/defaults parity,
  binding resolution, decision table.
- During remediation use only the related UT groups above; follow the maintenance
  workflow for per-commit formatting and one final full verification after all fixes.

## Change checklist

- Keep `keyboard-defaults.json` the single default source; never hardcode a
  default binding elsewhere.
- Update both registries, i18n, settings-search hints, and the tests above
  together with the dispatch branch.
- Update this reference when layers, the add-shortcut flow, id routing,
  event names, or availability constraints change.

### Batch paste target lease

`commands/config/paste_batch.rs` owns one process-local opaque UUID lease. `begin_paste_batch` consumes the remembered target once, rejects a concurrent live batch and returns null without a valid external target. `validate_paste_batch({token})` guards staging; `paste_to_previous_application({batchToken?})` reuses that lease, while omitted tokens retain single-item take-once behavior and reject overlap with an active batch. `end_paste_batch({token})` releases only the matching lease. No config/schema change is needed. Idle leases expire after 30 seconds and every lease has a five-minute absolute limit.

The first item accepts this process's foreground or the captured target; later items require the same target identity/focus. Windows targets must be live external windows: `is_external_paste_target` rejects zero handles, zero PIDs, and our own process before a single-item paste or batch lease is used. The Windows paste path hands activation to the target before hiding the main window, because Windows only lets the current foreground process transfer it; a hidden panel cannot focus the target for the next item. `focus_quick_paste_target` is the single verification authority: it validates HWND/PID, attaches the calling thread to the current foreground thread when needed to call `SetForegroundWindow`, checks its result, and polls until the target is actually foreground. If the target is already foreground it returns early, so re-activation from a background process cannot turn into a false failure. One item is in flight at a time; queued native work rechecks cancellation/focus, and Windows checks foreground/PID again after modifier release before SendInput. Failures invalidate the native lease and are logged through the leveled release logger. `target_is_elevated(target)` compares the target process's `TokenElevation` with this process on the failure path only; a SendInput failure with `ERROR_ACCESS_DENIED` (5) or a focus failure against an elevated target is reported as an elevated-target/UIPI reason. `paste_to_previous_application` returns a tagged `PasteDeliveryError { kind, message }` (`elevated-target`, `focus-lost`, `modifier-held`, `accessibility-permission`, `unsupported`, or `failed`); the frontend maps the kind to localized info-toast keys and never displays the raw message or target application name. The bulk controller snapshots selection, stops after the first failure, keeps failed/unprocessed/newly selected rows, and releases its lease in finally. Existing paste cleaning/format writers remain shared through PasteItemHooks.batchToken. Real bridge tests cover a consumed target across three items, loss of focus before staging and no-target refusal. Native delivery timing and non-Windows focus behavior remain unverified until matching runtime/CI evidence; a returned SendInput success alone is not application-content confirmation.
