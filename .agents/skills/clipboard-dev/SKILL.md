---
name: clipboard-dev
description: Develop and maintain the Clipboard Desktop repository. Use for repository orientation, TODO audits, Svelte/Tauri feature work, frontend-backend contract changes, settings and theme UI work, storage/search/OCR/platform changes, verification, and minimal Git commits. Enforces direct-evidence completion, the approved main-page style, settings style gates, reference routing, lifecycle safety, and a mandatory skill/reference currency check before every commit.
---

# Clipboard Desktop Development

## Start every task

1. Read [references/maintenance-workflow.md](references/maintenance-workflow.md) completely before changing the repository.
2. Inspect `git status --short --branch`, recent commits, `TODO.md`, and the exact source and tests in scope. Preserve unrelated user changes.
3. Select the relevant references from the routing table below and read each selected file completely before editing its subsystem.
4. Treat current source, tests, configuration, and rendered/runtime behavior as authoritative. References are navigation aids and must be corrected when evidence disagrees.
5. Define one independently verifiable feature, fix, audit, style pass, or documentation update for the next commit.

## Non-negotiable principles

- Check a TODO only when direct implementation evidence and proportionate verification cover its full wording. A stub, setting, UI shell, similarly named symbol, or untested platform file is not completion.
- Preserve the approved main-page visual language. Do not redesign it unless the task explicitly requests a main-page redesign.
- Apply the settings style gate before any settings CSS or markup change. Reuse project-wide semantic variables and shared settings primitives.
- Protect local data first. Be conservative around migrations, cleanup, custom resource roots, self-trigger suppression, favorites, recycle-bin records, OCR, and derived search data.
- Keep parallel ownership non-overlapping. The primary agent owns shared integration files and final verification.
- Commit one verified minimal unit at a time; never mix unrelated cleanup into the same commit.

## Mandatory documentation currency gate — every commit

Before **every** commit, inspect the staged diff and decide whether `SKILL.md` or any file under `references/` must change. This gate is required even when the answer is “no documentation update needed.”

Update the matching reference in the same commit when the change affects any of these:

- routes, components, services, utilities, backend modules, or ownership boundaries;
- Tauri commands/events, TypeScript/Rust types, database/config schemas, defaults, or serialization;
- lifecycle, data-safety, search-cache, OCR, platform, or verification invariants;
- theme variables, project-wide styles, settings primitives, layout hierarchy, or an approved pattern;
- a recurring pitfall, workflow rule, or stable project preference.

Keep stable workflow and routing rules in `SKILL.md`. Put module-specific facts, signatures, examples, and style details in the relevant reference. Do not edit documentation merely to create churn, but never commit a known-stale skill or reference.

## Pre-commit hooks

The repository ships Git hooks in `.githooks/`, enabled per clone by `npm run hooks:install`
(`npm install` runs the same installer through `prepare`, and never fails an install). The hooks
watch the mechanical rules below; they do not replace the judgement ones.

Blocking checks:

- `commit-msg` enforces the gitmoji contract in "Commit message format": one leading emoji, a
  type from the mapping table, an emoji that maps to that type, a lowercase scope, and
  English-only text. Generated subjects (`Merge`, `Revert`, `fixup!`, `squash!`, `amend!`) are skipped.
- `pre-commit` rejects staged whitespace errors and conflict markers, Prettier violations in
  staged files, `cargo fmt` drift when Rust files are staged, a version bump committed together
  with anything outside the release artifact list, and a new or removed source module that
  arrives without any `.agents/skills/clipboard-dev/` change.

Advisory output (printed, never blocking): the references that probably need an update for the
staged source files, and the pre-release gate commands when a version bump is staged. Set
`CLIPBOARD_DOC_GATE=none` to waive the new-module documentation block for one commit.

`git commit --no-verify` bypasses both hooks and must stay a deliberate exception. TODO
evidence, one verified unit per commit, the documentation decision itself, and rendered, runtime
or platform verification remain human work.

## Reference router

| Task                                                                    | Read before editing                                                                                             |
| ----------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| Any repository change, TODO audit, verification, or commit              | [maintenance-workflow.md](references/maintenance-workflow.md)                                                   |
| Repository orientation, routes, directories, runtime surfaces           | [project-structure.md](references/project-structure.md)                                                         |
| Svelte component behavior or component ownership                        | [components.md](references/components.md)                                                                       |
| Frontend stores, invoke wrappers, mapping, or settings bootstrap        | [services.md](references/services.md)                                                                           |
| Database/config/type/IPC/event contract changes                         | [data-contracts.md](references/data-contracts.md)                                                               |
| Rust startup, workers, storage, search, OCR, privacy, platform, CLI/API | [backend-architecture.md](references/backend-architecture.md)                                                   |
| Any UI or CSS change                                                    | [css-theming.md](references/css-theming.md)                                                                     |
| Settings shell, panel markup, controls, feedback, or settings CSS       | [settings-panels.md](references/settings-panels.md) and [css-theming.md](references/css-theming.md)             |
| General setting fields, defaults, normalization, persistence            | [settings-reference.md](references/settings-reference.md) and [data-contracts.md](references/data-contracts.md) |
| Search pagination or cache behavior                                     | [search-cache-strategy.md](references/search-cache-strategy.md)                                                 |
| Global hotkeys, window shortcuts, keyboard config, or dispatch          | [hotkey-architecture.md](references/hotkey-architecture.md)                                                     |
| Reviewing a local/niche UI exception                                    | [niche_ui_style.md](references/niche_ui_style.md); treat it as a review queue, never as an approved pattern     |
| Agent workflow skills, vendored skill maintenance, or `docs/agents/`    | [project-structure.md](references/project-structure.md) and [AGENTS.md](../../../AGENTS.md) "Agent skills"      |

