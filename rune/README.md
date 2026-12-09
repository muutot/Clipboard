# Rune preview workspace

> **Freeze decision revoked (2026-12-08).** Muu's latest direction: "do not freeze, continue the full
> scope, Windows only". The Rune preview is **no longer frozen**; work continues Windows-only toward
> the full scope. Latest authoritative structural evidence:
> `rune/target/unified-style-check/out/ROUND15_REPORT.md` (agent-434, 2026-12-09) — serial gate
> **814 tests** (app 455 + core 358 + bench 1) at HEAD `9bdff570`, **562/562 tree assertions PASS**,
> 163 combinations, global scan zero violations, one build; current tree HEAD `9bdff570`
> (217 commits) has **814 tests** (app 455 + core 358 + bench 1) after 64 rounds of work. Equivalent 45/81. No product
> FAIL. Headless structure is **not** human-eye or real-device proof; external gates (CI/credentials,
> real hardware, IME, OCR, visual sign-off) remain open. Original (revoked) decision record:
> [`dsh/rune-completion-decision.md`](../dsh/rune-completion-decision.md).

`rune/` is an independent Cargo workspace: a migration **spike** for the Rune UI path, deliberately
separate from the shipped Tauri build in `src-tauri/`. It does not touch, replace, or affect the
released app, and it is not wired into `npm run verify` or the release workflow (`rune/Cargo.toml:1-5`).
Build it from this directory (`cd rune`). The toolchain is pinned to Rust **1.99.1** with `clippy`
and `rustfmt` (`rune/rust-toolchain.toml`); upstream `anomalyco/rune` is pinned to git revision
`10feeb1f400a778e59e28cee93051bdd126b814b` (`rune/Cargo.toml:23`).

> Scope of this document: only commands that are present in the current source and already verified
> locally. Headless PNG/tree output is **structural** evidence; it is not human visual sign-off.
> `rune/target/` is gitignored — all evidence paths below are reproducible temporary artifacts.

## 1. Build commands

Run all commands from `rune/`.

| Purpose                  | Command                                                              | Notes                                                                                                                                                                                                                                                     |
| ------------------------ | -------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Dev build                | `cargo build -p clipboard-app`                                       | Debug profile automatically enables Rune's `--snap`/`--tree` tooling via `debug_assertions`. Output: `target/debug/clipboard-rune.exe`.                                                                                                                   |
| Release build            | `cargo build --release -p clipboard-app`                             | Normal shipping-shaped build; **does not** parse headless flags by design. Local `[profile.release]` uses `codegen-units = 16`, `incremental = true` — the extreme LTO/opt-level-3 profile is GitHub-Actions-only (`rune/Cargo.toml:45-51`, `AGENTS.md`). |
| Headless-capable release | `cargo build --release -p clipboard-app --features headless-tooling` | Enables `rune/tooling` through the `headless-tooling` feature declared in `crates/clipboard-app/Cargo.toml:13-20`. Needed only for `--snap`/`--tree` on a release binary; normal release keeps unchanged size/behaviour.                                  |

Debug builds need `debug = false` in `[profile.dev]`: `stacker` compiles a C helper whose `-Z7`
flag makes MSVC `cl.exe` fail with D8050 (`rune/Cargo.toml:53-59`).

The canonical five gates used by verification (same commands, no per-feature rebuild):

```powershell
cd B:\Program\Project\Open\Clipboard\rune
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p clipboard-app
cargo build --release -p clipboard-app --features headless-tooling
```

## 2. Headless verification — one target, one batch

**Rule (user directive):** all agents share a single `CARGO_TARGET_DIR`; build **once** and reuse
the same executable for a whole batch of combinations — never one build per feature/combination
(`dsh/rune-parallel-round.md:9-10`, `dsh/rune-style-gaps.md:20-23`). Prior runs used
`CARGO_TARGET_DIR=rune/target/unified-style-check` with a single tooling release build and a batch of
main-window 730/1280/520 × dark/light plus settings 520/720 `snap`/`tree` combinations, writing
evidence under `rune/target/unified-style-check/out/`. Do not create per-combination build scripts.

Recipe (build once, then drive one exe over many combinations):

