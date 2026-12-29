# Native desktop verification

`TODO.md` lists the native checks that CI cannot prove (F02/F06, E01 and
V01). F07's desktop evidence is recorded in Item 6, E01's encrypted-backup
evidence in Item 7, and F08 was dropped by the 2026-11-17 decision. Every
referenced item is a **runtime or visual evidence gap**, not a missing feature:
the underlying capture, write, broadcast and shutdown paths exist and are
covered by unit/contract tests, but the real OS clipboard, real second window
and real window compositor are outside the scope of `npm run verify`.

This document is the reproducible procedure. Record the observed result next to
the matching checkbox in `TODO.md`; leave the box unchecked until it is actually
observed.

## Ground rules

- Use a disposable application directory. `resolve_project_directory()` uses the
  executable's directory when it is writable, so copying
  `src-tauri/target/debug/clipboard-desktop.exe` into a fresh temp directory
  isolates the database, logs, managed storage and single-instance lock. A
  window opened next to the packaged install shares the real profile instead.
- Native clipboard checks overwrite the OS clipboard. Save `Get-Clipboard` into
  a temp **file** (a shell variable does not survive across tool invocations),
  then restore from that file. Only CF_UNICODETEXT can be restored losslessly;
  other formats are gone for the session.
- Write config JSON without a BOM. `Set-Content -Encoding utf8` writes a BOM on
  Windows PowerShell and the loader then rejects the file as corrupt; use
  `[System.IO.File]::WriteAllText($path, $json)`.
- The GUI subsystem build has no console. Capture output with
  `Start-Process -RedirectStandardOutput/-RedirectStandardError`.
- A running packaged or dev instance owns the OS clipboard and the single-instance
  lock of its own directory. Close it, or accept that the isolated copy cannot
  observe clipboard changes it did not make.

## Item 1 — HTML, files and remote media round-trip

Text round-trip is already recorded (Windows, 2026-10-15). The remaining three
representations:

`scripts/native-clipboard-verify.ps1` automates the capture and copy-back halves
of the HTML and file cases against a real clipboard with an isolated profile. It
writes `HTML Format`, checks the stored `html_content`, writes CF_HDROP, checks
the `file` record plus managed copy, then runs the CLI `copy` and checks the
clipboard formats. The isolated database lives at
`storage\database\clipboard.sqlite3`, not `history.sqlite` in the executable
directory. The parts it cannot script — WebView "format paste", Explorer paste,
and remote media — stay manual below.

### HTML

Capture side: a producer writes CF_HTML (`"HTML Format"`) to the clipboard. The
isolated app must store the fragment in `html_content` unchanged. Read path:
`src-tauri/src/platform/windows/html.rs`. Write path for a formatted paste:
`writeClipboardHtml` in `src/lib/services/clipboard.ts` invokes the registered
`write_clipboard_html` command, which on Windows writes CF_HTML,
`CF_UNICODETEXT`, optional `Rich Text Format`, and the native self-trigger
marker (`platform/windows/html.rs` / `write.rs`). macOS/Linux adapters report
the native writer as unsupported and the frontend falls back to
`navigator.clipboard.write`; the CLI still does not expose a formatted write.

1. Set a CF_HTML payload containing a unique fragment (`<b>marker-<guid></b>`).
2. Wait for the capture worker, then read the record:
   `select html_content from clipboard_items where html_content is not null`
   via `python -c "import sqlite3, ..."` against the isolated `clipboard.sqlite3`.
3. Assert the stored fragment equals the marker.
4. In the GUI, use the card's **format paste** action (not the plain copy) and
   paste into a rich-text target (WordPad/Word); the bold marker must survive.
   A plain copy intentionally writes text only; that is the designed behaviour,
   not a regression.

### Files

Capture side: CF_HDROP of a real temp file must produce a `file` record whose
managed copy exists. Write side: `write_clipboard_files_with_self_trigger`
rebuilds CF_HDROP so Explorer paste copies the source file.

1. Create `C:\...\marker-<guid>.txt`, put it on the clipboard as CF_HDROP.
2. Assert a `file` record appears and its `resource_path` file exists under the
   isolated managed storage.
