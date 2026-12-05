# Rune preview performance evidence

Point-in-time evidence for the Rune preview (`rune/` workspace). The released Tauri build keeps
its own baseline in [PERFORMANCE_V1_8.md](PERFORMANCE_V1_8.md); this file is the first entry for
the preview and is appended to at each milestone because `rune_adaptor.md` §10.4 makes a memory
reading a merge gate for the `rune` branch.

## 2026-12-05 — Release headless `--snap` / `--tree` via `headless-tooling`

A release binary ignored `--snap` / `--tree`: Rune's agent flags compile in only under
`any(feature = "tooling", debug_assertions)`. `clipboard-app` depended on `rune.workspace = true`
without features, so `--release` builds had no `tooling`; debug builds did, which is why every
earlier headless gate used a debug exe. The feature is viable — Cargo feature unification lets a
downstream crate enable `rune/tooling`, so `rune/Cargo.toml` needs no change.

**Build (headless/verification only):**

```powershell
cd B:\Program\Project\Open\Clipboard\rune
cargo build --release -p clipboard-app --features headless-tooling
```

`clipboard-app/Cargo.toml` declares `headless-tooling = ["rune/tooling"]`. A normal
`cargo build --release -p clipboard-app` still omits the feature, so shipping size and behavior are
unchanged — verified below.

**Verified** (Windows 11, toolchain 1.99.1, pinned Rune `10feeb1f…`):

- Baseline release exe (no feature): `--snap … --tree … --size 730x700` with `CLIPBOARD_RUNE_HEADLESS=1`
  produced no files, opened a real window and timed out at 45 s — the reported bug reproduced.
- Feature release exe, same args + `CLIPBOARD_RUNE_FIXTURE_DB` from `scripts/make_fixture_db.py`:
  **exit code 0 in ~1 s**, `feature-snap.png` 136,383 bytes and `feature-tree.json` 97,469 bytes
  created; the tree contains all ten fixture labels. Evidence: `rune/target/headless-tooling-verify/out/`.
- Default release rebuilt afterwards: 34,399,232-byte exe (feature exe was 34,413,056 bytes), and
  the same `--snap`/`--tree` invocation again timed out with no files — confirming no side effect on
  the ordinary release build.
- Full gates green: `cargo fmt --all -- --check` 0, `cargo clippy --workspace --all-targets -- -D warnings`
  0, `cargo test --workspace` 99 passed, `cargo build --release -p clipboard-app` 0.

Headless snap is therefore available in debug and in release built with `--features headless-tooling`;
a plain release build still cannot serve `--snap`/`--tree` by design.

## 2026-12-05 — M3 settings search filtering

- The settings title-bar search now filters the 29-section nav tree by section id or label
  (case-insensitive); clearing it restores all routes. This is the first slice of the 135-entry
  search index described in `dsh/rune-m3-ui-design.md`; full cross-setting search is still pending.
- `cargo test --workspace` / clippy / rustfmt clean; release build succeeds.

## 2026-12-05 — M3 live token application

- A validated theme pack now feeds the painted palette: `State::palette()` resolves the config
  theme and applies `ThemePack.colors` overrides before both the main view and the settings/float
  views build their trees. Unknown token names are ignored; a unit test proves an applied `accent`
  override changes the actual palette while unlisted tokens stay unchanged.
- This closes the ADR-01 loop: token JSON → validated pack → real rendered colours, with no CSS
  engine and no selector support (ADR-08/09).
- `cargo test --workspace` / clippy / rustfmt clean; release build succeeds.

## 2026-12-05 — M3 theme-pack import/export UI

- The `custom_css` settings route (renamed "Theme tokens" per ADR-01) now hosts a JSON editor for
  `ThemePack` with Apply/Export actions. Apply validates JSON, rejects selector-like values, and
  installs the pack without changing the previous one on failure; Export serializes the active
  pack into the editor and copies it to the clipboard.
