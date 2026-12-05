//! Rune preview build of Clipboard Desktop (milestones M0–M5 are cumulative).
//!
//! The released app's SQLite database is opened read-only (`clipboard_core::history`) for the
//! main list, search, detail and keyboard path. On top of that M0 shell sit the layers added by
//! later milestones: M2 capture/mutation against a preview-owned writable store, M3 settings and
//! theme-pack editing, M4 tray/global shortcut plus secondary windows, and M5 rich-content detail
//! previews. History reads never write to the released app's data.

#![forbid(unsafe_code)]

mod api;
mod cli;
mod palette;
mod rich;
mod secondary;
#[cfg(test)]
mod test_support;
mod tokens;
mod view;

use tokens::ThemePack;

use std::path::PathBuf;
use std::sync::Arc;

use clipboard_core::history::{HistoryDetail, HistoryReader, HistoryRow};
use clipboard_core::history_write::WriteStore;
use clipboard_core::logging::{Level, Logger};
use clipboard_core::settings::SettingsStore;
use clipboard_core::settings_inventory::SettingsInventory;
use clipboard_core::settings_search::SearchIndex;
use clipboard_core::{Paths, PreviewConfig};
use rune::{
    App, AppHandle, AppSpec, CloseResponse, Image, ImageCache, Key, KeyEvent, SharedWindowSpec,
    TextEdit, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Waker, WindowBackdrop, WindowOptions,
};

/// Reverse-DNS identifier for the preview build (ADR-06).
const APP_ID: &str = "com.clipboard.desktop.rune";

const DEFAULT_WIDTH: f32 = 730.0;
const DEFAULT_HEIGHT: f32 = 700.0;
const MIN_WIDTH: f32 = 730.0;
const MIN_HEIGHT: f32 = 500.0;
/// The released build's `pageSizeLimit` default; M1 keeps one page in memory.
const PAGE_SIZE: u32 = 500;

/// M3 settings-window state: registry route, search filter, edited values and theme pack.
/// Kept separate from `State` so the settings subsystem owns its own fields and methods instead
/// of scattering nine loosely related fields through the shared window state.
pub struct SettingsState {
    // Selected registry route, search filter and edited values.
    section: usize,
    query: TextEdit,
    values: SettingsStore,
    path: PathBuf,
    // ADR-09: theme-pack JSON editing, validation and preview state.
    theme_json: TextEdit,
    theme_pack: ThemePack,
    theme_status: Option<String>,
    /// Generated 163-entry search index, with a registry-derived fallback.
    index: SearchIndex,
    /// Full generated inventory (29 sections / 163 settings) driving the detail pane.
    inventory: SettingsInventory,
    /// One reusable editor for text settings; `text_field_id` says which field it currently holds.
    /// A single editor avoids one `TextEdit` per field while still using Rune's native IME binding.
    text_editor: TextEdit,
    text_field_id: Option<String>,
}

/// Shared state of the Rune preview: M0–M5 capabilities live in one `App` because Rune's
/// `SharedWindowSpec` keeps the main, settings and float windows in sync through this value.
/// Grouped by concern below; `impl State` methods are ordered to match these groups.
struct State {
    // M0 facts, still rendered in the header/status line.
    config: PreviewConfig,
    config_source: String,
    data_root: String,
    // M1 main path.
    search: TextEdit,
    database_path: PathBuf,
    rows: Vec<HistoryRow>,
    selected: Option<usize>,
    detail: Option<HistoryDetail>,
    /// Tauri parity: the default `detailDisplayMode` is not split, so selecting a row opens an
    /// overlay `DetailPanel` with an `onclose` button. This flag tracks that open/closed state;
    /// `detail` may stay loaded underneath after closing without painting the panel.
    detail_open: bool,
    history_error: Option<String>,
    /// Last query applied to the database. `poll` compares it with `search.text` so edits made
    /// through IME composition are picked up without a UI-thread cursor dance.
    applied_query: String,
    // M2: preview-owned writable store (ADR-06). Never points at the released database.
    preview_database_path: PathBuf,
    store: Option<WriteStore>,
    use_preview: bool,
    last_action: Option<String>,
    // M4: AppHandle is stored so a global shortcut (a plain fn handler) can show/focus the window.
    handle: Option<AppHandle<State>>,
    shortcut_status: Option<String>,
    // M4: retained handles of the two secondary windows. Tray shortcuts open them today; the
    // main-window toolbar (view.rs) calls `handle.open()` so they are reachable without a tray.
    settings_window: Option<rune::WindowHandle>,
    float_window: Option<rune::WindowHandle>,
    // M3 settings window: route, search, values, theme pack and inventory.
    settings: SettingsState,
    // M5 media preview state, grouped so the God State does not scatter image/file concerns.
    media: MediaState,
    /// M5/Tauri Toolbar parity: the active history group filter.
    pub active_filter: HistoryFilterKind,
    /// F28 detail editor: Rune's `text_input` needs a State-owned `TextEdit` to bind `on_edit`.
    /// Kept separate from settings' editor so the two windows never share draft text.
    pub detail_edit: TextEdit,
    pub detail_edit_id: Option<String>,
    /// Title rename (Tauri `DetailPanel.svelte:515-565`): a dedicated draft so renaming never
    /// shares the body editor's `TextEdit` (agent-115's per-window binding lesson).
    pub title_edit: TextEdit,
    pub title_edit_id: Option<String>,
}

/// Selection-derived media state: the image decoder handle, its waker, and the parsed file list.
/// `ImageCache` is created lazily on the first image row, so a text-only session pays no worker
/// cost; the file list is parsed once per selection instead of on every rendered frame.
pub struct MediaState {
    pub image_cache: Option<ImageCache>,
    pub image_waker: Option<Waker>,
    pub preview_image: Option<Image>,
    pub image_status: Option<String>,
    pub files: Vec<clipboard_core::file_entries::FileEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryFilterKind {
    All,
    Text,
    Links,
    Images,
    Files,
    /// Soft-deleted rows (recycle bin view, F27).
    Recycle,
}

impl HistoryFilterKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Text => "Text",
            Self::Links => "Links",
            Self::Images => "Images",
            Self::Files => "Files",
            Self::Recycle => "Recycle",
        }
    }

    pub fn storage_kind(self) -> Option<&'static str> {
        match self {
            Self::Text => Some("text"),
            Self::Links => Some("link"),
            Self::Images => Some("image"),
            Self::Files => Some("file"),
            Self::All | Self::Recycle => None,
        }
    }

    /// Whether this filter shows soft-deleted rows instead of live ones (F27).
    pub fn include_deleted(self) -> bool {
        matches!(self, Self::Recycle)
    }
}