3. `clipboard-desktop.exe copy --query <id>` then inspect the clipboard formats
   (CF_HDROP must be present). Paste in Explorer and confirm the file content
   matches.

### Remote media

A record synced from another device has a remote resource and no local file.
`materialize_clipboard_item` (`src-tauri/src/commands/sync/mod.rs`) downloads it
on copy/preview.

1. Point a second device at the same S3 bucket, sync a file/image, then delete
   the local managed copy on the first device.
2. Copy the item; assert the download runs and the local bytes match the
   original (SHA-256).

## Item 2 — Two windows: settings and item state

Settings: `set_general_settings` merges a patch against the **current** config
under the config lock before writing, and broadcasts `general-settings-changed`
(`src-tauri/src/commands/config/settings.rs`); the frontend re-applies it
(`src/lib/services/settings.ts`). Two windows therefore converge, and unrelated
fields edited concurrently do not clobber each other.

Item state: 11 item commands carry `AppHandle` and broadcast
`clipboard-items-changed`, folded by `src/lib/utils/store/item-changes.ts`.

1. Open the main window and the float window side by side on the same isolated
   profile.
2. Change a general setting in one; assert the other reflects it without a manual
   reload.
3. Change a different general field in the second window before the first
   broadcast arrives; assert both edits survive.
4. Favorite/copy/delete in one window; assert the other's row updates live.
   Screenshot each step into the run directory.

Partial evidence (2026-12-28): the UI Automation tree of the isolated debug
main window exposed named roles for the search edit, tabs, list items and
per-item action buttons, and the settings window exposed named category/tab
buttons and the confirmation dialog; the theme/width matrix is recorded in
Item 4. Two real windows, live cross-window updates, focus handoff and full
keyboard traversal remain unverified because the running installed app owns
the global shortcuts and the OS clipboard is shared with it.

Evidence (2026-12-29, Windows 11 Pro): embedded debug build from clean `core`
@ `8cd22aa6`; isolated temp profile with `WEBVIEW2_USER_DATA_FOLDER` and
`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9340`; unique
isolated global bindings `Ctrl+Alt+Shift+F9` (`toggleWindow`) and
`Ctrl+Alt+Shift+F10` (`toggleFloatPanel`) so the installed app's `Alt+C`/`Alt+V`
stay untouched. The installed packaged instance was never closed or driven,
the OS clipboard was not written, and `scripts/native-clipboard-verify.ps1`
was not used.

- Multi-window and settings: settings opened from the main toolbar; changing
  dark to light in settings updated the main window without reload and
  persisted `theme=light`; concurrent settings patches (`rememberWindowPosition`
  from settings, `pinCopiedToTop` from main) merged without clobbering each
  other. Item state synced live both ways: main `Ctrl+G` favorite/unfavorite
  updated the float row marker without reload, and float click favorite/delete
  updated/removed the main card.
- Global hotkeys and focus: OS `keybd_event` injection of `Ctrl+Alt+Shift+F9`
  hid the main window (foreground moved to the external owner) and restored it
  focused; `Ctrl+Alt+Shift+F10` opened the 320 px float panel with foreground
  equal to the Float HWND, hid it when focused, and reopened it focused after
  Escape hid it. Escape in the float returned foreground to the main HWND.
  Opening settings from foreground main focused the Settings HWND while main
  and float stayed visible; closing settings returned foreground to main.
- Keyboard traversal (CDP key events): main Tab order visits search, active
  toolbar tab, Apps, Time, Saved searches, Pin, Settings and each card's
  action buttons, then cycles; detail dialog traps Tab across nine controls;
  Escape closes the detail find bar first, then the detail, returning focus to
  the selected card; `Ctrl+K` focuses search, typing `beta` filters to one
  record and Escape clears; blur plus printable `a` triggers type-to-search;
  `Alt+ArrowRight`/`Alt+ArrowLeft` and `Alt+1`/`Alt+6` switch filters;
  ArrowUp/Down move selection; Space opens detail; `Ctrl+F` opens and focuses
  detail find (`alpha` -> 1/1); `Ctrl+A` selects all, Backspace clears, and
  Escape clears bulk selection without hiding the window; Enter opens Apps and
  Time dropdowns, Tab reaches the source-app search input, and Escape closes
  the dropdown and refocuses its toggle. Float Tab order cycles its tabs,
  close button and three rows.
