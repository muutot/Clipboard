import assert from "node:assert/strict";
import test from "node:test";

import {
  cargoLockRootVersion,
  normalizeCargoLockRootVersion,
  replaceCargoLockRootVersion,
} from "../.agents/skills/version-release/scripts/cargo-lock.mjs";

const lock = [
  "version = 4",
  "",
  "[[package]]",
  'name = "ab_glyph"',
  'version = "0.2.32"',
  "",
  "[[package]]",
  'name = "clipboard-desktop"',
  'version = "1.8.7"',
  "dependencies = [",
  ' "ab_glyph",',
  "]",
  "",
  "[[package]]",
  'name = "clipboard-sync"',
  'version = "0.1.0"',
  "",
].join("\n");

test("release bump changes only the root package version line", () => {
  const updated = replaceCargoLockRootVersion(lock, "clipboard-desktop", "1.8.8");
  assert.equal(updated, lock.replace('version = "1.8.7"', 'version = "1.8.8"'));
  assert.match(updated, /name = "ab_glyph"\nversion = "0\.2\.32"/);
  assert.match(updated, /name = "clipboard-sync"\nversion = "0\.1\.0"/);
});

test("normalization detects unrelated dependency drift", () => {
  const bumped = replaceCargoLockRootVersion(lock, "clipboard-desktop", "1.8.8");
  assert.equal(
    normalizeCargoLockRootVersion(bumped, "clipboard-desktop"),
    normalizeCargoLockRootVersion(lock, "clipboard-desktop"),
  );
  const drifted = bumped.replace('version = "0.2.32"', 'version = "0.2.33"');
  assert.notEqual(
    normalizeCargoLockRootVersion(drifted, "clipboard-desktop"),
    normalizeCargoLockRootVersion(lock, "clipboard-desktop"),
  );
});

test("handles CRLF lockfiles without touching workspace members", () => {
  const crlf = lock.replace(/\n/g, "\r\n");
  const updated = replaceCargoLockRootVersion(crlf, "clipboard-desktop", "1.8.8");
  assert.equal(updated, crlf.replace('version = "1.8.7"', 'version = "1.8.8"'));
});

test("rejects a lockfile without the root package entry", () => {
  assert.throws(
    () => replaceCargoLockRootVersion(lock, "missing-package", "1.8.8"),
    /root package entry not found/,
  );
});

test("reads only the named root package version", () => {
  assert.equal(cargoLockRootVersion(lock, "clipboard-desktop"), "1.8.7");
  assert.equal(cargoLockRootVersion(lock, "clipboard-sync"), "0.1.0");
  assert.equal(cargoLockRootVersion(lock, "missing-package"), null);
});
