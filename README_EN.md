<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="static/logo-dark.png">
    <img src="static/logo-light.png" alt="Clipboard Desktop">
  </picture>
</h1>

<p align="center">
  <strong>High-performance · Local-first · Cross-platform clipboard manager</strong><br>
  <sub>Built with Tauri 2 · Rust · Svelte 5 · Tantivy · SQLite</sub>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-blue" alt="platform">
  <img src="https://img.shields.io/badge/license-AGPL--3.0-blue" alt="license">
  <img src="https://img.shields.io/badge/Tauri-2.x-ffc131?logo=tauri" alt="tauri">
  <img src="https://img.shields.io/badge/Svelte-5.x-ff3e00?logo=svelte" alt="svelte">
  <img src="https://img.shields.io/badge/Rust-2024%20edition-dea584?logo=rust" alt="rust">
</p>

---

> [中文文档](README.md)

## Introduction

Clipboard Desktop is a **high-performance, cross-platform, local-first** clipboard manager. It runs quietly in the background and keeps recording your clipboard history. Summon it with a global hotkey (default `Alt+C`, **Windows only**) and **full-text search (with Chinese tokenization)**, **image OCR text recognition**, favorites, editing, and quick paste are all one keystroke away.

> **Privacy commitment**: All data is stored locally by default, with no telemetry. OCR runs fully offline and needs no network. The app only uses the network when you explicitly: configure and enable S3 sync (your data goes to your own bucket), check for updates, or download OCR models. With "local-only mode" on, update checks and model downloads are blocked.

### Quick glance

```
Alt+C to open → type keywords to search → ↑↓ to navigate → Enter to paste
```