- Screen reader tree: CDP `Accessibility.getFullAXTree` on main returned 169
  nodes (126 non-ignored) with named `RootWebArea`, `main`, `status`,
  `sectionheader`, `tablist` (six tabs), `textbox`, `listbox` (three options),
  and 21 named buttons; float returned named `tablist`, tabs, close button and
  row buttons; settings returned named dialog, searchbox, category buttons,
  Close settings button and switches.
- Observations recorded without code changes: toolbar and float tablists set
  inactive tabs to `tabindex=-1` and do not implement Arrow/Home/End navigation
  (filter switching remains keyboard-accessible via `Alt+1..6`); choosing
  delete for a favorite item from the float panel shows the generic delete
  failure toast, matching the backend's intentional favorite protection and
  the main window's hidden Delete button.
- Remaining unverified on this host: four-format OS clipboard fidelity,
  large-file copy timing, install/upgrade, and symlink/path-traversal native
  checks (see their owning TODO items); macOS/Linux platform paths stay
  unverified for lack of a matching device/session.

## Item 3 — Exit during tags, restore and a slow S3 transfer

`RunEvent::ExitRequested` calls `stop_runtime_services`
(`src-tauri/src/shutdown.rs`), which cancels the sync token, then
`BackgroundOperations::shutdown` cancels and waits up to 30 s for in-flight tag/
backup operations before stopping every worker.

1. Tag apply: start `apply_auto_tag_history` on a large history, exit the app
   mid-run, relaunch, and assert the row count/tags are consistent (no partial
   transaction, no duplicate).
2. Restore: start a backup restore, exit mid-run, relaunch, and assert the
   import either fully committed or rolled back, with the quarantine snapshot
   still present.
3. Slow S3: run `scripts/sync-s3-test.ps1` for the transport contract, then use a
   throttled endpoint so a snapshot/segment PUT is in flight, exit the app, and
   assert the published head did not advance and pending work survives a
   restart-then-retry convergence.

   Evidence (2026-12-28): on Windows 11 Pro with an embedded debug build
   (`npx tauri build --debug --no-bundle`), isolated profile, local rustfs 1.0.1 and
   `scripts/sync-wan-proxy.mjs --throttle-kbps 64 --delay-ms 5 --status-file`, 600 synthetic
   items were synced. Closing the main window while a snapshot PUT had forwarded 130,338 of
   416,397 bytes exited in 153 ms (idle baseline 159 ms). The remote prefix contained only
   `namespace.json` (no head or snapshot), and local data kept 600 items with no head cache.
   Relaunch against a healthy proxy retried in 1,490 ms; a second isolated device converged
   600 items in 1,788 ms. Steps 1 and 2 (tag apply and restore exit) remain unverified.

## Item 4 — Theme and width visual matrix

Capture the **real** window, not browser fixtures. Structural/type checks do not
prove appearance.

`scripts/theme-screenshot-matrix.ps1` drives this: it launches an isolated copy
per scenario, seeds `themeColors` (not just the `theme` selector — the applied
palette comes from `themeColors`), seeds rows straight into the isolated SQLite
database, and captures with `scripts/capture-window.ps1` (Win32 + GDI+
`PrintWindow(PW_RENDERFULLCONTENT)`, with a screen-rectangle fallback when the
bitmap comes back flat).

### Width contract

The main window enforces a **730 px minimum** (`tauri.conf.json` `minWidth`, the
backend `MAIN_WINDOW_MIN_WIDTH`, and `geometry.rs`). A native main window
therefore cannot reach 520 px. The 520 px responsive breakpoint lives in
`DetailPanel.svelte` (`width: min(520px, 100vw)`, `@media (max-width: 520px)`)
and in the browser fixtures — not in a resizable native main window. Forcing the
window below its minimum clips the layout (`+page.svelte` `.app-shell {
min-width: 710px }` keeps the shell wide), which is out of contract, not a
regression.