```powershell
cd B:\Program\Project\Open\Clipboard\rune
$env:CARGO_TARGET_DIR = 'B:\Program\Project\Open\Clipboard\rune\target\unified-style-check'
$env:CLIPBOARD_RUNE_DATA_DIR = 'B:\Program\Project\Open\Clipboard\rune\target\headless-fixture'

# Single build of the headless-capable binary.
cargo build --release -p clipboard-app --features headless-tooling
$exe = 'target\unified-style-check\release\clipboard-rune.exe'

# Fixture: one deterministic DB covering all ten content types.
python scripts\make_fixture_db.py 'target\headless-fixture\fixture.sqlite3'
$env:CLIPBOARD_RUNE_HEADLESS = '1'
$env:CLIPBOARD_RUNE_FIXTURE_DB = 'B:\Program\Project\Open\Clipboard\rune\target\headless-fixture\fixture.sqlite3'

# Reuse $exe for a batch of combinations (example matrix).
foreach ($theme in @('dark','light')) {
  foreach ($size in @('730x700','520x400','1280x900')) {
    $tag = "$theme-$size"
    & $exe --snap "target\unified-style-check\out\main-$tag.png" `
           --tree "target\unified-style-check\out\main-$tag.tree.json" `
           --size $size --theme $theme --scale 1 --settle
    if ($LASTEXITCODE -ne 0) { throw "snap failed: $tag (exit $LASTEXITCODE)" }
  }
}
# Settings window: add the script that opens/navigates settings, e.g.
#   --script 'assets\snap\open-settings.json' --size '720x560'
Remove-Item Env:CLIPBOARD_RUNE_DATA_DIR, Env:CLIPBOARD_RUNE_HEADLESS, Env:CLIPBOARD_RUNE_FIXTURE_DB, Env:CARGO_TARGET_DIR
```

Notes, all backed by source/docs:

- `CLIPBOARD_RUNE_HEADLESS=1` skips the single-instance lock (`app/setup.rs::run()`) and makes both
  secondary windows visible so Rune's `--script` can address their keys (`visible: headless` in
  `app/setup.rs::run()`). A normal launch starts with only the main window.
