#!/usr/bin/env node
/**
 * release.mjs — Release orchestration.
 *
 * Normal flow:
 *   1. Bump version across all configs
 *   2. Generate changelog from commits since last tag
 *   3. Verify RELEASE.md references the target version (exit for LLM to curate)
 *   4. Commit version files + CHANGELOG.md + RELEASE.md
 *   5. Create git tag
 *   6. Local-only: NO remote push — print the push commands for the user to run manually
 *
 * Regenerate mode (--regenerate):
 *   Before normal flow, drops the old release commit + tag from history via
 *   `git rebase --committer-date-is-author-date --onto <parent> <commit> <branch>`
 *   (preserving other commits' content and timestamps), then runs normal flow.
 *
 * Usage:
 *   node .agents/skills/version-release/scripts/release.mjs <version|patch|minor|major>
 *   node .agents/skills/version-release/scripts/release.mjs --regenerate <version>
 *   node .agents/skills/version-release/scripts/release.mjs --dry-run <version>
 */

import { execSync } from "node:child_process";
import { readFileSync, existsSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { argv, exit } from "node:process";

import { resolveBranchRefs } from "./branch-ref.mjs";
import { normalizeCargoLockRootVersion, replaceCargoLockRootVersion } from "./cargo-lock.mjs";

const ROOT = execSync("git rev-parse --show-toplevel", { encoding: "utf-8" }).trim();
const RELEASE_PATH = resolve(ROOT, "RELEASE.md");
const { branch: BRANCH, ref: BRANCH_REF } = resolveBranchRefs(
  execSync("git rev-parse --abbrev-ref HEAD", { cwd: ROOT, encoding: "utf-8" }),
);

const MAX_OUTPUT_BYTES = 64 * 1024 * 1024;

function run(cmd, opts = {}) {
  console.log(`  > ${cmd}`);
  try {
    return execSync(cmd, {
      cwd: ROOT,
      encoding: "utf-8",
      stdio: opts.silent ? "pipe" : "inherit",
      shell: true,
      // `cargo metadata --locked` (without --no-deps) prints several MB of JSON;
      // Node's default 1 MB maxBuffer fails with ENOBUFS before it can validate.
      maxBuffer: MAX_OUTPUT_BYTES,
      ...opts,
    });
  } catch (err) {
    console.error(`\n  ERROR: ${err.stderr || err.message}`);
    exit(1);
  }
}

function getVersion() {
  return JSON.parse(readFileSync(resolve(ROOT, "package.json"), "utf-8")).version;
}

function cargoPackageName() {
  const manifest = readFileSync(resolve(ROOT, "src-tauri/Cargo.toml"), "utf-8");
  const match = manifest.match(/^name = "([^"]+)"/m);
  if (!match) throw new Error("Cargo.toml package name not found");
  return match[1];
}

/**
 * Sync only the root package's version line in Cargo.lock. Running
 * `cargo generate-lockfile` here rewrites unrelated dependency versions (the
 * v1.8.7 release commit carried 445 lines of such drift), so the lockfile is
 * edited in place and validated by `cargo metadata --locked` below.
 */
function syncCargoLockRootVersion(version) {
  const lockPath = resolve(ROOT, "src-tauri/Cargo.lock");
  const lock = readFileSync(lockPath, "utf-8");
  const updated = replaceCargoLockRootVersion(lock, cargoPackageName(), version);
  if (updated !== lock) writeFileSync(lockPath, updated, "utf-8");
}