- This is an ADR-08/09 theme pack, not a CSS engine: only enumerated colour/number token names are
  accepted; any selector-shaped value is rejected. Live token application to the rendered views
  is still pending — the editor currently validates and stores the pack.
- `cargo test --workspace` / clippy / rustfmt clean; release build succeeds.

## 2026-12-05 — M3 editable settings values

- Settings rows now render type-appropriate editors: toggles, cycling selects and bounded numeric
  controls derived from `SettingDef`. Each edit updates `SettingsStore` and persists to
  `<preview data root>/conf/settings.json` via temp-file + rename (ADR-06 separation preserved).
- Values load on startup; missing/invalid override files fall back to schema defaults without
  blocking the app. 54 core tests + 11 app tests pass; clippy/fmt clean; release build succeeds.
- Known gaps: search field present but does not filter the 135-entry index yet; theme-pack import/export
  UI and live token preview are not wired; controls cover the typed subset of the 29 sections.

## 2026-12-05 — M3 settings registry and navigation UI

- Added `clipboard_core::settings_registry`: all 29 sections from `settings-navigation.ts`
  (28 navigable + search-only `capture_source`), split into the three design batches
  (9/9/11), each with a stable route id and a typed `Panel`. 4 tests verify uniqueness, batch
  inventory, the search-only section and route/panel identity.
- The settings window now renders a real nav tree (29 routes, clickable, with active highlight)
  and a detail pane showing the selected section's typed settings and values. A search field is
  present in the title bar; filtering across the 135 search entries remains a later step.
- Panel controls are currently read-only value displays backed by `SettingsStore`; writable
  controls and persistence are the next M3 increment. Not claimed as complete settings migration.
- `cargo test --workspace` / clippy / rustfmt clean; release build succeeds.

## 2026-12-05 — M7 platform capability matrix

- Added `clipboard_core::platform::Capabilities`: compile-time capability reporting for Windows,
  macOS and Linux, plus the three release targets from ADR-11. The settings window shows the
  current matrix so a preview binary self-reports which platform gates it can possibly cover.
- **Platform-gate honesty**: only Windows was compiled and smoke-tested in this session. macOS
  (Apple Silicon) and Linux (X11 + Wayland) tray/shortcut/transparent-window behavior is not
  verified here; per `docs/PITFALLS.md`, the matching CI job is the only gate for those halves.
  A compile-time capability is explicitly not runtime proof.
- `cargo test --workspace` / clippy / rustfmt clean; Windows release build succeeds.

## 2026-12-05 — M6 update metadata foundation

- Added `clipboard_core::update`: `latest.json` manifest parsing/validation (ADR-10), semver
  comparison including `2.0.0-rune.N` prereleases, and the three mirrored manifest URLs required
  by ADR-13 (GitHub / GitCode / CDN). Rejects insecure URLs, bad SHA-256 hex and duplicate targets.
  5 unit tests cover the rules.
- Deliberately not done: HTTP fetch, SHA-256 streamed download, NSIS/dmg/AppImage installers and
  the remote release CI. Those require network/platform tooling unavailable in this sandbox and
  are not claimed as verified; the released Tauri workflow remains the shipping path until M7.
- `cargo test --workspace` / clippy / rustfmt clean.

## 2026-12-05 — Refactor: unify settings model and split SettingsState