- `CLIPBOARD_RUNE_FIXTURE_DB` is honoured **only** alongside `CLIPBOARD_RUNE_HEADLESS`, so a normal
  launch can never be redirected to a different history file (`State::new()` in `app/history.rs`;
  the same gate is repeated inline in `cli.rs`'s search command).
- Rune tooling flags supported by the pinned revision include `--snap <png>`, `--tree <json>`,
  `--size WxH`, `--scale N`, `--theme light|dark`, `--settle`, `--script <file>`,
  `--until-idle T`, `--tree-at`, `--crop` (`dsh/rune-m5-verification.md:104`, upstream `tooling/args.rs`).
  No `--window` flag was found in this workspace; the settings/float windows are addressed via
  `--script` plus the headless-visibility switch above.
- `--size` is logical points; a `--scale 2` capture of `730x700` produces a 1460×1400 physical PNG
  (`docs/PERFORMANCE_RUNE.md` M7). Headless does **not** enforce `min_size`: a `520x400` request
  yields a 520×400 viewport despite `MIN_WIDTH=730` (`docs/PERFORMANCE_RUNE.md` M7).
- A plain `--release` binary silently ignores `--snap`/`--tree` (flags are compiled in only under
  `debug_assertions` or `rune/tooling`); use the debug build or `--features headless-tooling`
  (`crates/clipboard-app/Cargo.toml:14-19`, `docs/PERFORMANCE_RUNE.md` "Headless in release").
- The main-window search box debounces input by 300 ms (`SEARCH_DEBOUNCE` in `main.rs`): consecutive
  keystrokes collapse into one query after the text holds still, so typing does not hit the database
  per key (`State::query_settled()` in `app/history.rs`). This applies to the GUI search only;
  `--cli search` runs one query directly.

## 3. Read-only CLI (`--cli`)

`clipboard-rune --cli <command> [args]` is a **local subset** of the released CLI
contract (`cli.rs`, dispatched from `app/setup.rs::run_pre_gui_exits()`). "Read-only" describes the **released**
history DB: `list`/`search`/`stats`/`export` never write it. The `import`, `backup-create`,
`get` and `delete` subcommands do write — but only to the preview-owned store / a standalone
metadata snapshot file, never the released DB; `get`/`delete` reuse the same ADR-06 root predicate
as the pre-GUI API (`app/setup.rs::api_write_capable()`) and refuse the released data root. It runs
before any GUI, window, event loop, config load, or single-instance claim — arguments are read
straight from `std::env::args_os()`
(`cli::extract_cli_args()`) and non-UTF-8 arguments are rejected, never panicking.

```
clipboard-rune --cli list [limit]                   # default limit 20
clipboard-rune --cli search <query> [limit]         # default limit 50
clipboard-rune --cli stats                          # total clipboard items: N
clipboard-rune --cli export [--format json|csv|text] [--favorite] [--kind <kind>] [--from <utc-ms|YYYY-MM-DD>] [--to <utc-ms|YYYY-MM-DD>] <path>
clipboard-rune --cli import <path> [--format json|csv]  # default format json; writes preview-owned store
clipboard-rune --cli backup-create <path>           # F61 metadata-only snapshot, NOT restorable
clipboard-rune --cli backup-inspect <path>          # validate + print backup_kind / item_count
clipboard-rune --cli get <id> [--output-path PATH]  # export one live row's full text (preview store only)
clipboard-rune --cli delete <id> [--permanent]      # soft-delete; --permanent hard-deletes recycle-bin rows only
clipboard-rune --cli copy | paste                   # explicit "unsupported" diagnostics
```

`list` and `search` open the **released** history read-only through `HistoryReader` and print the
**release-aligned** `[id] title - text` format, with text truncated to 80 Unicode scalars
(`cli::print_list()` / `cli::print_search()`, mirroring `src-tauri/src/cli/mod.rs:188-207`). JSON Lines is no longer the
default; the shape is ambiguous when a title itself contains `-`. `list`
accepts a positional or `--limit` limit and `search` accepts `<query>`/`--query` plus a positional
or `--limit` limit (`cli::parse()`); positional limits are a Rune-specific difference. Both
honour `CLIPBOARD_RUNE_FIXTURE_DB` only when `CLIPBOARD_RUNE_HEADLESS` is set (inline gate in `cli.rs`).

`stats` prints `total clipboard items: N` via `HistoryReader::item_count` (`cli::print_stats()`). The
default `export <path>` reuses `run_export()` and writes the preview-owned store's JSON snapshot
plus a `<stem>.stats.json` sidecar. `--format csv|text`, `--favorite`, `--kind` and `--from`/`--to`
route through the filtered writers (`cli::run_export_csv()` / `run_export_text()` /
`run_export_json_filtered()`) and force a matching `.csv`/`.txt` suffix. `--from`/`--to` accept UTC
epoch milliseconds or `YYYY-MM-DD` (midnight UTC), apply a half-open `[from, to)` interval, and are
parsed by `cli::parse_boundary()` inside `cli::parse_export()`.

`copy` and `paste` remain **unimplemented**: they return explicit gap diagnostics — they need a
platform clipboard (and paste additionally the privacy gate) that Rune does not have. `get <id>` is
the honest data-export half of `copy`: it prints one live row's full text to stdout (or
`--output-path PATH`) and never writes the OS clipboard. `delete <id>` soft-deletes a live row;
`--permanent` hard-deletes only a row **already in the preview recycle bin** (`WriteStore::list_deleted`
gate). Unknown commands, malformed options and non-UTF-8 arguments fail closed with a non-zero exit
(`app/setup.rs::run_pre_gui_exits()` and `cli::extract_cli_args()`). No platform clipboard write is
faked. ROUND35_FINAL (HEAD `cfed9726`) verified `stats` and `list` output against an isolated fixture
(4/4 assertions); this is historical. The export date bounds and `get`/`delete` are committed. ROUND5
verified the CLI end-to-end (10 calls all exit 0, including `stats`, `list`, `search`,
`import`/`export` round-trip and `backup-create`/`backup-inspect`); the latest authoritative headless
evidence is **ROUND15** (98/98 assertions, 75 combinations, 722 tests at HEAD `872afa8e`; current
tree HEAD `9bdff570` has 814 tests). ROUND15's batch does not enumerate CLI calls, so ROUND5 remains
the CLI reference; earlier 507-test runs were gate-only and are historical.

Round-37 additions (now **committed** and covered by ROUND5's CLI/runtime batch; the boundaries
below are capability limits, not missing verification of the stated paths):

- `import <path> [--format json|csv]`: `ImportFormat` / `cli::parse_import()`,
  dispatches via `cli::run_import()` to `WriteStore::import_json` / `import_csv`
  (`history_write/import.rs`). Default format is `json`;
  `--format=csv` is accepted. Export-only filters (`--favorite`/`--kind`) and `--query`/`--limit`
  are rejected on this path. UTs in `cli.rs`. ROUND5 CLI verified `imported 3, skipped 0, failed 0`
  and an export→import round-trip preserving all 3 items.
