# Release Process

## Quick Reference

```sh
# Normal release (bump version, generate changelog, tag)
node .agents/skills/version-release/scripts/release.mjs 0.2.0

# Semantic version bump
node .agents/skills/version-release/scripts/release.mjs patch       # 0.1.0 → 0.1.1
node .agents/skills/version-release/scripts/release.mjs minor       # 0.1.0 → 0.2.0
node .agents/skills/version-release/scripts/release.mjs major       # 0.1.0 → 1.0.0

# Dry run (preview without committing)
node .agents/skills/version-release/scripts/release.mjs --dry-run 0.2.0

# Re-generate changelog from current content (re-release same version)
node .agents/skills/version-release/scripts/release.mjs --regenerate 0.1.0
```

## Prerequisites

- Working directory must be clean (`git status` shows no changes)
- Pre-release gate passes: `npm run format:check`, `npm run check`, and `npm run lint:rust`
- Git remote is configured for push

## Branch model and release cadence

- `core` is the default, long-lived mainline branch. Pull requests and new clones target
  `core`; it should contain the released history.
- `vX.Y.Z` branches are short-lived integration/release branches cut from `core` (or from
  the previous release branch when a release train is still open). Finish the release work
  there, create the release commit and tag `vX.Y.Z`, push or fast-forward the result into
  `core`, then delete the version branch. A local branch must not keep the same name as an
  existing tag: `git rev-parse vX.Y.Z` becomes ambiguous when both `refs/heads/vX.Y.Z` and
  `refs/tags/vX.Y.Z` exist.
- Releases are local-only until the user pushes them; the script prints push commands for
  the checked-out branch using its disambiguated ref. When the release commit is on `core`,
  those commands are `git push origin refs/heads/core` and `git push origin refs/tags/vX.Y.Z`.
- Release cadence: patch releases (`x.y.z`) ship every 1–2 weeks for verified fixes and
  regressions. Feature work is batched into the next minor release (for example `v1.9.0`)
  instead of being mixed into patch releases. A release ships only after the pre-release
  gate, final `npm run verify`, and any platform-specific native evidence required by
  `TODO.md`.

## Release Flow

### 1. Pre-flight

The release script refuses to start unless the working directory is clean: the
release commit stages every changed path, so an unreviewed in-progress edit
would otherwise be tagged and shipped. Commit or stash first.

### 2. Pre-release gate

The local gate runs on the final tree; it does not build locally:

```sh
npm run format:check
npm run check
npm run lint:rust
```

The GitHub Actions `release.yml` workflow performs the build after the `v*` tag is pushed.

### 3. Version Bump

Updates version in four files atomically:

- `package.json`
- `package-lock.json`
- `src-tauri/tauri.conf.json`
- `src-tauri/Cargo.toml`

Can also be run standalone:

```sh
node .agents/skills/version-release/scripts/version.mjs 0.2.0          # to specific version
node .agents/skills/version-release/scripts/version.mjs patch          # semver bump
node .agents/skills/version-release/scripts/version.mjs --current      # show current version
```

### 4. Changelog Generation

Generates `CHANGELOG.md` from gitmoji commit messages since the last git tag. Commits are grouped by type:

| Section          | Commit Type      |
| :--------------- | :--------------- |
| ✨ Features      | `feat`           |
| 🐛 Bug Fixes     | `fix`            |
| 🚀 Performance   | `perf`           |
| ♻️ Refactoring   | `refactor`       |
| 🎨 Styling       | `style`          |
| 📝 Documentation | `docs`           |
| ✅ Testing       | `test`           |
| 🔧 Chores        | `chore`, `build` |
| 🌐 i18n          | `i18n`           |

Standalone usage:

```sh
node .agents/skills/version-release/scripts/changelog.mjs              # since last tag
node .agents/skills/version-release/scripts/changelog.mjs --all        # full history
node .agents/skills/version-release/scripts/changelog.mjs --from v0.1.0  # since specific tag
node .agents/skills/version-release/scripts/changelog.mjs --preview    # preview only
```

