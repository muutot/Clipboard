//! UI-independent ignored-application rule model (matrix F44).
//!
//! The released build seeds a user-editable ignore list with known password
//! managers and filters clipboard capture by matching the source application
//! name against that list (`src-tauri/src/privacy/mod.rs:10-27`,
//! `src-tauri/src/state.rs:298-330`).
//!
//! This module reproduces that *rule model* as pure functions: no capture
//! thread, no shared state, no I/O. The Rune capture path is owned elsewhere.

use std::path::Path;

/// Canonical password-manager / credential-vault application names from the
/// release (`src-tauri/src/privacy/mod.rs:10-20`). Sorted alphabetically.
pub const PASSWORD_MANAGER_APPS: &[&str] = &[
    "1Password",
    "Bitwarden",
    "Dashlane",
    "iCloud Keychain",
    "KeePass",
    "KeePassXC",
    "LastPass",
    "NordPass",
    "Windows Credential Manager",
];

/// Owned form of [`PASSWORD_MANAGER_APPS`], mirroring the release's
/// `default_password_manager_apps()` (`privacy/mod.rs:22-27`).
pub fn default_password_manager_apps() -> Vec<String> {
    PASSWORD_MANAGER_APPS
        .iter()
        .map(|name| (*name).to_owned())
        .collect()
}

/// Normalize an application name to its comparison key.
///
/// Mirrors `normalize_app_name` (`src-tauri/src/state.rs:322-330`): trim, take
/// the leaf after the last `/` or `\`, strip the file extension via
/// `Path::file_stem`, then lowercase. Both the source app and each pattern go
/// through this, so a pattern may be a bare name, a spaced name, or a full path.
fn normalize_app_name(app: &str) -> String {
    let trimmed = app.trim();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let path_name = Path::new(leaf)
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| leaf.to_owned());
    path_name.to_lowercase()
}

/// Whether `app` matches any entry in `patterns`.
///
/// Reproduces the release's `app_matches` (`src-tauri/src/state.rs:313-320`):
/// both sides are normalized with [`normalize_app_name`] and compared for
/// **equality, not substring**. Case is folded, extensions and directory
/// prefixes are ignored, so `C:\Tools\KeePass.exe` matches `KeePass`.
///
/// An empty (or stem-less) `app` never matches, and an empty `patterns` slice
/// never matches — the ignore branch stays inert until a pattern is supplied.
pub fn is_ignored(app: &str, patterns: &[String]) -> bool {
    let key = normalize_app_name(app);
    if key.is_empty() {
        return false;
    }
    patterns
        .iter()
        .any(|pattern| normalize_app_name(pattern) == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patterns(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn exact_normalized_name_hits_and_misses() {
        let list = patterns(&["KeePass", "notepad"]);
        assert!(is_ignored("KeePass", &list));
        assert!(is_ignored("notepad", &list));
        assert!(!is_ignored("firefox", &list));
    }

    #[test]
    fn substring_does_not_match() {
        // Release compares normalized names for equality (`state.rs:319`),
        // never containment: "ignore" must not swallow "ignoredapp".
        let list = patterns(&["ignore"]);
        assert!(is_ignored("ignore", &list));
        assert!(!is_ignored("ignoredapp", &list));
        assert!(!is_ignored("notepad", &list));
    }

    #[test]
    fn matching_is_case_insensitive_and_extension_aware() {
        let list = patterns(&["ignoredapp"]);
        assert!(is_ignored("ignoredapp.exe", &list));
        assert!(is_ignored("IGNOREDAPP.EXE", &list));
        assert!(!is_ignored("notepad.exe", &list));
    }

    #[test]
    fn patterns_are_normalized_too() {
        let list = patterns(&[r"C:\Program Files\KeePass\KeePass.exe", "  Bitwarden  "]);
        assert!(is_ignored("KeePass", &list));
        assert!(is_ignored("keepass.EXE", &list));
        assert!(is_ignored("bitwarden", &list));
    }

    #[test]
    fn empty_list_and_empty_app_never_match() {
        assert!(!is_ignored("KeePass", &[]));
        assert!(!is_ignored("", &patterns(&["KeePass"])));
        assert!(!is_ignored("   ", &patterns(&["KeePass"])));
    }

    #[test]
    fn default_password_manager_list_matches_release() {
        let list = default_password_manager_apps();
        assert_eq!(
            list,
            vec![
                "1Password",
                "Bitwarden",
                "Dashlane",
                "iCloud Keychain",
                "KeePass",
                "KeePassXC",
                "LastPass",
                "NordPass",
                "Windows Credential Manager",
            ]
        );
        for app in [
            "1Password",
            "1password.exe",
            "BITWARDEN",
            "Dashlane",
            "iCloud Keychain",
            "KeePass",
            "KeePassXC",
            "LastPass",
            "NordPass",
            "Windows Credential Manager",
        ] {
            assert!(is_ignored(app, &list), "expected {app:?} to be ignored");
        }
        assert!(!is_ignored("Notepad", &list));
        assert!(!is_ignored("chrome.exe", &list));
    }
}