> Global hotkeys and "paste to the previous window" have native macOS/X11 backends pending acceptance; Wayland hotkeys require portal authorization and quick paste is limited to Sway/Hyprland + wtype (see [Platform support status](#platform-support-status)).

---

## Screenshots

Two English UI galleries with colorful icons and compact spacing, rendered in browser preview with fictional sample data. Click a gallery or the links below for full-size images.

<p align="center">
  <a href="static/screenshots/en/overview.png"><img src="static/screenshots/en/overview.png" width="100%" alt="English interface overview: colorful icons, compact clipboard history, icon colors, Markdown details and floating panel"></a><br>
  <sub><a href="static/screenshots/en/main.png">Main window</a> · <a href="static/screenshots/en/settings.png">Icon colors</a> · <a href="static/screenshots/en/detail.png">Content details</a> · <a href="static/screenshots/en/float.png">Floating panel</a></sub>
</p>

<p align="center">
  <a href="static/screenshots/en/workflow.png"><img src="static/screenshots/en/workflow.png" width="100%" alt="English workflow gallery: keyword search results, card spacing settings, syntax-highlighted code and floating favorites"></a><br>
  <sub><a href="static/screenshots/en/search.png">Search results</a> · <a href="static/screenshots/en/layout.png">Layout settings</a> · <a href="static/screenshots/en/code.png">Code preview</a> · <a href="static/screenshots/en/favorites.png">Favorites</a></sub>
</p>

## Features

<table>
<tr>
<td width="50%">

### 📋 Clipboard history

- **Text** / **link** / **image** / **file** content types
- Smart content detection: email, phone, color values, dates, currency, IP
- Quick actions: email, dial, open link, view date
- Rich text (HTML / RTF) capture with **paste with formatting** and **clean & paste** (strips tracking parameters and extra whitespace)
- **Source mapping**: rename web sources with custom names by domain / title-keyword rules
- Content-hash deduplication
- Self-trigger suppression to avoid capturing its own writes
- 10,000 items / 30 days retention by default (configurable)

### 🔍 Full-text search

- Tantivy full-text engine, N-gram Chinese tokenization
- Unordered multi-keyword AND matching + BM25 ranking
- Natural-language date search in English and Chinese ("yesterday", "last week", "last month" / "昨天", "上周", "上月")
- Source application name participates in search
- In-detail find (Ctrl+F)
- Search suggestions (dropdown / inline hints)
- Index query P95 < 0.1ms at 80k items ([measured](docs/SEARCH_OPTIMIZATION_REPORT.md)); the first search may need to drain a large index backlog (batch import/recovery), ~227ms per 10k backlog

### 🏷️ Tags

- Tag any item; tags participate in full-text search and list filtering
- Tag management panel: batch rename / delete / color, presets + custom colors
- Card tags: click to filter, right-click to rename / recolor; the toolbar Tags filter supports search and one-click clear

### 🔒 Privacy & security

- **Local-first**: all data in local SQLite, no telemetry
- **Pause**: one-click pause/resume of capture, timed pauses for 15/30/60 minutes, and skip-next-copy once
- **Ignore apps**: automatic detection of password managers (1Password, Bitwarden, KeePass, …)
- **Sensitive content**: configurable regex patterns
- **Clipboard auto-clear** (Windows): clears the system clipboard 1/5/15/30 minutes after each copy, off by default; history and favorites are kept
- **Clear history & recycle bin**: clear active history or empty the recycle bin from Storage limits, or empty it from the recycle-bin header; a matching system clipboard is cleared too; the list header offers select-all and selected counts, and recycled multi-selection supports bulk restore / permanent delete
- **End-to-end sync** (optional): S3 bucket + AES-256-GCM with password-derived keys, see `docs/SYNC_V1.md`

</td>
<td width="50%">

### 🖼️ Image OCR

- PP-OCR engine, runs locally with no network
- Background task queue, incremental index updates
- Model selection / download / install / hot reload
- Recognition status panel with OCR text view

### 🎨 Modern UI

- Svelte 5 reactive interface
- Virtual scrolling for smoothly rendering tens of thousands of items
- Detail panel: overlay mode and side-by-side mode
- Code preview: syntax highlighting for 17+ languages (highlight.js) with 5 selectable themes; in-place code editing with word wrap and manual language switching
- Image fullscreen viewer with zoom and drag
- Custom theme colors (20 CSS variables), dark / light presets
- System tray, transparent windows, autostart

### ⚙️ Complete settings

- Two-column settings UI with category navigation + global search
- General / Appearance / Capture / Tags / Storage / Shortcuts / OCR / Stats / About
- 5 independent font-size sliders (body / secondary / micro / card title / card preview) with pixel-level control
- Performance panel (startup time, search latency, memory)
- Custom data / storage directories, database repair, search index rebuild
- Frosted-glass window effect, version checks, trilingual UI (English, Simplified Chinese, Traditional Chinese; follows the OS language)

### 🔌 Extensibility

- **CLI**: `clipboard list / search / copy / paste / delete / export / stats`
- **Local API**: loopback-only HTTP interface with Bearer token auth
- **Import/export**: JSON / CSV / plain text, **PPaste backup import** supported
- **Shortcuts**: in-app shortcuts (cross-platform) + global hotkey and double-modifier (Shift+Shift, **Windows only**)

</td>
</tr>
</table>

---

## Tech stack

<p align="left">
  <img src="https://skillicons.dev/icons?i=tauri,rust,svelte,typescript,vite,sqlite" alt="tech stack" />
</p>

| Layer    | Technology                 | Notes                                                         |
| :------- | :------------------------- | :------------------------------------------------------------ |
| Desktop  | **Tauri 2**                | Lightweight cross-platform shell, Rust backend + web frontend |
| Backend  | **Rust** (edition 2024)    | Clipboard watch, storage, search, OCR, shortcuts              |
| Database | **SQLite** (rusqlite 0.43) | Versioned schema, repository pattern, backup/restore          |
| Search   | **Tantivy 0.27**           | Full-text, custom N-gram tokenizer (Chinese-friendly)         |
| OCR      | **oar-ocr 0.11** (PP-OCR)  | Local ONNX inference, Tesseract fallback                      |
| Frontend | **Svelte 5 + SvelteKit**   | Runes reactivity, SPA mode                                    |
| Build    | **Vite 8 + Cargo**         | Frontend HMR + incremental Rust builds                        |
| Bundle   | **Tauri Bundler**          | NSIS (Windows) / App Bundle (macOS) / Deb/AppImage (Linux)    |

---

## Getting started

### Requirements

- **Node.js** >= 20.19 (Vite 8 requirement; 22 / 24 recommended, CI uses 24)
- **Rust** 1.101.0 (pinned in root `rust-toolchain.toml`; rustup selects it automatically)
- [Tauri 2 system dependencies](https://v2.tauri.app/start/prerequisites/) for your platform

### Install

```powershell
# Windows
winget install Rustlang.Rustup
winget install OpenJS.NodeJS.LTS
```

```sh
# macOS
brew install node
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

```sh
# Linux (Ubuntu/Debian)
sudo apt install -y libwebkit2gtk-4.1-dev libappindicator3-dev \
  librsvg2-dev patchelf libssl-dev libgtk-3-dev libdbus-1-dev \
  libjavascriptcoregtk-4.1-dev libsoup-3.0-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

### Develop

```sh
npm install          # install frontend dependencies
npm run tauri dev    # run the desktop app (hot reload)
npm run dev          # or frontend only (browser preview + demo data)
```

### Production build

```sh
npm run tauri build  # installers land in src-tauri/target/release/bundle/
```

---

## Platform support status

| Feature                                | Windows                 | macOS                                                                                     | Linux X11                                                  | Linux Wayland                                                   |
| :------------------------------------- | :---------------------- | :---------------------------------------------------------------------------------------- | :--------------------------------------------------------- | :-------------------------------------------------------------- |
| Read clipboard text                    | ✅ Native Win32         | ✅ Native ObjC FFI                                                                        | ✅ Native Xlib FFI                                         | ⚠️ `wl-paste`                                                   |
| Write clipboard (self-trigger flag)    | ✅ Native Win32         | ⚠️ `pbcopy` (no flag)                                                                     | ⚠️ `xclip` (no flag)                                       | ⚠️ `wl-copy` (no flag)                                          |
| Read clipboard image                   | ✅ Native Win32         | ⚠️ `pngpaste` / `osascript`+`sips`                                                        | ⚠️ `xclip`                                                 | ⚠️ `wl-paste`                                                   |
| Read file paths                        | ✅ Native Win32         | ✅ Native `NSFilenamesPboardType`¹                                                        | ⚠️ `xclip` (uri-list)                                      | ⚠️ `wl-paste` (uri-list)                                        |
| Foreground application                 | ✅ Native Win32         | ✅ Native ObjC FFI                                                                        | ✅ Native Xlib + `/proc`                                   | ⚠️ `swaymsg`/`hyprctl`/`xdotool`                                |
| Extract app icons                      | ✅ Native Win32         | ⚠️ `plutil` + `sips`                                                                      | ⚠️ freedesktop icons                                       | ⚠️ freedesktop icons                                            |
| Global hotkey / double modifier        | ✅ Native Win32         | ⚠️ Native chords / 10ms double-tap sampling (unverified)                                  | ⚠️ Native chords / 10ms double-tap sampling (unverified)   | ⚠️ GlobalShortcuts portal; no double modifier tap               |
| Quick paste to previous window         | ✅ Native Win32         | ⚠️ Native activation + CGEvent (accessibility permission)                                 | ⚠️ Native EWMH + XTest                                     | ⚠️ Sway/Hyprland + wtype                                        |
| Window transparency / blur             | ✅ Native Win32         | ⚠️ Native opacity / Vibrancy (pending platform verification)                              | ⚠️ GTK opacity / KWin-compatible blur request              | ⚠️ GTK opacity; blur is compositor-controlled                   |
| RTF capture                            | ✅ Native Win32         | ⚠️ Native public.rtf (pending platform verification)                                      | ⚠️ `xclip` / `wl-paste`                                    | ⚠️ `xclip` / `wl-paste`                                         |
| Paste with formatting (HTML/RTF write) | ✅ Native CF_HTML + RTF | ⚠️ WebView `navigator.clipboard.write` (no native marker; hidden windows may be rejected) | ⚠️ Same                                                    | ⚠️ Same                                                         |
| Clipboard sequence number              | ✅ Native Win32         | ⚠️ Native changeCount (pending platform verification)                                     | ⚠️ Double-read validation and bounded retries              | ⚠️ Double-read validation and bounded retries                   |
| Single-instance wake-up                | ✅ Named event          | ⚠️ Local authenticated IPC (pending platform verification)                                | ⚠️ Local authenticated IPC (pending platform verification) | ⚠️ Local authenticated IPC (activation is compositor-dependent) |
| Secret storage (OS keychain)           | ✅ DPAPI                | ⚠️ Keychain (falls back to plaintext)                                                     | ⚠️ Secret Service (same)                                   | ⚠️ Secret Service (same)                                        |

- ✅ **Native API** — direct FFI calls, no external dependencies
- ⚠️ **Partial** — relies on external command-line tools or source-format constraints
- ❌ **Not implemented** — returns empty/error

> **Note**: Change detection differs per platform — Windows uses native clipboard sequence numbers; Linux uses XFixes events (X11) or the data-control protocol (Wayland), falling back to 500ms polling when the protocol is unavailable; macOS has no push API and polls every 500ms. Text is compared first, then file paths and image content, so image/file copies are captured too. Self-trigger protection keeps an in-memory hash guard of content the app itself wrote, rather than relying on private clipboard markers (which CLI writers cannot carry).

> **Hotkey note**: System-wide chords register natively through `global-hotkey` on macOS and X11, and a double modifier tap is recognized by sampling key state for 10ms (a tap shorter than the sampling interval may be missed; macOS requires input-monitoring permission). Wayland requests desktop authorization through the GlobalShortcuts portal and reports availability only after the binding succeeds; a double modifier tap has no general interface and fails with an explicit error. Quick paste adds native macOS/X11 backends; Wayland is supported only when Sway/Hyprland and `wtype` are available. External foreground windows are tracked continuously, and window/process identity is rechecked after focus is restored. **Platform CI status**: the macOS and Linux jobs (which compile every `#[cfg(target_os = ...)]` block and run its unit tests) have been green since 2026-10-15; the remaining gap behind the "unverified / pending platform verification" annotations is real-desktop functional testing, not a compile gate.

> ¹ macOS file paths are read via a native `NSFilenamesPboardType` implementation (`platform/macos/clipboard.rs::read_nsfilenames_paths`), not external commands. The file is macOS-only, and its verdict follows the matching platform CI: the `Rust (macos-latest)` job has compiled and exercised the module (including a no-panic smoke test) since 2026-10-15, so the cell moved from ⚠️ to ✅. Reading paths from a real Finder copy is still an unverified macOS desktop gap recorded in `TODO.md` V01 (no macOS device is available).

---

## Development commands

| Command                | Description                                                 |
| :--------------------- | :---------------------------------------------------------- |
| `npm run dev`          | Start the Vite dev server (frontend only)                   |
| `npm run build`        | Frontend production build                                   |
| `npm run tauri dev`    | Tauri desktop development mode                              |
| `npm run tauri build`  | Tauri desktop production build                              |
| `npm run check`        | TypeScript / Svelte type checking                           |
| `npm run format`       | Format code (Prettier + `cargo fmt`)                        |
| `npm run format:check` | Format check (no writes)                                    |
| `npm run test:rust`    | Rust unit tests                                             |
| `npm run lint:rust`    | Rust Clippy                                                 |
| `npm run verify`       | **Full gate**: format + types + build + Rust tests + Clippy |

### Recommended IDE extensions

- [Svelte for VS Code](https://marketplace.visualstudio.com/items?itemName=svelte.svelte-vscode)
- [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode)
- [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)

---

## Project layout

```
clipboard/
├── src/                         # Svelte 5 frontend (SPA)
│   ├── routes/
│   │   ├── +page.svelte         # Main window (list, search, detail)
│   │   └── settings/+page.svelte # Settings window
│   └── lib/
│       ├── components/          # Reusable components
│       ├── services/            # Tauri IPC wrappers
│       ├── types/               # TypeScript types
│       ├── i18n/                # Internationalization (zh-CN / zh-TW / en)
│       ├── utils/               # Utilities
│       └── data/                # Browser-preview demo data
├── src-tauri/                   # Rust backend
│   ├── tauri.conf.json          # Tauri 2 config
│   ├── Cargo.toml               # Rust dependencies
│   └── src/
│       ├── main.rs              # Entry point
│       ├── lib.rs               # Command registration and app init
│       ├── cli/                 # CLI argument parsing
│       ├── commands/            # Tauri IPC commands
│       ├── config/              # Config read/write and defaults
│       ├── domain/              # Domain models
│       ├── storage/             # SQLite database and repositories
│       ├── tags/                # Tag domain logic
│       ├── search/              # Tantivy search engine and index sync
│       ├── ocr/                 # OCR engine and task queue
│       ├── keyboard/            # Shortcut matching
│       ├── platform/            # Platform adapters (Windows / macOS / Linux)
│       ├── content/             # Content detection, hashing, thumbnails
│       ├── privacy/             # Privacy management
│       ├── memory/              # Memory diagnostics
│       ├── performance/         # Performance monitoring
│       ├── sync/                # S3 end-to-end sync adapter
│       ├── crates/clipboard-sync/ # Sync engine and encrypted wire protocol
│       └── export/              # Import/export
├── docs/                        # Design docs
├── static/                      # Static assets
├── CONTRIBUTING.md              # Contributor guide
└── package.json
```

---

## Docs

| Document                                                                 | Content                                                    |
| :----------------------------------------------------------------------- | :--------------------------------------------------------- |
| [docs/USER_GUIDE.md](docs/USER_GUIDE.md)                                 | User guide: onboarding, shortcuts, all features (Chinese)  |
| [CONTRIBUTING.md](CONTRIBUTING.md)                                       | Dev setup, coding conventions, commit conventions          |
| [docs/SEARCH.md](docs/SEARCH.md)                                         | Search architecture: Tantivy, N-gram tokenization, queries |
| [docs/OCR.md](docs/OCR.md)                                               | OCR pipeline: engines, models, task queue                  |
| [docs/SYNC_V1.md](docs/SYNC_V1.md)                                       | Sync protocol and encrypted wire format                    |
| [docs/ENCRYPTED_BACKUP_DESIGN.md](docs/ENCRYPTED_BACKUP_DESIGN.md)       | Encrypted portable backup format and integration contract  |
| [docs/PITFALLS.md](docs/PITFALLS.md)                                     | Svelte 5 / Tauri / Rust pitfalls                           |
| [docs/DEFAULTS_AND_PRIVACY.md](docs/DEFAULTS_AND_PRIVACY.md)             | Default policies and privacy boundaries                    |
| [docs/NATIVE_VERIFICATION.md](docs/NATIVE_VERIFICATION.md)               | Native desktop verification procedures and evidence        |
| [docs/RELEASE.md](docs/RELEASE.md)                                       | Release process, branch model and release cadence          |
| [docs/SEARCH_OPTIMIZATION_REPORT.md](docs/SEARCH_OPTIMIZATION_REPORT.md) | Search optimization benchmark report                       |

---

## Contributing

Issues and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) for the development conventions and submission workflow.

Commit messages follow the **gitmoji** convention:

```
<gitmoji> <type>[<scope>]: <message>
```

Examples: `✨ feat[search]: add backend SearchResultCache` | `🐛 fix[viewer]: handle window close state`

---

## License

AGPL-3.0 © Clipboard Desktop Contributors

---

## Links

- [Linux.do](https://linux.do)