impl State {
    fn new(
        config: PreviewConfig,
        config_source: String,
        data_root: PathBuf,
        paths: &Paths,
    ) -> Self {
        // Headless verification needs to inject a fixture database with all ten content types.
        // An explicit override is accepted only alongside the headless switch, so a normal launch
        // can never be tricked into reading a different user's history.
        let database_path = if std::env::var_os("CLIPBOARD_RUNE_HEADLESS").is_some()
            && let Some(fixture) = std::env::var_os("CLIPBOARD_RUNE_FIXTURE_DB")
        {
            PathBuf::from(fixture)
        } else {
            paths
                .existing_data_root()
                .join("storage/database/clipboard.sqlite3")
        };
        let preview_database_path = paths.data_root().join("storage/database/clipboard.sqlite3");
        let store = WriteStore::open(paths.data_root()).ok();
        // Parse the embedded inventory once; both the search index and the field schema need it,
        // and serde_json over 79 KB is not free even at startup.
        let inventory = SettingsInventory::from_json(
            include_str!("../../../assets/settings-inventory.json").as_bytes(),
        )
        .unwrap_or_default();
        let search_entries = if inventory.sections.is_empty() {
            SearchIndex::from_sections(clipboard_core::settings_registry::sections()).entries
        } else {
            inventory.search_entries()
        };
        let mut state = Self {
            config,
            config_source,
            data_root: data_root.display().to_string(),
            search: TextEdit::new(""),
            database_path,
            rows: Vec::new(),
            selected: None,
            detail: None,
            detail_open: false,
            history_error: None,
            applied_query: String::new(),
            preview_database_path,
            store,
            use_preview: false,
            last_action: None,
            handle: None,
            shortcut_status: None,
            settings_window: None,
            float_window: None,
            detail_edit: TextEdit::new(""),
            detail_edit_id: None,
            title_edit: TextEdit::new(""),
            title_edit_id: None,
            settings: SettingsState {
                section: 0,
                query: TextEdit::new(""),
                values: SettingsStore::default(),
                path: paths.data_root().join("conf").join("settings.json"),
                theme_json: TextEdit::new("{}"),
                theme_pack: ThemePack::default(),
                theme_status: None,
                // 163 entries extracted from the released Svelte settings system (29 sections,
                // 135 search templates). Embedded at compile time: no runtime file dependency.
                index: SearchIndex::new(search_entries),
                inventory,
                text_editor: TextEdit::new(""),
                text_field_id: None,
            },
            media: MediaState {
                image_cache: None,
                image_waker: None,
                preview_image: None,
                image_status: None,
                files: Vec::new(),
            },
            active_filter: HistoryFilterKind::All,
        };
        state.refresh();
        state
    }

    /// Re-reads the list from the released database. Cheap at M1: one short-lived read-only
    /// connection and at most 500 rows. Full bodies are loaded only on selection.
    fn refresh(&mut self) {
        let path = if self.use_preview {
            &self.preview_database_path
        } else {
            &self.database_path
        };
        match HistoryReader::open_file(path) {
            Err(error) => {
                self.rows.clear();
                self.detail = None;
                self.detail_open = false;
                self.media.files.clear();
                self.clear_image_preview();
                self.selected = None;
                self.history_error = Some(error.to_string());
            }
            Ok(reader) => {
                let query = self.search.text.trim();
                let query = if query.is_empty() { None } else { Some(query) };
                let result = if self.active_filter.include_deleted() {
                    reader.list_deleted(query, PAGE_SIZE)
                } else {
                    reader.list_filtered(query, false, self.active_filter.storage_kind(), PAGE_SIZE)
                };
                match result {
                    Ok(rows) => {
                        self.history_error = None;
                        self.rows = rows;
                        // Keep the selection when it still names the same row.
                        if let Some(index) = self.selected
                            && self.rows.get(index).is_none()
                        {
                            self.selected = None;
                            self.detail = None;
                            self.detail_open = false;
                            self.media.files.clear();
                            self.clear_image_preview();
                        }
                    }
                    Err(error) => {
                        self.history_error = Some(error.to_string());
                        self.rows.clear();
                        self.detail = None;
                        self.detail_open = false;
                        self.media.files.clear();
                        self.clear_image_preview();
                    }
                }
            }
        }
        self.applied_query = self.search.text.clone();
    }

    /// Called once with the event-loop waker. Keep it until an image row is actually selected;
    /// building `ImageCache` here would spawn its worker even for a text-only session.
    fn setup(&mut self, waker: Waker) {
        self.media.image_waker = Some(waker);
    }

    fn load_image_preview(&mut self, path: &str, scale: f32) {
        self.media.preview_image = None;
        if path.is_empty() {
            self.media.image_status = Some("image has no resource path".into());
            return;
        }
        if self.media.image_cache.is_none() {
            let Some(waker) = self.media.image_waker.clone() else {
                self.media.image_status = Some("image cache unavailable".into());
                return;
            };
            self.media.image_cache = Some(ImageCache::new(waker));
        }
        let Some(cache) = &self.media.image_cache else {
            self.media.image_status = Some("image cache unavailable".into());
            return;
        };
        // `file_scaled` reads and downsamples on Rune's worker; the UI only keeps a handle.
        let image = cache.file_scaled(std::path::Path::new(path), 320.0, scale);
        self.media.preview_image = Some(image);
        self.media.image_status = Some(format!("previewing {path}"));
    }

    fn select(&mut self, index: usize) {
        if index >= self.rows.len() {
            return;
        }
        self.selected = Some(index);
        let id = self.rows[index].id.clone();
        self.load_detail(&id);
        // Tauri parity: selecting a row opens the overlay detail panel (default non-split mode).
        self.detail_open = true;
        self.refresh_image_preview();
    }

    /// Selects by stable id, which is what virtualized row handlers must use: an index is only
    /// where a row sat when the handler was built.
    fn select_by_id(&mut self, id: &str) {
        let Some(index) = self.rows.iter().position(|row| row.id == id) else {
            return;
        };
        self.selected = Some(index);
        self.load_detail(id);
        // Tauri parity: selecting a row opens the overlay detail panel (default non-split mode).
        self.detail_open = true;
        self.refresh_image_preview();
    }

    /// Closes the overlay detail panel without dropping the loaded detail: Tauri's `onclose`
    /// only hides the panel (`detailDisplayMode` stays non-split), it does not clear `detailItem`.
    /// Keeping the data lets the editor and quick actions retain their last state, and a fresh
    /// selection reopens the panel with new content.
    pub fn close_detail(&mut self) {
        self.detail_open = false;
    }

