/**
 * Minimal Cargo.lock edits for a release version bump.
 *
 * The release must not rewrite dependency versions: `cargo generate-lockfile`
 * used to drift dozens of unrelated crates in the release commit. These helpers
 * touch only the root package's `version` line.
 */

function escapePackageName(packageName) {
  return packageName.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

export function cargoLockRootPattern(packageName) {
  const escaped = escapePackageName(packageName);
  return new RegExp(`(\\[\\[package\\]\\]\\r?\\nname = "${escaped}"\\r?\\nversion = ")[^"]+(")`);
}

export function cargoLockRootVersion(lock, packageName) {
  const escaped = escapePackageName(packageName);
  const match = lock.match(
    new RegExp(`\\[\\[package\\]\\]\\r?\\nname = "${escaped}"\\r?\\nversion = "([^"]+)"`),
  );
  return match ? match[1] : null;
}

export function replaceCargoLockRootVersion(lock, packageName, version) {
  const pattern = cargoLockRootPattern(packageName);
  if (!pattern.test(lock)) throw new Error("Cargo.lock root package entry not found");
  return lock.replace(pattern, `$1${version}$2`);
}

export function normalizeCargoLockRootVersion(lock, packageName) {
  const pattern = cargoLockRootPattern(packageName);
  if (!pattern.test(lock)) throw new Error("Cargo.lock root package entry not found");
  return lock.replace(pattern, `$1<version>$2`);
}