- `backup-create <path>` / `backup-inspect <path>`: `cli::parse_backup()` and runners
  `cli::run_backup_create()` / `cli::run_backup_inspect()`. **Honest boundary:** `backup-create`
  writes only an F61 stage-A **metadata snapshot** (`clipboard-core/src/backup.rs::create_metadata_snapshot()`:
  `backup_kind` + `item_count` + verbatim `items`/`tags`); it carries
  **no image/file resource bytes and cannot restore them**. `backup-inspect` only validates the
  metadata and prints `backup_kind`/`item_count` — it never restores anything. UTs in `cli.rs`.
  ROUND5 CLI confirmed the stage-A output (`metadata-only ... (no resource bytes; not restorable)`,
  `backup_kind: metadata-only, item_count: 3`). F61 stage B (`create_backup_zip` + 13 UTs) has **no
  CLI/GUI entry — stage C/D are not done**; no byte-backup runtime claim is made.

## 4. Fixture / manifest / packaging scripts

All four scripts live in `rune/scripts/`. Run them from `rune/` with `python scripts/<name>.py`.

### `make_fixture_db.py` — deterministic history fixture

```
python scripts/make_fixture_db.py <path.sqlite3>
```

Creates (replacing any existing file) a small SQLite DB with exactly **10 rows** covering the ten
presentation types: plain text, URL, HTML, RTF, Markdown, code, color, image, three files, folder
(`scripts/make_fixture_db.py:26-37`). Image rows point at a sibling `fixture.png`; the file-set rows
carry `metadata_json`. Pair with `CLIPBOARD_RUNE_HEADLESS=1 CLIPBOARD_RUNE_FIXTURE_DB=<abs path>`
to make preview read it instead of the user's history. Verified gate result: `history rows=10
error=None` with all ten labels present (`docs/PERFORMANCE_RUNE.md` M5).

### `make_manifest.py` — `latest.json` generator

```
python scripts/make_manifest.py [--self-check] <version> <out.json> <asset> [<asset> ...]
```

Each asset is `target|https-url|file-path`. It enforces the `clipboard_core::update::Manifest`
contract locally: version `2.0.0-rune.N`, `https://` URLs, unique targets, lowercase 64-hex
SHA-256 and matching `size_bytes` (`scripts/make_manifest.py:20-45`). `--self-check` re-reads the
source assets and verifies digest + size after generation (mirrors `Manifest::verify_asset`,
`:48-61`). A checked-in sample (`rune/assets/sample-latest.json`) is parsed by a Rust test — a real
cross-language generator↔validator check (`docs/PERFORMANCE_RUNE.md` M6).

### `package_preview.py` — stage one platform's preview bundle

```
python scripts/package_preview.py <version> <target> <binary> <out-dir> [--base-url https://...]
```

Supported targets: `windows-x86_64`, `macos-aarch64`, `linux-x86_64` (`scripts/package_preview.py:25-29`).
Copies the already-built binary, builds a byte-reproducible zip (fixed 1980 timestamps, `README.txt`
inside), then generates and verifies a `latest.json` in `<out-dir>` via `make_manifest`'s functions
(`:32-75`). Default `--base-url` is the non-resolvable `https://example.invalid` placeholder; CI must
rewrite the URL to the real release base before publishing — bytes and SHA-256 are final either way
(`:62-66`, `docs/PERFORMANCE_RUNE.md` M6). This is **local, verifiable packaging only** — no installer,
no signing, no mirror upload; NSIS/dmg/deb/rpm/AppImage and the three-mirror upload remain CI-only
and unverified.

Example:

```
python scripts/package_preview.py 2.0.0-rune.1 windows-x86_64 \
    target/release/clipboard-rune.exe target/package
```

### `verify_hashes.py` — local ADR-13 three-mirror gate

```
python scripts/verify_hashes.py [--assets-dir <dir>] <manifest> [<manifest> ...]
```