The real narrow native surface is the 320 px float panel
(`commands/float.rs`, `FLOAT_WIDTH = 320`). Capture that for the narrow theme
rows.

### Procedure

1. Capture `dark`, `light` and a `custom` palette at the normal size and at the
   enforced 730 px minimum.
2. Capture the 320 px float panel per theme.
3. Include the text-transparency toggle combined with `acrylic`/`mica` on the
   main window.
4. Assert readability: no clipped controls, no overlapping text, and legible
   foreground over the translucent layer.

`PrintWindow` renders the window's own content, not the desktop behind it, so it
cannot prove the _translucency_ itself. Judge that from an on-screen capture of
the window over a controlled backdrop. A washed-out `light` + `mica` +
text-transparency-at-85% frame was observed but is not yet attributed between
real appearance and the capture method.

Evidence (2026-12-28): `scripts/theme-screenshot-matrix.ps1` ran against the
embedded debug build with isolated profiles (capture paused) for all nine
scenarios. `dark`, `light` and `custom` at 746 px and the enforced 730 px
minimum rendered readable text and a complete tab/search/action row with no
clipped controls; long content ellipsized as designed. The forced 520 px
below-minimum capture clipped the right-side action row, matching the
out-of-contract note above. `acrylic`/`mica` with text transparency remained
readable in the captured content, but translucency itself still needs an
on-screen capture. Screenshots are in the local git-ignored
`.tools/theme-matrix-2026-12-28/`. The seed's Unicode sample is written with
Python `\u` escapes (commit `94612964`) so Windows PowerShell 5.1 does not
mojibake it before seeding.

## Item 5 — Batch paste platform support and degradation (F02)

Windows delivery is natively verified (2026-11-11, see the F02 record in
`TODO.md`): three items delivered in list order into Notepad, UIA-verified
content and order, lease rejection/focus-loss/end-of-batch behaviours exercised
with the real commands. The remaining platform surface is recorded here as
supported-with-conditions; none of it can be exercised on a Windows machine or
a headless CI runner, so these stay unverified rather than passing:

- macOS (`platform/quick_paste.rs` mac backend): activates the target via
  NSWorkspace `activateWithOptions:`, waits for focus, waits for held modifiers
  to release, then posts CGEvent Cmd-V. Requires Accessibility permission and
  returns an explicit error without it.
- Linux X11 (`quick_paste.rs` x11 backend): re-checks `_NET_WM_PID` ownership,
  reactivates via `_NET_ACTIVE_WINDOW`, waits for a clear keymap, then fakes
  Ctrl+V through XTEST.
- Linux Wayland (`linux/wayland/paste.rs`): only Sway (`swaymsg` + `wtype`) and
  Hyprland (`hyprctl` + `wtype`) are supported; other compositors return an
  explicit unsupported error instead of degrading silently.
- The batch lease itself (`begin_paste_batch`/`validate_paste_batch`/
  `end_paste_batch`) is platform-independent and covered by the Windows native
  record plus the frontend/Rust suites.

## Item 6 — Markdown remote images (F07)

Verified 2026-11-11 on Windows with the v1.8.5 release build in an isolated
profile, real CSP, both `zh-CN` and `en` locales:

1. Seed two markdown rows directly into the isolated database (capture paused;
   the OS clipboard is never touched): one referencing remote images
   (`https://example.com/pixel.png`, an `http://127.0.0.1:<port>/probe.png`
   recorder, a forged `https://asset.localhost.evil/a.png`, and a `data:` URI),
   one referencing a real PNG inside the isolated `storage` root via
   `http://asset.localhost/<percent-encoded path>`.
2. Run an HTTP request recorder on `127.0.0.1:<port>`. Result: **zero requests
   arrived during either session** — network-level proof that no background or
   preview fetch is issued for blocked images.
3. Drive the real window with UI Automation: open each card's detail panel via
   the eye button, read the accessibility tree, capture the window with
   `scripts/capture-window.ps1`. Observed: every remote/forged/`data:` image
   renders as the localized placeholder text
   （「为保护隐私，未加载远程图片： …」/ "Remote image blocked for privacy: …"）
   with no `<img>` element; the local asset-protocol image renders as a real
   loaded image (visible pixels in the preview, alt text present as its
   accessible name).
