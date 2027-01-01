use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    str::FromStr,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::storage::StorageError;

use super::ShortcutBinding;
use super::actions::is_global_action;

const CONFIG_DIRECTORY_NAME: &str = "conf";
const KEYBOARD_CONFIG_FILE_NAME: &str = "keyboard.json";
/// Canonical default bindings shared with the frontend. The single source
/// of truth is `keyboard-defaults.json` at the repository root (read by the
/// frontend through `src/lib/keyboard-defaults.ts`). A malformed bundle
/// fails loudly here instead of registering wrong global hotkeys.
const KEYBOARD_DEFAULTS_JSON: &str = include_str!("../../../keyboard-defaults.json");

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct KeyboardConfig {
    pub shortcuts: BTreeMap<String, Vec<String>>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for KeyboardConfig {
    fn default() -> Self {
        // Parse into a plain helper instead of `KeyboardConfig` itself:
        // the config type carries a container-level `#[serde(default)]`,
        // so deserializing it from inside `Default::default()` would
        // recurse into this very function and overflow the stack.
        #[derive(Deserialize)]
        struct KeyboardDefaultsFile {
            shortcuts: BTreeMap<String, Vec<String>>,
        }
        let bundled: KeyboardDefaultsFile =
            serde_json::from_str(KEYBOARD_DEFAULTS_JSON).expect("bundled keyboard defaults parse");
        Self {
            shortcuts: bundled.shortcuts,
            extra: BTreeMap::new(),
        }
    }
}

impl KeyboardConfig {
    pub fn from_shortcuts(shortcuts: BTreeMap<String, Vec<String>>) -> Self {
        Self {
            shortcuts,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug)]
pub struct KeyboardConfigStore {
    path: PathBuf,
    config: KeyboardConfig,
    saved_revision: Option<[u8; 32]>,
}

impl KeyboardConfigStore {
    pub fn load(project_directory: &Path) -> Result<Self, StorageError> {
        let config_directory = project_directory.join(CONFIG_DIRECTORY_NAME);
        fs::create_dir_all(&config_directory)?;
        let path = config_directory.join(KEYBOARD_CONFIG_FILE_NAME);
        // Creation, quarantine, default merging and saves use the same OS lock
        // across instances. Never replace a newer keyboard snapshot with ours.
        let _write_lock = keyboard_write_lock(&path)?;
        let (config, merged_defaults, saved_revision) = if path.exists() {
            let bytes = fs::read(&path)?;
            match Self::load_and_validate(&bytes) {
                Ok((config, merged)) => (config, merged, Some(Sha256::digest(&bytes).into())),
                Err(error) => {
                    // Preserve the damaged generation before using defaults,
                    // matching `ConfigStore::load`. A failed quarantine must
                    // keep the original and surface the recovery failure.
                    Self::quarantine_corrupt(&config_directory, &path, &error)?;
                    (KeyboardConfig::default(), false, None)
                }
            }
        } else {
            (KeyboardConfig::default(), false, None)
        };
        let mut store = Self {
            path,
            config,
            saved_revision,
        };

        if !store.path.exists() || merged_defaults {
            store.save_locked()?;
        }

        Ok(store)
    }

    fn load_and_validate(bytes: &[u8]) -> Result<(KeyboardConfig, bool), StorageError> {
        let loaded: KeyboardConfig = serde_json::from_slice(bytes)?;
        // Migration must run before the default merge: it frees `Ctrl+F` from
        // `favoriteItem`, and the merge then backfills the new `findInDetail`
        // action with that chord. Running the merge first would see `Ctrl+F`
        // still owned, skip the backfill, and leave `findInDetail` unbound.
        let mut config = loaded;
        let migrated_favorite = migrate_legacy_favorite_default(&mut config);
        let migrated_enter_paste = migrate_legacy_enter_paste_default(&mut config);
        let (mut config, merged) = merge_missing_default_actions(config);
        normalize_and_validate(&mut config)?;
        Ok((config, migrated_favorite || migrated_enter_paste || merged))
    }

    fn quarantine_corrupt(
        config_directory: &Path,
        path: &Path,
        error: &StorageError,
    ) -> Result<(), StorageError> {
        let quarantined = config_directory.join(format!(
            "{KEYBOARD_CONFIG_FILE_NAME}.corrupt-{}",
            uuid::Uuid::new_v4()
        ));
        fs::rename(path, &quarantined)?;
        crate::log_error!(
            "[keyboard] {} is unreadable ({error}); quarantining it as {} and starting with defaults",
            path.display(),
            quarantined.display()
        );
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn config(&self) -> &KeyboardConfig {
        &self.config
    }

    pub fn set_action_shortcuts(
        &mut self,
        action: String,
        shortcuts: Vec<String>,
    ) -> Result<Vec<String>, StorageError> {
        validate_action_name(&action)?;
        let normalized = normalize_shortcuts(&shortcuts)?;
        // Only OS-global actions need a registrable global-hotkey chord. A
        // window action may legitimately use a key with no global mapping
        // (e.g. the shipped `focusSearch` default `/`), which is dispatched by
        // the webview instead of `RegisterHotKey`.
        if is_global_action(&action) {
            for shortcut in &normalized {
                let binding = ShortcutBinding::from_str(shortcut)
                    .map_err(|error| StorageError::InvalidShortcut(error.to_string()))?;
                if crate::platform::hotkey_common::hotkey_registration_identity(&binding).is_none()
                {
                    return Err(StorageError::InvalidShortcut(format!(
                        "'{shortcut}' uses a key that cannot be registered as a global shortcut"
                    )));
                }
            }
        }
        let mut updated = self.config.clone();
        updated.shortcuts.insert(action, normalized.clone());
        normalize_and_validate(&mut updated)?;
        self.replace_and_save(updated)?;
        Ok(normalized)
    }

    pub fn delete_action(&mut self, action: &str) -> Result<(), StorageError> {
        // Store an explicit empty binding instead of removing the key. The
        // load-time default merge treats an absent key as "this config predates
        // the action" and re-adds the bundled default, so removing the key here
        // would silently undo the deletion on the next launch.
        let mut updated = self.config.clone();
        updated.shortcuts.insert(action.to_owned(), Vec::new());
        normalize_and_validate(&mut updated)?;
        self.replace_and_save(updated)
    }

    pub fn reset_to_defaults(&mut self) -> Result<(), StorageError> {
        self.replace_and_save(KeyboardConfig::default())
    }

    /// Replaces the whole configuration after validation. Used to roll back a
    /// rejected runtime binding change or to persist a startup fallback; the
    /// previous config stays in memory and on disk when validation or saving
    /// fails.
    pub(crate) fn replace_config(
        &mut self,
        mut updated: KeyboardConfig,
    ) -> Result<(), StorageError> {
        normalize_and_validate(&mut updated)?;
        self.replace_and_save(updated)
    }

    fn replace_and_save(&mut self, updated: KeyboardConfig) -> Result<(), StorageError> {
        let previous = std::mem::replace(&mut self.config, updated);
        if let Err(error) = self.save() {
            self.config = previous;
            return Err(error);
        }
        Ok(())
    }

    fn save(&mut self) -> Result<(), StorageError> {
        let _write_lock = keyboard_write_lock(&self.path)?;
        self.save_locked()
    }

    /// Caller holds the lock through revision comparison and atomic publish.
    fn save_locked(&mut self) -> Result<(), StorageError> {
        use std::io::Write;

        let current_revision = match fs::read(&self.path) {
            Ok(bytes) => Some(Sha256::digest(&bytes).into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if current_revision != self.saved_revision {
            return Err(StorageError::Io(std::io::Error::other(
                "keyboard configuration changed since this instance loaded it; restart Clipboard before saving",
            )));
        }
        let directory = self.path.parent().ok_or_else(|| {
            StorageError::Io(std::io::Error::other(
                "keyboard config has no parent directory",
            ))
        })?;
        let temporary_path =
            directory.join(format!(".clipboard-keyboard.tmp-{}", uuid::Uuid::new_v4()));
        let contents = serde_json::to_vec_pretty(&self.config)?;
        let revision = Sha256::digest(&contents).into();
        // Own staging before writes/cleanup; a fixed path could follow an
        // unrelated file's preexisting link even while our OS lock is held.
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary_path)?;

        let result = (|| -> Result<(), StorageError> {
            file.write_all(&contents)?;
            file.sync_all()?;
            drop(file);
            crate::storage::replace_file(&temporary_path, &self.path)?;
            Ok(())
        })();

        if result.is_err() {
            let _ = fs::remove_file(&temporary_path);
        } else {
            self.saved_revision = Some(revision);
        }
        result
    }
}

fn keyboard_write_lock(path: &Path) -> Result<fs::File, StorageError> {
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock");
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(Path::new(&name))?;
    lock.lock()?;
    Ok(lock)
}

/// One-time default migration: `favoriteItem` shipped as `Ctrl+F` until the
/// detail-panel find action (`findInDetail`) claimed that chord. A config
/// that still carries exactly the old default moves to the new `Ctrl+G`
/// default; any other value is a deliberate user customization and stays
/// untouched (this cannot distinguish a manual rebind back to exactly the
/// old default). The move is skipped when `Ctrl+G` is already owned by
/// another action, so the result can never fail `normalize_and_validate`.
fn migrate_legacy_favorite_default(config: &mut KeyboardConfig) -> bool {
    const LEGACY_FAVORITE: &str = "Ctrl+F";
    const NEW_FAVORITE: &str = "Ctrl+G";

    let Some(chords) = config.shortcuts.get("favoriteItem") else {
        return false;
    };
    let is_legacy = chords.len() == 1
        && ShortcutBinding::from_str(chords[0].as_str())
            .is_ok_and(|binding| binding.canonical() == LEGACY_FAVORITE);
    if !is_legacy {
        return false;
    }

    let Some(new_identity) = ShortcutBinding::from_str(NEW_FAVORITE)
        .ok()
        .and_then(|binding| crate::platform::hotkey_common::hotkey_registration_identity(&binding))
    else {
        return false;
    };
    let taken_elsewhere = config
        .shortcuts
        .iter()
        .filter(|(action, _)| action.as_str() != "favoriteItem")
        .flat_map(|(_, chords)| chords.iter())
        .filter_map(|shortcut| ShortcutBinding::from_str(shortcut).ok())
        .filter_map(|binding| {
            crate::platform::hotkey_common::hotkey_registration_identity(&binding)
        })
        .any(|identity| identity == new_identity);
    if taken_elsewhere {
        return false;
    }

    config
        .shortcuts
        .insert("favoriteItem".to_owned(), vec![NEW_FAVORITE.to_owned()]);
    true
}

/// One-time default migration: `Enter` shipped on `copyItem` while
/// `quickPaste` was unbound; the new defaults bind `Enter` to `quickPaste`
/// so Enter pastes the selected entry. A config that still carries exactly
/// the old defaults (`copyItem` = `["Ctrl+C", "Enter"]`, `quickPaste` absent
/// or empty) moves to the new split. Any other value on either action is a
/// deliberate customization and stays untouched.
fn migrate_legacy_enter_paste_default(config: &mut KeyboardConfig) -> bool {
    const NEW_COPY: &str = "Ctrl+C";
    const ENTER: &str = "Enter";

    let Some(copy_chords) = config
        .shortcuts
        .get("copyItem")
        .and_then(|chords| canonical_chords(chords))
    else {
        return false;
    };
    let mut legacy_copy = copy_chords;
    legacy_copy.sort();
    legacy_copy.dedup();
    if legacy_copy != [NEW_COPY, ENTER] {
        return false;
    }

    let quick_paste_is_default = config
        .shortcuts
        .get("quickPaste")
        .is_none_or(|chords| chords.is_empty());
    if !quick_paste_is_default {
        return false;
    }

    config
        .shortcuts
        .insert("copyItem".to_owned(), vec![NEW_COPY.to_owned()]);
    config
        .shortcuts
        .insert("quickPaste".to_owned(), vec![ENTER.to_owned()]);
    true
}

fn canonical_chords(chords: &[String]) -> Option<Vec<String>> {
    chords
        .iter()
        .map(|shortcut| {
            ShortcutBinding::from_str(shortcut)
                .ok()
                .map(|binding| binding.canonical())
        })
        .collect()
}

/// Backfills bundled defaults for actions that are absent from a loaded
/// config file. The settings UI only ever rebinds an action to a new chord
/// list (possibly empty), never deletes its key, so a missing key means the
/// file predates the action — without this merge, upgraders never receive
/// new defaults like `toggleFloatPanel`. Defaults whose chords would
/// collide with a binding the user already owns are skipped, so the merge
/// can never introduce a `normalize_and_validate` conflict or fail load.
fn merge_missing_default_actions(mut config: KeyboardConfig) -> (KeyboardConfig, bool) {
    let taken: HashSet<String> = config
        .shortcuts
        .values()
        .flatten()
        .filter_map(|shortcut| ShortcutBinding::from_str(shortcut).ok())
        .filter_map(|binding| {
            crate::platform::hotkey_common::hotkey_registration_identity(&binding)
        })
        .collect();

    let mut merged = false;
    for (action, chords) in KeyboardConfig::default().shortcuts {
        if chords.is_empty() || config.shortcuts.contains_key(&action) {
            continue;
        }
        if chords.iter().any(|chord| {
            ShortcutBinding::from_str(chord)
                .ok()
                .and_then(|binding| {
                    crate::platform::hotkey_common::hotkey_registration_identity(&binding)
                })
                .is_some_and(|identity| taken.contains(&identity))
        }) {
            continue;
        }
        config.shortcuts.insert(action, chords);
        merged = true;
    }
    (config, merged)
}

pub(crate) fn normalize_and_validate(config: &mut KeyboardConfig) -> Result<(), StorageError> {
    let mut owners = HashMap::<String, String>::new();

    for (action, shortcuts) in &mut config.shortcuts {
        validate_action_name(action)?;
        *shortcuts = normalize_shortcuts(shortcuts)?;

        for shortcut in shortcuts {
            // Compare the resolved OS chord, not the spelling: `Ctrl+Esc` and
            // `Ctrl+Escape` are different canonicals that register the same
            // virtual key, so a string comparison would miss the collision.
            let Some(identity) = ShortcutBinding::from_str(shortcut)
                .ok()
                .and_then(|binding| {
                    crate::platform::hotkey_common::hotkey_registration_identity(&binding)
                })
            else {
                // A key without a global-hotkey mapping is kept (older configs
                // may contain one) but cannot collide with anything.
                continue;
            };
            if let Some(existing_action) = owners.insert(identity, action.clone()) {
                return Err(StorageError::ShortcutConflict {
                    shortcut: shortcut.clone(),
                    first_action: existing_action,
                    second_action: action.clone(),
                });
            }
        }
    }

    Ok(())
}

fn normalize_shortcuts(shortcuts: &[String]) -> Result<Vec<String>, StorageError> {
    let mut seen = HashSet::new();
    let mut normalized = Vec::with_capacity(shortcuts.len());

    for shortcut in shortcuts {
        let canonical = ShortcutBinding::from_str(shortcut)
            .map_err(|error| StorageError::InvalidShortcut(error.to_string()))?
            .canonical();
        if seen.insert(canonical.clone()) {
            normalized.push(canonical);
        }
    }

    Ok(normalized)
}

fn validate_action_name(action: &str) -> Result<(), StorageError> {
    let mut characters = action.chars();
    let valid_first = characters
        .next()
        .is_some_and(|character| character.is_ascii_lowercase());
    let valid_rest = characters.all(|character| character.is_ascii_alphanumeric());

    if valid_first && valid_rest {
        Ok(())
    } else {
        Err(StorageError::InvalidKeyboardAction(action.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::SystemTime};

    use serde_json::{Value, json};

    use super::KeyboardConfigStore;
    use crate::storage::StorageError;

    #[test]
    fn keyboard_writes_preserve_preexisting_staging_and_its_external_alias() {
        for initial_creation in [true, false] {
            let project = temporary_directory("staging-alias");
            fs::create_dir_all(project.join("conf")).unwrap();
            let mut store =
                (!initial_creation).then(|| KeyboardConfigStore::load(&project).unwrap());
            let unrelated = project.join("unrelated.txt");
            let staging = project.join("conf/.keyboard.json.tmp");
            fs::write(&unrelated, b"unrelated existing content").unwrap();
            fs::hard_link(&unrelated, &staging).unwrap();
            if let Some(store) = store.as_mut() {
                store.delete_action("toggleWindow").unwrap();
            } else {
                KeyboardConfigStore::load(&project).unwrap();
            }
            let original = fs::read(&unrelated).unwrap();
            let staged = fs::read(&staging);
            let loaded = KeyboardConfigStore::load(&project).unwrap();
            assert_eq!(
                loaded.config().shortcuts["toggleWindow"].is_empty(),
                !initial_creation
            );
            let entries = fs::read_dir(project.join("conf")).unwrap().count();
            fs::remove_dir_all(project).unwrap();
            assert!(
                original == b"unrelated existing content",
                "keyboard write overwrote the external alias"
            );
            assert_eq!(staged.unwrap(), b"unrelated existing content");
            assert_eq!(
                entries, 3,
                "no owned staging should survive a successful write"
            );
        }
    }

    #[test]
    fn concurrent_keyboard_saves_from_one_revision_have_one_winner() {
        let project = temporary_directory("concurrent-save");
        let first = KeyboardConfigStore::load(&project).unwrap();
        let second = KeyboardConfigStore::load(&project).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let workers = [first, second]
            .into_iter()
            .enumerate()
            .map(|(index, mut store)| {
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    store
                        .set_action_shortcuts(
                            format!("customAction{index}"),
                            vec![format!("Ctrl+F{}", index + 10)],
                        )
                        .is_ok()
                })
            })
            .collect::<Vec<_>>();
        let winners = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .filter(|won| *won)
            .count();
        let reopened = KeyboardConfigStore::load(&project).unwrap();
        let committed = reopened
            .config()
            .shortcuts
            .keys()
            .filter(|action| action.starts_with("customAction"))
            .count();
        fs::remove_dir_all(project).unwrap();
        assert_eq!(winners, 1);
        assert_eq!(committed, 1);
    }

    #[test]
    fn concurrent_keyboard_initialization_publishes_one_valid_default_file() {
        let project = temporary_directory("concurrent-load");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let workers = (0..4)
            .map(|_| {
                let project = project.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    KeyboardConfigStore::load(&project)
                        .unwrap()
                        .config()
                        .shortcuts
                        .clone()
                })
            })
            .collect::<Vec<_>>();
        let configs = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>();
        let saved: Value =
            serde_json::from_slice(&fs::read(project.join("conf/keyboard.json")).unwrap()).unwrap();
        assert_eq!(saved["shortcuts"]["toggleWindow"], json!(["Alt+C"]));
        assert!(configs.iter().all(|config| config == &configs[0]));
        assert_eq!(quarantine_count(&project.join("conf")), 0);
        assert!(!project.join("conf/.keyboard.json.tmp").exists());
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn creates_a_separate_keyboard_configuration_file() {
        let project = temporary_directory("default");

        let store = KeyboardConfigStore::load(&project).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();

        assert_eq!(store.path(), project.join("conf/keyboard.json"));
        assert_eq!(saved["shortcuts"]["toggleWindow"], json!(["Alt+C"]));
        assert_eq!(saved["shortcuts"]["toggleFloatPanel"], json!(["Alt+V"]));
        assert_eq!(saved["shortcuts"]["copyItem"], json!(["Ctrl+C"]));
        assert_eq!(saved["shortcuts"]["deleteItem"], json!(["Ctrl+D"]));
        assert_eq!(saved["shortcuts"]["favoriteItem"], json!(["Ctrl+G"]));
        assert_eq!(saved["shortcuts"]["findInDetail"], json!(["Ctrl+F"]));
        assert_eq!(saved["shortcuts"]["addTag"], json!(["Ctrl+T"]));
        assert_eq!(saved["shortcuts"]["openDetail"], json!(["Space", "Ctrl+E"]));
        assert_eq!(saved["shortcuts"]["selectAll"], json!(["Ctrl+A"]));
        assert_eq!(saved["shortcuts"]["quickPaste"], json!(["Enter"]));
        assert_eq!(saved["shortcuts"]["plainPaste"], json!(["Ctrl+Shift+V"]));
        assert_eq!(saved["shortcuts"]["quickCopy1"], json!(["Ctrl+1"]));
        assert_eq!(saved["shortcuts"]["quickCopy9"], json!(["Ctrl+9"]));
        assert_eq!(saved["shortcuts"]["hideWindow"], json!(["Escape"]));
        assert_eq!(saved["shortcuts"]["focusSearch"], json!(["/", "Ctrl+K"]));
        assert_eq!(saved["shortcuts"]["clearSelection"], json!(["Backspace"]));
        assert_eq!(saved["shortcuts"]["downloadItem"], json!(["Ctrl+S"]));
        assert_eq!(saved["shortcuts"]["moveSelectionUp"], json!(["Arrowup"]));
        assert_eq!(
            saved["shortcuts"]["moveSelectionDown"],
            json!(["Arrowdown"])
        );
        assert_eq!(
            saved["shortcuts"]["switchFilterNext"],
            json!(["Alt+Arrowright"])
        );
        assert_eq!(
            saved["shortcuts"]["switchFilterPrev"],
            json!(["Alt+Arrowleft"])
        );
        assert_eq!(saved["shortcuts"]["switchFilter1"], json!(["Alt+1"]));
        assert_eq!(saved["shortcuts"]["switchFilter7"], json!(["Alt+7"]));
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn stores_multiple_bindings_for_one_action() {
        let project = temporary_directory("multiple");
        let mut store = KeyboardConfigStore::load(&project).unwrap();

        let saved = store
            .set_action_shortcuts(
                "toggleWindow".to_owned(),
                vec![
                    "shift + ctrl + y".to_owned(),
                    "Shift+Shift".to_owned(),
                    "Ctrl+Shift+Y".to_owned(),
                ],
            )
            .unwrap();

        assert_eq!(saved, vec!["Ctrl+Shift+Y", "Shift+Shift"]);
        let reopened = KeyboardConfigStore::load(&project).unwrap();
        assert_eq!(reopened.config().shortcuts["toggleWindow"], saved);
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn allows_window_actions_without_a_global_hotkey_mapping() {
        let project = temporary_directory("window-action");
        let mut store = KeyboardConfigStore::load(&project).unwrap();

        // `focusSearch` is a window action; `/` has no global-hotkey mapping
        // and must still be saveable.
        let saved = store
            .set_action_shortcuts(
                "focusSearch".to_owned(),
                vec!["/".to_owned(), "Ctrl+K".to_owned()],
            )
            .unwrap();
        assert_eq!(saved, vec!["/", "Ctrl+K"]);

        // A global action still rejects an unregistrable key.
        let error = store
            .set_action_shortcuts("toggleWindow".to_owned(), vec!["/".to_owned()])
            .unwrap_err();
        assert!(matches!(error, StorageError::InvalidShortcut(_)));

        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn rejects_a_binding_owned_by_another_action() {
        let project = temporary_directory("conflict");
        let mut store = KeyboardConfigStore::load(&project).unwrap();

        let error = store
            .set_action_shortcuts("quickPaste".to_owned(), vec!["Alt+V".to_owned()])
            .unwrap_err();

        assert!(matches!(
            error,
            StorageError::ShortcutConflict { shortcut, .. } if shortcut == "Alt+V"
        ));
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn preserves_unknown_keyboard_configuration_fields() {
        let project = temporary_directory("preserve");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        fs::write(
            config_directory.join("keyboard.json"),
            serde_json::to_vec_pretty(&json!({
                "shortcuts": { "toggleWindow": ["Alt+C"] },
                "doubleTapIntervalMs": 280
            }))
            .unwrap(),
        )
        .unwrap();
        let mut store = KeyboardConfigStore::load(&project).unwrap();

        store
            .set_action_shortcuts("toggleWindow".to_owned(), vec!["Ctrl+Space".to_owned()])
            .unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();

        assert_eq!(saved["doubleTapIntervalMs"], 280);
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn merges_missing_default_actions_into_an_existing_config() {
        let project = temporary_directory("merge-missing");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        // A v1.5.2-era file: no toggleFloatPanel key at all.
        fs::write(
            config_directory.join("keyboard.json"),
            serde_json::to_vec_pretty(&json!({
                "shortcuts": { "toggleWindow": ["Ctrl+Space"], "copyItem": [] }
            }))
            .unwrap(),
        )
        .unwrap();

        let store = KeyboardConfigStore::load(&project).unwrap();

        assert_eq!(store.config().shortcuts["toggleWindow"], vec!["Ctrl+Space"]);
        assert_eq!(store.config().shortcuts["toggleFloatPanel"], vec!["Alt+V"]);
        // An explicit empty binding is a user choice, not a missing key.
        assert_eq!(store.config().shortcuts["copyItem"], Vec::<String>::new());
        // The merge is persisted so later saves keep the new defaults.
        let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
        assert_eq!(saved["shortcuts"]["toggleFloatPanel"], json!(["Alt+V"]));
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn skips_a_default_that_would_conflict_with_existing_bindings() {
        let project = temporary_directory("merge-conflict");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        // The user kept the v1.5.2 default Alt+V for toggleWindow, which is
        // also the new toggleFloatPanel default: the merge must skip the
        // float default instead of failing load with a conflict.
        fs::write(
            config_directory.join("keyboard.json"),
            serde_json::to_vec_pretty(&json!({
                "shortcuts": { "toggleWindow": ["Alt+V"] }
            }))
            .unwrap(),
        )
        .unwrap();

        let store = KeyboardConfigStore::load(&project).unwrap();

        assert_eq!(store.config().shortcuts["toggleWindow"], vec!["Alt+V"]);
        assert!(!store.config().shortcuts.contains_key("toggleFloatPanel"));
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn migrates_the_legacy_favorite_default_and_backfills_find_in_detail() {
        let project = temporary_directory("migrate-favorite");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        // A pre-findInDetail file: favoriteItem still carries the exact old
        // shipped default `Ctrl+F`.
        fs::write(
            config_directory.join("keyboard.json"),
            serde_json::to_vec_pretty(&json!({
                "shortcuts": { "favoriteItem": ["Ctrl+F"], "toggleWindow": ["Alt+C"] }
            }))
            .unwrap(),
        )
        .unwrap();

        let store = KeyboardConfigStore::load(&project).unwrap();

        assert_eq!(store.config().shortcuts["favoriteItem"], vec!["Ctrl+G"]);
        // The freed chord is picked up by the default merge right after the
        // migration (merge runs second by design).
        assert_eq!(store.config().shortcuts["findInDetail"], vec!["Ctrl+F"]);
        let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
        assert_eq!(saved["shortcuts"]["favoriteItem"], json!(["Ctrl+G"]));
        assert_eq!(saved["shortcuts"]["findInDetail"], json!(["Ctrl+F"]));
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn keeps_a_customized_favorite_binding_untouched() {
        let project = temporary_directory("migrate-favorite-custom");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        fs::write(
            config_directory.join("keyboard.json"),
            serde_json::to_vec_pretty(&json!({
                "shortcuts": { "favoriteItem": ["Ctrl+Shift+F"], "toggleWindow": ["Alt+C"] }
            }))
            .unwrap(),
        )
        .unwrap();

        let store = KeyboardConfigStore::load(&project).unwrap();

        assert_eq!(
            store.config().shortcuts["favoriteItem"],
            vec!["Ctrl+Shift+F"]
        );
        assert_eq!(store.config().shortcuts["findInDetail"], vec!["Ctrl+F"]);
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn skips_the_favorite_migration_when_the_new_chord_is_taken() {
        let project = temporary_directory("migrate-favorite-taken");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        // `Ctrl+G` is already owned by another action: migrating would trade
        // one conflict for another, so favoriteItem keeps `Ctrl+F` and the
        // merge must also skip the `findInDetail` backfill (chord still owned).
        fs::write(
            config_directory.join("keyboard.json"),
            serde_json::to_vec_pretty(&json!({
                "shortcuts": {
                    "favoriteItem": ["Ctrl+F"],
                    "toggleWindow": ["Ctrl+G"]
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let store = KeyboardConfigStore::load(&project).unwrap();

        assert_eq!(store.config().shortcuts["favoriteItem"], vec!["Ctrl+F"]);
        assert!(!store.config().shortcuts.contains_key("findInDetail"));
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn migrates_the_legacy_enter_copy_default_to_quick_paste() {
        for quick_paste in [Some(json!([])), None] {
            let project = temporary_directory("migrate-enter-paste");
            let config_directory = project.join("conf");
            fs::create_dir_all(&config_directory).unwrap();
            // A pre-quickPaste-default file: Enter still ships on copyItem and
            // quickPaste is empty (or absent in an even older file).
            let mut shortcuts = serde_json::Map::new();
            shortcuts.insert("copyItem".to_owned(), json!(["Ctrl+C", "Enter"]));
            if let Some(quick_paste) = quick_paste.clone() {
                shortcuts.insert("quickPaste".to_owned(), quick_paste);
            }
            fs::write(
                config_directory.join("keyboard.json"),
                serde_json::to_vec_pretty(&json!({ "shortcuts": shortcuts })).unwrap(),
            )
            .unwrap();

            let store = KeyboardConfigStore::load(&project).unwrap();

            assert_eq!(store.config().shortcuts["copyItem"], vec!["Ctrl+C"]);
            assert_eq!(store.config().shortcuts["quickPaste"], vec!["Enter"]);
            let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
            assert_eq!(saved["shortcuts"]["copyItem"], json!(["Ctrl+C"]));
            assert_eq!(saved["shortcuts"]["quickPaste"], json!(["Enter"]));
            fs::remove_dir_all(project).unwrap();
        }
    }

    #[test]
    fn keeps_customized_enter_or_quick_paste_bindings_untouched() {
        let project = temporary_directory("migrate-enter-paste-custom");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        // The user added F2 to copyItem: a deliberate customization, not the
        // exact old default. quickPaste stays explicitly empty.
        fs::write(
            config_directory.join("keyboard.json"),
            serde_json::to_vec_pretty(&json!({
                "shortcuts": {
                    "copyItem": ["Ctrl+C", "Enter", "F2"],
                    "quickPaste": []
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let store = KeyboardConfigStore::load(&project).unwrap();

        assert_eq!(
            store.config().shortcuts["copyItem"],
            vec!["Ctrl+C", "Enter", "F2"]
        );
        assert_eq!(store.config().shortcuts["quickPaste"], Vec::<String>::new());
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn quarantines_an_unparsable_keyboard_config_instead_of_failing() {
        let project = temporary_directory("corrupt-unparsable");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        fs::write(config_directory.join("keyboard.json"), b"{ not valid json").unwrap();

        let store = KeyboardConfigStore::load(&project)
            .expect("an unparsable keyboard config must not abort startup");

        assert_eq!(store.config().shortcuts["toggleWindow"], vec!["Alt+C"]);
        assert_eq!(quarantine_count(&config_directory), 1);
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn quarantines_a_wrong_shape_keyboard_config_instead_of_failing() {
        let project = temporary_directory("corrupt-shape");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        fs::write(
            config_directory.join("keyboard.json"),
            serde_json::to_vec_pretty(&json!({
                "shortcuts": { "toggleWindow": "Alt+C" }
            }))
            .unwrap(),
        )
        .unwrap();

        let store = KeyboardConfigStore::load(&project)
            .expect("a wrong-shape keyboard config must not abort startup");

        assert_eq!(store.config().shortcuts["toggleWindow"], vec!["Alt+C"]);
        assert_eq!(quarantine_count(&config_directory), 1);
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn quarantines_every_corrupt_generation_without_overwriting_recovery_files() {
        let project = temporary_directory("corrupt-generations");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        let originals = [
            b"{ damaged one".to_vec(),
            b"{ damaged two".to_vec(),
            b"{ damaged three".to_vec(),
        ];
        for original in &originals {
            fs::write(config_directory.join("keyboard.json"), original).unwrap();
            KeyboardConfigStore::load(&project).unwrap();
        }
        let mut recovered = fs::read_dir(&config_directory)
            .unwrap()
            .map(Result::unwrap)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("keyboard.json.corrupt-")
            })
            .map(|entry| fs::read(entry.path()).unwrap())
            .collect::<Vec<_>>();
        let mut expected = originals.to_vec();
        recovered.sort();
        expected.sort();
        fs::remove_dir_all(project).unwrap();
        assert_eq!(recovered, expected);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn rejects_defaults_when_corrupt_config_cannot_be_quarantined() {
        use std::os::windows::fs::OpenOptionsExt;

        let project = temporary_directory("corrupt-locked");
        let config_directory = project.join("conf");
        fs::create_dir_all(&config_directory).unwrap();
        let path = config_directory.join("keyboard.json");
        let original = b"{ damaged but recoverable";
        fs::write(&path, original).unwrap();
        // Share reads only: parsing remains possible, but Windows denies both
        // rename and deletion while this isolated fixture is held open.
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        let result = KeyboardConfigStore::load(&project);
        let retained = fs::read(&path).unwrap();
        drop(held);
        fs::remove_dir_all(project).unwrap();
        assert!(
            result.is_err(),
            "unquarantined input must not report defaults loaded"
        );
        assert_eq!(retained, original);
    }

    #[test]
    fn deleting_an_action_is_not_undone_by_the_default_merge() {
        let project = temporary_directory("delete-action");
        let mut store = KeyboardConfigStore::load(&project).unwrap();
        assert_eq!(store.config().shortcuts["toggleWindow"], vec!["Alt+C"]);

        store.delete_action("toggleWindow").unwrap();
        let reopened = KeyboardConfigStore::load(&project).unwrap();

        assert_eq!(
            reopened.config().shortcuts["toggleWindow"],
            Vec::<String>::new()
        );
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn rejects_alias_collisions_that_map_to_the_same_os_chord() {
        let project = temporary_directory("alias-collision");
        let mut store = KeyboardConfigStore::load(&project).unwrap();
        store
            .set_action_shortcuts("toggleWindow".to_owned(), vec!["Ctrl+Esc".to_owned()])
            .unwrap();

        let error = store
            .set_action_shortcuts("quickPaste".to_owned(), vec!["Ctrl+Escape".to_owned()])
            .unwrap_err();

        assert!(
            matches!(error, StorageError::ShortcutConflict { .. }),
            "{error:?}"
        );
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn rejects_a_key_without_a_global_hotkey_mapping() {
        let project = temporary_directory("unsupported-key");
        let mut store = KeyboardConfigStore::load(&project).unwrap();

        let error = store
            .set_action_shortcuts("toggleWindow".to_owned(), vec!["Ctrl+,".to_owned()])
            .unwrap_err();

        assert!(
            matches!(error, StorageError::InvalidShortcut(_)),
            "{error:?}"
        );
        fs::remove_dir_all(project).unwrap();
    }

    fn quarantine_count(config_directory: &std::path::Path) -> usize {
        fs::read_dir(config_directory)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("keyboard.json.corrupt-")
            })
            .count()
    }

    fn temporary_directory(label: &str) -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        std::env::temp_dir().join(format!(
            "clipboard-keyboard-config-{label}-{}-{unique}",
            std::process::id()
        ))
    }
}
