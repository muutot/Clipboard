# Security Policy

## Reporting a vulnerability

Please report security vulnerabilities privately through
[GitHub Security Advisories](https://github.com/muutot/Clipboard/security/advisories/new).
Do **not** open a public issue, discussion, or pull request containing vulnerability details,
proof-of-concept payloads, or real user data.

Include, when possible:

- affected version, operating system, and installation type (installer, portable, AppImage, source);
- the affected subsystem (for example clipboard capture, local API, sync/S3, encrypted backup, update check);
- minimal reproduction steps that use synthetic data;
- the impact you believe is possible and any suggested mitigation.

Never include real clipboard contents, API tokens, S3 credentials, sync or backup passwords, database
files, or personal file paths. If a secret may have been exposed, revoke or rotate it first.

This is a volunteer-maintained project with no bug bounty program. Reports are handled on a
best-effort basis; we will acknowledge the report and coordinate disclosure through the advisory
once a fix or mitigation is ready.

## Scope and privacy model

Clipboard Desktop is local-first and has **no telemetry**. Relevant security boundaries include:

- clipboard capture filtering, sensitive-text rules, and pause/ignore controls;
- the loopback local API (`conf/api.token` authorization, `Host`/`Origin` checks, and bind address);
- sync namespace encryption, S3 credentials, and provider-neutral replication;
- portable backup integrity and encryption;
- update metadata and release-asset verification;
- on-disk credential permissions and log redaction.

The local SQLite database, Tantivy index, managed resource directories, and user-exported plain
backup files are **not** encrypted at rest by default. A local attacker with access to the user's
profile is outside the protection of the application unless the deployment adds OS-level disk or
profile protection.

User-requested diagnostic bundles are generated locally after an explicit save-dialog choice. They
contain whitelisted runtime/configuration/storage summaries and path-redacted, size-capped logs;
they exclude clipboard contents, credentials, passwords and hashes, tokens, sensitive patterns,
custom CSS, tag rules, source mappings, and local paths. They are never uploaded automatically, so
review a bundle before attaching it to an issue.

Unsupported or best-effort platform integrations (documented in the README platform matrix and
`TODO.md`) are still in scope for memory-safety and command-injection issues, but missing
platform features are not vulnerabilities.

## Supported versions

Security fixes are made against the latest released version on the `v1.8.x` line and the current
default branch. Users should update to the newest GitHub/GitCode release before reporting an issue.
Pre-release or `rune` preview branches are not supported release channels.

## Safe harbor

We welcome good-faith security research that respects user privacy and data. Avoid privacy
violations, data destruction, denial-of-service attacks, and social engineering. Test only against
data and systems you own or have explicit permission to use.
