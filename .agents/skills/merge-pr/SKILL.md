---
name: merge-pr
description: >
  Merge a GitHub pull request into the Clipboard mainline as exactly one commit.
  Use when asked to merge, land, squash, or re-land a PR, or when fixing a PR
  whose mainline commit shape or message is wrong. Enforces one commit per PR,
  the PR title as the commit subject, the PR description after a blank line,
  contributor authorship, verification, and safe recovery without changing
  unrelated history.
---

# Merge PR

This repository keeps a linear mainline (`core`): **one merged pull request is
exactly one commit**. A PR branch may contain any number of commits
(implementation, tests, clippy/lint follow-ups, review fixes); all of them land as
one commit on the mainline.

Read [.agents/skills/clipboard-dev/SKILL.md](../clipboard-dev/SKILL.md) and its
[maintenance workflow](../clipboard-dev/references/maintenance-workflow.md) before
changing repository state. For release-tag interactions also read
[version-release](../version-release/SKILL.md) and
[delete-remote-release](../delete-remote-release/SKILL.md).

## Authorization and remote writes

By project convention, remote pushes are normally performed by the user (see
`version-release` and `delete-remote-release`). `gh pr merge`, `git push`, deleting
remote tags/releases, and commenting on PRs are remote writes: run them only when
the user has explicitly authorized that action. A direct request to merge PR #N
authorizes that PR's merge; a request for a plan, review, or message draft does not.
When authorization is missing, prepare the exact message and commands and stop.

## Trigger patterns

Use this skill when the user says, for example:

- "合入这个 PR" / "合并 PR #N" / "把 PR 合入主线"
- "merge this PR" / "squash merge PR #N" / "land PR #N"
- "一个 PR 在主线上应该只有一个提交"
- "用 PR 标题和描述作为提交信息"
- "修复已经合入但提交数量或提交信息不对的 PR"

## Hard rules

### 1. One PR = one commit on the mainline

- The PR's complete change — including review follow-ups such as
  `fix(clippy): ...` commits that belong to the same PR — lands as **one**
  commit on `core`.
- Use **squash merge** only. Never use GitHub **Create a merge commit** or
  **Rebase and merge** (the latter keeps every branch commit).
- Never `git cherry-pick` or replay individual PR branch commits into `core`, and
  never add a separate follow-up commit for the same PR after merging.
- Contributor commit history stays on the PR branch. It is not copied into the
  mainline; squash it instead.

### 2. Commit message contract

The single mainline commit MUST have this exact shape:

```text
<PR title>

<PR description>
```

- **Line 1 = the PR title**, exactly (trimmed; no added `(#N)` suffix and no
  rephrasing). The PR title must itself satisfy the repository gitmoji contract
  `<gitmoji> <type>[<scope>]: <message>` and the English-only rule enforced by
  `.githooks/commit-msg` (`scripts/hooks/lib/commit-message.mjs`); it must also be
  parseable by `version-release/scripts/changelog.mjs` so releases do not skip it.
  If the live PR title is invalid, fix the PR title first (or ask the user); never
  merge with a different subject.
- **Line 2 = one blank line.**
- **Lines 3+ = the PR description** (`gh pr view <n> --json body --jq .body`),
  preserving its paragraphs and Markdown. Do not replace it with the PR's commit
  list, GitHub's default squash text, or a generated summary. Strip only surrounding
  blank lines; if the description is empty, keep only the subject.
- The commit-msg hook rejects CJK/full-width characters anywhere in the message
  (the written English-only rule is broader still). If the PR description is not
  English, translate it to English (or ask the user) before merging; do not bypass
  the hook.
- Validate the prepared message file with
  `node scripts/hooks/commit-msg.mjs <message-file>` before merging.

### 3. Authorship and history

- Attribute the mainline commit to the **PR author** (name and email from the PR's
  commits / GitHub author), not the maintainer who merges it. The committer is the
  merger or GitHub. Verify with `git show -s --format=fuller <sha>` after merging.
- Never change unrelated mainline commits or their timestamps. When replaying
  history during recovery, use `--committer-date-is-author-date` and restore author
  and committer metadata. Call out any commit whose author and committer dates
  differ so the user can decide whether keeping that difference is intended.
- Preserve unrelated working-tree changes (for example another worktree), do not
  delete contributor branches/forks unless explicitly asked, and do not push or
  close anything outside the requested merge.

### 4. Release tags

`vX.Y.Z` tags may only point at `🔖 chore[release]: bump version to X.Y.Z`, and a
release commit contains only the seven release files. Never move a release tag onto
a PR commit. If a PR changes the tree after a release, coordinate with
`version-release`; if a published tag/release must be rewritten, follow
`delete-remote-release` and regenerate the release commit/tag through the release
script.

## Standard workflow — GitHub squash merge

1. Inspect the live PR and lock its head:

   ```sh
   gh repo view --json nameWithOwner --jq .nameWithOwner   # expect muutot/Clipboard
   gh pr view <n> --json number,title,body,author,state,isDraft,mergeable,baseRefName,headRefName,headRepositoryOwner,headRefOid,url
   gh pr diff <n> --name-only
   gh pr checks <n>
   git fetch origin core
   git status --short --branch
   ```

   Confirm the PR is open, targets `core` (not a short-lived `vX.Y.Z` release
   branch; see `docs/RELEASE.md`), is mergeable, contains only the intended change,
   and has a valid gitmoji title. Review CI and run the proportionate local checks
   from `clipboard-dev` if you resolved conflicts or the PR changes code (at
   minimum the relevant focused tests plus `npm run format:check`,
   `npm run check`, and `npm run lint:rust` as applicable). If the PR is not ready,
   stop and report; do not bypass failing checks.