    /// Starts a scaled image preview for the selected row when it is an image resource.
    fn refresh_image_preview(&mut self) {
        let Some(detail) = &self.detail else {
            self.clear_image_preview();
            return;
        };
        if detail.kind == "image" {
            let path = detail.resource_path.clone();
            self.load_image_preview(&path, 1.0);
        } else {
            // The decoder worker pool reserves ~17 MiB (4 threads × large stacks). Dropping the
            // cache on a non-image row lets idle workers be reclaimed; the next image selection
            // recreates it lazily from the stored waker.
            self.clear_image_preview();
        }
    }

    fn load_detail(&mut self, id: &str) {
        let path = if self.use_preview {
            &self.preview_database_path
        } else {
            &self.database_path
        };
        self.detail = match HistoryReader::open_file(path) {
            Ok(reader) => match reader.detail(id) {
                Ok(detail) => detail,
                Err(error) => {
                    self.history_error = Some(error.to_string());
                    None
                }
            },
            Err(error) => {
                self.history_error = Some(error.to_string());
                None
            }
        };
        self.media.files = self
            .detail
            .as_ref()
            .map(|detail| {
                clipboard_core::file_entries::parse_file_entries(detail.metadata_json.as_deref())
            })
            .unwrap_or_default();
    }

    /// Switches between the released read-only view (M1) and the preview's own writable store
    /// (M2). ADR-06 forbids writing the released database, so writes are only possible here.
    fn toggle_preview(&mut self) -> Result<(), String> {
        if self.store.is_none() {
            return Err("preview store unavailable".into());
        }
        self.use_preview = !self.use_preview;
        self.selected = None;
        self.detail = None;
        self.detail_open = false;
        self.media.files.clear();
        self.clear_image_preview();
        self.last_action = Some(if self.use_preview {
            "preview database (writable)".into()
        } else {
            "released database (read-only)".into()
        });
        self.refresh();
        Ok(())
    }

    fn ensure_writable(&self) -> Result<&WriteStore, String> {
        if !self.use_preview {
            return Err("switch to the preview database before writing".into());
        }
        self.store
            .as_ref()
            .ok_or_else(|| "preview store unavailable".into())
    }

    /// F28: open the detail editor on the selected row. Reads the full body from the read-only
    /// detail (not the bounded list preview), and refuses cleanly when the row is not writable.
    pub fn begin_detail_edit(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let text = self
            .detail
            .as_ref()
            .map(|detail| detail.text.clone())
            .unwrap_or_default();
        // Fail early on a read-only profile so the UI never offers an editor that cannot save.
        self.ensure_writable()?;
        self.detail_edit_id = Some(id);
        self.detail_edit = TextEdit::new(text);
        Ok(())
    }

    pub fn cancel_detail_edit(&mut self) {
        self.detail_edit_id = None;
        self.detail_edit.clear();
    }

    /// Persists the draft through the same write funnel as the other actions, then refreshes the
    /// list/detail so the new title and body are visible immediately.
    pub fn save_detail_edit(&mut self) -> Result<(), String> {
        let Some(id) = self.detail_edit_id.clone() else {
            return Err("no detail being edited".into());
        };
        let text = self.detail_edit.text.clone();
        let result = self
            .ensure_writable()?
            .edit_text(&id, &text)
            .map_err(|error| error.to_string());
        self.report(result);
        self.cancel_detail_edit();
        self.refresh();
        Ok(())
    }

    /// Starts a title rename on the selected row using the dedicated draft editor. The current
    /// title comes from the full detail, and the read-only released DB refuses early.
    pub fn begin_title_edit(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let title = self
            .detail
            .as_ref()
            .map(|detail| detail.title.clone())
            .unwrap_or_default();
        self.ensure_writable()?;
        self.title_edit_id = Some(id);
        self.title_edit = TextEdit::new(title);
        Ok(())
    }

    pub fn cancel_title_edit(&mut self) {
        self.title_edit_id = None;
        self.title_edit.clear();
    }

    /// Persists the renamed title through `WriteStore::rename_title`, which flags the title as
    /// custom so a later re-capture keeps it, then refreshes the list/detail like the body editor.
    pub fn save_title_edit(&mut self) -> Result<(), String> {
        let Some(id) = self.title_edit_id.clone() else {
            return Err("no title being edited".into());
        };
        let title = self.title_edit.text.clone();
        let result = self
            .ensure_writable()?
            .rename_title(&id, &title)
            .map_err(|error| error.to_string());
        self.report(result);
        self.cancel_title_edit();
        self.refresh();
        Ok(())
    }