/** Refuse a release when Cargo.lock changed beyond the root version line. */
function verifyCargoLockOnlyVersionChanged() {
  const lockPath = resolve(ROOT, "src-tauri/Cargo.lock");
  let headLock;
  try {
    headLock = execSync("git show HEAD:src-tauri/Cargo.lock", {
      cwd: ROOT,
      encoding: "utf-8",
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch {
    return;
  }
  const packageName = cargoPackageName();
  if (
    normalizeCargoLockRootVersion(headLock.trim(), packageName) !==
    normalizeCargoLockRootVersion(readFileSync(lockPath, "utf-8").trim(), packageName)
  ) {
    console.error(
      "\n  ERROR: src-tauri/Cargo.lock changed beyond the root package version.\n" +
        "  Commit dependency lockfile updates separately before releasing.",
    );
    exit(1);
  }
}

function checkReleaseMd(ver) {
  if (!existsSync(RELEASE_PATH)) return false;
  return readFileSync(RELEASE_PATH, "utf-8").includes(`v${ver}`);
}

// --- Parse args ---
const args = argv.slice(2);
const isRegenerate = args.includes("--regenerate");
const isDryRun = args.includes("--dry-run");
const versionArg = args.filter((a) => !a.startsWith("--"))[0];

if (!versionArg) {
  console.log(
    `Usage: node .agents/skills/version-release/scripts/release.mjs [--regenerate] [--dry-run] <version|patch|minor|major>`,
  );
  console.log(`Current version: ${getVersion()}`);
  exit(1);
}

// --- Regenerate: drop old release commit + tag before normal flow ---
let forcePush = false;
if (isRegenerate) {
  const tagVer = `v${versionArg}`;
  const localTag =
    execSync(`git tag -l "${tagVer}"`, { cwd: ROOT, encoding: "utf-8" }).trim() === tagVer;

  const isAncestorOfHead = (sha) => {
    try {
      execSync(`git merge-base --is-ancestor "${sha}" HEAD`, {
        cwd: ROOT,
        encoding: "utf-8",
        stdio: "pipe",
      });
      return true;
    } catch {
      return false;
    }
  };

  const gitOutput = (cmd) => execSync(cmd, { cwd: ROOT, encoding: "utf-8", stdio: "pipe" }).trim();

  // Find the old release commit for the target version: from the local tag, or by
  // scanning history (including remote-tracking refs) for the release message.
  let tagCommit = "";
  if (localTag) tagCommit = gitOutput(`git rev-list -n 1 "${tagVer}"`);
  if (!tagCommit) {
    const match = gitOutput(
      `git log --exclude="refs/backup/*" --all --format="%H %s" --grep="bump version to ${versionArg}" -n 1`,
    );
    if (match) tagCommit = match.split(" ")[0];
  }

  if (tagCommit) {
    const shortSha = tagCommit.slice(0, 7);
    const commitMsg = gitOutput(`git log --format="%s" -1 "${tagCommit}"`);

    if (commitMsg.includes("chore[release]") || commitMsg.includes("bump version to")) {
      console.log(`\n[Regenerate] Found old release commit ${shortSha}: "${commitMsg}"`);
      if (!isDryRun) {
        if (isAncestorOfHead(tagCommit)) {
          let parentSha = "";
          try {
            parentSha = gitOutput(`git rev-parse --verify --quiet "${tagCommit}^"`);
          } catch {
            // root commit — handled below
          }
          if (!parentSha) {
            console.error(
              `  ERROR: commit ${shortSha} is the root commit and cannot be removed this way.`,
            );
            exit(1);
          }
          if (!isCleanTree()) {
            console.error(
              "  ERROR: working tree is not clean. Commit or stash changes before regenerating.",
            );
            exit(1);
          }
          // The bare rebase below rewrites whatever HEAD is attached to; make
          // sure that is actually the release branch.
          const headRef = gitOutput(`git symbolic-ref -q HEAD`);
          if (headRef !== BRANCH_REF) {
            console.error(
              `  ERROR: HEAD is not attached to '${BRANCH}' (found '${headRef || "detached HEAD"}').` +
                ` Check out the branch before regenerating.`,
            );
            exit(1);
          }

          const tip = gitOutput(`git rev-parse ${BRANCH_REF}`);
          const backupRef = `refs/backup/pre-release-delete-${shortSha}`;
          run(`git update-ref ${backupRef} ${tip}`);
          console.log(
            `  Backup of '${BRANCH}' saved at ${backupRef} (old tip ${tip.slice(0, 12)})`,
          );

          // Warn if any replayed commit has author date != committer date; the rebase
          // would rewrite those committer timestamps to the author date.
          const DATE_RE = /^(?:author|committer) .* (\d+) [+\-]\d{4}/gm;
          let mismatch = 0;
          for (const sha of gitOutput(`git rev-list "${tagCommit}..${tip}"`)
            .split(/\r?\n/)
            .filter(Boolean)) {
            const matches = gitOutput(`git cat-file commit ${sha}`).match(DATE_RE) || [];
            const ts = matches.map((m) => m.match(/(\d+) [+\-]\d{4}$/)[1]);
            if (ts.length >= 2 && ts[0] !== ts[ts.length - 1]) mismatch++;
          }
          if (mismatch) {
            console.warn(
              `  WARNING: ${mismatch} commit(s) in the replayed range have author date != ` +
                "committer date; their committer timestamps will be rewritten to the author date.",
            );
          } else {
            console.log(
              "  All replayed commits have author date == committer date: timestamps preserved exactly.",
            );
          }

          // Standard single-commit removal: replay everything after the old release
          // commit onto its parent. --committer-date-is-author-date keeps every
          // surviving commit's original timestamp. No <branch> operand: git rebase
          // treats a branch argument as a commit-ish, rebases a detached HEAD and
          // never moves the branch ref (exit 0) — the drop would be silently lost.
          // HEAD is attached to BRANCH here (it is derived from HEAD), so a bare
          // rebase updates the branch ref natively.
          console.log(
            `  Dropping commit ${shortSha} via rebase --committer-date-is-author-date (preserving timestamps)...`,
          );
          try {
            execSync(
              `git rebase --committer-date-is-author-date --onto ${parentSha} ${tagCommit}`,
              { cwd: ROOT, encoding: "utf-8", stdio: "inherit", shell: true },
            );
          } catch {
            try {
              execSync(`git rebase --abort`, {
                cwd: ROOT,
                encoding: "utf-8",
                stdio: "inherit",
                shell: true,
              });
            } catch {
              // no rebase in progress
            }
            execSync(`git update-ref ${BRANCH_REF} ${tip}`, {
              cwd: ROOT,
              encoding: "utf-8",
              stdio: "pipe",
            });
            console.error(
              `\n  ERROR: rebase failed (likely conflicts); '${BRANCH}' restored to its previous tip.`,
            );
            console.error(`  Restore if needed: git update-ref ${BRANCH_REF} ${backupRef}`);
            exit(1);
          }

          // Guard against silent no-ops: the dropped commit must no longer be an
          // ancestor of HEAD, and the branch must carry the rewritten tip.
          if (isAncestorOfHead(tagCommit)) {
            console.error(
              `\n  ERROR: rebase reported success but ${shortSha} is still reachable from HEAD;` +
                `'${BRANCH}' left unchanged. Restore if needed: git update-ref ${BRANCH_REF} ${backupRef}`,
            );
            exit(1);
          }

          const newTip = gitOutput(`git rev-parse ${BRANCH_REF}`);
          console.log(
            `  ✓ Dropped ${shortSha}: '${BRANCH}' ${tip.slice(0, 12)} → ${newTip.slice(0, 12)}`,
          );
        } else {
          console.log(
            `  Old release commit is not in the current branch (only on a remote ref); ` +
              `drop it from the remote by force-pushing / deleting the remote tag manually.`,
          );
        }
        if (localTag) {
          run(`git tag -d ${tagVer}`);
        }
        forcePush = true;
        console.log(`  ✓ Old release commit removed, tag ${tagVer} deleted\n`);
      } else {
        console.log(`  (would drop ${shortSha} and tag ${tagVer} in real run)\n`);
      }
    }
  } else {
    console.log(
      `\n[Regenerate] No old release commit found for v${versionArg} — creating a fresh release.`,
    );
  }
}

/**
 * True when nothing is staged and nothing is modified in the working tree.
 *
 * The commit step stages every `git diff --name-only` path, so a dirty tree
 * would put unreviewed in-progress edits into the tagged release commit. Both
 * the normal flow and `--regenerate` refuse on this.
 */
function isCleanTree() {
  try {
    execSync("git diff --quiet", { cwd: ROOT, stdio: "pipe" });
    execSync("git diff --cached --quiet", { cwd: ROOT, stdio: "pipe" });
    return true;
  } catch {
    return false;
  }
}

// --- Normal flow ---
let currentVersion = getVersion();
let tagVersion = `v${currentVersion}`;
// The commit step below stages every `git diff --name-only` path, so edits to
// files outside the release set would ship unreviewed. Refuse on those before
// any mutation rather than after. The seven release files themselves are the
// expected output of Pass 1 (bump + changelog) and the curated RELEASE.md, so
// they are allow-listed — a blanket dirty-tree refusal would make the
// documented two-pass flow impossible to complete.
const RELEASE_FILES = new Set([
  "package.json",
  "package-lock.json",
  "src-tauri/tauri.conf.json",
  "src-tauri/Cargo.toml",
  "src-tauri/Cargo.lock",
  "CHANGELOG.md",
  "RELEASE.md",
]);
const changedPaths = [
  ...new Set(
    [
      execSync("git diff --name-only", { cwd: ROOT, encoding: "utf-8" }).trim(),
      execSync("git diff --cached --name-only", { cwd: ROOT, encoding: "utf-8" }).trim(),
    ]
      .filter(Boolean)
      .flatMap((block) => block.split("\n")),
  ),
];
const unexpectedChanges = changedPaths.filter((path) => !RELEASE_FILES.has(path));
if (unexpectedChanges.length > 0) {
  console.error(
    "\n  ERROR: the working tree has changes outside the release files.\n" +
      "  The release commit stages every changed path, so an unreviewed edit would ship.\n" +
      "  Commit or stash these first:\n" +
      unexpectedChanges.map((path) => `    ${path}`).join("\n"),
  );
  process.exit(1);
}

// Step 1: Bump version
console.log(`\n[1/6] Bumping version (${BRANCH})...`);
if (currentVersion !== versionArg) {
  run(`node .agents/skills/version-release/scripts/version.mjs ${versionArg}`);
  currentVersion = getVersion();
  tagVersion = `v${currentVersion}`;
  console.log(`  ✓ ${currentVersion}`);
} else {
  console.log(`  ✓ Already at ${currentVersion}`);
}
syncCargoLockRootVersion(currentVersion);
verifyCargoLockOnlyVersionChanged();
run("cargo metadata --locked --manifest-path src-tauri/Cargo.toml --format-version 1", {
  silent: true,
});
console.log("  ✓ Cargo.lock root version synced and locked");

// Step 1b: Rust crate ↔ npm package minor sync.
// A dependency lockfile update can move the Rust-side tauri crates to a newer
// minor while the npm-side @tauri-apps packages stay behind; the tauri CLI's
// consistency check then aborts every release build after the tag is pushed
// (this is exactly how the v1.7.2 release lost all three build jobs). Fail
// here, before the changelog and tag, with the exact fix.
function cargoLockVersion(crate) {
  const m = readFileSync(resolve(ROOT, "src-tauri/Cargo.lock"), "utf-8").match(
    new RegExp(`name = "${crate}"\\r?\\nversion = "([^"]+)"`),
  );
  return m ? m[1] : null;
}
function npmDependencyVersion(pkg) {
  const deps = JSON.parse(readFileSync(resolve(ROOT, "package.json"), "utf-8")).dependencies;
  return deps[pkg] ? deps[pkg].replace(/^[^\d]*/, "") : null;
}
const PAIRS = [
  ["tauri", "@tauri-apps/api"],
  ["tauri-plugin-dialog", "@tauri-apps/plugin-dialog"],
];
const mismatches = PAIRS.flatMap(([crate, npmPkg]) => {
  const rust = cargoLockVersion(crate);
  const npm = npmDependencyVersion(npmPkg);
  if (!rust || !npm) return [`  ${crate}=${rust ?? "missing"} / ${npmPkg}=${npm ?? "missing"}`];
  if (rust.split(".").slice(0, 2).join(".") !== npm.split(".").slice(0, 2).join(".")) {
    return [`  ${crate} ${rust} : ${npmPkg} ${npm} — run: npm install ${npmPkg}@${rust}`];
  }
  return [];
});
if (mismatches.length > 0) {
  console.error(
    "\n  ERROR: Tauri crate and npm package minors diverge; the tauri CLI refuses\n" +
      "  to build such a tree, so the release would fail on every platform:\n" +
      mismatches.join("\n"),
  );
  exit(1);
}
console.log("  ✓ Tauri crates and npm packages on the same minor");

// Step 2: Generate changelog
console.log("\n[2/6] Generating changelog...");
run("node .agents/skills/version-release/scripts/changelog.mjs");

// Step 3: RELEASE.md check
console.log("\n[3/6] Checking RELEASE.md...");
if (!checkReleaseMd(currentVersion)) {
  console.log(`  RELEASE.md needs update for v${currentVersion}.`);
  console.log("  → Read CHANGELOG.md and curate RELEASE.md, then re-run.");
  process.exit(0);
}
console.log(`  ✓ RELEASE.md matches v${currentVersion}`);

// Step 4: Commit
if (!isDryRun) {
  console.log("\n[4/6] Committing...");
  const changedFiles = execSync("git diff --name-only", { cwd: ROOT, encoding: "utf-8" }).trim();
  if (changedFiles) {
    run(`git add ${changedFiles.split("\n").join(" ")}`);
    run(`git commit -m "\u{1F516} chore[release]: bump version to ${currentVersion}"`);
    console.log("  ✓ Committed");
  } else {
    console.log("  No changes to commit.");
  }
} else {
  console.log("\n[4/6] Commit (skipped in dry-run mode)");
}

// Step 5: Tag
if (!isDryRun) {
  console.log("\n[5/6] Tagging...");
  // HARD RULE: the version tag may ONLY ever point at the release commit
  // (`🔖 chore[release]: bump version to x.x.x`). Never tag any other commit —
  // the tag drives the release build, so a tag on a non-release commit ships
  // an unverified tree. Verify HEAD's subject before creating the tag and
  // refuse to proceed on any mismatch.
  const expectedSubject = `🔖 chore[release]: bump version to ${tagVersion.slice(1)}`;
  const headSubject = execSync(`git log -1 --pretty=%s`, { cwd: ROOT, encoding: "utf-8" }).trim();
  if (headSubject !== expectedSubject) {
    console.error(
      `\nERROR: refusing to tag ${tagVersion}: HEAD is '${headSubject}', ` +
        `but the tag must point at the release commit '${expectedSubject}'. ` +
        `Commit any pending work first so the release commit is HEAD.`,
    );
    process.exit(1);
  }
  const exists =
    execSync(`git tag -l "${tagVersion}"`, { cwd: ROOT, encoding: "utf-8" }).trim() === tagVersion;
  if (!exists) {
    run(`git tag -a ${tagVersion} -m "Release ${tagVersion}"`);
    console.log(`  ✓ ${tagVersion}`);
  } else {
    // HARD RULE extension: an existing tag must already point at the current
    // release commit. A stale tag (e.g. from an earlier run of the same
    // version before RELEASE.md curation) would ship the old tree while the
    // subject check above still passes, so refuse instead of silently reusing it.
    const taggedCommit = execSync(`git rev-parse "${tagVersion}^{}}"`, {
      cwd: ROOT,
      encoding: "utf-8",
    }).trim();
    const headCommit = execSync(`git rev-parse HEAD`, { cwd: ROOT, encoding: "utf-8" }).trim();
    if (taggedCommit !== headCommit) {
      console.error(
        `\nERROR: ${tagVersion} already exists but points at ${taggedCommit}, ` +
          `not the current release commit ${headCommit}. Delete the stale tag ` +
          `('git tag -d ${tagVersion}') and re-run, or keep the existing release as-is.`,
      );
      process.exit(1);
    }
    console.log(`  ✓ Tag ${tagVersion} already exists and points at the release commit`);
  }
} else {
  console.log("\n[5/6] Tag (skipped in dry-run mode)");
}

// Step 6: Remote push — local-only by design.
// All git operations (bump, commit, tag, history rewrite) happen locally. This
// script NEVER pushes to any remote. The user pushes manually when ready; doing so
// triggers the GitHub Actions release workflow. After --regenerate (history rewrite)
// the user must force-push.
if (!isDryRun) {
  console.log("\n[6/6] Remote push — skipped (local-only by design)");
  console.log("  The release commit and tag exist only locally. Push them yourself:");
  console.log(`    git push origin ${BRANCH_REF}`);
  console.log(`    git push origin refs/tags/${tagVersion}`);
  if (forcePush) {
    console.log("  History was rewritten by --regenerate; use --force-with-lease when pushing:");
    console.log(`    git push origin ${BRANCH_REF} --force-with-lease`);
    console.log(`    git push origin refs/tags/${tagVersion} --force`);
  }
} else {
  console.log("\n[6/6] Push (skipped in dry-run mode)");
}

console.log(`\n✓ Release ${currentVersion} complete! Tag: ${tagVersion}`);