2. Build and validate the exact message from the live PR:

   ```sh
   TMP_DIR="${TMPDIR:-/tmp}"
   TITLE="$(gh pr view <n> --json title --jq .title)"
   gh pr view <n> --json body --jq .body > "$TMP_DIR/pr-<n>-body.md"
   {
     printf '%s\n\n' "$TITLE"
     cat "$TMP_DIR/pr-<n>-body.md"
   } > "$TMP_DIR/pr-<n>-message.txt"
   node scripts/hooks/commit-msg.mjs "$TMP_DIR/pr-<n>-message.txt"
   ```

   Preview the message file. Line 1 must be the PR title, line 2 must be blank, and
   the PR description follows.

3. Squash-merge with the explicit subject/body and head guard:

   ```sh
   HEAD_SHA="$(gh pr view <n> --json headRefOid --jq .headRefOid)"
   gh pr merge <n> --squash --subject "$TITLE" \
     --body-file "$TMP_DIR/pr-<n>-body.md" \
     --match-head-commit "$HEAD_SHA"
   ```

   `--squash` is mandatory. Do not pass `--merge` or `--rebase`. If using the
   GitHub web UI instead, choose **Squash and merge** and replace the default
   title/body with the exact message above. Do not use `--delete-branch` for fork
   PRs or unless the user asks to delete the branch.

4. Verify the mainline result:

   ```sh
   git fetch origin core
   git log --oneline -2 origin/core
   git show --format=fuller --stat origin/core
   gh pr view <n> --json state,mergedAt,mergeCommit
   ```

   Check all of the following:

   - `gh pr view` reports `MERGED` with `mergeCommit` equal to `origin/core`.
   - Exactly one new commit exists on `core` for this PR.
   - The subject equals the PR title; a blank line separates the body; the body
     equals the PR description; the author is the PR author; changed files equal
     `gh pr diff <n>`.
   - The `core` CI run triggered by the merge is watched to completion; report
     failures with evidence.

If GitHub refuses `--squash` (branch protection, merge queue) or the user requires a
local squash, stop and report the restriction. Only with explicit approval use a
temporary local branch, `git merge --squash`, and
`git commit -F <message-file> --author "<PR author>"`; push normally, then confirm
the PR state. Never fall back to `--merge` or `--rebase`.

## Recovery: repairing a PR that landed incorrectly

A PR is mis-merged if it was cherry-picked, landed through Rebase and merge as
multiple commits, or has the wrong commit message. **Only rewrite history with
explicit user authorization**, and keep the work reversible.

1. Inventory without changing anything:
   - Record PR metadata (`gh pr view <n> --json number,title,body,author,headRefOid,url`).
   - List the mainline commits belonging to the PR, including follow-up fixes from
     the same PR (for example a clippy fix), and separate them from unrelated
     commits.
   - Back up the current tip:
     `git update-ref refs/backup/<name> <old-tip>` (and a bundle if the rewrite
     touches release tags or many commits).
   - Check whether any `vX.Y.Z` tag or release commit is in the rewrite range.
2. With user approval, choose the smallest rewrite:
   - If only the message is wrong and the PR already occupies one commit, rewrite
     just that commit's message locally, replay later commits preserving timestamps,
     then push with `--force-with-lease`.
   - If the PR occupies multiple commits or is interleaved with other changes,
     rebuild from the PR's parent: apply the PR diff as one squash commit with
     `<PR title>\n\n<PR description>` and the PR author, then replay subsequent
     commits in order.
3. During any rebuild:
   - If a tagged release commit is in range, first cancel/stop its workflows and
     clear the remote tag/draft per `delete-remote-release` (dry-run and explicit
     user approval first; a published release needs a separate explicit decision).
     Prefer the existing rewrite helpers (`version-release --regenerate` and
     `delete-commit.mjs`) over hand-rolled history rewriting. Regenerate the
     release commit and tag through `version-release` after the rewrite; never
     hand-move a tag onto a non-release commit or fold PR changes into the release
     commit.
   - Replay surviving commits with `git rebase --committer-date-is-author-date` and
     preserve each surviving commit's author and committer timestamp; resolve
     conflicts on the final tree, never by dropping unrelated commits.
   - Compare the final tree with the pre-rewrite tip: differences must be limited to
     the intended PR, message, documentation, or release changes. Verify every
     surviving commit's timestamp and identity.
   - Re-run the pre-release gate (`npm run format:check`, `npm run check`,
     `npm run lint:rust`) and regenerate `CHANGELOG.md`, `RELEASE.md`, the release
     commit, and the tag on the final tree when a release is involved. `release.mjs`
     is the only supported way to create or tag the release commit.
   - Push the branch with `--force-with-lease` first, then the tag. Verify remote
     refs, tag binding (`git rev-parse <tag>^{}` must resolve to a commit whose
     subject is `🔖 chore[release]: bump version to X.Y.Z`), CI, and release runs.
   - Update or comment on the PR only after the user approves the wording.

## Pitfalls

- **Rebase and merge keeps every commit.** A PR with a locale commit plus a clippy
  follow-up becomes two mainline commits; squash it into one instead.
- **Default squash text is not the contract.** GitHub may use
  `PR title (#N)` plus commit bullets; overwrite it with the PR title, a blank
  line, and the PR description.
- **Cherry-picking PR commits bypasses PR merge.** The PR can remain open while the
  code is already in `core`; do not use cherry-pick as a merge method.
- **Do not add post-merge fixes as extra mainline commits for the same PR.** Fold
  them into the PR branch and squash once.
- **Release rewrites need release coordination.** After any history rewrite that
  includes a release, regenerate the release commit and tag through the release
  script; never move a tag to a PR commit.
- **Respect unrelated state.** Do not touch other worktrees, running app instances,
  contributor branches, or existing commit timestamps without explicit permission.