### 5. Commit & Tag

Creates a release commit and annotated tag:

```sh
git commit -m "🔖 chore[release]: bump version to 0.2.0"
git tag -a v0.2.0 -m "Release v0.2.0"
```

### 6. No local build

The release flow does **not** build locally — building is performed remotely
by the GitHub Actions `release.yml` workflow when the `v*` tag is pushed.
The pre-release gate is `npm run format:check` + `npm run check` +
`npm run lint:rust` only.

### 7. Publish

After successful build, push the branch that contains the release commit, then the tag:

```sh
git push origin refs/heads/<current-branch>
git push origin refs/tags/v0.2.0
```

The release script prints the exact disambiguated branch ref for the checked-out branch;
`<current-branch>` is `core` in the mainline flow. Push the branch first and the tag last,
because the tag triggers the release workflow.

Pushing the tag triggers the CI/CD pipeline (`.github/workflows/release.yml`) which:

- Builds for Windows (x64), macOS (arm64), Linux (x64)
- Intel macOS (x86_64-apple-darwin) is excluded: ort-sys ships no prebuilt ONNX Runtime for it
- Creates a draft GitHub Release with artifacts attached

The pushed `v*` tag also triggers `.github/workflows/ci.yml` on all three platforms.
Inside `release.yml`, the frontend and Rust verification jobs run in parallel alongside
the platform builds; the publish job waits for both verify jobs and every build leg.

## Special: Regenerate Mode

`--regenerate` re-releases the specified version with updated content:

```sh
node .agents/skills/version-release/scripts/release.mjs --regenerate 0.1.0
```

This is useful when:

- You've made changes and want to update the release artifacts
- The changelog needs to be regenerated from scratch
- You're iterating on a pre-release version

### No existing tag

If no tag for the version exists yet:

1. Keeps the current version (does not bump)
2. Re-generates `CHANGELOG.md` from the full commit history (`--all`)
3. Commits and tags normally

### Existing tag → auto drop from history

If a release commit and tag already exist for the version, the script automatically:

1. Detects the existing tag (e.g., `v1.0.0`)
2. Runs `git rebase --onto <parent> <tag-commit>` to **drop** the old release commit from history entirely
3. Deletes the local tag
4. Bumps to the target version, regenerates changelog from full history
5. Creates a fresh commit and tag

The old release commit is **removed from the Git DAG**, as if it never existed. All subsequent commits are rewired on top of the parent, preserving their timestamps and content. After pushing:

```sh
git push origin refs/heads/<current-branch> --force-with-lease
git push origin refs/tags/v<version> --force
```

## Version Management

### Version Sources

| File                        | Key        | Format      |
| :-------------------------- | :--------- | :---------- |
| `package.json`              | `.version` | JSON string |
| `package-lock.json`         | `.version` | JSON string |
| `src-tauri/tauri.conf.json` | `.version` | JSON string |
| `src-tauri/Cargo.toml`      | `version`  | TOML string |

All four must stay in sync. The `.agents/skills/version-release/scripts/version.mjs` script ensures atomic updates.

### Pre-release Versions

Semver pre-release tags are supported:

```sh
node .agents/skills/version-release/scripts/release.mjs 0.2.0-beta.1
node .agents/skills/version-release/scripts/release.mjs 0.2.0-rc.1
```

All releases start as draft releases in CI/CD; pre-release tags additionally get `prerelease: true` on publish.

A pre-release is published **without** becoming the repository's "latest" release: GitHub rejects `make_latest` for a draft or a pre-release ("Drafts and prereleases cannot be set as latest"), so the publish job only sends `--latest` for tags without a pre-release suffix.

## Rollback

If a release needs to be rolled back:

```sh
# Delete local tag
git tag -d v0.2.0

# Delete remote tag
git push --delete origin v0.2.0

# Revert to previous version
node .agents/skills/version-release/scripts/version.mjs 0.1.0
git commit -m "🐛 fix[release]: rollback to v0.1.0"
```