    fn capture_test(&mut self) -> Result<(), String> {
        let store = self.ensure_writable()?;
        let text = format!("Rune preview capture {}", now_ms());
        let outcome = store
            .capture(&text, "rune-preview", false)
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!(
            "{} {}",
            if outcome.inserted {
                "captured"
            } else {
                "reused"
            },
            outcome.id
        ));
        self.refresh();
        Ok(())
    }

    fn toggle_favorite_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let favorite = self
            .rows
            .get(self.selected.expect("selected_id checked"))
            .is_some_and(|row| row.is_favorite);
        let store = self.ensure_writable()?;
        store
            .set_favorite(&id, !favorite)
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!("favorite {} = {}", id, !favorite));
        self.refresh();
        Ok(())
    }

    fn delete_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let store = self.ensure_writable()?;
        store.soft_delete(&id).map_err(|error| error.to_string())?;
        self.last_action = Some(format!("moved {id} to recycle bin"));
        self.selected = None;
        self.detail = None;
        self.detail_open = false;
        self.media.files.clear();
        self.clear_image_preview();
        self.refresh();
        Ok(())
    }

    fn restore_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let store = self.ensure_writable()?;
        store.restore(&id).map_err(|error| error.to_string())?;
        self.last_action = Some(format!("restored {id}"));
        self.refresh();
        Ok(())
    }

    fn selected_id(&self) -> Result<String, String> {
        let index = self.selected.ok_or_else(|| "no row selected".to_owned())?;
        self.rows
            .get(index)
            .map(|row| row.id.clone())
            .ok_or_else(|| "selected row is gone".to_owned())
    }

    fn report(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {}
            Err(error) => self.last_action = Some(format!("error: {error}")),
        }
    }

    /// Moves the selection by `delta`, clamped to the loaded page.
    fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let current = self.selected.map_or(-1, |index| index as isize);
        let next = (current + delta).clamp(0, self.rows.len() as isize - 1) as usize;
        self.select(next);
    }

    fn placeholder_init() -> Self {
        Self::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        )
    }

    /// Resolves the painted palette from the config theme + the active validated theme pack.
    /// The pack lives in `SettingsState`; the base theme comes from the shared config.
    fn palette(&self, system_dark: bool) -> palette::Palette {
        let mut palette = palette::Palette::resolve(&self.config.general.theme, system_dark);
        palette.apply_pack(&self.settings.theme_pack);
        palette
    }

    /// Drops the image preview and its worker pool. Called whenever the selection is cleared by a
    /// path that does not go through `refresh_image_preview` (filter change, delete, DB toggle).
    fn clear_image_preview(&mut self) {
        self.media.preview_image = None;
        self.media.image_status = None;
        self.media.image_cache = None;
    }

    /// Classification signals for the selected row, for the detail pane's ten-type rendering.
    pub fn content_signals(&self) -> clipboard_core::content::ContentSignals {
        use clipboard_core::content::ContentSignals;
        let Some(detail) = &self.detail else {
            return ContentSignals::default();
        };
        let files = &self.media.files;
        let kind = clipboard_core::file_entries::FileSetKind::classify(files, &detail.title);
        ContentSignals {
            storage_kind: match detail.kind.as_str() {
                "link" => "link",
                "image" => "image",
                "file" => "file",
                _ => "text",
            },
            has_html: detail.has_html,
            has_rtf: detail.has_rtf,
            file_count: files.len(),
            is_folder: kind == clipboard_core::file_entries::FileSetKind::Folder,
        }
    }

    /// Changes the Toolbar group filter and refreshes the list. No-op when unchanged.
    pub fn set_filter(&mut self, filter: HistoryFilterKind) {
        if self.active_filter == filter {
            return;
        }
        self.active_filter = filter;
        self.selected = None;
        self.detail = None;
        self.detail_open = false;
        self.media.files.clear();
        self.clear_image_preview();
        self.refresh();
    }

    fn query_changed(&self) -> bool {
        self.applied_query != self.search.text
    }
}

impl SettingsState {
    /// Opens the shared text editor on one text setting. The inventory default is used when the
    /// field has never been overridden; the editor is bound to `TextEdit` in the view, so IME
    /// composition works without a per-field input widget.
    pub fn begin_text_edit(&mut self, id: &str, current: &str) {
        if self.text_field_id.as_deref() == Some(id) {
            return;
        }
        self.text_field_id = Some(id.to_owned());
        self.text_editor = TextEdit::new(current.to_owned());
    }

    pub fn cancel_text_edit(&mut self) {
        self.text_field_id = None;
        self.text_editor.clear();
    }

    /// Loads the preview's own settings overrides. A missing file is normal and yields defaults.
    fn load(&mut self) {
        if let Ok(bytes) = std::fs::read(&self.path)
            && let Ok(store) = serde_json::from_slice::<SettingsStore>(&bytes)
        {
            let (clean, rejected) = self.inventory.validate_store(&store);
            self.values = clean;
            if !rejected.is_empty() {
                // Persist the cleaned store once, so a bad hand-edit does not produce the same
                // warning on every startup. If persistence itself fails, say so: the in-memory
                // values are safe but the next launch will warn again.
                let not_persisted = self.save().is_err();
                self.theme_status = Some(format!(
                    "{} invalid setting value(s) dropped on load{}",
                    rejected.len(),
                    if not_persisted {
                        " (not persisted)"
                    } else {
                        ""
                    }
                ));
            }
        }
        // The generated inventory is a build-time artifact in the repo; the preview reads it
        // from beside its own settings file if present, otherwise the registry fallback stays.
        let index_path = self.path.with_file_name("search-index.json");
        if let Ok(bytes) = std::fs::read(&index_path)
            && let Ok(index) = SearchIndex::load_from_json(&bytes)
            && !index.entries.is_empty()
        {
            self.index = index;
        }
    }

    /// Persists settings overrides under the preview data root (ADR-06: never the released dir).
    fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let bytes = serde_json::to_vec_pretty(&self.values).map_err(|error| error.to_string())?;
        let temp = self.path.with_extension("json.tmp");
        std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
        std::fs::rename(&temp, &self.path).map_err(|error| error.to_string())
    }

    /// Validates the JSON in the theme editor and installs it as the active preview pack.
    /// A malformed pack is rejected without changing the current one.
    fn apply_theme_json(&mut self) {
        match serde_json::from_str::<ThemePack>(&self.theme_json.text) {
            Ok(pack) => {
                if pack.colors.values().any(|value| value.starts_with(".")) {
                    self.theme_status = Some("rejected: selector-like value".into());
                    return;
                }
                self.theme_pack = pack;
                self.theme_status = Some(format!("applied {}", self.theme_pack.name));
            }
            Err(error) => self.theme_status = Some(format!("invalid JSON: {error}")),
        }
    }

    fn export_theme_json(&mut self, tx: &mut rune::Tx) {
        let json = serde_json::to_string_pretty(&self.theme_pack).unwrap_or_else(|_| "{}".into());
        self.theme_json = TextEdit::new(json.clone());
        tx.copy_then(json, |_: &mut State, _, _| {});
        self.theme_status = Some("exported to clipboard".into());
    }
}

/// Headless export of the preview's own writable store.
///
/// `CLIPBOARD_RUNE_EXPORT=<path>` makes the process dump `WriteStore::export_all()` as pretty JSON
/// to `<path>` and `WriteStore::stats()` to a sibling `<stem>.stats.json`, then exit before any
/// window, tray, shortcut or single-instance lock is created. Errors go to stderr and end the
/// process with a non-zero status so a failed export is never mistaken for a successful one.
///
/// `data_root` is passed in so the same logic can be exercised with a temp `Paths` in a unit test;
/// `main` supplies `Paths::for_current_executable().data_root()`, the same root a normal launch
/// uses, so the export honours `CLIPBOARD_RUNE_DATA_DIR` for disposable profiles.
pub(crate) fn run_export(
    data_root: &std::path::Path,
    out_path: &std::path::Path,
) -> Result<(), String> {
    let store = WriteStore::open(data_root).map_err(|error| error.to_string())?;
    let export = store.export_all().map_err(|error| error.to_string())?;
    let stats = store.stats().map_err(|error| error.to_string())?;
    let export_json = serde_json::to_vec_pretty(&export).map_err(|error| error.to_string())?;
    // `StoreStats` is a plain read-only count struct without a Serialize impl; build the JSON
    // from its public fields here so the core crate stays untouched.
    let stats_value = serde_json::json!({
        "total_items": stats.total_items,
        "deleted_items": stats.deleted_items,
        "favorite_items": stats.favorite_items,
        "total_bytes": stats.total_bytes,
    });
    let stats_json = serde_json::to_vec_pretty(&stats_value).map_err(|error| error.to_string())?;

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(out_path, &export_json).map_err(|error| error.to_string())?;

    let mut stats_path = out_path.to_path_buf();
    let stem = out_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("export");
    stats_path.set_file_name(format!("{stem}.stats.json"));
    std::fs::write(&stats_path, &stats_json).map_err(|error| error.to_string())?;

    println!(
        "exported {} item(s) to {} (stats: {})",
        export["items"].as_array().map_or(0, Vec::len),
        out_path.display(),
        stats_path.display()
    );
    Ok(())
}

