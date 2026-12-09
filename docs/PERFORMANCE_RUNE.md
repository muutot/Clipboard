# Rune preview performance evidence

This is the **current-status evidence ledger for the Rune preview** (the independent `rune/` Cargo
workspace). The Rune preview is a migration spike: it does not touch, replace, or affect the
released Tauri build, whose own baseline lives in [PERFORMANCE_V1_8.md](PERFORMANCE_V1_8.md).
`rune_adaptor.md` §10.4 makes a memory reading a merge gate for the `rune` branch, so this document
keeps the measurements that gate depends on.

Content is organised by milestone (M0–M7), not by commit date. Each section records capability, key
evidence (numbers / paths / commands), and anything not yet proven, explicitly marked `unverified`.
Some older paragraphs still describe in-flight or uncommitted batches as historical snapshots; where
such a statement conflicts with [Current verification baseline](#current-verification-baseline),
the current HEAD `f7598fab` / ROUND15 verdict governs. Superseded build-up (earlier test counts and
intermediate "test result: ok / clippy clean" restatements) has been removed; see
[Current verification baseline](#current-verification-baseline) for the one authoritative test
result. The 2026-12-08 "freeze the spike" decision has been **revoked** (2026-12-08 Muu: "do not
freeze, continue the full scope, Windows only"); see the same section and
[Acceptance status](#acceptance-status-121-functional-equivalence).

> Legend — **verified**: backed by a recorded local run or a structural/runtime check on Windows.
> **unverified**: implementation may exist, but the required runtime, visual, platform, packaging,
> or release evidence is absent. A green headless run is never treated as proof of a human-visible,
> platform-specific, or packaged outcome.

## Current verification baseline

This is the single authoritative validation statement for the preview; it supersedes every
per-commit "tests ok / clippy clean" line in the former dated log. Per Muu's **2026-12-08** direction
("do not freeze, continue the full scope, Windows only"), the earlier **freeze decision is revoked**:
the Rune preview is **no longer frozen** and work continues Windows-only toward the full scope. The
latest authoritative structural evidence is **ROUND15** (`agent-434`, 2026-12-09,
`rune/target/unified-style-check/out/ROUND15_REPORT.md`, gitignored), executed at HEAD `872afa8e`:
**722 tests (app 377 + core 344 + bench 1)** under a serial gate, **98/98 tree assertions PASS**,
**75 UI combinations** (all exit 0, clean stderr), **77-tree global invariant scan** with zero
warnings / zero horizontal overflow / zero duplicate-key violations, and one tooling release build
(exe covers the final tree). Its verdict is **PASS**, no product FAIL.

**Current tree HEAD is `9bdff570` (short `9bdff570`, 217 commits on
the rune-relative baseline `v1.8.6..HEAD`).** ROUND15 was executed at HEAD `872afa8e`; the three
commits after it (`9288ef91` path-namespaced file-payload write API, `28307b50` fullscreen drag pan

- export kind filters, `9ef6f14d` docs) add 12 unit tests, and later commits (F01 file-payload UI button) bring the current test count to **740 tests
  (app 384 + core 349 + bench 1 + doc 0)**; those three commits are source + test + docs only and do
  not change the ROUND15 structural verdict's conclusions. This is headless structural evidence —
  **not** human-visual or real-device proof; macOS/Linux, CI packaging, real OS clipboard, IME, OCR and
  human-eye visual sign-off remain unverified (see Acceptance). ROUND5 (562 tests / 67 combinations /
  10 CLI), ROUND2–4, ROUND37_FINAL (360 tests, 24 combinations at `03255ed7`) and the gate-only runs
  below are historical and do not replace this verdict; `rune/README.md` §§3/5 is the current-source
  CLI/API surface if a milestone section below still carries an older round's wording.

> **Gate-only ≠ headless evidence:** `fmt` / `clippy -D warnings` / `cargo test --workspace` alone
> prove source and tests only. A bare 722/734 test count, without the one-build + 75-combination +
> 98-assertion batch and 77-tree global scan, is **not** a replacement for ROUND15's runtime-structure
> verdict and never implies human-visual or real-device approval. The untracked `pnpm-lock.yaml`
> makes `npm run format:check` exit 1 (environmental, not a HEAD defect); ROUND12–15 gates treat the
> three cargo commands as authoritative.

ROUND36_FINAL (agent-241, 307 tests at `97f7ba45`) with its two explicitly-not-covered items
(density+font-size 10k frame variant, F58 onboarding overlay) and ROUND35_FINAL (273 at
`cfed9726`), FINAL3 (173 at `3865cd23`), plus older totals (128, 118, 115, 109, 97, 99, ...)
below are retained only as historical evidence.

Commands (run from `rune/`; the five gate commands are the same ones used by both verifiers):

```powershell
cd B:\Program\Project\Open\Clipboard\rune
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p clipboard-app
cargo build --release -p clipboard-app --features headless-tooling
```

Results, latest first:

- **ROUND15 headless verification (agent-434; executed at HEAD `872afa8e`; current tree HEAD
  `9ef6f14d`; authoritative)**: serial gate **722 tests (377 app + 344 core + 1 bench)**, `fmt`=0 /
  `clippy -D warnings`=0; one tooling release build (exit 0, 6 s, exe mtime covers the final tree);
  **75 UI combinations** (all exit 0, clean stderr) and **98/98 tree assertions PASS**; 77-tree global
  invariant scan with zero warnings / zero horizontal overflow / zero duplicate-key violations.
  Verdict **PASS**, no product FAIL. Not human-visual or real-device proof. Evidence:
  `rune/target/unified-style-check/out/ROUND15_REPORT.md`.
- **Current tree HEAD `9bdff570` (217 commits, 814 tests = app 455 + core 358 + bench 1)**: two code-quality refactors (info.rs/chrome.rs split, zero behaviour change) plus 64 rounds of Rune feature work
  commits after ROUND15 (`9288ef91` path-namespaced file-payload write API, `28307b50` fullscreen
  drag pan + export kind filters, `9ef6f14d` docs) add 12 UTs; no new full round has run against this
  HEAD, so ROUND15 remains the authoritative structural verdict and 734 is the current test count.
- **ROUND5 headless verification (agent-366; executed at HEAD `4f9924c3`; historical, superseded by
  ROUND15)**: **562 tests (262 app + 299 core + 1 bench)**; gate `fmt`=0 /
  `clippy -D warnings`=0, first `cargo test --workspace` exit 101 on the P95 bench jitter and rerun
  exit 0 (stabilised by best-of-3 at `78897c98`, 300 ms budget unchanged). One tooling release build
  (exit 0, exe covers the final tree), **67 combinations** all exit 0 with clean stderr, **10 CLI**
  calls all exit 0, **19/21 structural assertion groups PASS**, 8 new capabilities functionally
  PASS. Two strict FAILs — the bench first-run jitter and the ROUND4-pre-existing F16 split-column
  520×400 overflow — are not introduced by this batch. Evidence:
  `rune/target/unified-style-check/out/ROUND5_REPORT.md`. Structural evidence only — not
  human-visual or real-device.
- **ROUND4 (agent-356, HEAD `028eaeee`, 529 tests / 67 combinations; historical)**: 17/19 assertion
  groups; its new bulk-colour 520 overflow was fixed in this batch (`652e7a53`) and verified at
  zero; the F16 split-column 520×400 overflow was already recorded as pre-existing there (§5.2,
  rect byte-identical to ROUND5). Evidence: `rune/target/unified-style-check/out/ROUND4_REPORT.md`.
- **ROUND3 (agent-347, HEAD `761a5624` at start / `61f47600` sealed, 507 tests / 57 combinations;
  historical)**: gates green, 67/67 assertion groups, API 29/29, five new capabilities PASS.
  Evidence: `rune/target/unified-style-check/out/ROUND3_REPORT.md`.
- **ROUND2 (HEAD `761a5624`, 487 tests / 58 combinations; historical)**: 67/67 structural assertions
  and API 29/29; superseded by ROUND5.
- **ROUND37_FINAL unified verification (agent-266, HEAD `03255ed7`; historical, superseded by
  ROUND5)**: all three gates green — `fmt` 0, `clippy -D warnings` 0, `cargo test --workspace` **360 passed
  (119 app + 241 core)** — one tooling release build (exit 0, 10.85 s), 24 combinations reused
  from one exe all exit 0 with 29 structural assertions PASS (viewport, `warnings=[]`, zero
  horizontal overflow, ten content types, 7 tabs, 29 nav, overlay/Ctrl+F/save-as-new, Chinese
  i18n strings), CLI `stats`/`list`/`import` round-trip/`backup-create`/`backup-inspect` all PASS
  on an isolated data root. `npm format:check` exit 1 was due only to the untracked
  `pnpm-lock.yaml`, not HEAD content. Structural evidence only — not human-visual or real-device.
- **ROUND36_FINAL unified verification (agent-241, HEAD `97f7ba45`; historical)**: all three
  gates green — `fmt` 0, `clippy -D warnings` 0, `cargo test --workspace` **307 passed
  (96 app + 211 core)** — one tooling release build (exit 0, 8.91 s), 22 combinations reused from
  one exe all exit 0 with 22 structural assertions PASS (viewport, `warnings=[]`, zero overflow,
  12 rows / 7 tabs / 29 nav / 12 colour markers / overlay state), CLI `stats`/`list` output
  assertions 4/4 PASS, and the default-token 10k-row frame budget PASS (<16 ms; all batches p99
  <16 ms, over budget 0). **Not covered (not FAIL):** density + font-size ThemePack on 10k rows
  (§4) and F58 onboarding overlay display/Dismiss (§5, headless-shielded). This verdict covers
  committed HEAD `97f7ba45` **only**; the subsequent single frame-budget variant test at
  `25267271` and the uncommitted round-37 source files above are not included. Evidence:
  `rune/target/unified-style-check/out/ROUND36_FINAL_REPORT.md`.
- **ROUND35_FINAL unified verification (agent-219, HEAD `cfed9726`; historical)**: all three
  gates green — `fmt` 0, `clippy -D warnings` 0, `cargo test --workspace` **273 passed
  (70 app + 203 core)** — one tooling release build (exit 0), 19 combinations reused from one exe
  (main 730×700 dark/light, settings 720×560, float 320×180, detail overlay/close/Esc, favorite
  row + filter, currency/date value, copy-text, five settings cards) all exit 0 with 21 structural
  assertions PASS, and CLI `stats`/`list` output assertions 4/4 PASS. This verdict covers committed
  HEAD `cfed9726` **only**; the seven uncommitted round-36 source files listed above are not
  included. Evidence: `rune/target/unified-style-check/out/ROUND35_FINAL_REPORT.md`.
- **FINAL3 unified verification (agent-131, HEAD `3865cd23`; 173 tests at HEAD `4831af34`, historical)**:
  all three gates green — `fmt` 0, `clippy -D warnings` 0, `cargo test --workspace` **173 passed
  (46 app + 127 core)** — plus one tooling release build (exit 0). One tooling release exe reused across a
  7-combination batch plus 1 supplementary text-detail overlay combination (main 730×700 dark/light,
  detail overlay for folder + plain text, Close/Esc dismissal, settings 720×560, float 320×180):
  all exit 0, exact viewport, `warnings=[]`, zero horizontal overflow, ten content types, six filter
  tabs, 29 settings nav keys, overlay detail contract 8/8. Search-suggestion UI, runtime theme
  toggle and settings-search empty state each got a runtime structural check. Evidence:
  `rune/target/unified-style-check/out/FINAL3_REPORT.md`.
- **Round-28 unified verification (agent-105, HEAD `2393166e`)**: all five gates green — `fmt` 0,
  `clippy -D warnings` 0, `cargo test --workspace` **128 passed (30 app + 98 core)**, both release
  variants build. One tooling release exe reused across a seven-combination batch (main 730×700
  dark/light, 1280×900 dark, 520×400 dark, selected-row detail, settings 520×400 / 720×560): all
  exit 0, exact viewport, `warnings=[]`, zero horizontal overflow, ten content types, six filter
  tabs, 29 settings nav keys, detail meta nodes. Evidence: `rune/target/unified-style-check/out/FINAL_REPORT.md`.
- **Round-21 final verification (agent-70, HEAD `d32abc9d`)**: all five gates green — `fmt` 0,
  `clippy -D warnings` 0, `cargo test --workspace` **118 passed (27 app + 91 core)**, both release
  variants build. Headless with a 10-row fixture and 198-character data root: `history rows=10
error=None`, all ten content types, zero bounds overflow, `warnings=[]`, no settings/float
  contamination. Evidence: `rune/target/agent70-evidence/`.
- **Round-12 memory measurement (agent-42, read-only)**: on the same machine/toolchain, a 10-row
  fixture snap with a long isolated data dir reached a steady **~60 MiB private working set**
  (two runs: 60.5 / 59.7 MiB, commit ~87 MiB) versus the M1 baseline 43 MiB private / 72.6 MiB
  commit. GPU init improved (88–97 ms) and steady first frame returned to ~17.4–17.7 ms.
  The +17 MiB was subsequently **attributed** by agent-48's controlled experiment (three
  independent processes per scenario): selecting an image row starts ImageCache's four decode
  workers (4 × 8 MiB stacks, ~4 MiB committed each — `rune-core/src/task/pool.rs:21`), giving
  WS 52.1→69.1 MiB and commit +16.6 MiB; an invalid path and a 1×1 PNG give the same increase, so
  it is the worker pool, not bitmap pixels. History (10 rows) and the inventory JSON are <1 MiB;
  the rune-kit syntax tables are **not compiled** (`default-features=false`, only `markdown`
  enabled). The cache handle is now created lazily and dropped on every selection-clear path
  (select, filter, delete, DB toggle),
  which is correct but **does not itself reclaim the 17 MiB**: Rune's decode threads live in a
  process-global pool (`task/pool.rs`: keep=2 workers permanently, others linger 10 s), independent
  of the `ImageCache` handle. A real reduction requires an upstream Rune change (smaller 8 MiB worker
  stacks, or `task_pool_keep_threads(0)` with app-wide side effects). This distinction is recorded
  honestly — no saving is claimed for the handle drop.
- **Round-9 final verification (agents 28–32)**: `cargo test --workspace`
  **115 tests pass (27 app + 88 core)**, zero failures; `fmt` 0 and `clippy -D warnings` 0.
  Headless gates were previously
  verified on the round-8 tree (109 tests); round 9 added pure-logic tests (update decisions,
  multi-monitor geometry, colour detection, signals de-duplication) plus an app test, with no UI
  or window-visibility changes after that headless run.
- **Round-8 final verification (agent-27)**: all five gates green — `fmt` 0,
  `clippy -D warnings` 0, `cargo test --workspace` **109 tests pass (26 app + 83 core)**, both
  release variants build. Headless run with a 10-row fixture logged `history rows=10 error=None`;
  the 730×700 tree had zero overflow nodes, all ten fixture labels, no settings/float contamination
  of the main-window snap, and `--window settings --tree` found `nav-storage_paths` (the headless
  visibility fix works). Evidence: `rune/target/final-verify/evidence-20261205/`.
  The test count rose from 97 as round 8 added streaming-asset-verification, file-set classification,
  text-editor reuse and virtual-row regression tests.
- **Post-refactor re-verification (historical)**: all five gates green with 97 tests; the drop from
  99 to 97 was intentional (the duplicate hand-written `SettingDef` model was removed). Evidence:
  `rune/target/verify-agent14-20261205/`.
- **agent-14 independent re-verification (pre-refactor baseline)**: all five gates green with
  **99 tests pass**, plus a headless long-path fixture run with **zero overflow nodes** and all ten
  content types present. Evidence: `rune/target/verify-agent-20261205/out/`. This run also
  established that total commits from the v1.8.6 fork point are **30** (including the four
  `docs[rune]` planning commits), and that the debug binary is `clipboard-rune.exe`, not
  `clipboard-app.exe`.

Latest runtime / fixture facts worth retaining:

- **Authoritative full run: 722 tests (377 app + 344 core + 1 bench) at ROUND15 HEAD `872afa8e`
  (current tree HEAD `f7598fab`, 740 tests)** (agent-434, `ROUND15_REPORT.md`): 75 combinations,
  98/98 tree assertions, 77-tree global scan zero violations, one build; no product FAIL. Older
  totals (ROUND5 562, ROUND4 529, ROUND3 507, ROUND2 487, ROUND36_FINAL 307, ROUND35_FINAL 273,
  173, 144, 128, 118, 115, 109, 97, 94, 90, 83, 79, 76, 75, 50, 45, 37, 27, 17) are historical
  and intentionally omitted.
- **Headless long path**: zero overflow nodes; the settings status-bar originally printed a full
  absolute data path and overflowed the 730 px window. Fixed by showing a short suffix with a
  regression test; `rune/target/agent12-longpath/` holds the post-fix snap + tree.
- **History fixture**: `history rows=10 error=None`, all ten presentation labels present.
- **Fixture count**: ten types (plain text, URL, HTML, RTF, Markdown, code, color, image, three
  files, folder), generated by `rune/scripts/make_fixture_db.py`.
- **Headless in release — pitfall + fix (still valid)**: Rune's agent flags compile in only under
  `any(feature = "tooling", debug_assertions)`; `clipboard-app` depended on `rune.workspace = true`
  without features, so a plain `--release` build silently ignored `--snap`/`--tree` (earlier headless
  gates had all used a debug exe). `clipboard-app/Cargo.toml` declares
  `headless-tooling = ["rune/tooling"]`; Cargo feature unification lets the downstream crate enable
  `rune/tooling`, so `rune/Cargo.toml` needs no change. Measured (Windows 11, toolchain 1.99.1,
  pinned Rune `10feeb1f…`): plain release with `CLIPBOARD_RUNE_HEADLESS=1` produced no files and
  timed out at 45 s; feature release with `CLIPBOARD_RUNE_FIXTURE_DB` exited **0 in ~1 s**, writing
  `feature-snap.png` **136,383 bytes** and `feature-tree.json` **97,469 bytes** containing all ten
  fixture labels (evidence `rune/target/headless-tooling-verify/out/`); a plain release rebuilt
  afterwards was **34,399,232 bytes** vs the feature exe's **34,413,056 bytes** and still timed out
  on `--snap`/`--tree` — confirming no side effect on the ordinary shipping build. Headless snap is
  therefore available in debug and in release built with `--features headless-tooling`; a plain
  release cannot serve those flags by design (shipping size/behaviour unchanged).

### F51 real performance / memory probe (Windows process-level)

This is the authoritative **real-probe** data for the F51 statistics view; it is process-level,
measured on this machine with Win32 `GetProcessMemoryInfo` / `Get-CimInstance`, not extrapolated.
Evidence: `ROUND12_REPORT.md` / `ROUND13_REPORT.md` under
`rune/target/unified-style-check/out/` (gitignored).

- **Memory (F51 "Statistics" card)**: `memory.current-working-set` = **12.0 MiB** and
  `memory.current-private-bytes` = **2.4 MiB** (ROUND13, HEAD at that round); `process-details`
  mirrors both values ("Private commit 2.4 MiB / working set 12.0 MiB"). ROUND12 first observed
  11.9 MiB / 2.4 MiB. These are genuine `GetProcessMemoryInfo` readings from the headless Windows
  process — distinct from the larger idle/visible-window working-set figures in M0/M1/M7, which are
  sampled with a different fixture/lifecycle.
- **Startup (F51 "performance.startup-total" / "uptime")**: **2.6 ms**, a real probe from
  `main()`→`State::new` (`perf.rs:163-190`, per ROUND13).
- **Search timing (F51 "search-input"/"search-average"/"search-count"/"search-p95")**: the
  headless F51 verification process ran no settled query, so the card honestly shows
  `Preview: not measured` for all six performance fields. The real-ms formatting path is covered by
  a source UT (`secondary/info.rs:814-887`, `timing_performance_field` with
  `TimingMetrics{ startup_ms: 120.4, last_search_ms: 0.8, search_average_ms: 1.24,
search_p95_ms: 3.5, ... }`); a `None` sample correctly yields `not measured`. **No search latency
  number is claimed for the headless F51 process.**
- **Search P95 bench (F15 / `search_p95_bench.rs`)**: the 80k-fixture bench enforces a **300 ms
  debounce budget** (`P95_BUDGET_MS = 300.0`), with the product's stated yardstick being 300 ms
  debounce + 16 ms frame budget. ROUND5's first run hit a jitter outlier (wildcard p95 452.20 ms,
  exit 101); reruns measured OVERALL p95 **58.60–81.41 ms** (same order as the user's 66.58 ms),
  and HEAD `78897c98` stabilised the test with best-of-3 sampling at an unchanged 300 ms ceiling.
  ROUND12/ROUND15 gates ran the bench green. The product-facing 50 ms figure appears as a per-query
  budget reference in the bench design; the enforced ceiling is 300 ms — do not present 50 ms as a
  separately measured result. F15 remains `unverified` for equivalence (LIKE full-scan is not the
  released Tantivy BM25), regardless of bench green.

Evidence paths below are **gitignored temporary artifacts** (`rune/target/` is ignored in
`.gitignore`); they are reproducible with the re-run commands in `rune/scripts/`. The scripts
present today are `make_fixture_db.py` (deterministic 10-row fixture DB) and `make_manifest.py`
(`latest.json` generator). The headless gate commands above are the canonical re-run recipe.

## M0 — skeleton, toolchain and baseline footprint

**Capability.** Independent `rune/` workspace, upstream `anomalyco/rune` pinned to
`10feeb1f400a778e59e28cee93051bdd126b814b`; all nine `[patch.crates-io]` entries resolve to the
same git source (no "patch was not used" warning). Tray shell + read-only config loading.

**Key evidence.** Windows 11 build 29712, Intel UHD Graphics 770 (integrated, shared memory),
28 logical processors, 32 GiB RAM; toolchain 1.99.1.

- Build: `cargo build --release -p clipboard-app` in `rune/`, 2 m 37 s, 29,095,936-byte
  `clipboard-rune.exe`. Workspace uses `codegen-units = 16` with `incremental = true` in release;
  a controlled A/B (agent-68) showed disabling it made the binary 186,880 B larger, so it stays on.
  The extreme release profile remains a GitHub-Actions-only concern (AGENTS.md).
- Measurement: `CLIPBOARD_RUNE_DATA_DIR` pointed at a disposable dir under `rune/target/`, sampled
  after 18 s with `Win32_PerfFormattedData_PerfProc_Process` + `Get-Process`; one process, no
  WebView children. Private working set **45.1 MiB** (≤ 60 MiB limit, pass), total working set
  99.0 MiB, private commit 75.2 MiB, 1 process. The 60 MiB limit in `rune_adaptor.md` §11 is on
  **private** working set (upstream examples measured 38.3–49.9 MiB); total working set is recorded
  alongside because §10.2 names `WorkingSet` as primary — do not compare the two bases with the
  released Tauri figure (423 MiB total, 53 MiB private) without saying which is meant. The preview
  is below the released build on both.
- Build note: `stacker` (a transitive Rune dependency for stack growth) compiles one C helper;
  MSVC `cl.exe` fails with D8050 when Cargo enables debug info, so this workspace sets
  `[profile.dev] debug = false`. Release builds unaffected; remove that setting if a future Rune
  revision drops the C helper.
- Reproduce (still valid):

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

**Unverified.** Tray icon: `Shell_NotifyIconW` returns Win32 error 5 (access denied) under the
agent sandbox, so the app logs `tray unavailable` and keeps running; tray activation needs a normal
desktop session (Hide/Quit buttons remain available). Not applicable at M0: 1,000-row scrolling,
IME input, settings panels, multi-window (later gates).

## M1 — read-only main path

**Capability.** Reads the released app's SQLite history read-only into a disposable preview profile;
virtualised list, search and detail with type badge + resource path.

**Key evidence.** Same machine/toolchain as M0. Build `cargo build --release -p clipboard-app`,
32 s incremental, 30,842,880-byte binary. Real-data smoke: released `storage/` copied into
`rune/target/release/storage/`; preview logged `history rows=1 error=None` without writing to the
released file. A first run failed with `Invalid column type Null at index: 7` because an older real
row has NULL timestamps; the reader now COALESCEs nullable text/int columns and a regression test
covers it.

- Memory at 12 s, isolated data dir, one process: **43.0 MiB private working set**, 105.6 MiB
  working set, 72.6 MiB commit — inside the M1 ≤140 MiB total / ≤60 MiB private targets.
- 10,000 synthetic rows: headless `Runtime` frame after three warmup frames took **<16 ms**
  (`ten_thousand_rows_stay_within_a_frame_budget`), confirming `virtual_rows` does not build the
  whole list. This is a frame-budget check, not a GPU-specific benchmark.
- Visual alignment (agent-100/101): main-window cards now match `ClipboardCard.svelte:809-822`
  (transparent at rest, transparent border, radius 7, Tauri padding 6/8/4), and the inline detail
  panel drops its card border/shadow/radius in favour of a flat `--bg-settings` surface with a
  single header divider (`DetailPanel.svelte:806-834`). Settings nav is a fixed 168px column with
  rest-transparent buttons and `text-primary` active labels (`StorageSettingsDialog.svelte:577/655/674`).
  Colour tokens were already byte-identical to `app.css`; these are layout/hierarchy fixes.
- Content classification entry: `clipboard_core::content::ContentType` classifies the ten released
  UI types (text/link/markdown/code/color plus storage image/file → resource) from stored signals,
  with unit tests. Colour detection accepts 3/4/6/8-digit hex plus `rgb(`/`hsl(` and rejects invalid
  hex; `FileSetKind` distinguishes single/multi-file/folder from parsed `metadata_json`.
- Virtual-row overflow fix: a user-observed overlap when selecting a multi-line row was caused by
  fixed 54 pt rows with `.wrap()` text (45–81 pt) painting over neighbours — not by `virtual_rows`
  reuse. Rune's `.truncate()` does not stop embedded `\n` from laying out multiple lines, so row
  text is now flattened to one line before truncating (the `label` keeps full text for a11y) and
  rows clip. A regression UT plus headless `--script` tree evidence (`rune/target/ui-agent-verify/`)
  show every selected row's text inside its own bounds, with zero overflow nodes. Detail-pane
  `content_signals()` reuses `FileSetKind::classify` for the folder flag instead of a second
  hand-written heuristic. Row text flattening (the overflow fix) now returns `Cow<str>`: the common
  single-line case borrows with zero allocation, and the flatten path writes one `String` instead of
  collecting a `Vec<&str>` first — this runs for every visible virtual row on every frame.
  `metadata_json` is parsed once on selection into `MediaState::files`; classification and the
  detail file list read that cache instead of re-parsing JSON on every rendered frame. These media
  fields now live in a dedicated `MediaState` alongside the earlier `SettingsState`, keeping the
  shared window state from drifting back into a single God object.

**Unverified.** IME composition in the search field: Rune's `TextEdit` has native IMM32 composition
support in the pinned revision, but a sandboxed session cannot type into a window; the M1 kill
criterion needs a normal desktop with a real IME. Tray remains blocked by `Shell_NotifyIconW`
error 5 as in M0.

## M2 — preview-owned write path

**Capability.** A **preview-owned** writable SQLite store (`clipboard_core::history_write`),
separate from the released database (ADR-06); the released file is never opened for writing. UI
switches between the read-only released view (M1) and the writable preview view (M2).

**Key evidence.** Semantics covered by unit tests against the released repository's write funnel:
dedup on `(kind, content_hash)` reuses a row and records reuse as `last_used_at_ms`; re-capture
revives a soft-deleted row; a user-authored `customTitle` survives re-capture; favorites are
monotonic on dedup but can be cleared explicitly; soft delete / restore; text edit; tags add/remove;
invalid input and missing/deleted rows are errors. UI actions: Switch DB, Capture, Favorite,
Delete, Restore — all refresh the list and report the outcome in the action bar.
`WriteStore::export_all()` (`history_write/export.rs::export_all()`) produces a read-only
`version/schema_version/format/items/tags` JSON snapshot (soft-deleted rows excluded);
`WriteStore::stats()` (`history_write/stats.rs::stats()`) returns total/deleted/favorite counts and
total bytes (i64). Neither is wired to a Tauri command, but the preview exposes a headless
`CLIPBOARD_RUNE_EXPORT=<path>` entry (`app/setup.rs::run_export()`) that writes the snapshot plus a
sibling `<stem>.stats.json` with no GUI side effects and a non-zero exit on failure; it resolves the
same `Paths::for_current_executable()` root as a normal launch, so `CLIPBOARD_RUNE_DATA_DIR`
isolation is honoured.

- **F59 export formats — three data-layer formats now implemented (degraded, not equivalent).**
  JSON is the `export_all()` snapshot above. `WriteStore::export_csv()`
  (`history_write/export.rs::export_csv()`, with `csv_field` in `history_write/schema.rs::csv_field()`;
  UTs in `history_write/export.rs`) emits RFC 4180 CSV with commas/quotes/newlines/formula prefixes
  escaped. `clipboard_core::export_text::render_plain_text()` (`export_text.rs:1-139`,
  registered in `clipboard-core/src/lib.rs:9`) reproduces the release framing — lazy
  `\clipboard-plain-text-v1` header, `\n---\n` separator, `---`/`\` escaping (4 UTs at
  `export_text.rs:84-139`) — and adds a title line per record. **Gap (verdict at `cfed9726`):** none
  of CSV/plain-text was wired to a file/CLI/UI entry — the headless `CLIPBOARD_RUNE_EXPORT` and
  `--cli export` wrote the JSON snapshot only, and there was no type/date/favorite filter or
  settings/action-bar export UI. Status stays `degraded`; do not read this as export parity.
  **Round-36 uncommitted work (pending re-verification):** `cli.rs:192-253` adds `export --format
json|csv|text [--favorite] [--kind <kind>]` routed through
  `WriteStore::export_all_with_filter`
  (`history_write/export.rs::export_all_with_filter()`) /
  `WriteStore::export_csv_with_filter` (`history_write/export.rs::export_csv_with_filter()`), with UTs
  in `cli.rs` and `history_write/export.rs`. These are source-only in the working tree, not in the
  273-test verdict.
- **F28 title rename (preview store only).** `WriteStore::rename_title()`
  (`history_write/store.rs::rename_title()`) changes the title and flags
  `metadata_json.customTitle = 1` so re-capture preserves it (UT in `history_write/store.rs`); the UI
  draft editor is `State::begin_title_edit()` / `State::cancel_title_edit()` /
  `State::save_title_edit()` (`app/detail.rs`), with the `m5-title-rename` / `m5-title-editor`
  controls (`view/ui_detail/editors.rs`), offered only on the writable preview store — the released
  DB stays read-only per ADR-06. Save-as-new was still missing at the historical ROUND36_FINAL
  verdict, so F28 remained `degraded` there.
- **Round-37 in-flight write-path capabilities (uncommitted working tree; no runtime verification).**
  `git status` shows these as uncommitted tracked/untracked changes; they are **not** in the
  307-test ROUND36_FINAL verdict: **F60 import** (`WriteStore::import_json` /
  `WriteStore::import_csv`, `history_write/import.rs::import_json()` / `import_csv()`, UTs in that
  module), **F61 metadata-only backup** (new `clipboard-core/src/backup.rs`,
  `create_metadata_snapshot()` / `validate_metadata_snapshot()`), **F28 save-as-new**
  (`WriteStore::save_as_new`, `history_write/store.rs::save_as_new()`, UTs in that module, bare
  `m5-detail-save-as-new` in `view/ui_detail/actions.rs`), and **F05 source-rule CRUD**
  (`app/source.rs::source_rules()` / `add_source_rule()` / `remove_source_rule()` /
  `save_source_rule_edit()`, UTs in `app/source.rs`). Source + unit tests only; do not claim verified.
- **Round-36 uncommitted write-path work (F27/F08/F23; pending re-verification).** In the working
  tree only, `WriteStore::delete_permanently` / `empty_recycle_bin`
  (`history_write/store.rs::delete_permanently()` / `empty_recycle_bin()`) add the real hard-delete
  escapes (live row, recycle row and empty-bin, cascading `item_tags`, gated by
  `State::ensure_writable()` in `app/write.rs`); `State::auto_retention_after_capture()`
  (`app/storage.rs`) makes a successful preview capture apply storage-limit retention automatically
  with a read-only-view guard; `WriteStore::all_tags()` (`history_write/tags.rs::all_tags()`)
  exposes the cross-item DISTINCT tag inventory for the settings card
  (`secondary/tags.rs::tags_manage_card()`).
  Source + unit tests only — **not committed, not covered by the 273-test verdict**.

**Unverified / out of scope.** Real clipboard listening and self-trigger suppression (platform
capture thread), HTML/RTF/image/file payload writes, and end-to-end A/B comparison against the
running Tauri app. M2's behavioural comparison is against the released repository source and its
unit-test semantics, not a live A/B run.

## M3 — settings, tokens and themes

**Capability.** Full settings inventory, editable values, navigation + search, theme-pack
import/export and live token application. No CSS engine, no selector support (ADR-08/09).

**Key evidence.**

- Inventory: generated from Svelte source with per-field line evidence into
  `rune/assets/settings-inventory.json` — **29 sections / 163 settings / 135 search templates**.
  Detail pane renders all 163 fields (editable toggles/selects; info/custom read-only) instead of a
  15-field subset; `capture_source` (search-only) and three sync sections (no search template in
  the released app) are present. `settings_search.rs` matches id/label/description/keyword, so nav
  filter searches real Chinese keywords and setting ids; falls back to the registry index if the
  embedded JSON is invalid.
- Registry + navigation: `clipboard_core::settings_registry` is a pure 29-route table (28 navigable
  - search-only `capture_source`) split into the three design batches (9/9/11), each with stable
    route id (field schema lives only in the generated inventory); tests cover uniqueness, batch
    inventory, search-only section, and inventory coverage. Settings window renders a clickable 29-route nav tree with active highlight
    and a detail pane; title-bar search filters by section id or label (case-insensitive), clearing
    restores all routes; the embedded inventory supplies 163 search entries including Chinese
    keywords from the released search templates.
- Editors: type-appropriate controls derived from the generated `FieldDef` — toggles, cycling selects, bounded
  numeric controls (per-key step/min/max, parsed from released panel source; 33 numeric fields now
  have real bounds instead of a guessed `0..1000`), 8-colour preset cycling with swatch. `FieldDef`
  (generated `settings_inventory.rs`, min/max/step + `validate()`) now gates **every** settings
  write; the old camelCase key→range maps never matched the 163 kebab-case generated fields.
  Path fields use Rune's native folder picker (`tx.open_folder`); text fields use one shared
  `TextEdit` with Edit/Save/Cancel (IME-safe, no per-field widget), both routed through the same
  validate→set→save path. Loading a hand-edited `settings.json` runs every known value through
  `FieldDef::validate`; invalid values are dropped and counted in the status bar, while unknown keys
  are preserved for forward compatibility. The 29-route table is built once behind a `OnceLock` and
  shared per frame instead of being reallocated on every settings search keystroke. The embedded
  inventory JSON is parsed once at startup and shared by the search index and the field schema
  instead of being deserialized twice. `ImageCache` is created on the first image selection rather
  than at startup, so a text-only session pays no decoder-worker or cache residency. Selects with no declared options (backend-owned enums)
  accept any non-empty string so a future value is not silently reset. Under headless gates both secondary
  windows are visible so their controls can be addressed by `--script`; normal launches still start
  with only the main window.
- Persistence: `SettingsStore` + stable dotted keys; `PreviewConfig::save_atomic` writes the
  preview's own `conf/conf.json` via temp-file + rename (ADR-06 separation — never the released
  directory), with missing/invalid override files falling back to schema defaults without blocking.
- Tokens: `tokens.rs` holds the full `app.css` colour-token set (36 colours) as overridable data,
  `ThemePack` JSON import/export (ADR-08/09), and a consistency test that fails if `app.css` gains
  or loses a variable; `NumberTokens` covers font-size/density. `State::palette()` resolves the
  config theme and applies `ThemePack.colors` overrides before main and settings/float trees build —
  unknown token names ignored; a unit test proves an applied `accent` override changes the real
  palette while unlisted tokens stay unchanged (closes ADR-01).
  **Round-36 uncommitted work (F66 palette-token completion; pending re-verification):** in the
  working tree `palette.rs:37,145` adds `placeholder`/`selection`/`favorite`/`scrollbar`/
  `modal_scrim` (plus `danger-color`/`warning-color`/`success-color`) to `Palette` and its
  `apply_pack()` mapping, with default-value and override UTs at `palette.rs:210-280`. These match
  `app.css`/`tokens.rs` names; source + UTs only, **not committed, not in the 273-test verdict**.
- Refactor (current shape): `settings.rs` holds only ten top-level sections + `SettingsStore`;
  `settings_registry.rs` is a pure route table; generated `settings_inventory.rs` is the single
  field schema; `SearchIndex::from_sections` indexes route ids and a test asserts every route exists
  in the inventory (net −268 lines). `main.rs` has one merged `impl State`; `SettingsState`
  consolidates the nine settings/theme fields (`section/query/values/path/index/inventory/theme_*`);
  `State.settings` is one field (21 `secondary.rs` call-site updates, no `Deref` magic).
  `project-structure.md` routing was updated in the same commit (documentation currency gate).
- Settled defects: >180 lines of unreachable settings code removed (`setting_row` and four hardcoded
  key→range maps); comments falsely claiming validation/persistence/deferred work corrected;
  `rich.rs`'s stale `allow(dead_code)` removed; status-bar data-path overflow fixed (see baseline).

**Unverified.** Cross-window broadcast of settings/theme changes to other open windows needs a
normal desktop session (headless `--tree` dumps one window at a time); the OS-level native folder
dialog and IME typing are intercepted by headless tooling. Runtime _reachability_ of the editors
was verified: agent-54 tapped `nav-storage_paths` and a path Browse button (file-dialog event
intercepted, written value checked in `settings.json`), and a text Edit/Save/Cancel flow (write-back
and cancel verified), and all 29 sections were swept at both 520×400 and 720×560 with zero
horizontal overflow nodes. Human-visual review of theme application: only numeric palette sampling
exists (see M7).

## M4 — multi-window and shortcuts

**Capability.** Three windows in one process sharing `State`: main, `settings` (720×560, min
520×400) and `float` (320×180, always-on-top, borderless), both opened hidden and live-synced;
tray `Settings` / `Quick panel` items call each retained `WindowHandle::open()`, and the main
toolbar has `Settings` / `Quick` buttons using the same handles (no tray needed). The float panel
shows the 100 most-recent rows in a scrollable list with click-to-copy.

**Key evidence.**

- Verified three windows coexist: after launching the release binary, Win32 `EnumWindows` found
  top-level HWNDs titled `Clipboard` (visible), `Clipboard — Settings` and `Clipboard — Quick`
  (both hidden); process stayed alive at 86.4 MiB working set — direct evidence, not inference.
- Shortcut coverage (USER_GUIDE:92-95,110): Enter/Ctrl+Shift+C copy the detail, Delete/Backspace
  soft-delete, Ctrl+Home/End jump to list boundaries, Ctrl+1..5 pick the first five toolbar filters,
  Ctrl+G toggles favourite — 2 routing UT, 30/30 app tests. Wide chords (Alt+1..7, Ctrl+F/T/S/A)
  and F30 "activate previous window" need platform APIs or a new UI state machine and are not bound.
- Geometry: `clipboard_core::geometry` restores window rects with the released build's 730×500
  minimum and work-area clamping; saved bounds come from `conf.json` and are clamped to current
  displays so a window saved on a large monitor cannot reopen off-screen (unit tests cover
  partial, undersized, offscreen, second-monitor and closest-monitor cases).
- Shortcut: startup global shortcut with a stable portal id (`com.clipboard.desktop.rune.show`);
  its handler shows/focuses the main window via stored `AppHandle`; registration errors (e.g.
  `ShortcutError::Conflict`) are read in `on_ready`, logged, and surfaced in the status bar as
  `Shortcut conflict: ...` instead of swallowed. **Fixed a real coexistence defect**: `Alt+C`
  made startup fatal (`rune: shortcut is already registered`, owned by the released app); the
  preview now defaults to `Ctrl+Alt+Shift+C` with a `CLIPBOARD_RUNE_SHORTCUT` env override — a
  normal desktop smoke run logged `[m4] global shortcut registered` and stayed alive.
- **F63/F64 headless side doors (degraded, not equivalent).** Both run **before** GUI/window/tray/
  shortcut/single-instance setup and are documented in `rune/README.md` §§3/5. At the historical
  ROUND36_FINAL HEAD `97f7ba45` the `--cli` subset printed the **release-aligned** format: `list`/`search` produce
  `[id] title - text` (text truncated to 80 chars, `cli.rs:261-305`) and `stats` produces
  `total clipboard items: N` via `HistoryReader::item_count` (`cli.rs:279-291`); ROUND35_FINAL ran
  both against an isolated fixture and asserted 4/4 output checks (`ROUND35_FINAL_REPORT.md` §5).
  `copy`/`paste` still return explicit unsupported diagnostics — no platform clipboard write is faked.
  `CLIPBOARD_RUNE_API_HEALTH` (`api.rs`) now starts a loopback API with 5 read-only GET endpoints
  (`/health`, `/items`, `/items/deleted`, `/search`, `/export`) and 3 ADR-06-gated preview write
  endpoints (`DELETE /items/{id}`, `DELETE /items/{id}/permanent`, `POST /items/{id}/restore`). A
  Bearer token comes from `CLIPBOARD_RUNE_API_TOKEN` (env first) or the preview store key
  `api.token`; `api.port` in the same store fixes the bind (no env override). `rune/README.md` §5
  carries the current-source contract. All routes still fail closed on loopback `Host`/anti-`Origin`,
  and write routes answer 403 without the ADR-06 gate. F64's Bearer gate is committed; API 29/29 was
  verified in ROUND2/ROUND3 (historical — ROUND5 did not re-run the API matrix, only the 10 CLI
  calls); this paragraph claims no live process-level check.
  **Round-37 CLI/API additions (now committed; ROUND5 CLI-verified).** `import <path>
[--format json|csv]` and `backup-create` / `backup-inspect` are in the current tree and covered by
  ROUND5's 10-call CLI batch (import→export round-trip 3/3, `backup_kind: metadata-only,
item_count: 3`). `backup-create` writes only an **F61 stage-A metadata-only snapshot**
  (`clipboard-core/src/backup.rs`) — no image/file resource bytes and **not restorable**;
  `backup-inspect` only validates metadata. F61 stage B (`create_backup_zip` + 13 UTs) has no CLI/GUI
  entry — stage C/D are not done. The `CLIPBOARD_RUNE_TZ_OFFSET_MINUTES` env (committed at
  `5d009641`) is parsed by `parse_tz_offset_minutes()` (`main.rs`) and injected into date-phrase
  search via `State::refresh()` (`app/history.rs`), but got no dedicated headless runtime check.
  **Committed at `cfed9726` (F26 Favorite filter):** a 7th filter tab `m1-filter-Favorite` is
  driven by `HistoryFilterKind::Favorite` (`main.rs`) and rendered by
  `view/filter.rs::filter_toolbar()`; `State::refresh()` (`app/history.rs`) narrows the list across
  all storage kinds via the `favorite_only` parameter. ROUND35_FINAL verified the tab and
  favorite-row star keys structurally (19-combination batch).

**Unverified.** Tray icon activation: `Shell_NotifyIconW` error 5 under the sandbox; windows are
opened via tray menu in code, but that click path needs a normal desktop session. Login item is
not implemented. The CLI/health side doors have unit-test and contract evidence only, no live
process-level runtime proof.

## M5 — rich-content rendering

**Capability.** Ten-type detail rendering wired to real Toolbar filter tabs, with worker-backed
image preview and deterministic headless fixture.

**Key evidence.**

- Classification: `ContentType` covers the exact ten types in `rune_adaptor.md:606` (text, link,
  html, rtf, image, multi-file, folder, color, code, markdown) with `ContentSignals` carrying
  storage kind, html/rtf presence, file count and folder flag. Classification prefers stored
  signals over text-shape heuristics so a Markdown-looking file list is still classified by what it
  is. The earlier six-type `detect()` remains as a text-only convenience for the detail badge
  (6 tests). `HistoryReader::detail` exposes `kind` and `resource_path`, and detects
  `html_content`/`rtf_content` via `PRAGMA table_info` to expose `has_html`/`has_rtf` (legacy
  profiles without those columns still load — same lesson as the NULL-timestamp fix).
- Rendering: `rune-kit` (same pinned rev, `default-features = false`, `markdown` feature) + `rich.rs`
  helpers — `markdown_el` (`MarkdownStyle::neutral`, no full `Kit`), `code_el`
  (`syntax::highlight` + `SyntaxTheme::spans` + `rune::rich`), conservative `language_hint`. API
  survey in `dsh/rune-m5-rich-api.md`; gate design in `dsh/rune-m5-verification.md`. Wired view:
  Markdown via `rune-kit`, code via syntax highlight + language hint, file lists via
  `parse_file_entries` showing only name/extension/size (never `original_path`), colour swatch,
  image preview retained. HTML/RTF remain plain text with an explicit degradation note — Rune has
  no renderer (ADR trade-off, not rich-text parity).
- File-list payload: `clipboard_core::file_entries` parses the released `metadata_json.files[]`
  camelCase payload, accepts the legacy `path` key, applies the frontend's name/extension
  fallbacks, returns empty for NULL/malformed metadata (never an error; 4 unit tests).
  `HistoryDetail.metadata_json` is exposed via the same `PRAGMA table_info` guard.
- Image preview: `ImageCache`-backed; `AppSpec::setup` receives Rune's `Waker` and builds the cache;
  selecting an `image` row calls `file_scaled(path, 320pt, scale)` on Rune's worker (no file I/O on
  UI thread), painted with `pixels_fit(..., SurfaceFit::Fit)`.
- UI layout: main window restructured into Tauri-equivalent bands — 52px search header, 38px filter
  toolbar, list/detail split, write-action bar, 32px status bar; settings window got 168px grouped
  nav + detail cards + status bar. M1/M2/M3 functions preserved; 10k-row frame test stays green.
- Filter backend: `HistoryReader::list_filtered(query, favorite_only, kind, limit)` adds
  storage-kind filtering matching the Tauri Toolbar groups (All/Text/Links/Images/Files);
  `State::active_filter` + `set_filter` drive it and reset selection on change (2 app tests).
  `State::content_signals()` converts the selected `HistoryDetail` into `ContentSignals`; the
  former `set_filter` dead-code warning is gone.
- Headless gate: `CLIPBOARD_RUNE_FIXTURE_DB` (honoured only with `CLIPBOARD_RUNE_HEADLESS=1`) +
  `rune/scripts/make_fixture_db.py` write 10 rows covering all ten presentation types (plain text,
  URL, HTML, RTF, Markdown, code, color, image, three files, folder), closing the G3 gap with a
  deterministic fixture that can never redirect a normal launch. `CLIPBOARD_RUNE_HEADLESS=1` skips
  the single-instance lock and tray for headless gates. Verified: `history rows=10 error=None` and
  all ten labels in the tree; `rune/target/fixture/detail2.png` + `detail2.json` are structural
  evidence.
- **F11 date-phrase search (degraded).** `clipboard_core::history::parse_relative_date()`
  (`history.rs:435-508`) resolves 昨天/今天/本周/上周/本月/上月 plus English synonyms to half-open
  time windows; `find_date_phrase()` (`history.rs:514-530`) consumes two-word "this/last week/month"
  phrases, and `list_filtered_at` applies them to `created_at_ms` (UTs `history.rs:583-813`,
  including `month_phrases_filter_created_at_in_sql` at `:735`). **Committed at `cfed9726`**
  (`62400b86`, core only): `parse_relative_date_at` / `find_date_phrase_at` /
  `list_filtered_at_offset` (`history.rs:129-160,466-599`) accept a caller-injected local UTC offset
  (e.g. `+480`) and compute local-calendar day/month boundaries, matching the release's
  `startOfDay`/`startOfMonth` with a fixed offset (no DST table); UTs at `history.rs:670-749`.
  **Wired path (current source):** the GUI refresh (`State::refresh()` in `app/history.rs`) reads
  `CLIPBOARD_RUNE_TZ_OFFSET_MINUTES` via `effective_tz_offset_minutes()` (`main.rs`) and calls
  `HistoryReader::list_filtered_at_offset()` (`clipboard-core/src/history.rs`), so the caller-injected
  offset now reaches the runtime query; the bare `list_filtered()` UTC wrapper remains only on the
  CLI path. **Remaining gap:** no Chinese word segmentation. Automatic local-offset detection now
  uses chrono's safe `Local` API in `effective_tz_offset_minutes()` (`main.rs`): a valid env value
  wins, otherwise unset/blank/malformed values fall back to the machine's current local offset (not
  0), sampled as a fixed value with no DST table. There is still no dedicated headless runtime
  check of the injected-offset behaviour.
- **F02 date/currency recognition + quick action (committed at `cfed9726`, `9282f188`).**
  `clipboard_core::content::detect_date_or_currency()` / `ValueKind` (`content.rs:282-332,441-470`)
  recognise a standalone date (`2024-01-15`, `2024/1/5`, `2024年01月05日`, `DD/MM/YYYY` with
  calendar-validity checks) or currency (`¥ $ € £` and `USD/CNY/EUR/GBP/JPY` prefix or suffix),
  rejecting malformed/ambiguous values (UTs `content.rs:780-877`). The plain-text detail layers a
  quick action via `view/ui_detail/presentation.rs::value_copy_label()` /
  `value_copy_feedback()`: a date gets "Copy date", a currency gets "Copy amount", both copying the
  trimmed text with `copied date`/`copied amount` feedback (UTs in `view/ui_detail/presentation.rs`).
  Bare dates/currency stay plain text, not a new presentation type.
  ROUND35_FINAL exercised both value-combinations structurally (currency/date fixture rows,
  `m5-value-copy` + Copy amount/date in the 19-combination batch).
- **F16 detail overlay (degraded).** The detail panel is now a Tauri-parity **right-anchored 75%
  overlay popup** rather than a permanent split column: the list owns the full width and
  the `m1-detail-overlay-hidden` key replaces the overlay when closed (`view.rs::view()`), the panel
  is the root's last child so it paints above normal flow (`view/detail.rs::detail_overlay()`,
  `m1-detail-close` in `view/detail.rs`), and `app/input.rs::on_key()` peels Esc one layer at a time
  (detail overlay → selection → filter → window hide). FINAL3
  verified at 730×700: default full width with no permanent detail, click → overlay panel
  `[182.5,0,547.5,700]` with left 25% visible, Close and Esc both dismiss; 8/8 tree assertions PASS.
  **Gap:** only the overlay mode exists — side-by-side split mode and slide-in animation are not
  implemented, so this stays `degraded`.
- **F14 search-suggestion UI (degraded).** Pure model `clipboard_core::search_suggestions::suggest()`
  (`search_suggestions.rs:1-163`, 8-cap, case-folded dedupe) is wired into a window-clamped dropdown
  `m1-search-suggestions` (`view/search.rs::suggestion_panel()`) with click-to-accept and Esc
  light-dismiss. FINAL3 runtime: tap `m1-search` → type `fix` produced `m1-search-suggestions` +
  `m1-suggestion-fixture`; empty query shows `m1-search-suggestions-hidden`. **Current source:** the
  dropdown now feeds real pools — `view/search.rs::suggestion_pools()` derives app/tag pools from
  loaded rows and `State::search_history()` supplies recent applied queries. **Remaining gap:** no
  Tab/→/↑↓ keyboard navigation or inline suffix completion — not equivalent.
- **Theme toggle + settings-search empty state (runtime verified).** FINAL3 tapped `m1-theme-toggle`
  and saw root fill flip dark↔light with the button label following (in-memory only, config not
  immediately persisted); typing `zzzznotfound` into `settings-search` produced
  `settings-search-empty` / `-title` / `-hint` and hid the normal note. These are runtime structural
  checks, not human-visual sign-off.

**Unverified.** Human visual review of rendered PNGs (the harness model cannot view images);
rich-text HTML/RTF parity (no Rune renderer); OCR entry (no OCR dependency wired); F11 local-timezone
semantic parity and F16 split-mode parity (stated gaps above).

## M6 — update metadata and packaging contracts

**Capability.** Manifest contract foundation for the release/update path — parsing, validation,
version comparison, and a cross-language generator↔validator check.

**Key evidence.**

- `clipboard_core::update`: `latest.json` manifest parsing/validation (ADR-10), semver comparison
  including `2.0.0-rune.N` prereleases, three mirrored manifest URLs (GitHub / GitCode / CDN,
  ADR-13), rejects insecure URLs, bad SHA-256 hex and duplicate targets (5 unit tests).
  `Manifest::to_json_pretty()` validates before serializing and `load_from_bytes()` validates bytes
  from any mirror — the ADR-13 "same bytes everywhere" loop at the data layer.
- `rune/scripts/make_manifest.py` builds `latest.json` with the exact shape of
  `clipboard_core::update::Manifest` (https URL, 64-hex SHA-256, unique targets, `2.0.0-rune.N`).
  A real sample generated from a fixture asset is checked in as `rune/assets/sample-latest.json`;
  a Rust test parses and validates those Python-generated bytes — a real cross-language contract
  check, not just a matching schema claim. `--self-check` re-verifies digests/sizes against source
  assets after generation.
- `Manifest::verify_asset` / `verify_current_asset` reject a download before any installer starts:
  size mismatch, digest mismatch, unknown/missing asset and unsupported OS/arch all fail closed;
  uppercase SHA-256 is accepted consistently. `AssetVerifier` is the streaming counterpart for
  large installers (`stream_verifier`/`push`/`finish`, poisoned on any rejected chunk); a verifier
  is never reusable after failure. `current_release_target()` maps only supported OS/arch pairs
  to one of the three `RELEASE_TARGETS`.
- **Local packaging chain closed**: `rune/scripts/package_preview.py` stages a built binary into a
  byte-reproducible zip (fixed ZIP timestamps) and a checked `latest.json`. Independent verification
  confirmed identical zip SHA-256 across two runs, matching size/digest, tamper fail-closed, relative
  archive paths, and an `example.invalid` HTTPS placeholder that passes `Manifest::validate()`.
  The placeholder URL must be rewritten to the real release URL by CI before publishing.
- `UpdatePlan::resolve(current_version, source, manifest)` is the pure update decision: validate
  the manifest, compare versions, resolve the selected mirror's manifest URL and pick **only the
  running platform's** asset — it never offers another platform's installer. `download_url()` is
  `None` when no update applies, so the client cannot leak a stale download link.
- M6 data-layer end-to-end (agent-64): staging one built binary three times with the same
  `--base-url` produced three byte-identical `latest.json` (SHA `702fb241…`) and three identical
  zips (SHA `3ad95a27…`, 15,726,793 B); `verify_hashes.py --assets-dir` over the three copies
  returned PASS. This closes the local part of ADR-13; actual three-channel upload remains CI.
- `rune/scripts/verify_hashes.py` is the local ADR-13 gate: given two or more `latest.json` copies
  (local files or https URLs) it checks byte identity, preview-version/schema rules and, with
  `--assets-dir`, every asset's SHA-256 and size — fail-closed with a precise diff report.
- Packaging CI is a reviewed **draft only** in `dsh/rune-m6-ci-draft.yml` + `rune-m6-ci-notes.md`
  (PyYAML static check passed; no `v*` trigger; action pins reused from existing workflows).

**Unverified.** The packaged release itself and everything requiring real runners/credentials is
**not done and not claimed**: **NSIS installer, dmg bundle, deb, rpm, AppImage, GitCode sync and
CDN publish**; HTTP fetch itself, silent install, and the remote release CI. `verify_hashes.py`'s
https-URL mode is implemented but was only smoke-tested against unreachable URLs (fail-closed), not
a real three-channel download. Until M7 lands those gates, the released Tauri workflow remains the
shipping path.

## M7 — platform capability matrix, DPI/theme and packaging

**Capability.** Compile-time capability reporting for Windows, macOS and Linux plus the three ADR-11
release targets; `clipboard_core::platform::Capabilities` is shown in the settings window so a
preview binary self-reports which platform gates it can possibly cover.

**Key evidence (local, Windows only).**

- DPI/theme consistency: headless `--snap --size 730x700 --scale 2` produced
  `rune/target/fixture/light-2x.png` (141 KB); dark 1x produced `detail2.png` (98 KB). Both PNGs
  are **1460×1400 physical pixels** (730×700 logical points at 2× density) — Rune's `--size` is
  logical, as documented. Numeric pixel samples (PIL, no human visual claim): dark top-left
  `(27,27,27,242)` and centre `(30,30,30)` match `app.css` `--bg-app: #1b1b1b`; light top-left
  `(249,249,250,242)` and centre `(255,255,255)` match `#f8f8f9` / card white; alpha 242 ≈ 95%
  comes from `window_transparency`. Both trees contain all ten fixture rows.
- Multi-monitor geometry: `WindowRect::clamped_to` now makes two passes — leave the window where
  the user placed it if it is mostly visible on **any** work area, otherwise clamp into the area
  with the greatest overlap. The old first-miss clamp dragged a window living on a second monitor
  back to the first; two regression tests cover second-monitor placement (order-independent) and
  offscreen recovery into the closest monitor.
- Performance gates against `rune_adaptor.md` §10.1 (working set, main metric): idle/headless
  ~52 MiB sits in the 50–70 MiB target (cap 90); main-window visible ~108 MiB sits in the
  90–110 MiB target (cap 140); selecting an image peaks ~69 MiB, far under the 250 MiB large-image
  cap. **Not measured**: tray-hidden resident after 15 s, 1,000-row + thumbnails scenario, the
  settings-window delta (+15–25 MiB target). These remain `unverified`, not passes.
- Round-28 baseline (agent-107, HEAD `2393166e`): steady-state 62-frame run (fixture 10 rows,
  730×700 dark) measured cpu p50 **0.408 ms** / p95 **0.677 ms**, **0/61 frames over budget**;
  memory sampled at 5 s: private WS **59.98 MiB**, WS 107.75 MiB, commit 87.02 MiB. Same band as
  the historical samples; the parallel style/shortcut/export changes show **no regression signal**.
  No A/B isolation was run, so no "optimisation" is claimed. Evidence:
  `rune/target/unified-style-check/out/perf-REPORT.md`.
- Self-report is honest by construction: a compile-time capability is explicitly **not** runtime
  proof. Only Windows was compiled and smoke-tested locally.
- §12.2 partial structural evidence (agent-78): 10 headless combinations (main window dark/light
  at 730×700 / 520×400 / 1280×900; settings dark/light at 520×400 / 720×560) all produced a tree
  and snap with exact viewport, `warnings=[]` and no pollution keys. Four main-window combinations
  at 730×700 and 1280×900 had zero horizontal/vertical overflow; four settings combinations had
  zero horizontal overflow (vertical nodes are sidebar scroll content). The 520×400 main window
  exposed a status-bar horizontal overflow (`m2-action` right 696 > 520) — handed to a fix agent —
  and headless does **not** enforce `min_size` (a 520×400 request yields a 520×400 viewport despite
  `MIN_WIDTH=730`). This is structural only: no pixel diff, no golden baseline, no float window,
  and the theme was injected indirectly via config; it is **not** §12.2 visual sign-off.

**Unverified.** Do not let headless green stand in for any of these:

- **Packaging / distribution**: NSIS, dmg bundle, deb, rpm, AppImage, GitCode sync and CDN publish.
- **Real hardware**: macOS (Apple Silicon) and Linux (X11 + Wayland) tray, shortcut and
  transparent-window behavior. Per `docs/PITFALLS.md`, code behind `#[cfg(target_os = ...)]` is not
  compiled by a local Windows run; the matching CI job is the only real gate for those halves.
- **Human-eye visual review**: appearance at target window sizes/themes is not proven by type/build
  checks or numeric pixel samples; it needs rendered inspection on a normal desktop.

## Acceptance status (§12.1 functional equivalence)

An evidence-based audit (agent-77) ticked all 81 function points from the `README.md` feature table
and `docs/USER_GUIDE.md` main flows. The full matrix with per-row source, evidence, difference and
confirmation flag is in `dsh/rune-equivalence-matrix.md` (research output, not committed). The
**current** matrix counts (§2 of that file) are:

| Status     | Count | Meaning                                                                                      |
| ---------- | ----- | -------------------------------------------------------------------------------------------- |
| equivalent | 33    | implementation + UT/headless/documented evidence                                             |
| degraded   | 33    | implemented but reduced (e.g. Tantivy→SQL LIKE, HTML/RTF→plain text, CSS→tokens)             |
| missing    | 9     | no implementation (some OCR pipeline, platform clipboard FFI, installers, auto-update, sync) |
| unverified | 6     | code exists but no real-hardware/CI/visual evidence                                          |

**Current matrix:** `dsh/rune-equivalence-matrix.md` §2 records **equivalent 33 / degraded 34 /
missing 9 / unverified 6 = 81** (48 differences, of which 2 are ADR-approved and 46 still need new
confirmation). The older 10/44/21/6 split (at HEAD `4831af34`, 173 tests) and the intermediate
23/81 split (at `761a5624`) are **historical snapshots**, not the current baseline. Only a handful
of degradations are ADR-approved (ADR-01 CSS→tokens, ADR-05/06 spike swap, macOS notarisation).
**Conclusion: headless structural equivalence has grown substantially (33/81 equivalent), but the
Rune preview is still not a shipping replacement** — external gates (CI/credentials, real hardware,
IME, OCR, human-eye visual sign-off) remain open and "full rune_adaptor" is not yet met. Per Muu's
2026-12-08 direction, work continues Windows-only rather than freezing.

ROUND15 does **not** re-judge this matrix: its structural PASS results are functional/structural
evidence only, not an equivalence sign-off. F15 stays `unverified`, F10/F09 stay `degraded` (no
equivalent upgrade), F61 byte-backup stages C/D and the external C-class conditions are not closed.

### 2026-12-08 freeze decision — **REVOKED (historical snapshot)**

> **Revoked.** Muu's latest direction (2026-12-08): "do not freeze, continue the full scope, Windows
> only". The paragraph below is the original freeze decision retained as a historical record; it is
> **not** the current stance.

Per the user's 2026-12-08 decision ("apply all your recommendations"), the Rune preview was
**frozen as a spike — not a shipping replacement**; the original A choice is recorded in
[`dsh/rune-completion-decision.md`](../dsh/rune-completion-decision.md), and the locally closable
items had been exhausted by ROUND5. At that time **ROUND5 was the final authoritative structural
evidence** (`rune/target/unified-style-check/out/ROUND5_REPORT.md`): 562 tests, one build, 67
combinations, 10 CLI calls, 8 new capabilities functionally PASS; its only two strict FAILs were the
bench first-run jitter (rerun green, then fixed by best-of-3 at HEAD `78897c98` with the 300 ms
ceiling unchanged) and the ROUND4-pre-existing F16 split-column 520×400 overflow (contract-outside
debt, rect byte-identical). ROUND1–4, including ROUND37_FINAL (360 tests, 24 combinations at
`03255ed7`), remain historical only; the untracked `pnpm-lock.yaml` caused an environmental
`npm run format:check` exit 1, not a HEAD defect.
Ctrl+1..9 quick-copy now follows the released app's semantics in `app/input.rs` (committed after the
older freeze wording). The 10/44/21/6 equivalence split above was a historical snapshot and was not
re-judged by ROUND5: CI/packaging credentials, real-hardware platforms, IME, OCR and human-eye visual
sign-off remain `unverified`/`missing`. Headless structural evidence must not be read as visual or
real-device approval. ADR-05/06 keep the preview out of the release line.

**Current stance:** the freeze is revoked; work continues Windows-only toward the full scope.
Locally closable items keep converging (F61 backup chain, F37 OCR end-to-end, F04 rich text +
F01/F36 payloads, F77 autostart, F34 double-click, F30 paste, F53/F52/F56/F59/F64/F68/F18, F51 real
probe); external gates (CI/credentials, real hardware, IME, OCR engine/model, human-eye sign-off) are
**awaiting the user**. Headless structural evidence must not be read as visual or real-device
approval; ADR-05/06 keep the preview out of the release line.