4. Evidence (per-row screenshots, UIA dumps, recorder output) lives in the
   local git-ignored `code-auditor/result/` directory; this document records
   the procedure and observed outcome.

## Item 7 — Encrypted portable backup (E01)

Verified 2026-12-28 on Windows 11 Pro with
`npx tauri build --debug --no-bundle` (embedded `frontendDist`) and two
isolated profiles. The BackupPanel defaults to Encrypted (`.clipbackup`) and
retains an explicit Legacy ZIP (unencrypted) option; format dispatch uses the
file magic, not the extension. The encrypted path was exercised end to end
with synthetic `text`, `image` and `file` records:

1. Source profile: open Settings → Storage → Maintenance → Portable resource
   backup, enter a synthetic passphrase twice and create the backup through
   the native Save dialog. Result: a 1,888-byte file with the `CLIPENC2`
   magic. An ASCII scan of the ciphertext found no passphrase, no synthetic
   record text, no file secret and no PNG payload text.
2. Preview in the source profile: the wrong passphrase produced the localized
   "Wrong passphrase or damaged backup" error, cleared the restore field and
   left no Restore button. The correct passphrase showed
   `3 records (3 already present), 2 resources, 111 B. All checksums passed.`
   Editing the restore passphrase cleared the preview and Restore button.
3. Fresh empty profile: preview showed
   `3 records (0 already present), 2 resources, 111 B. All checksums passed.`
   During validation and restore, the only scratch directory was
   `%TEMP%\clipboard-backup-<uuid>`, containing `.clipboard-backup-scratch`
   (28 bytes) and `backup.cipher` (1,888 bytes); neither contained the
   passphrase or synthetic secrets. Zero scratch directories remained after
   each operation.
4. Restore: `Import complete: 3 imported, 0 skipped`; the main window reported
   `Records: 3`. The isolated SQLite database held the three rows: text
   content matched exactly, image bytes equaled the source PNG, file bytes
   matched the synthetic secret, and the file record's
   `metadata_json`/`text_content` paths pointed to the new
   `storage\image\backup-<uuid>-1.png` and `storage\files\backup-<uuid>-2.bin`
   copies. No `.clipboard-restore-*.tmp` or `.clipboard-export-*.tmp`
   remained, and neither profile's `clipboard.log` contained the passphrase or
   synthetic secrets.
5. UI check: screenshots of the validated preview and post-restore panel at
   the settings window size (`776x649`, dark theme) showed no clipped controls;
   the create passphrase fields were cleared after the operations.

Legacy unencrypted ZIP retention is covered by the Rust backup tests and the
BackupPanel jsdom/lifecycle tests; it was not re-created natively in this run.
macOS/Linux remain unverified until run on a matching platform. Evidence
copies (screenshots, the synthetic `CLIPENC2` archive, the database assertion
script and a summary) were kept in the local git-ignored
`.tools/encnative-evidence/` directory.

## Item 8 — Derived data after permanent deletion (V01)

Verified 2026-12-28 on Windows 11 Pro with the embedded debug build and an
isolated profile (`language=en`, capture paused). The seeded fixture contained
an active image with a managed resource and a preview under
`storage\image\previews`, a recycled image, an OCR result row for the active
image, and a kept text record.

1. Open Settings → Storage → Limits & Cleanup and choose Delete Permanently
   for the Image kind, then confirm Delete. The image row showed `0 items · 0 B`,
   the main status bar showed `Records: 1`, and `clipboard_items` kept only
   `seed-text-keep`.
2. The OCR row was removed by the foreign-key cascade (`ocr_results` empty),
   `search_outbox` drained to 0, the `search-index` manifest reported `ready`,
   and both the image resource file and its preview file were removed from
   `storage\image` and `storage\image\previews` (only ownership metadata
   remained).
3. Main-window search for `derived` and `SYNTHETIC-OCR-DERIVED-TOKEN` returned
   `Search index returned 0 results`; searching `keep` returned the kept text
   record with `Search index returned 1 results`.

The screenshot and assertion output are in the local git-ignored
`.tools/derived-evidence/` directory.