All skills for this repository (first-party and vendored) live under
`.agents/skills/`. DSH discovers this directory automatically: every
`<name>/SKILL.md` with valid `name` and `description` frontmatter appears in the
session skill catalog and is loadable with the `skill` tool. Only one level of
`SKILL.md` is discovered, so `references/` and other bundles stay linked from the
skill body.

The curated third-party set (`tdd`, `diagnosing-bugs`, `codebase-design`,
`code-review`, `domain-modeling`, `grilling`) is pinned to mattpocock/skills
`4ae2317ddb22b046e26455e4f9c9b3aaaf62212d`. `AGENTS.md` and this SKILL.md override
them whenever they disagree. Do not run their upstream slash commands or setup
wizard, and do not reformat the vendored files — `.prettierignore` excludes those
directories so upstream copies stay byte-for-byte comparable. When vendoring a new
one, copy the whole upstream skill folder (including `agents/openai.yaml`) unchanged,
list it in the `## Agent skills` block of `AGENTS.md`, and record the new upstream SHA.

Also read the focused project document when relevant: `docs/PITFALLS.md`, `docs/SEARCH.md`, `docs/OCR.md`, or `docs/DEFAULTS_AND_PRIVACY.md`.

## Cross-cutting change gates

- **Tauri contract:** keep command name, Rust arguments/result, frontend `invoke`, serde casing, error handling, and tests aligned.
- **Settings contract:** update TypeScript type, defaults, normalization/ranges, Rust config serde/defaults, UI, persistence, cross-window application, i18n, tests, and references as applicable.
- **Async settings contract:** a control bound to backend-loaded state must hydrate before it renders — a shared module-level store (`generalSettings`, `windowConfig`) or a load gate — never a placeholder default that the fetch later overwrites. Lazy settings panels are destroyed and recreated on every section switch, so a per-mount fetch makes the wrong value (and any toggle animation) flash on each visit. See [settings-panels.md](references/settings-panels.md).
- **Database contract:** update schema/migration, row mapping, repository behavior, derived search/OCR cleanup, recovery expectations, and tests.
- **i18n contract:** update `src/lib/i18n/locales/en.ts`, `zh-CN.ts`, `zh-TW.ts`, and `src/lib/i18n/types.ts` together unless the string is intentionally non-localized and documented.
- **Worker/listener contract:** retain stop signals, join handles, unlisten functions, and the unified shutdown path.
- **Platform contract:** separate shared behavior from per-platform implementation and degradation. Do not infer macOS/Linux completion from a compiled adapter or documentation scaffold. Code behind `#[cfg(target_os = ...)]` is not compiled by a local run on another OS, so its only gate is the matching CI job — see `docs/PITFALLS.md`.
- **Visual contract:** type/build checks do not prove appearance. Use structural comparison and, when available, rendered/runtime inspection at the target window size and theme.

## Verification commands

```powershell
npm run check
npm run test
npm run build
npm run test:rust
npm run lint:rust
npm run format:check
npm run verify
```

The local `verify` and `ci:local` gates include the frontend Vitest suite. The
Rust format, test, and Clippy scripts cover every Cargo workspace member, including the
Tauri-independent sync crate. During bug remediation, verify each minimal fix with only its
relevant unit tests (UTs), including cross-layer fixes; do not run the full Vitest suite, Cargo
workspace suite, or `npm run verify` between fixes. After all requested fixes are complete, run
`npm run verify` once as the final integration gate. Keep the per-commit formatting, hooks and
documentation currency gates. If an environment prevents a required runtime, visual, platform, packaging, or performance
check, report the missing evidence and leave the corresponding TODO unverified.

The pre-release gate runs `format` + `check` + `lint:rust` and does **not** build locally (see `.agents/skills/version-release/SKILL.md`); building happens remotely in the GitHub Actions `release.yml` workflow on tag push, so the local build profile stays fast.

## Local build and run model

Build profiles in `src-tauri/Cargo.toml` are split so local builds are fast and storage-light, and only the GitHub Actions release build applies extreme runtime optimization:

- `npm run tauri dev` — local dev run. `[profile.dev]` keeps dependencies unoptimized (opt-level 0, no debug symbols) with `incremental` + `split-debuginfo = "unpacked"`, so the cached target is reused and rebuilds are as fast as possible.
- `npm run tauri build` — local packaging. `[profile.release]` is likewise tuned for build speed and minimal cache (opt-level 0, `codegen-units = 256`, no debug info, `incremental = false`).
- GitHub Actions release — the only place extreme runtime optimization is enabled. `.github/workflows/release.yml` sets `CARGO_PROFILE_RELEASE_LTO=true`, `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1`, `CARGO_PROFILE_RELEASE_OPT_LEVEL=3` plus `RUSTFLAGS` (`target-cpu=x86-64-v3` on Windows/Linux, intentionally empty on macOS because `target-cpu=native` panics at compile time with ring 0.17.x, `-fuse-ld=mold` on Linux). Local builds are unaffected.
- CI checks (`ci.yml`, release `verify`) build with `--profile ci` (deps at opt-level 0) and use `sccache`, mold on Linux, and `cargo-nextest` for tests.

## Commit message format

Follow the gitmoji convention established by the earliest ~70 commits of this repository:

```
<gitmoji> <type>[<scope>]: <message>
```

- **gitmoji**: single emoji indicating the change category (see table below).
- **type**: lowercase change type matching the emoji (e.g., `feat`, `fix`, `docs`, `refactor`).
- **scope**: optional, lowercase, in **square brackets** (e.g., `[storage]`, `[settings]`, `[search]`).
- **message**: concise imperative description in **English only**. Chinese (or any non-English) descriptions are strictly forbidden — always write the message in English imperative (e.g., `add pagination`, `fix vertical centering`).

### Gitmoji mapping

| Emoji | Type     | Use when                                             |
| ----- | -------- | ---------------------------------------------------- |
| ✨    | feat     | new feature or capability                            |
| 🐛    | fix      | bug fix or correction                                |
| 📝    | docs     | documentation, roadmap, skill, or reference update   |
| ♻️    | refactor | code restructuring without behavior change           |
| 🎨    | style    | formatting, CSS, visual polish                       |
| 🚀    | perf     | performance improvement                              |
| ✅    | test     | adding or updating tests                             |
| 🔧    | chore    | tooling, dependencies, build scripts, CI             |
| 🎉    | chore    | initial commit / project bootstrap                   |
| 🗃️    | feat     | database / schema changes                            |
| 🔒    | feat     | privacy, security, permissions, defaults enforcement |
| 🔍    | feat     | search / index functionality                         |
| 🔌    | feat     | exposing commands / connecting frontend to backend   |
| 🔄    | feat     | synchronization, reload, outbox                      |
| ⌨️    | feat     | keyboard / shortcuts                                 |
| ⚙️    | feat     | configuration / settings                             |
| 💾    | feat     | storage / persistence                                |
| 📦    | feat     | packaging / dependencies                             |
| 🔎    | feat     | search / query / listing                             |
| 🏷️    | feat     | versioning / identification                          |
| 💬    | fix      | messaging / empty-state / user-facing text           |
| 🙈    | fix      | hiding / ignoring / suppressing                      |
| 📁    | feat     | file / directory organization                        |
| 📂    | feat     | directory / path support                             |
| 🔡    | fix      | text normalization / case handling                   |
| ✏️    | fix      | minor text / copy corrections                        |
| ⚡    | chore    | build / dependency addition                          |
| 🛠️    | feat     | tooling / utility commands                           |

### Examples

```
📝 docs[skill]: document commit message format convention
✨ feat[search]: add backend SearchResultCache and DB-level pagination truncation
🐛 fix[viewer]: finalize fullscreen refactor, a11y fix, cleanup old viewer route
♻️ refactor[css]: remove !important from actions-hidden and transfer-column
🎨 style[settings]: format code and minor cleanup across settings modules
🚀 perf[frontend]: cache virtual scroll heights, updateItem helper, named card handlers
```

## Commit discipline

1. Review `git diff` and `git diff --cached`; stage only the intended unit.
2. Run the relevant verification and the mandatory documentation currency gate.
3. Update matching TODO evidence in the same commit only when completion is directly proven.
4. Write the commit message in the gitmoji format described above — **message must be English only** (no Chinese). This is a strong constraint: any Chinese/non-English message is a violation and must be rewritten to English before committing, and existing history must be reworded to English without changing timestamps (`GIT_COMMITTER_DATE` preserved).
5. Recheck `git status` after committing and report verification plus any evidence gaps.

> ⚠️ **Strong constraint — English only:** All commit messages (including `feat`, `fix`, `style`, `docs`, etc.) must be written in English. Do not use Chinese for the message body. If a recent commit was made in Chinese, reword it to English immediately while preserving the original author/committer timestamps.