Each manifest is a local file or an `https://` URL (read-only, response capped at 8 MiB). It checks
byte identity across all manifests, preview version/schema rules, and — with `--assets-dir` — every
asset's SHA-256 and size against the local files. Exit 0 on all pass, 1 otherwise; never modifies
any file (`scripts/verify_hashes.py:1-12,117-154`). A local three-copy run returned PASS with identical
`latest.json` (SHA `702fb241…`) and zips (SHA `3ad95a27…`, 15,726,793 B) (`docs/PERFORMANCE_RUNE.md` M6).
The https-URL mode was only smoke-tested against unreachable URLs (fail-closed); a real three-channel
download is **not** claimed.

## 5. Environment variables

| Variable                           | Source                                                                                              | Effect                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| ---------------------------------- | --------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `CLIPBOARD_RUNE_DATA_DIR`          | `clipboard-core/src/paths.rs::DATA_DIR_OVERRIDE` / `Paths::for_current_executable()`                | Overrides the preview's own data root (`data_root`) only; the read-only released-data root is unchanged. Empty values are ignored. For disposable profiles / gates; normal runs do not need it.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `CLIPBOARD_RUNE_HEADLESS`          | `clipboard-app/src/app/setup.rs::run()` + `app/history.rs::State::new()`                            | Presence (any value, e.g. `1`) skips the single-instance lock (`app/setup.rs::run()`), makes both secondary windows visible for `--script` (`visible: headless` in `app/setup.rs::run()`), and is required before `CLIPBOARD_RUNE_FIXTURE_DB` is honoured (`State::new()` in `app/history.rs`; the CLI path repeats the gate inline in `cli.rs`). Normal launches keep the one-instance rule.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `CLIPBOARD_RUNE_FIXTURE_DB`        | `clipboard-app/src/app/history.rs::State::new()`                                                    | Path to a fixture SQLite DB used as the history source. **Only honoured when `CLIPBOARD_RUNE_HEADLESS` is also set** (the CLI path applies the same gate inline in `cli.rs`).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `CLIPBOARD_RUNE_SHORTCUT`          | `clipboard-app/src/app/setup.rs::run()`                                                             | Global show shortcut accelerator, read via `std::env::var` with default `Ctrl+Alt+Shift+C` (avoids the released app's `Alt+C`, which caused a fatal registration conflict).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `CLIPBOARD_RUNE_EXPORT`            | `clipboard-app/src/app/setup.rs::run_pre_gui_exits()` / `run_export()`                              | `CLIPBOARD_RUNE_EXPORT=<path>` exports the preview's own writable store (`WriteStore::export_all()` in `history_write/export.rs`) as pretty JSON to `<path>` plus `WriteStore::stats()` (`history_write/stats.rs`) to the sibling `<stem>.stats.json`, with no GUI, window, tray, shortcut or single-instance lock. Runs before all GUI setup; errors go to stderr and exit non-zero. Honours `CLIPBOARD_RUNE_DATA_DIR` for the source store via `Paths::for_current_executable()`. Note the name is `CLIPBOARD_RUNE_EXPORT`, not bare `EXPORT`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `CLIPBOARD_RUNE_API_HEALTH`        | `clipboard-app/src/api.rs::serve_api()` / `read_api_config()` / `app/setup.rs::run_pre_gui_exits()` | Presence (any value, e.g. `1`) starts a loopback API on `127.0.0.1:<port>` before any GUI/tray/shortcut side effect and owns the process (`-> !`). It exposes **5 read-only GET endpoints** — `/health` (`{"status":"ok"}`), `/items`, `/items/deleted`, `/search`, `/export` — plus **3 preview-only write endpoints** behind the ADR-06 gate: `DELETE /items/{id}` (soft delete), `DELETE /items/{id}/permanent` (recycle-bin rows only) and `POST /items/{id}/restore`. Writes go only through the preview `WriteStore`; with the released library as data root (or `writable = false`) every write route answers 403 before any id is touched. Loopback `Host` is required and `Origin` rejected (403); a configured token gates every non-`/health` route. The port can be fixed by the preview store key `api.port` in `<data_root>/conf/settings.json` (`1..=65535`); missing/invalid/zero keeps the OS-assigned ephemeral bind — **no env override**. The bound port is printed once to stdout. Still **not** the released Local API: `/paste`, `/copy/{id}`, `/stats`, the platform clipboard and remote/media paths are absent, and this headless process has no UI-invalidation callback. |
| `CLIPBOARD_RUNE_API_TOKEN`         | `clipboard-app/src/api.rs::TOKEN_ENV` / `token_eq()` / `resolve_token()` / `read_api_config()`      | When set, every non-`/health` endpoint on the loopback API requires `Authorization: Bearer <token>` with a constant-time comparison (`token_eq()`): a missing/invalid token returns 401, a duplicate `Authorization` header 403; `GET /health` stays token-exempt (still Host/Origin gated). The token may also come from the preview store key `api.token` in `<data_root>/conf/settings.json`; the env value wins and a blank env value counts as unset (`resolve_token()` in `api.rs`). If neither source supplies a token, only `/health` is exposed. The Bearer gate is committed; API 29/29 was verified in ROUND2/ROUND3 (historical — ROUND5 did not re-run the API matrix, only the 10 CLI calls); a store token is read only from the preview-owned settings store, never the released `conf/api.token`.                                                                                                                                                                                                                                                                                                                                                                                   |
| `CLIPBOARD_RUNE_TZ_OFFSET_MINUTES` | `main.rs::TZ_OFFSET_ENV` / `effective_tz_offset_minutes()` / `app/history.rs::State::refresh()`     | Local UTC offset **in minutes, east of UTC positive** (e.g. `480` = Asia/Shanghai) injected into date-phrase search so `昨天/今天/本周/...` resolve against local calendar day/month boundaries rather than the UTC frame. A valid env value is parsed once per debounced refresh and wins (`effective_tz_offset_minutes()` / `parse_tz_offset_minutes_strict()` in `main.rs`); when the env is **unset, blank or malformed the app falls back to the machine's current local offset via chrono's safe `Local` API** (`Local::now().offset().fix().local_minus_utc() / 60`) — **not `0`**. The wired path calls `HistoryReader::list_filtered_at_offset()` from `State::refresh()` (`app/history.rs`); core offset-aware helper UTs live in `clipboard-core/src/history.rs`. chrono is a direct dependency (`clipboard-app/Cargo.toml:23`), so this stays pure Rust under `#![forbid(unsafe_code)]`. Fixed offset sampled at query time — **no DST table**; **Chinese word segmentation is still missing**. No dedicated headless runtime check of the injected-offset behaviour has been recorded.                                                                                                  |