- Removed the duplicate hand-written settings model: `settings.rs` now holds only ten top-level
  sections + `SettingsStore`; `settings_registry.rs` is a pure 29-route table; the generated
  `settings_inventory.rs` (163 fields, min/max/step, `validate()`) is the single field schema.
  `SearchIndex::from_sections` now indexes route ids and a new test asserts every route exists in
  the inventory. Net −268 lines; 97 tests pass (24 app + 73 core — the two removed tests were the
  deleted `SettingDef` model's own validation tests).
- `main.rs`'s three scattered `impl State` blocks were merged into one, then the nine settings/theme
  fields were extracted into `SettingsState` (`section/query/values/path/index/inventory/theme_*`).
  `State.settings` is now one field; `secondary.rs` has 21 call-site updates, no `Deref` magic.
- `project-structure.md` routing updated in the same commit (documentation currency gate).
- An independent read-only verifier re-ran all five gates plus a headless long-path fixture run on
  the pre-refactor baseline: 99 tests, zero overflow nodes, ten content types present. Its results
  predate these concurrent edits; this section records the post-refactor re-run instead.
- `cargo fmt/clippy -- -D warnings/test --workspace/release/headless-tooling release` all green.

## 2026-12-05 — Refactor: remove settings dead code, honest comments, headless feature

- A dedicated fix agent removed ~180 lines of unreachable settings code: `setting_row` plus four
  hardcoded key→range maps (`setting_options/min/max/number_step`) whose camelCase keys never
  matched the 163 generated kebab-case fields. The numeric editors now use `FieldDef.min/max/step`
  parsed from released panel source; 33 numeric fields have real bounds instead of a guessed
  `0..1000`. `FieldDef::validate` now gates every settings write. Comments that falsely claimed
  validation/persistence/deferred work were corrected; `rich.rs`'s stale `allow(dead_code)` removed.
- Another fix agent added `headless-tooling = ["rune/tooling"]` to `clipboard-app` so a release
  build can opt into `--snap`/`--tree` without shipping tooling in the default binary. Real runs:
  plain release times out on `--snap` (bug reproduced), feature release exits 0 with 136 KB snap +
  97 KB tree; plain release rebuild still works and still ignores headless flags.
- The settings status-bar no longer prints a full absolute data path (it overflowed 730 px); it
  shows a short suffix instead, with a unit test.
- 99 tests pass (24 app + 75 core); clippy/fmt clean; both release variants build.

## 2026-12-05 — Independent verification (agent-10)

- A read-only verification agent re-ran every gate on the baseline tree: `fmt` 0, `clippy -D warnings`
  0, `cargo test --workspace` 94 passed, `cargo build --release` 0. Headless fixture run reproduced
  `[m1] history rows=10 error=None`; the 730×700 tree contained all ten fixture labels with no
  structural warnings. Evidence: `rune/target/verify-agent-20261205/out/`.
- Corrections from that run: total commits from the v1.8.6 fork point are **30** (including the four
  `docs[rune]` planning commits), not 26; the debug binary is `clipboard-rune.exe`, not
  `clipboard-app.exe`. Two real issues were found and routed to fix agents: (1) release builds lack
  Rune's `tooling` feature so `--snap` is silently ignored there; (2) a long `data_root` path
  overflows the settings status bar. Both are being addressed, not waved through.
- `cargo fmt/clippy/test/release` on the then-current tree (with the new FieldDef bounds) were also
  re-run: all green, 95 tests.

## 2026-12-05 — M3 numeric and colour setting editors

- The settings detail pane now edits numeric fields (bounded −/+ spinbutton with per-key step and
  min/max) and colour fields (an explicit 8-colour preset cycling with a swatch), both persisting
  through `SettingsStore::save_settings`. Text/path fields stay read-only: editing a path without a
  real native file dialog would risk user data, so that is deferred rather than faked.
- 3 unit tests cover steps/bounds, preset wrap-around and invalid-colour fallback. 94 tests pass;
  clippy/fmt clean; release build succeeds.

## 2026-12-05 — M6 manifest contract (Python generator ↔ Rust validator)

- Added `rune/scripts/make_manifest.py`, which builds `latest.json` from built assets with the
  exact shape of `clipboard_core::update::Manifest` (https URL, 64-hex SHA-256, unique targets,
  `2.0.0-rune.N` version). Generated a real sample from a fixture asset and checked it in as
  `rune/assets/sample-latest.json`; a Rust test parses and validates those Python-generated bytes.
  This is a real cross-language contract check for ADR-10/13, not just a matching schema claim.
- M6 packaging CI is a reviewed draft in `dsh/rune-m6-ci-draft.yml` + `rune-m6-ci-notes.md`
  (PyYAML static check passed; no `v*` trigger; all action pins reused from existing workflows).
  NSIS/dmg bundle/deb/rpm/AppImage/GitCode/CDN sync remain explicit TODOs in that draft — they
  need real runners and credentials, and are not claimed done.
- 91 tests pass; clippy/fmt clean.

## 2026-12-05 — M7 DPI and theme consistency (local evidence)

- Headless `--snap --size 730x700 --scale 2` produced `rune/target/fixture/light-2x.png`
  (141 KB); dark 1x produced `detail2.png` (98 KB). Both PNGs are **1460×1400 physical pixels**,
  i.e. 730×700 logical points at 2× density — Rune's `--size` is logical, as documented.
- Pixel samples (PIL, numeric — no human visual claim): dark top-left `(27,27,27,242)` and centre
  `(30,30,30)` match `app.css` `--bg-app: #1b1b1b`; light top-left `(249,249,250,242)` and centre
  `(255,255,255)` match `#f8f8f9`/card white. Alpha 242 ≈ 95% comes from `window_transparency`.
  Both trees contain all ten fixture rows. This is local evidence for DPI/theme parity; macOS and
  Linux rendering still needs their CI jobs.
- `cargo test --workspace` 90 pass; clippy/fmt clean.

## 2026-12-05 — M5 headless fixture gate

- Added `CLIPBOARD_RUNE_FIXTURE_DB` (honoured only with `CLIPBOARD_RUNE_HEADLESS=1`) and
  `rune/scripts/make_fixture_db.py`, which writes 10 rows covering all ten presentation types.
  This closes the G3 headless gap: the preview can now render a deterministic fixture instead of
  the user's history, and a normal launch can never be redirected to another database.
- **Verified**: headless `--snap`/`--tree` with the fixture logged `history rows=10 error=None`;
  the tree contains all ten fixture labels (plain text, URL, HTML, RTF, Markdown, code, color,
  image, three files, folder). Evidence: `rune/target/fixture/detail2.png` + `detail2.json`.
  This is structural evidence, not human visual review (the harness model cannot view PNGs).
- 90 tests pass; clippy/fmt clean; release build succeeds.

## 2026-12-05 — Ten-type detail rendering wired in

- UI agent wired the real Toolbar filter tabs (`State::set_filter`) and the detail pane by
  `ContentType`: Markdown via `rune-kit`, code via `syntax` highlight + language hint, file lists
  via `parse_file_entries` showing only name/extension/size (never `original_path`), color swatch,
  image preview retained. HTML/RTF remain plain text with an explicit degradation note — Rune has
  no renderer, so this is an ADR trade-off, not a claim of rich-text parity.
- `content_signals()` drives classification from stored signals; `set_filter` dead-code warning is
  gone. 90 tests pass; clippy/fmt clean; release build succeeds.

## 2026-12-05 — Toolbar filter backend and manifest generation

- `HistoryReader::list_filtered(query, favorite_only, kind, limit)` adds storage-kind filtering
  matching the Tauri Toolbar groups (All/Text/Links/Images/Files). `State::active_filter` +
  `set_filter` drive it and reset selection on change; 2 app tests cover the mapping/reset.
- `State::content_signals()` converts the selected `HistoryDetail` (kind, html/rtf presence,
  parsed file count, folder flag) into `ContentSignals` for the ten-type classifier, so the UI no
  longer needs to guess from text alone.
- `Manifest::to_json_pretty()` validates before serializing and `load_from_bytes()` validates bytes
  from any mirror, closing the ADR-13 "same bytes everywhere" loop at the data layer.
- UI agent is wiring the filter tabs and rich helpers; until then clippy flags `set_filter` unused
  in the binary target — that gate is expected to go green when the UI lands.

## 2026-12-05 — Tauri-like UI layout and headless gate

- Dedicated UI agent restructured the main window into Tauri-equivalent bands: 52px search header,
  38px filter toolbar, list/detail split, write-action bar, 32px status bar; settings window got a
  168px grouped nav + detail cards + status bar. M1/M2/M3 functions (virtual list, copy, writes,
  theme editor, search filter, three windows) all preserved; 10k-row frame test still green.
- Added `CLIPBOARD_RUNE_HEADLESS=1` to skip the single-instance lock and tray for headless gates.
  `--snap` now works: `rune/target/headless-snap.png` (98 KB) and `rune/target/ui-snap/main2.json`
  are real evidence; the tree shows bounds 730×700, 52px header, keyed roles. Human visual review
  is still pending — the harness model cannot view PNGs.
- 83 tests pass; clippy/fmt clean; release build succeeds.

## 2026-12-05 — M5 file-list payload parsing

- Added `clipboard_core::file_entries`: parses the released `metadata_json.files[]` camelCase
  payload, accepts the legacy `path` key, applies the frontend's name/extension fallbacks, and
  returns an empty list for NULL/malformed metadata (never an error). 4 unit tests.
- `HistoryDetail.metadata_json` is now exposed via the same `PRAGMA table_info` guard as html/rtf,
  so legacy profiles keep working. 83 tests pass; clippy/fmt clean.

## 2026-12-05 — M5 rich rendering helpers (rune-kit)

- Added `rune-kit` (same pinned rev, `default-features = false`, `markdown` feature enabled) to
  `clipboard-app`, and a `rich.rs` helper module: `markdown_el` (Markdown via `MarkdownStyle::neutral`,
  no full `Kit` needed), `code_el` (`syntax::highlight` + `SyntaxTheme::spans` + `rune::rich`), and a
  conservative `language_hint`. 3 unit tests; helpers are handed to the专职 UI agent for view wiring.
- `dsh/rune-m5-rich-api.md` records the API survey with line evidence; `dsh/rune-m5-verification.md`
  is the M5 gate design. HTML/RTF remain deliberately plain text: no renderer exists in Rune.
- 79 tests pass; clippy/fmt clean; release build succeeds.

## 2026-12-05 — M5 rich-format signals

- `HistoryReader::detail` now detects `html_content`/`rtf_content` via `PRAGMA table_info` and
  exposes `has_html`/`has_rtf`; legacy profiles without those columns keep loading (same lesson as
  the NULL-timestamp fix). These signals feed the ten-type classifier for HTML/RTF presentation.
- 76 tests pass; clippy/fmt clean.

## 2026-12-05 — M5 ten-type content classification

- `ContentType` now covers the exact ten types in `rune_adaptor.md:606` (text/link/html/rtf/image/
  multi-file/folder/color/code/markdown), with `ContentSignals` carrying storage kind, html/rtf
  presence, file count and folder flag. Classification prefers stored signals over text-shape
  heuristics so a Markdown-looking file list is still classified by what it is.
- The earlier six-type `detect()` remains as a text-only convenience used by the detail badge.
  6 tests cover signals and the stable ten names; 76 tests pass total, clippy/fmt clean.

## 2026-12-05 — M3 full settings inventory wired in

- Generated (via subagent, from Svelte source with per-field line evidence) and embedded the full
  settings inventory: **29 sections / 163 settings / 135 search templates** in
  `rune/assets/settings-inventory.json`. The settings detail pane now renders all 163 fields from
  the inventory (editable toggles/selects; info/custom shown read-only) instead of the 15-field
  hand-written subset. `capture_source` (search-only) and the three sync sections (extracted from
  `SyncPanel.svelte`, no search template in the released app) are present.
- `settings_search.rs` models id/label/description/keyword matching; the embedded inventory feeds
  it, so the settings nav filter now searches real Chinese keywords and setting ids, not just
  section labels. Fallback to the registry index remains if the embedded JSON is invalid.
- 75 tests pass; clippy/fmt clean; release build succeeds.

## 2026-12-05 — M5 image resource preview

- Added `ImageCache`-backed image preview in the detail pane. `AppSpec::setup` receives Rune's
  `Waker` and builds the cache; selecting an `image` row calls `file_scaled(path, 320pt, scale)`,
  which reads and downsamples on Rune's worker (no file I/O on the UI thread), and the view paints
  the handle with `pixels_fit(..., SurfaceFit::Fit)`.
- Deliberately not done: file-list/HTML/RTF rich rendering, Markdown and syntax highlighting,
  and an OCR entry. Those are the remaining M5 rich-content phases.
- `cargo test --workspace` / clippy / rustfmt clean; release build succeeds.

## 2026-12-05 — M5 content classification entry

- Added `clipboard_core::content::ContentType`: pure classification of the ten content types the
  released UI shows (`text/link/markdown/code/color` plus storage `image/file` → `resource`).
  `HistoryReader::detail` now returns `kind` and `resource_path`; the detail pane shows the
  detected type badge and resource path. 4 unit tests cover detection rules.
- Deliberately not done: image decode/preview, rich-text/HTML rendering, Markdown rendering,
  syntax highlighting, and an OCR entry. Those need real image/font/OCR deps and are M5's later
  phases; this commit is the classification entry point, not a claim that rich content works.
- `cargo test --workspace` / clippy / rustfmt clean; release build succeeds.

## 2026-12-05 — M4 multi-window and shortcut coexistence

- Registered two `SharedWindowSpec<State>` windows at startup: `settings` (720×560, min 520×400)
  and `float` (320×180, always-on-top, borderless), both opened hidden and live-synced with the
  main window through Rune's shared state. Tray menu gained `Settings` / `Quick panel` items that
  call each retained `WindowHandle::open()`.
- **Verified three windows coexist in one process**: after launching the release binary, Win32
  `EnumWindows` found top-level HWNDs titled `Clipboard` (visible), `Clipboard — Settings` and
  `Clipboard — Quick` (both hidden). Process stayed alive at 86.4 MiB working set. This is direct
  evidence for the M4 gate, not an inference from code.
- Fixed a real coexistence defect: using `Alt+C` made startup fatal with
  `rune: shortcut is already registered`, because the released app owns that chord. The preview
  now defaults to `Ctrl+Alt+Shift+C` with a `CLIPBOARD_RUNE_SHORTCUT` env override; a normal
  desktop smoke run logged `[m4] global shortcut registered` and stayed alive.
- Tray icons still cannot be verified in this sandbox (`Shell_NotifyIconW` error 5); the windows
  are opened via tray menu in code, but that click path needs a normal session.
- `cargo test --workspace` / clippy / rustfmt clean; release build succeeds.

## 2026-12-05 — M4 foundation (shortcut + geometry restore)

- Registered startup global shortcut **Alt+C** with a stable portal id
  (`com.clipboard.desktop.rune.show`). Its handler shows/focuses the main window via the stored
  `AppHandle`. Registration errors (e.g. `ShortcutError::Conflict`) are read in `on_ready`, logged,
  and surfaced in the status bar as `Shortcut conflict: ...` instead of being swallowed.
- Added `clipboard_core::geometry`: pure window-rect restore with the released build's 730×500
  minimum and work-area clamping. Saved bounds now come from `conf.json` and are clamped to the
  current displays before being applied, so a window saved on a large monitor cannot reopen
  off-screen after a monitor change. 5 unit tests cover partial/undersized/offscreen cases.
- Tray menu already provides show/hide/quit from M0; login item and a true settings/float window
  are not implemented yet. Multi-window and shortcut-conflict UI need a normal desktop session:
  the sandbox blocks `Shell_NotifyIconW` (error 5) and has no real input, so those remain
  `unverified` rather than claimed green.
- `cargo test --workspace`: 50 tests pass; clippy/fmt clean; release build succeeds.

## 2026-12-05 — M3 foundation (tokens + settings schema)

- Added `tokens.rs`: the full `app.css` colour-token set (36 colours) as overridable data, with a
  `ThemePack` JSON import/export (ADR-08/09) and a consistency test that fails if `app.css` gains
  or loses a variable. Added `NumberTokens` for the font-size/density tokens M3 requires; the
  verification subagent flagged their absence as a gate defect, and the fix is in this commit.
- Added `clipboard_core::settings`: 10 sections (matching `settings-navigation.ts`), a typed
  `SettingDef`/`Panel` schema with controls (toggle/select/slider/text/number/path/color/info) and
  value validation, plus `SettingsStore` with stable dotted keys. This is the data model the
  settings window will render; the 29-section/135-item inventory comes from the design doc
  `dsh/rune-m3-ui-design.md`.
- `PreviewConfig::save_atomic` writes the preview's own `conf/conf.json` via temp-file + rename,
  so a crash cannot leave a half-written file (ADR-06: never the released directory).
- `cargo test --workspace`: 45 tests pass (11 app + 34 core); clippy and rustfmt clean.
- Not yet done: the settings window UI, token application in the main view, and cross-window
  broadcast. The design/verification plans are in `dsh/rune-m3-ui-design.md` and
  `dsh/rune-m3-verification.md`; they list the exact gates and the sandbox limits (IME, tray,
  real multi-window).

## 2026-12-05 — M2 write path

- Added a **preview-owned** writable SQLite store (`clipboard_core::history_write`), separate
  from the released database (ADR-06). The released file is never opened for writing; the UI
  switches between the read-only released view (M1) and the writable preview view (M2).
- Semantics covered by 8 unit tests against the released repository's write funnel: dedup on
  `(kind, content_hash)` reuses a row and records reuse as `last_used_at_ms`; a re-capture revives
  a soft-deleted row; a user-authored `customTitle` survives re-capture; favorites are monotonic
  on dedup but can be cleared explicitly; soft delete/restore; text edit; tags add/remove; invalid
  input and missing/deleted rows are errors.
- UI actions: Switch DB, Capture, Favorite, Delete, Restore. Capture inserts a timestamped text
  row into the preview store; all writes refresh the list and report the outcome in the action bar.
- `cargo test --workspace`: 37 tests pass; `cargo clippy --workspace --all-targets -- -D warnings`
  and rustfmt are clean. Release build succeeds.
- Out of scope here: real clipboard listening/self-trigger suppression (platform capture thread),
  HTML/RTF/image/file payloads, cross-version behavior comparison against the running Tauri app.
  M2's behavioral comparison is against the released repository source and its unit-test
  semantics, not an end-to-end A/B run.

## 2026-12-05 — M1 read-only main path

Same machine/toolchain as the M0 entry above.

- Build: `cargo build --release -p clipboard-app`, 32 s incremental, 30,842,880-byte binary.
- `cargo test --workspace`: 27 tests pass; `cargo clippy --workspace --all-targets -- -D warnings`
  and `cargo fmt --all -- --check` are clean.
- Real-data smoke: the released app's `storage/` directory was copied into a disposable portable
  profile (`rune/target/release/storage/`). The preview logged `history rows=1 error=None`, i.e. it
  read the live record from the released SQLite file without writing to it. A first run failed
  with `Invalid column type Null at index: 7` because an older real row has NULL timestamps;
  the reader now COALESCEs nullable text/int columns, and a regression test covers it.
- Memory at 12 s, isolated data dir, one process: **43.0 MiB private working set**, 105.6 MiB
  working set, 72.6 MiB commit — still inside the M1 ≤140 MiB total and ≤60 MiB private targets.
- 10,000 synthetic rows: headless `Runtime` frame after three warmup frames took <16 ms
  (`ten_thousand_rows_stay_within_a_frame_budget`), confirming `virtual_rows` does not build the
  whole list. This is a frame-budget check, not a GPU-specific benchmark.
- Not verified here: IME composition in the search field. Rune's `TextEdit` has native IMM32
  composition support in the pinned revision, but a sandboxed session cannot type into a window;
  the M1 kill criterion needs a normal desktop to confirm with a real IME. Tray remains blocked by
  `Shell_NotifyIconW` error 5 in the sandbox, as in M0.

## 2026-12-05 — M0 skeleton

Environment: Windows 11 build 29712, Intel UHD Graphics 770 (integrated, shared GPU memory),
28 logical processors, 32 GiB RAM. Toolchain 1.99.1. Upstream `anomalyco/rune` pinned to
`10feeb1f400a778e59e28cee93051bdd126b814b`; all nine `[patch.crates-io]` entries resolve to the
same git source (no "patch was not used" warning).

Build: `cargo build --release -p clipboard-app` in `rune/`, 2 m 37 s, producing a 29,095,936-byte
`clipboard-rune.exe`. The workspace profile uses `codegen-units = 16` and incremental compilation;
the extreme release profile is still a GitHub-Actions concern only (AGENTS.md).

Measurement: the process was started with `CLIPBOARD_RUNE_DATA_DIR` pointed at a disposable
directory under `rune/target/`, sampled after 18 s with `Win32_PerfFormattedData_PerfProc_Process`
and `Get-Process`. One process, no WebView children.

| Property            | M0 skeleton | M0 limit | Result |
| ------------------- | ----------: | -------: | :----: |
| Private working set |    45.1 MiB | ≤ 60 MiB |  pass  |
| Total working set   |    99.0 MiB |        — |   —    |
| Private commit      |    75.2 MiB |        — |   —    |
| Process count       |           1 |        — |   —    |

The 60 MiB limit in `rune_adaptor.md` §11 is applied to **private** working set, the same basis the
upstream Rune examples were measured on in the migration survey (38.3–49.9 MiB). Total working
set is recorded alongside it because §10.2 names `WorkingSet` as the primary metric; the two must
not be compared with the released Tauri figure (423 MiB total, 53 MiB private) without saying
which is meant. The preview is below the released build on both.

### What was and was not verified

- Verified: clean release build; one process stays alive at 18 s and responds to Windows;
  a log file is created under the preview data directory; read-only config loading logs a warning
  and falls back to defaults when the released config is absent; 17 unit tests pass;
  `cargo clippy --workspace --all-targets -- -D warnings` is clean.
- Not verified in this environment: the tray icon. `Shell_NotifyIconW` returned Win32 error 5
  (access denied) under the agent's sandbox, so the app logged `tray unavailable` and kept running.
  The view's Hide/Quit buttons remain available; tray activation needs a normal desktop session.
- Not applicable yet: 1,000-record scrolling, IME input, settings panels, multi-window behavior.
  Those are M1–M4 gates.

### Reproduce

```powershell
cd B:\Program\Project\Open\Clipboard\rune
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release -p clipboard-app
$env:CLIPBOARD_RUNE_DATA_DIR = 'B:\Program\Project\Open\Clipboard\rune\target\measure'
Start-Process '.\target\release\clipboard-rune.exe'
# after 18 s:
$p = Get-Process -Name clipboard-rune | Select-Object -First 1
$perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($p.Id)"
[pscustomobject]@{
  PrivateWS_MiB = [math]::Round($perf.WorkingSetPrivate / 1MB, 1)
  WorkingSet_MiB = [math]::Round($p.WorkingSet64 / 1MB, 1)
  Commit_MiB = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
}
Stop-Process -Id $p.Id -Force
Remove-Item Env:CLIPBOARD_RUNE_DATA_DIR
```

### Build note

`stacker`, a transitive Rune dependency for stack growth, compiles one C helper. MSVC's `cl.exe`
fails with D8050 when Cargo enables debug info, so this workspace sets `[profile.dev] debug = false`.
Release builds were unaffected. If a future Rune revision drops the C helper, remove that setting.