fn main() {
    // Opt-in minimal loopback health API (see api.rs). Runs before every GUI side effect.
    if std::env::var_os("CLIPBOARD_RUNE_API_HEALTH").is_some() {
        api::serve_health();
    }

    // A headless export runs before every GUI side effect: no app id, no single-instance claim, no
    // config/logger, no window, no tray and no global shortcut. This makes the capability usable
    // from a script and verifiable on this machine without opening a window.
    if let Some(out_path) = std::env::var_os("CLIPBOARD_RUNE_EXPORT") {
        // `for_current_executable()` is the sole resolver that reads CLIPBOARD_RUNE_DATA_DIR
        // (paths.rs:39-45); `resolve(None, None)` would export from the real APPDATA instead of
        // the isolated preview root, so use the same root a normal launch uses.
        let data_root = Paths::for_current_executable().data_root().to_path_buf();
        if let Err(error) = run_export(&data_root, std::path::Path::new(&out_path)) {
            eprintln!("clipboard-rune export failed: {error}");
            std::process::exit(1);
        }
        return;
    }

    // `--cli` runs a read-only command without touching the GUI, config or single-instance lock.
    if let Some(args) = cli::extract_cli_args() {
        if let Err(error) = cli::run(&args) {
            eprintln!("clipboard-rune cli failed: {error}");
            std::process::exit(1);
        }
        return;
    }

    rune::set_app_id(APP_ID);
    // Headless verification (`--snap` / `--tree`) must be able to run alongside a real preview or
    // the released app; claiming the single-instance lock would make those gates fail for the
    // wrong reason. The env switch is explicit so a normal launch keeps the one-instance rule.
    let headless = std::env::var_os("CLIPBOARD_RUNE_HEADLESS").is_some();
    if !headless && !rune::single_instance(APP_ID) {
        return;
    }

    let paths = Paths::for_current_executable();

    let source = paths.existing_config_file();
    let mut startup_warnings = Vec::new();
    let config = PreviewConfig::load(&paths, |message| startup_warnings.push(message.to_owned()));

    let logger = Arc::new(
        Logger::open(&paths, Level::from_setting(&config.general.log_level))
            .unwrap_or_else(Logger::disabled),
    );
    for warning in &startup_warnings {
        logger.warn(warning);
    }
    logger.info(&format!(
        "[m1] config source={} loaded={}",
        source.display(),
        source.is_file()
    ));

    let (width, height) = window_size(&config);
    let spec = AppSpec::<State> {
        min_size: Some((MIN_WIDTH, MIN_HEIGHT)),
        setup: Some(State::setup),
        on_key: Some(on_key),
        poll: Some(poll),
        ..AppSpec::new(
            "Clipboard",
            (width, height),
            State::placeholder_init,
            view::view,
        )
    };

    let accelerator =
        std::env::var("CLIPBOARD_RUNE_SHORTCUT").unwrap_or_else(|_| "Ctrl+Alt+Shift+C".to_owned());
    let mut app = App::new(spec).global_shortcut_named(
        &accelerator,
        "com.clipboard.desktop.rune.show",
        "Show Clipboard preview",
        on_show_shortcut,
    );
    let handle = app.handle();

    let mut options = WindowOptions {
        transparent: true,
        borderless: !config.general.use_system_title_bar,
        visible: true,
        resizable: true,
        min_size: Some((MIN_WIDTH, MIN_HEIGHT)),
        always_on_top: config.general.always_on_top,
        ..WindowOptions::default()
    };
    if let Some(rect) = clipboard_core::geometry::WindowRect::from_config(
        config.window.x,
        config.window.y,
        config.window.width,
        config.window.height,
    ) {
        // The released build persists `outer_position()` (physical pixels), the same space Rune's
        // `WindowOptions::position` documents. Clamp to the current displays so a saved window
        // cannot land off-screen after a monitor change (M4).
        let areas: Vec<clipboard_core::geometry::WorkArea> = rune::displays()
            .iter()
            .map(|display| clipboard_core::geometry::WorkArea {
                x: display.position.0,
                y: display.position.1,
                width: display.size.0,
                height: display.size.1,
            })
            .collect();
        let restored = rect.clamped_to(&areas);
        options.position = Some((restored.x, restored.y));
    }
    app = app.window_options(options);

    if config.general.window_effect.eq_ignore_ascii_case("mica") {
        app = app.window_backdrop(WindowBackdrop::Mica);
    } else if config.general.window_effect.eq_ignore_ascii_case("acrylic") {
        app = app.window_backdrop(WindowBackdrop::Acrylic);
    }

    if config.window.close_to_tray {
        app = app
            .keep_running()
            .on_close_request(|_, _| CloseResponse::Close);
    }

    // M4: two secondary windows sharing State. Rune keeps them live-synced with the main window,
    // and closing either leaves the app and the other windows alive (three windows coexist).
    // They are opened hidden so the preview still starts with just the main window; the tray/view
    // can open them by key later when the full settings UI lands.
    let settings = SharedWindowSpec::new(
        "settings",
        "Clipboard — Settings",
        (720.0, 560.0),
        secondary::settings_view,
    )
    .min_size((520.0, 400.0))
    .on_key(secondary::secondary_key)
    .keep_running()
    .options(WindowOptions {
        // Headless gates must be able to reach settings controls by key; Rune's `--script` only
        // addresses visible windows (`tooling/headless/windows/target.rs:50`). A normal launch
        // still starts with just the main window.
        visible: headless,
        borderless: false,
        ..WindowOptions::default()
    });
    let settings_window = app.shared_window(settings);

    let float_panel = SharedWindowSpec::new(
        "float",
        "Clipboard — Quick",
        (320.0, 180.0),
        secondary::float_view,
    )
    .on_key(secondary::secondary_key)
    .keep_running()
    .options(WindowOptions {
        // Match the settings window: headless gates can address both secondary windows by key.
        visible: headless,
        borderless: true,
        always_on_top: true,
        min_size: Some((240.0, 120.0)),
        ..WindowOptions::default()
    });
    let float_window = app.shared_window(float_panel);

    let mut state = State::new(
        config.clone(),
        source.display().to_string(),
        paths.data_root().to_path_buf(),
        &paths,
    );
    state.settings.load();
    // Evidence that M1's read-only path actually reached the released database; a missing
    // database is recorded as an error on the status bar, not silently rendered as "no rows".
    logger.info(&format!(
        "[m1] history rows={} error={:?}",
        state.rows.len(),
        state.history_error
    ));
    let init_handle = handle.clone();
    // `State::new` runs before the secondary handles exist (it needs only the data root), so seed
    // the retained handles here, inside `init`, where the state actually enters the app. The
    // originals are cloned because the tray below also needs them.
    let init_settings_window = settings_window.clone();
    let init_float_window = float_window.clone();
    let app = app.init(move || {
        let mut state = state;
        state.handle = Some(init_handle.clone());
        state.settings_window = Some(init_settings_window.clone());
        state.float_window = Some(init_float_window.clone());
        state
    });

    let ready_handle = handle.clone();
    let ready_logger = Arc::clone(&logger);
    let app = app.on_ready(move |_| {
        let errors = ready_handle.take_shortcut_errors();
        if errors.is_empty() {
            ready_logger.info("[m4] global shortcut registered");
            return;
        }
        let summary = errors
            .iter()
            .map(|error| error.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        ready_logger.warn(&format!("[m4] global shortcut failed: {summary}"));
        ready_handle.update(move |state, _| {
            state.shortcut_status = Some(summary.clone());
        });
    });

    let tray = if headless {
        None
    } else {
        let tray = make_tray(
            handle,
            Arc::clone(&logger),
            settings_window.clone(),
            float_window.clone(),
        );
        if tray.is_none() {
            logger.warn("[m1] no system tray available; window can still be closed from the view");
        }
        tray
    };

    app.run();
    drop(tray);
    rune::release_instance();
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn window_size(config: &PreviewConfig) -> (f32, f32) {
    if let (Some(width), Some(height)) = (config.window.width, config.window.height) {
        return (
            (width as f32).clamp(MIN_WIDTH, 4096.0),
            (height as f32).clamp(MIN_HEIGHT, 4096.0),
        );
    }
    (DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

/// Called at the start of every frame. Re-run the query only when the text actually changed.
fn poll(state: &mut State, _seconds: f64, _tx: &mut rune::Tx) -> bool {
    if state.query_changed() {
        state.refresh();
        return true;
    }
    false
}

fn make_tray(
    handle: AppHandle<State>,
    logger: Arc<Logger>,
    settings_window: rune::WindowHandle,
    float_window: rune::WindowHandle,
) -> Option<Tray> {
    let icon = match TrayIcon::from_png_resized(
        include_bytes!("../../../../src-tauri/icons/32x32.png"),
        32,
    ) {
        Ok(icon) => icon,
        Err(error) => {
            logger.warn(&format!("[m1] invalid tray icon: {error}"));
            return None;
        }
    };

    let spec = TraySpec::new(APP_ID, "Clipboard (Rune preview)", icon)
        .tooltip("Clipboard — Rune preview (M1)")
        .menu(vec![
            TrayItem::action("show", "Show window"),
            TrayItem::action("hide", "Hide window"),
            TrayItem::action("settings", "Settings"),
            TrayItem::action("float", "Quick panel"),
            TrayItem::Separator,
            TrayItem::action("quit", "Quit preview"),
        ]);

    let event_logger = Arc::clone(&logger);
    let error_logger = Arc::clone(&logger);
    Tray::new(spec, move |event| match event {
        TrayEvent::Activate { .. } => handle.open(),
        TrayEvent::Menu(id) => match id.as_str() {
            "show" => handle.open(),
            "hide" => handle.hide(),
            // M4: secondary windows are opened by their retained WindowHandle. `open()` shows the
            // same tree; closing either window does not quit the app (SharedWindowSpec semantics).
            "settings" => settings_window.open(),
            "float" => float_window.open(),
            "quit" => handle.quit(),
            _ => event_logger.warn(&format!("[m4] unknown tray action: {id}")),
        },
        _ => {}
    })
    .map_err(|error| error_logger.warn(&format!("[m1] tray unavailable: {error}")))
    .ok()
}

/// Global shortcut: show/focus the main window from any application.
///
/// The released app already owns `Alt+C` (`keyboard-defaults.json`), and Rune treats a
/// registration conflict as a fatal startup error. ADR-06 requires both builds to coexist, so the
/// preview uses a distinct chord by default and allows an env override for local testing. The
/// accelerator is read once in `main`; the handler only uses the shared `AppHandle`.
fn on_show_shortcut(state: &mut State, _tx: &mut rune::Tx) {
    if let Some(handle) = &state.handle {
        handle.open();
    }
}

fn on_key(state: &mut State, event: &KeyEvent, tx: &mut rune::Tx) -> bool {
    match event.key {
        // Tauri `onclose` semantics: Escape first dismisses the open detail panel; only when no
        // panel is open does it fall through to the window's hide/close action.
        Key::Escape => {
            if state.detail_open {
                state.close_detail();
            } else {
                tx.close_window();
            }
            true
        }
        Key::Command('q') => {
            tx.quit();
            true
        }
        Key::Down => {
            state.move_selection(1);
            true
        }
        Key::Up => {
            state.move_selection(-1);
            true
        }
        // Enter copies the selected item's detail text (USER_GUIDE:93); Ctrl+Shift+C is the
        // equivalent explicit "copy current detail" chord (USER_GUIDE:94's Ctrl+C is claimed by
        // Rune's focused-text copy command, so Shift makes this an app-level chord).
        Key::Enter => {
            if let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) {
                tx.copy_then(text, |_: &mut State, _, _| {});
            }
            true
        }
        // Ctrl/Cmd+Shift+C: copy the selected detail explicitly, reusing Enter's copy_then path.
        _ if event.is_command('c') && event.mods.shift => {
            if let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) {
                tx.copy_then(text, |_: &mut State, _, _| {});
            }
            true
        }
        // Delete / Backspace move the selected row to the recycle bin (USER_GUIDE:95); both bare
        // keys reuse the existing soft-delete method. USER_GUIDE:102's Backspace only clears a
        // multi-selection, which this preview has no UI state for.
        Key::Delete | Key::Backspace => {
            let result = state.delete_selected();
            state.report(result);
            true
        }
        // Ctrl/Cmd+Home / Ctrl/Cmd+End jump to the first / last loaded row by reusing
        // move_selection's clamp: a delta larger than the page lands on the boundary.
        Key::Home | Key::End if event.mods.cmd => {
            let delta = if event.key == Key::Home {
                -(PAGE_SIZE as isize)
            } else {
                PAGE_SIZE as isize
            };
            state.move_selection(delta);
            true
        }
        _ if event.is_command('g') => {
            // Ctrl/Cmd+G toggles the favourite on the selected row (USER_GUIDE:59,97,120).
            if let Err(error) = state.toggle_favorite_selected() {
                state.last_action = Some(format!("favorite failed: {error}"));
            }
            true
        }
        // Ctrl/Cmd+1..5 switch the first five toolbar filters (USER_GUIDE:92,110: All / Text /
        // Links / Images / Files); the released app binds Alt+1..7, Alt is not used here.
        Key::Command(digit)
            if event.mods.cmd && !event.mods.shift && ('1'..='5').contains(&digit) =>
        {
            let filter = match digit {
                '1' => HistoryFilterKind::All,
                '2' => HistoryFilterKind::Text,
                '3' => HistoryFilterKind::Links,
                '4' => HistoryFilterKind::Images,
                '5' => HistoryFilterKind::Files,
                _ => HistoryFilterKind::All, // guarded by the match arm above
            };
            state.set_filter(filter);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_editor_is_reused_and_cleared_between_fields() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        assert!(state.settings.text_field_id.is_none());

        state
            .settings
            .begin_text_edit("capture.sensitive-patterns", "first");
        assert_eq!(
            state.settings.text_field_id.as_deref(),
            Some("capture.sensitive-patterns")
        );
        assert_eq!(state.settings.text_editor.text, "first");

        // Re-entering the same field must not discard in-progress typing.
        state.settings.text_editor = TextEdit::new("typing in progress");
        state
            .settings
            .begin_text_edit("capture.sensitive-patterns", "first");
        assert_eq!(state.settings.text_editor.text, "typing in progress");

        state.settings.begin_text_edit("another.field", "second");
        assert_eq!(
            state.settings.text_field_id.as_deref(),
            Some("another.field")
        );
        assert_eq!(state.settings.text_editor.text, "second");

        state.settings.cancel_text_edit();
        assert!(state.settings.text_field_id.is_none());
        assert!(state.settings.text_editor.text.is_empty());
    }

    #[test]
    fn embedded_inventory_covers_all_sections_and_fields() {
        let inventory = SettingsInventory::from_json(
            include_str!("../../../assets/settings-inventory.json").as_bytes(),
        )
        .expect("embedded inventory parses");
        assert_eq!(inventory.sections.len(), 29);
        assert_eq!(inventory.search_entries().len(), 163);
        assert!(
            inventory.section("capture_source").is_some(),
            "search-only section included"
        );
        assert!(
            inventory.section("sync_s3").is_some(),
            "panel-extracted sync section included"
        );
    }

    #[test]
    fn content_signals_uses_the_shared_file_set_classifier() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        assert_eq!(
            state.content_signals().file_count,
            0,
            "no selection is a neutral signal"
        );

        state.detail = Some(clipboard_core::history::HistoryDetail {
            title: "My Folder/".into(),
            text: String::new(),
            source_app: String::new(),
            created_at_ms: 0,
            last_used_at_ms: 0,
            kind: "file".into(),
            resource_path: String::new(),
            has_html: false,
            has_rtf: false,
            metadata_json: Some(r#"{"files":[{"originalPath":"C:/Users/me/My Folder/"}]}"#.into()),
            size_bytes: 0,
        });
        state.media.files = clipboard_core::file_entries::parse_file_entries(Some(
            r#"{"files":[{"originalPath":"C:/Users/me/My Folder/"}]}"#,
        ));
        let signals = state.content_signals();
        assert_eq!(signals.file_count, 1);
        assert!(
            signals.is_folder,
            "folder flag comes from FileSetKind, not a second heuristic"
        );
        assert_eq!(signals.storage_kind, "file");
    }

    #[test]
    fn search_changes_are_detected_by_poll() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.applied_query = state.search.text.clone();
        assert!(!state.query_changed(), "no change: no query");
        state.search.text = "hello".into();
        assert!(
            state.query_changed(),
            "changed text triggers a query on the next poll"
        );
    }

    #[test]
    fn toolbar_filter_maps_to_storage_kinds() {
        assert_eq!(HistoryFilterKind::All.storage_kind(), None);
        assert_eq!(HistoryFilterKind::Text.storage_kind(), Some("text"));
        assert_eq!(HistoryFilterKind::Links.storage_kind(), Some("link"));
        assert_eq!(HistoryFilterKind::Images.storage_kind(), Some("image"));
        assert_eq!(HistoryFilterKind::Files.storage_kind(), Some("file"));
    }

    #[test]
    fn changing_the_filter_resets_selection_and_refreshes() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        assert_eq!(state.active_filter, HistoryFilterKind::All);
        state.set_filter(HistoryFilterKind::Images);
        assert_eq!(state.active_filter, HistoryFilterKind::Images);
        assert!(state.selected.is_none());
        // Setting the same filter again is a no-op.
        state.set_filter(HistoryFilterKind::Images);
        assert_eq!(state.active_filter, HistoryFilterKind::Images);
    }

    /// Builds a KeyEvent the way Rune's input layer does: `Command(c)` carries the Ctrl/Cmd
    /// modifier in `mods` as well, so shortcut guards that check `event.mods` see it.
    fn command_key(character: char, shift: bool) -> KeyEvent {
        KeyEvent {
            key: Key::Command(character),
            mods: rune::Mods {
                cmd: true,
                ctrl: cfg!(not(target_os = "macos")),
                shift,
                ..rune::Mods::default()
            },
        }
    }

    #[test]
    fn on_key_routes_navigation_and_filter_chords() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = vec![
            HistoryRow {
                id: "a".into(),
                kind: "text".into(),
                title: "A".into(),
                preview: "a".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 1,
            },
            HistoryRow {
                id: "b".into(),
                kind: "text".into(),
                title: "B".into(),
                preview: "b".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 2,
                last_used_at_ms: 2,
                size_bytes: 1,
            },
        ];
        let mut tx = rune::Tx::default();

        // Ctrl+End jumps to the last loaded row; Ctrl+Home returns to the first.
        assert!(on_key(
            &mut state,
            &KeyEvent {
                key: Key::End,
                mods: rune::Mods {
                    cmd: true,
                    ctrl: cfg!(not(target_os = "macos")),
                    ..rune::Mods::default()
                },
            },
            &mut tx
        ));
        assert_eq!(state.selected, Some(1));
        assert!(on_key(
            &mut state,
            &KeyEvent {
                key: Key::Home,
                mods: rune::Mods {
                    cmd: true,
                    ctrl: cfg!(not(target_os = "macos")),
                    ..rune::Mods::default()
                },
            },
            &mut tx
        ));
        assert_eq!(state.selected, Some(0));

        // Ctrl+1..5 switch the first five filters in order.
        for (digit, expected) in [
            ('1', HistoryFilterKind::All),
            ('2', HistoryFilterKind::Text),
            ('3', HistoryFilterKind::Links),
            ('4', HistoryFilterKind::Images),
            ('5', HistoryFilterKind::Files),
        ] {
            assert!(on_key(&mut state, &command_key(digit, false), &mut tx));
            assert_eq!(state.active_filter, expected, "Ctrl+{digit}");
        }
        // Ctrl+Shift+1 is a different chord and must not change the filter.
        assert!(!on_key(&mut state, &command_key('1', true), &mut tx));

        // Unknown chords remain unclaimed so Rune's own handlers can use them.
        assert!(!on_key(&mut state, &command_key('z', false), &mut tx));
    }

    #[test]
    fn on_key_routes_copy_and_delete() {
        let scratch = test_support::scratch("on-key-copy-delete");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        // Give the state a selected row and a detail body to copy through the preview store.
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        assert!(!state.rows.is_empty(), "capture produced a row");
        state.select(0);
        assert!(state.detail.is_some(), "detail loaded for the captured row");
        let mut tx = rune::Tx::default();

        // Ctrl+Shift+C and Enter both claim the key and schedule the same detail copy.
        assert!(on_key(&mut state, &command_key('c', true), &mut tx));
        assert!(on_key(&mut state, &KeyEvent::from(Key::Enter), &mut tx));
        // Bare Ctrl+C is not our chord (Rune's focused-text copy owns it).
        assert!(!on_key(&mut state, &command_key('c', false), &mut tx));

        // Delete / Backspace soft-delete the selected row.
        assert!(on_key(&mut state, &KeyEvent::from(Key::Delete), &mut tx));
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("recycle bin")),
            "delete reported: {:?}",
            state.last_action
        );
        assert!(state.selected.is_none());
        assert!(state.detail.is_none());
    }

    #[test]
    fn selection_moves_are_clamped() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = vec![
            HistoryRow {
                id: "a".into(),
                kind: "text".into(),
                title: "A".into(),
                preview: "a".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 1,
            },
            HistoryRow {
                id: "b".into(),
                kind: "text".into(),
                title: "B".into(),
                preview: "b".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 2,
                last_used_at_ms: 2,
                size_bytes: 1,
            },
        ];
        state.move_selection(1);
        assert_eq!(state.selected, Some(0));
        state.move_selection(1);
        assert_eq!(state.selected, Some(1));
        state.move_selection(1);
        assert_eq!(state.selected, Some(1), "selection stays at the last row");
        state.move_selection(-5);
        assert_eq!(state.selected, Some(0), "selection stays at the first row");
    }

    /// M1 gate (`rune_adaptor.md` §11): 10,000 rows must render within one 60 fps frame.
    /// Rune's `virtual_rows` builds only mounted rows, so the cost must be independent of the
    /// total row count. This is a headless frame with real layout/paint setup, not a claim about
    /// a specific GPU.
    #[test]
    fn ten_thousand_rows_stay_within_a_frame_budget() {
        use std::time::Instant;

        use rune::{Env, Runtime};

        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = (0..10_000)
            .map(|index| HistoryRow {
                id: format!("row-{index}"),
                kind: "text".into(),
                title: format!("Item {index}"),
                preview: "A short synthetic preview for frame-budget measurement".into(),
                source_app: "fixture".into(),
                is_favorite: false,
                created_at_ms: index as i64,
                last_used_at_ms: index as i64,
                size_bytes: 48,
            })
            .collect();

        let mut runtime = Runtime::new(
            state,
            view::view,
            (DEFAULT_WIDTH, DEFAULT_HEIGHT),
            Env::new(true, 1.0),
        );
        // Warm the layout caches, then time a steady-state frame.
        for _ in 0..3 {
            runtime.frame(1.0 / 60.0);
        }
        let started = Instant::now();
        runtime.frame(1.0 / 60.0);
        let elapsed = started.elapsed();

        assert!(
            elapsed.as_millis() < 16,
            "a 10,000-row frame took {elapsed:?}; the M1 budget is 16 ms"
        );
    }

    /// Headless export is pure file logic: no Rune runtime, window or event loop. It writes the
    /// snapshot and a sibling stats file from the preview store, and both must describe the rows
    /// that were actually captured (items/tags/version in the export, counts in the stats).
    #[test]
    fn headless_export_writes_snapshot_and_sibling_stats() {
        let scratch = test_support::scratch("headless-export");
        let data_root = scratch.join("data-root");
        let paths = Paths::resolve(None, Some(data_root.clone()));
        let store = WriteStore::open(paths.data_root()).expect("open preview store");
        let first = store
            .capture("alpha", "test", false)
            .expect("capture alpha");
        store.capture("beta", "test", true).expect("capture beta");
        store.add_tag(&first.id, "work").expect("tag alpha");

        let out_path = scratch.join("nested").join("export.json");
        run_export(paths.data_root(), &out_path).expect("headless export");

        let export_bytes = std::fs::read(&out_path).expect("export file exists");
        let export: serde_json::Value =
            serde_json::from_slice(&export_bytes).expect("export is JSON");
        assert_eq!(export["version"], 1, "export carries a format version");
        assert!(
            export.get("tags").is_some_and(serde_json::Value::is_object),
            "export carries a tags object"
        );
        let items = export["items"].as_array().expect("export carries items");
        assert_eq!(items.len(), 2, "both captured rows are exported");
        assert!(
            items.iter().any(|item| item["text_content"] == "alpha"),
            "first row present in export"
        );

        let stats_path = scratch.join("nested").join("export.stats.json");
        let stats_bytes = std::fs::read(&stats_path).expect("stats file exists");
        let stats: serde_json::Value = serde_json::from_slice(&stats_bytes).expect("stats is JSON");
        assert_eq!(stats["total_items"], 2);
        assert_eq!(stats["deleted_items"], 0);
    }
}