## 6. Suggested cleanups (recorded, **not** applied)

These are observations only — merging scripts would change already-verified behaviour, so no code
was changed. Do not act without a deliberate decision and re-verification.

1. **SHA-256 computed in three places.** `make_manifest.py:34,60` computes digests and sizes;
   `package_preview.py:22-23,67-68` imports `make_manifest.manifest_for`/`verify_generated` and builds
   the manifest; `verify_hashes.py:103-114` independently recomputes SHA-256/size from `--assets-dir`.
   The three scripts also each keep their own `HEX64` regex (`make_manifest.py:20`,
   `verify_hashes.py:24`). A shared helper could centralise the digest/size check, but each script
   currently has a distinct verified role (generate / stage / cross-mirror verify) — keep them
   separate.
2. **`package_preview.py` hardcodes `notes = "Rune preview build"`** in its `manifest_for(...)` call
   (`package_preview.py:67`), while `make_manifest.py` derives notes from a fixed literal too
   (`:81`); neither exposes notes as a parameter. If release notes ever vary, both call sites must
   change.
3. **`verify_hashes.py` https URL mode is documented but not truly exercised** against real mirrors
   (`docs/PERFORMANCE_RUNE.md` M6); keep the "unverified" label in any future doc that mentions it.
4. **Headless command templates in `dsh/rune-m3-verification.md` / `dsh/rune-m5-verification.md`
   predate the product fixes** (they still describe `single_instance` blocking headless and a
   tooling feature that must be added). Those gaps are already fixed in current source
   (`app/setup.rs::run()`). Let the "dsh" notes serve as historical
   research; this README is the current-source command surface.

> **Status (2026-12-09).** The 2026-12-08 freeze decision is revoked; this README documents a
> Windows-only preview under continued full-scope development, not a delivery version. Latest
> authoritative structural evidence is ROUND15 (722 tests at HEAD `872afa8e`; 98/98 assertions; 75
> combinations; one build; current tree HEAD `9bdff570` has 814 tests). Headless structure is **not**
> human-eye or real-device proof: F15 stays `unverified`, F10/F09 stay `degraded` (no equivalent
> upgrade), F61 byte-backup stages C/D are not done, and the external C-class conditions (CI/credentials,
> real hardware, IME, OCR, visual sign-off) are open. Locally closable items keep converging; those
> external gates await the user.
