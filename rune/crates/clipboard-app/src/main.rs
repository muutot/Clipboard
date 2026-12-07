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
mod strings;
#[cfg(test)]
mod test_support;
mod tokens;
mod view;

use tokens::ThemePack;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clipboard_core::history::{HistoryDetail, HistoryReader, HistoryRow};
use clipboard_core::history_write::{StoreStats, WriteStore};
use clipboard_core::ignored_apps::{default_password_manager_apps, is_ignored};
use clipboard_core::logging::{Level, Logger};
use clipboard_core::repair::check_integrity_file;
use clipboard_core::settings::SettingsStore;
use clipboard_core::settings_inventory::SettingsInventory;
use clipboard_core::settings_search::SearchIndex;
use clipboard_core::source_map::{SourceRule, SourceRuleKind};
use clipboard_core::update::Manifest;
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
/// Mirrors the released build's `searchDebounceMs` default (`src/lib/services/settings/defaults.ts:64`,
/// `search-cache-strategy.md:129-137`): typing schedules one query after the text has held still
/// for this long instead of querying on every key. Zero memory: no result cache, just a timestamp.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);
/// Inventory defaults for the Storage Limits fields (`rune/assets/settings-inventory.json:1012,1024`).
/// Used when the settings store has no override for either key.
const DEFAULT_RETENTION_DAYS: u32 = 30;
const DEFAULT_MAX_ITEM_COUNT: u32 = 10_000;
/// F11: name of the optional local UTC offset injected into date-phrase queries. The Rune app
/// cannot read the Windows local UTC offset through `std`, so a caller (user/CI) supplies it as
/// `CLIPBOARD_RUNE_TZ_OFFSET_MINUTES` (minutes east of UTC, e.g. 480 for Asia/Shanghai). When
/// absent or malformed it defaults to 0, which keeps the historical UTC-frame semantics.
///
/// Known gap (P2, deliberately not closed here): there is NO automatic local-offset detection.
/// A real desktop user who never sets this env var keeps the UTC frame, so date phrases can be
/// off by the local offset (e.g. 8 h in Asia/Shanghai). Auto-detection on Windows would require
/// `GetTimeZoneInformation` through `extern "system"` + `unsafe`, but this crate declares
/// `#![forbid(unsafe_code)]` (line 9) and this change is scoped to main.rs only, so the FFI route
/// (方案 A) is declined in favour of reporting the gap. Closing it needs either a settings-window
/// "UTC offset (minutes)" control (secondary.rs, out of scope) or a scoped `unsafe` allowance plus
/// a Win32 `TIME_ZONE_INFORMATION` binding; either way the offset is a fixed value with no DST table.
const TZ_OFFSET_ENV: &str = "CLIPBOARD_RUNE_TZ_OFFSET_MINUTES";
/// F14: number of recent *applied* search queries retained for the suggestion pool. The released
/// app keeps 8 (`src/lib/utils/search/search-history.ts:7`), but this preview deliberately keeps
/// 20 so short sessions do not evict older terms; `suggest` still caps display at
/// `DEFAULT_SUGGESTION_LIMIT` (8). In-memory only (see `State::search_history`), so a restart
/// starts with an empty pool.
const SEARCH_HISTORY_LIMIT: usize = 20;
/// F05: settings-store key for the ordered web-source mapping rules. Deliberately NOT
/// `capture.sourceMapping`: that id is an inventory `custom` (read-only) field, and
/// `SettingsInventory::validate_store` drops any stored value for it on load. A separate key
/// survives validation while the `capture.sourceMapping` UI placeholder stays untouched.
const SOURCE_RULES_KEY: &str = "capture.sourceMappingRules";
/// F27: settings-store key for the direct-delete switch. Deliberately NOT an inventory field:
/// a separate key survives `SettingsInventory::validate_store`, so the toggle keeps its persisted
/// value across launches while the 29-section inventory stays read-only about it.
const DIRECT_DELETE_KEY: &str = "storage.directDelete";
/// F50: settings-store key for numeric theme tokens edited by the appearance font sliders.
/// Deliberately not an inventory field id: `SettingsInventory::validate_store` would treat it as
/// an unknown key (kept), but a dedicated key keeps the token map separate from the 163-field
/// settings schema and from the JSON theme editor's in-memory pack.
const NUMBER_TOKENS_KEY: &str = "theme.numberTokens";

/// Maps an appearance font-slider inventory id to the `NumberTokens::apply` key that the view's
/// `number_tokens` reads at render time. Only fields with a real `NumberTokens` slot are mapped:
/// `font.search` has no token, so the search slider intentionally stays a plain settings value.
/// Keys are the exact kebab-prefixed strings in `tokens.rs::NumberTokens::apply`.
fn number_token_key(field_id: &str) -> Option<&'static str> {
    match field_id {
        "font.base" => Some("font-size-base"),
        "font.secondary" => Some("font-size-secondary"),
        "font.tiny" => Some("font-size-tiny"),
        "font.card-title" => Some("font-size-cardTitle"),
        "font.card-preview" => Some("font-size-cardPreview"),
        _ => None,
    }
}

/// True when `key` is a real `NumberTokens` field and `value` passes the same finite/positive
/// gate `NumberTokens::apply` enforces at render time. `apply` ignores unknown names, so the
/// known-key list is explicit here: a slider must never write a dead key into the pack.
fn valid_number_token(key: &str, value: f32) -> bool {
    const KNOWN: &[&str] = &[
        "font-size-base",
        "font-size-secondary",
        "font-size-tiny",
        "font-size-cardTitle",
        "font-size-cardPreview",
        "font-size-small",
        "density",
        "radius-panel",
    ];
    KNOWN.contains(&key) && value.is_finite() && value > 0.0
}

/// Parses the injected local UTC offset once per refresh. Pure over its input so it can be unit
/// tested without touching the process environment (whose mutation is racy under parallel tests).
/// `None`/blank/invalid values fall back to `0`, matching `list_filtered`'s UTC frame.
fn parse_tz_offset_minutes(raw: Option<String>) -> i64 {
    raw.and_then(|value| value.trim().parse::<i64>().ok())
        .unwrap_or(0)
}

/// F24: applies the active tag-chip filter to freshly queried rows. Exact, case-sensitive match
/// mirrors the released `item_tags` `=` semantics; `None` keeps every row. Pure over its inputs so
/// the filtering rule is unit-testable without a database or window.
fn filter_rows_by_tag(rows: Vec<HistoryRow>, tag: Option<&str>) -> Vec<HistoryRow> {
    match tag {
        Some(tag) => rows
            .into_iter()
            .filter(|row| row.tags.iter().any(|value| value == tag))
            .collect(),
        None => rows,
    }
}

/// One in-progress text draft: the `TextEdit` bound by a view plus the row/field id it belongs to.
/// Each owner gets its own instance, so the detail body, the title rename and the settings text
/// field never share typed text or cancel state (the old six loose fields made that easy to mix up).
#[derive(Default)]
struct DraftEdit {
    editor: TextEdit,
    target_id: Option<String>,
}

impl DraftEdit {
    /// Starts (or re-enters) a draft on `id`. With `preserve_if_same_id` the current editor is
    /// kept when the same field is re-entered, so in-progress typing survives (settings semantics);
    /// otherwise a re-entry resets the editor to `text` (detail/title semantics). A different id
    /// always starts a fresh editor, regardless of the flag.
    fn begin(&mut self, id: &str, text: &str, preserve_if_same_id: bool) {
        if preserve_if_same_id && self.target_id.as_deref() == Some(id) {
            return;
        }
        self.target_id = Some(id.to_owned());
        self.editor = TextEdit::new(text);
    }

    fn cancel(&mut self) {
        self.target_id = None;
        self.editor.clear();
    }

    fn active_id(&self) -> Option<&str> {
        self.target_id.as_deref()
    }

    fn editor_mut(&mut self) -> &mut TextEdit {
        &mut self.editor
    }
}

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
    /// One reusable editor for text settings; `text_draft` also carries the active field id.
    /// A single editor avoids one `TextEdit` per field while still using Rune's native IME binding.
    text_draft: DraftEdit,
}

/// Shared state of the Rune preview: M0–M5 capabilities live in one `App` because Rune's
/// `SharedWindowSpec` keeps the main, settings and float windows in sync through this value.
/// Grouped by concern below; `impl State` methods are ordered to match these groups.
struct State {
    // M0 facts, still rendered in the header/status line.
    config: PreviewConfig,
    config_source: String,
    data_root: String,
    /// F56: interface language tag from `config.general.language` (`system`, `zh-CN`, `en`, ...).
    /// `strings::get` normalizes this to a dictionary language; `system` and unknown tags fall
    /// back to English until a later pass wires OS-locale detection.
    language: String,
    // M1 main path.
    search: TextEdit,
    database_path: PathBuf,
    rows: Vec<HistoryRow>,
    selected: Option<usize>,
    /// F-multi: stable ids of Ctrl/Cmd+checked rows (Ctrl+click in view.rs). Indices shift under
    /// virtual scroll, search and filters, so batch actions key by id. This is the single source
    /// of truth for multi-selection: view.rs used to keep a view-local `CHECKED_ROW_IDS` copy.
    selected_ids: HashSet<String>,
    detail: Option<HistoryDetail>,
    /// Tauri parity: the default `detailDisplayMode` is not split, so selecting a row opens an
    /// overlay `DetailPanel` with an `onclose` button. This flag tracks that open/closed state;
    /// `detail` may stay loaded underneath after closing without painting the panel.
    detail_open: bool,
    history_error: Option<String>,
    /// Last *trimmed* query applied to the database. `poll` compares it with the trimmed
    /// `search.text` so IME edits are picked up without a UI-thread cursor dance, while changes
    /// that only move leading/trailing whitespace no longer issue a no-op query.
    applied_query: String,
    /// Latest text seen by `poll` but not yet applied. `None` means nothing is pending. Compared
    /// by trimmed value so a trailing-space edit does not restart the debounce timer.
    pending_query: Option<String>,
    /// When the latest pending text was first seen. Drives the 300 ms quiet period; `Instant`
    /// rather than Rune's frame clock so tests need no window/timer plumbing.
    query_changed_at: Option<Instant>,
    /// F14: recent *applied* queries, newest first, for the suggestion panel's "recent" pool.
    /// In-memory only: the released app persists its history in localStorage, but this preview has
    /// no equivalent State-backed store to write without touching files outside this task's scope,
    /// so it intentionally resets on restart. `push_search_history` dedups case-insensitively and
    /// caps the list at `SEARCH_HISTORY_LIMIT` (20).
    search_history: Vec<String>,
    // M2: preview-owned writable store (ADR-06). Never points at the released database.
    preview_database_path: PathBuf,
    store: Option<WriteStore>,
    use_preview: bool,
    /// F51: read-only snapshot of the preview store's whole-database counts, refreshed off the
    /// render path (see `refresh_store_stats`). `None` means the snapshot has not been taken yet
    /// or the preview store is unavailable; the statistics card reports that honestly rather than
    /// inventing counts. `StoreStats` has no `Serialize`, so this stays an in-memory snapshot.
    stats_snapshot: Option<StoreStats>,
    /// F51: byte length of the preview database file, refreshed off the render path alongside
    /// `stats_snapshot`. Read only through `std::fs::metadata` — the released database (which
    /// `database_path` may point at) is never opened for a write connection here.
    db_file_size_bytes: Option<u64>,
    /// F27: when true, Delete/Backspace on live rows hard-deletes instead of soft-deleting into
    /// the recycle bin (USER_GUIDE:121 "关闭回收站后为直接删除"). Only honored in preview mode —
    /// the ADR-06 `ensure_writable` gate still applies. Loaded from the settings store and
    /// persisted through `set_direct_delete`.
    direct_delete: bool,
    last_action: Option<String>,
    /// F44: ignored-application patterns (seeded from the release's password-manager defaults).
    /// Only the preview's `run_capture_with_source` gate reads this; there is no OS capture thread
    /// here, so this never intercepts a real clipboard source.
    ignored_apps: Vec<String>,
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
    /// F24: tag chip filter. When set, `refresh()` keeps only rows whose `metadata_json.tags`
    /// contain this exact tag (case-sensitive, matching the released `item_tags` `=` semantics).
    /// Applied in memory after the core query, so the read-only SQL contract stays untouched.
    tag_filter: Option<String>,
    /// F28 detail editor: Rune's `text_input` needs a State-owned `TextEdit` to bind `on_edit`.
    /// This draft is private to the detail body; settings and the title rename have their own.
    pub detail_draft: DraftEdit,
    /// Title rename (Tauri `DetailPanel.svelte:515-565`): a dedicated draft so renaming never
    /// shares the body editor's `TextEdit` (agent-115's per-window binding lesson).
    pub title_draft: DraftEdit,
    /// F13 detail-pane find: a bare `TextEdit` (no `DraftEdit` — there is no save/cancel cycle).
    /// Owned here so Rune's `text_input.on_edit` can bind it and the Span highlighter can read the
    /// query straight from `state` instead of a view-local thread-local. Cleared on `close_detail`.
    pub detail_find: TextEdit,
    /// F05: ordered web-source mapping rules. The single source of truth for every `source_app`
    /// display name (list rows and detail pane); loaded from the settings store at startup and
    /// persisted on every mutation. Core's `SourceRule` has no serde derives, so the JSON codec
    /// lives here in the app rather than in `clipboard-core` (which is not owned by this task).
    pub source_rules: Vec<SourceRule>,
    /// F05: arbitrary rule editor drafts. Rune's `text_input.on_edit` borrows a specific
    /// State-owned `TextEdit`, so the pattern and replacement fields each get their own
    /// `DraftEdit` (agent-115/199's per-field binding lesson). They never share text or cancel
    /// state with `detail_draft`, `title_draft` or `settings.text_draft`.
    pub source_pattern_draft: DraftEdit,
    pub source_replacement_draft: DraftEdit,
    /// F05: which kind the next `save_source_rule_edit` appends — `true` = keyword rule,
    /// `false` = domain rule (the default). Toggled by the Domain/Keyword button in the card.
    pub source_rule_keyword: bool,
    /// F23: draft for renaming a global tag from the settings card. The target id is the *old*
    /// tag name, so the Rename button can call `WriteStore::rename_tag`; separate from the
    /// detail/title/settings/source drafts so an in-progress rename never shares text or cancel
    /// state with them.
    pub tag_draft: DraftEdit,
    /// F55: locally loaded `data_root/conf/latest.json` manifest, if one is present and valid.
    /// This is a *local file only*: the preview has no network check, download or installer, so a
    /// manifest here never means "an online update is available". Populated at startup by
    /// `load_local_update_manifest`; `None` with an `update_status` explains every failure path.
    pub update_manifest: Option<Manifest>,
    /// F55: human-readable outcome of the local manifest load (`local manifest vX.Y.Z`,
    /// `no local manifest`, or a parse/validation error). Shared status surface, like `last_action`.
    pub update_status: Option<String>,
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
    /// F26: favorite-only view across every storage kind (filter chip in view.rs).
    Favorite,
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
            Self::Favorite => "Favorite",
            Self::Recycle => "Recycle",
        }
    }

    pub fn storage_kind(self) -> Option<&'static str> {
        match self {
            Self::Text => Some("text"),
            Self::Links => Some("link"),
            Self::Images => Some("image"),
            Self::Files => Some("file"),
            // Favorite cuts across every storage kind; list_filtered's favorite_only
            // parameter does the narrowing in refresh().
            Self::All | Self::Favorite | Self::Recycle => None,
        }
    }

    /// Whether this filter shows soft-deleted rows instead of live ones (F27).
    pub fn include_deleted(self) -> bool {
        matches!(self, Self::Recycle)
    }
}

impl State {
    /// F56: translate `key` into the active interface language. Thin wrapper over the pure
    /// dictionary so view code can call `state.t("filter.all")` without importing `strings`.
    /// Returns a `&'static str`, so callers can pass it straight to Rune's text widgets.
    pub fn t(&self, key: &str) -> &'static str {
        strings::get(&self.language, key)
    }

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
        // F56: capture the persisted language before `config` moves into `Self`; `strings::get`
        // treats `system`/unknown tags as English until OS-locale detection is wired in a later pass.
        let language = config.general.language.clone();
        let mut state = Self {
            config,
            config_source,
            data_root: data_root.display().to_string(),
            language,
            search: TextEdit::new(""),
            database_path,
            rows: Vec::new(),
            selected: None,
            selected_ids: HashSet::new(),
            detail: None,
            detail_open: false,
            history_error: None,
            applied_query: String::new(),
            pending_query: None,
            query_changed_at: None,
            search_history: Vec::new(),
            preview_database_path,
            store,
            use_preview: false,
            stats_snapshot: None,
            db_file_size_bytes: None,
            direct_delete: false,
            last_action: None,
            ignored_apps: default_password_manager_apps(),
            handle: None,
            shortcut_status: None,
            settings_window: None,
            float_window: None,
            detail_draft: DraftEdit::default(),
            title_draft: DraftEdit::default(),
            detail_find: TextEdit::new(""),
            source_rules: Vec::new(),
            source_pattern_draft: DraftEdit::default(),
            source_replacement_draft: DraftEdit::default(),
            source_rule_keyword: false,
            tag_draft: DraftEdit::default(),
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
                text_draft: DraftEdit::default(),
            },
            media: MediaState {
                image_cache: None,
                image_waker: None,
                preview_image: None,
                image_status: None,
                files: Vec::new(),
            },
            active_filter: HistoryFilterKind::All,
            tag_filter: None,
            update_manifest: None,
            update_status: None,
        };
        // F55: try the local `data_root/conf/latest.json` once at startup. Missing file is the
        // normal case; a malformed file is reported through `update_status` and never panics.
        state.load_local_update_manifest();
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
                self.clear_selection_cascade();
                self.history_error = Some(error.to_string());
            }
            Ok(reader) => {
                let query = self.search.text.trim();
                let query = if query.is_empty() { None } else { Some(query) };
                let result = if self.active_filter.include_deleted() {
                    reader.list_deleted(query, PAGE_SIZE)
                } else {
                    // F26: the Favorite filter narrows list_filtered through its existing
                    // favorite_only parameter; Recycle is the only deleted-rows filter.
                    let favorite_only = self.active_filter == HistoryFilterKind::Favorite;
                    // F11: read the caller-injected local UTC offset once per refresh and pass it
                    // to the offset-aware entry point. `std` cannot obtain the Windows local UTC
                    // offset, so the environment is the explicit, honest injection channel; a
                    // refresh is infrequent (debounced by 300 ms) so a single env read costs
                    // nothing measurable. Offset 0 reproduces `list_filtered` exactly (core UT
                    // `list_filtered_at_offset_applies_local_window_to_created_at`), so non-date
                    // queries and unset-offset users keep byte-for-byte behaviour.
                    let offset_minutes = parse_tz_offset_minutes(std::env::var(TZ_OFFSET_ENV).ok());
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|elapsed| elapsed.as_millis() as i64)
                        .unwrap_or(0);
                    reader.list_filtered_at_offset(
                        query,
                        favorite_only,
                        self.active_filter.storage_kind(),
                        PAGE_SIZE,
                        now_ms,
                        offset_minutes,
                    )
                };
                match result {
                    Ok(rows) => {
                        self.history_error = None;
                        // F24: the tag filter is applied in memory after the core query, so the
                        // read-only SQL contract and the two shared column lists stay untouched.
                        self.rows = filter_rows_by_tag(rows, self.tag_filter.as_deref());
                        // Drop checked ids that no longer exist in the refreshed list (e.g. rows
                        // removed by a batch delete) so the toolbar badge never promises more than
                        // the batch actions can actually act on.
                        let rows = &self.rows;
                        let ids = &mut self.selected_ids;
                        ids.retain(|id| rows.iter().any(|row| row.id == *id));
                        // Keep the selection when it still names the same row.
                        if let Some(index) = self.selected
                            && self.rows.get(index).is_none()
                        {
                            self.clear_selection_cascade();
                        }
                    }
                    Err(error) => {
                        self.history_error = Some(error.to_string());
                        self.rows.clear();
                        self.clear_selection_cascade();
                    }
                }
            }
        }
        // Store the same trimmed value the query used, not the raw text: leading/trailing-space
        // edits then compare equal in `query_changed` and never schedule a redundant refresh.
        let applied = self.search.text.trim().to_owned();
        // F14: record the query only when it actually changes, so a refresh triggered by a filter
        // toggle or a write action does not reshuffle the recent pool. An empty query is not a
        // search term and is never recorded. `push_search_history` owns dedup and the cap.
        if applied != self.applied_query {
            self.push_search_history(&applied);
        }
        self.applied_query = applied;
        self.pending_query = None;
        self.query_changed_at = None;
        // F51: refresh the statistics snapshot off the render path. `refresh()` is already a
        // debounced/infrequent path (settled search, filters, writes), so neither the whole-
        // database `stats()` SQL query nor the file metadata read ever runs per frame.
        self.refresh_store_stats();
    }

    /// F51: refresh the two local statistics facts for the panel.
    ///
    /// Whole-database counts (`stats_snapshot`) come only from the preview `WriteStore`: the
    /// released database is opened read-only and the preview store must never point at it
    /// (ADR-06). In the released view the previous preview snapshot is left untouched and labelled
    /// as preview data by the card, rather than being silently relabelled as released data.
    ///
    /// The file byte length is a pure `std::fs::metadata` read — no connection, no write, no lock —
    /// so it is safe in either view. Preview mode reports `preview_database_path`; the released
    /// read-only view reports `database_path` (the file it is actually listing). Both probes fail
    /// soft to `None`, which the card reports as unavailable instead of fabricating a number.
    fn refresh_store_stats(&mut self) {
        if self.use_preview {
            self.stats_snapshot = self.store.as_ref().and_then(|store| store.stats().ok());
        }
        let path = if self.use_preview {
            &self.preview_database_path
        } else {
            &self.database_path
        };
        self.db_file_size_bytes = std::fs::metadata(path).ok().map(|metadata| metadata.len());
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

    /// Multi-select operations (F-multi). All of them key by stable row id, never by index: a
    /// virtualized row's index is only where it sat when the handler was built.
    pub fn toggle_selected_id(&mut self, id: &str) {
        if !self.selected_ids.remove(id) {
            self.selected_ids.insert(id.to_owned());
        }
    }

    pub fn clear_selected_ids(&mut self) {
        self.selected_ids.clear();
    }

    /// Read-only view of the checked ids, newest-first is intentionally NOT promised here: a
    /// HashSet has no order. The released app's paste queue order is not part of this preview.
    pub fn selected_ids(&self) -> &HashSet<String> {
        &self.selected_ids
    }

    /// F44: read-only view of the ignored-application patterns for the settings card. The list is
    /// seeded from `default_password_manager_apps()` and intentionally has no editor in the preview.
    pub fn ignored_apps(&self) -> &[String] {
        &self.ignored_apps
    }

    // ---- F05: ordered web-source mapping rules --------------------------------------------
    //
    // `clipboard_core::source_map::SourceRule` deliberately has no serde derives (core is not
    // owned by this task). The settings store persists `serde_json::Value`, so the codec below
    // encodes each rule as `{"matchPattern","replacement","kind"}` with the kind as the lowercase
    // string `"domain"`/`"keyword"`, and `load_source_rules` reverses it defensively. This keeps
    // the JSON shape identical to the released build's `SourceMappingRule` and needs no core edit.

    /// Read-only view of the ordered rules, used by `view::display_source`.
    pub fn source_rules(&self) -> &[SourceRule] {
        &self.source_rules
    }

    /// Appends a domain rule (first hit wins, so order is insertion order). Blank patterns and
    /// replacements are inert in `resolve_source`, but are rejected here so the persisted list
    /// never grows useless entries. Returns whether a rule was actually added.
    pub fn add_source_rule(&mut self, domain_pattern: &str, replacement: &str) -> bool {
        let pattern = domain_pattern.trim();
        let name = replacement.trim();
        if pattern.is_empty() || name.is_empty() {
            return false;
        }
        self.source_rules.push(SourceRule::domain(pattern, name));
        true
    }

    /// Appends a keyword rule (case-insensitive substring match). See `add_source_rule` for the
    /// blank guard and ordering semantics.
    pub fn add_source_keyword_rule(&mut self, keyword: &str, replacement: &str) -> bool {
        let pattern = keyword.trim();
        let name = replacement.trim();
        if pattern.is_empty() || name.is_empty() {
            return false;
        }
        self.source_rules.push(SourceRule::keyword(pattern, name));
        true
    }

    /// Removes the rule at `index`. Returns `false` (no mutation) when the index is out of range.
    pub fn remove_source_rule(&mut self, index: usize) -> bool {
        if index >= self.source_rules.len() {
            return false;
        }
        self.source_rules.remove(index);
        true
    }

    /// Serializes the current rules into the settings store under `SOURCE_RULES_KEY` and writes
    /// that store to disk via `SettingsState::save`. The store uses an atomic temp-file rename so
    /// a crash mid-write cannot truncate other settings.
    pub fn persist_source_rules(&mut self) -> Result<(), String> {
        let rules = self
            .source_rules
            .iter()
            .map(|rule| {
                serde_json::json!({
                    "matchPattern": rule.match_pattern,
                    "replacement": rule.replacement,
                    "kind": match rule.kind {
                        SourceRuleKind::Domain => "domain",
                        SourceRuleKind::Keyword => "keyword",
                    },
                })
            })
            .collect::<Vec<_>>();
        self.settings
            .values
            .set(SOURCE_RULES_KEY, serde_json::Value::Array(rules));
        self.settings.save()
    }

    /// Rebuilds `source_rules` from the persisted JSON array. Called once after
    /// `SettingsState::load`; malformed entries are skipped rather than aborting startup, so a
    /// hand-edited settings file cannot break the app. A missing/invalid key leaves the list empty.
    fn load_source_rules(&mut self) {
        let Some(value) = self.settings.values.values.get(SOURCE_RULES_KEY) else {
            return;
        };
        let Some(entries) = value.as_array() else {
            return;
        };
        self.source_rules = entries
            .iter()
            .filter_map(|entry| {
                let pattern = entry.get("matchPattern")?.as_str()?;
                let replacement = entry.get("replacement")?.as_str()?;
                let kind = match entry.get("kind")?.as_str()? {
                    "domain" => SourceRuleKind::Domain,
                    "keyword" => SourceRuleKind::Keyword,
                    _ => return None,
                };
                if pattern.trim().is_empty() || replacement.trim().is_empty() {
                    return None;
                }
                Some(SourceRule {
                    match_pattern: pattern.to_owned(),
                    replacement: replacement.to_owned(),
                    kind,
                })
            })
            .collect();
    }

    /// F05: open the arbitrary rule editor. `begin` with `preserve_if_same_id = false` so the
    /// drafts always start empty for a new rule; the two fields are independent State-owned
    /// editors. `keyword` selects which CRUD method `save_source_rule_edit` calls.
    pub fn begin_source_rule_edit(&mut self, keyword: bool) {
        self.source_pattern_draft
            .begin("source-rule-pattern", "", false);
        self.source_replacement_draft
            .begin("source-rule-replacement", "", false);
        self.source_rule_keyword = keyword;
    }

    /// F05: flip the Domain/Keyword flag while editing. The typed drafts are untouched.
    pub fn toggle_source_rule_kind(&mut self) {
        self.source_rule_keyword = !self.source_rule_keyword;
    }

    /// F05: close and clear both rule-editor drafts without touching the persisted rules.
    pub fn cancel_source_rule_edit(&mut self) {
        self.source_pattern_draft.cancel();
        self.source_replacement_draft.cancel();
    }

    /// F05: append the typed rule through the existing CRUD funnel and persist it. Returns
    /// `false` without mutating when a draft is not open or either field is blank (the CRUD
    /// methods own the trim/blank guard). On success both drafts are cleared so the next "Add
    /// rule" starts fresh; on failure the drafts stay for retry. The rule list reads straight
    /// from `state.source_rules` on the next frame, so no separate refresh is needed.
    pub fn save_source_rule_edit(&mut self) -> bool {
        if self.source_pattern_draft.active_id().is_none()
            || self.source_replacement_draft.active_id().is_none()
        {
            return false;
        }
        let pattern = self.source_pattern_draft.editor.text.clone();
        let replacement = self.source_replacement_draft.editor.text.clone();
        let added = if self.source_rule_keyword {
            self.add_source_keyword_rule(&pattern, &replacement)
        } else {
            self.add_source_rule(&pattern, &replacement)
        };
        if !added {
            return false;
        }
        if let Err(error) = self.persist_source_rules() {
            self.report(Err(error));
        }
        self.cancel_source_rule_edit();
        true
    }

    // ---- F23: global tag CRUD (settings → tags.manage) --------------------------------------
    //
    // The preview store owns the `tags` / `item_tags` tables, so rename/delete operate on real
    // cross-item associations via `WriteStore::rename_tag` / `delete_tag`. Every method below
    // goes through `ensure_writable` (ADR-06: never the released read-only database) and reports
    // the affected row count through `last_action`.

    /// Starts a rename draft for `tag`: the editor is seeded with the old name so the user can
    /// edit a copy in place. Refuses in the read-only view before opening an editor that cannot
    /// save.
    pub fn begin_tag_rename(&mut self, tag: &str) -> Result<(), String> {
        self.ensure_writable()?;
        self.tag_draft.begin(tag, tag, false);
        Ok(())
    }

    pub fn cancel_tag_edit(&mut self) {
        self.tag_draft.cancel();
    }

    /// Commits the rename from the draft's target id (old name) to its current editor text.
    /// Blank target names are rejected by the core `rename_tag`; the draft is cleared either way
    /// so a failed edit never leaves a stale editor behind.
    pub fn save_tag_rename(&mut self) -> Result<u32, String> {
        let from = self
            .tag_draft
            .active_id()
            .map(str::to_owned)
            .ok_or_else(|| "no tag being renamed".to_owned())?;
        let to = self.tag_draft.editor.text.clone();
        let result = self.ensure_writable().and_then(|store| {
            store
                .rename_tag(&from, &to)
                .map_err(|error| error.to_string())
        });
        match &result {
            Ok(changed) => {
                self.last_action = Some(format!("renamed tag {from} → {to}: {changed} item tags"));
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.cancel_tag_edit();
        result
    }

    /// Deletes `tag` from every item in the preview store. Returns the number of `item_tags`
    /// rows removed; the ADR-06 gate refuses in the released read-only view.
    pub fn delete_tag_global(&mut self, tag: &str) -> Result<u32, String> {
        let result = self
            .ensure_writable()
            .and_then(|store| store.delete_tag(tag).map_err(|error| error.to_string()));
        match &result {
            Ok(changed) => {
                self.last_action = Some(format!("deleted tag {tag}: {changed} item tags"));
            }
            Err(error) => self.report(Err(error.clone())),
        }
        result
    }

    /// Ctrl/Cmd+A: check every currently loaded row (search/filter results included).
    pub fn select_all_ids(&mut self) {
        self.selected_ids = self
            .rows
            .iter()
            .map(|row| row.id.clone())
            .collect::<HashSet<_>>();
    }

    /// Whether the given row is checked; view.rs uses it for the row highlight.
    pub fn is_selected_id(&self, id: &str) -> bool {
        self.selected_ids.contains(id)
    }

    /// Closes the overlay detail panel without dropping the loaded detail: Tauri's `onclose`
    /// only hides the panel (`detailDisplayMode` stays non-split), it does not clear `detailItem`.
    /// Keeping the data lets the editor and quick actions retain their last state, and a fresh
    /// selection reopens the panel with new content.
    pub fn close_detail(&mut self) {
        self.detail_open = false;
        // The find query belongs to the open panel; a fresh open starts with an empty filter.
        self.detail_find.clear();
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
        self.clear_selection_cascade();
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

    /// F27: hydrate the direct-delete switch from the settings store after validation. A missing
    /// key means the recycle bin is on (default false). The key is independent from the inventory
    /// fields, so `validate_store` cannot drop it.
    fn load_direct_delete(&mut self) {
        self.direct_delete = self
            .settings
            .values
            .get(DIRECT_DELETE_KEY, &serde_json::json!(false))
            .as_bool()
            .unwrap_or(false);
    }

    /// F27: flip and persist the direct-delete switch. Persistence errors are surfaced through
    /// `last_action` (the shared status surface) without reverting the in-memory value, matching
    /// the other settings controls' optimistic behaviour.
    pub fn set_direct_delete(&mut self, enabled: bool) {
        self.direct_delete = enabled;
        self.settings
            .values
            .set(DIRECT_DELETE_KEY, serde_json::json!(enabled));
        if let Err(error) = self.settings.save() {
            self.last_action = Some(format!("direct-delete save failed: {error}"));
        }
    }

    /// F27: read-only view of the switch for the settings toggle card.
    pub fn direct_delete(&self) -> bool {
        self.direct_delete
    }

    /// F08: apply the Storage Limits values to the preview store. Both values come from the
    /// inventory-backed settings (falling back to the declared defaults when unset); reading
    /// them through `settings.values` keeps a single source of truth with the steppers.
    /// `ensure_writable` is the ADR-06 gate: the released database is opened read-only and
    /// never reaches `enforce_retention`, which hard-deletes rows.
    ///
    /// Manual entry point for the Storage Limits cleanup. The count reported through
    /// `last_action` is the number of rows hard-deleted from the preview database; favorites and
    /// recycle-bin rows are exempt inside `enforce_retention` itself. Stepper +1 never calls this
    /// directly — only the explicit button and the post-capture auto path do.
    pub fn apply_retention(&mut self) -> Result<u32, String> {
        let result = self.enforce_retention_now();
        match &result {
            Ok(removed) => {
                self.last_action = Some(format!(
                    "retention applied: {removed} permanently deleted from preview"
                ));
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        result
    }

    /// Shared core of manual and auto retention: read the two Storage Limits values from the
    /// same SettingsStore the steppers write, and run `enforce_retention` against the preview
    /// store. No `refresh` and no `last_action` here so callers control their own reporting.
    fn enforce_retention_now(&self) -> Result<u32, String> {
        let retention_days = self
            .settings
            .values
            .get(
                "storage.retention-period",
                &serde_json::json!(DEFAULT_RETENTION_DAYS),
            )
            .as_u64()
            .unwrap_or(DEFAULT_RETENTION_DAYS as u64)
            .min(u32::MAX as u64) as u32;
        let max_items = self
            .settings
            .values
            .get(
                "storage.max-item-count",
                &serde_json::json!(DEFAULT_MAX_ITEM_COUNT),
            )
            .as_u64()
            .unwrap_or(DEFAULT_MAX_ITEM_COUNT as u64)
            .min(u32::MAX as u64) as u32;
        self.ensure_writable()?
            .enforce_retention(max_items, retention_days)
            .map_err(|error| error.to_string())
    }

    /// F08: after a successful preview capture, apply the same Storage Limits cleanup the manual
    /// button uses. Runs only when `use_preview` is active (ADR-06: the released database is never
    /// written), and a failure is reported through `last_action` without failing the capture —
    /// the caller has already committed the write and refreshed before this runs. `WriteStore`
    /// keeps a single connection for the session, so this adds no per-capture connection cost.
    fn auto_retention_after_capture(&mut self) {
        if !self.use_preview {
            return;
        }
        match self.enforce_retention_now() {
            Ok(removed) => {
                if removed > 0 {
                    let previous = self.last_action.clone().unwrap_or_default();
                    self.last_action = Some(format!(
                        "{previous} — retention: {removed} permanently deleted from preview"
                    ));
                    // The capture path already refreshed; only re-read when rows were removed.
                    self.refresh();
                }
            }
            Err(error) => self.report(Err(error)),
        }
    }

    /// F52: read-only integrity check of the preview database. The connection is opened by
    /// `clipboard_core::repair::check_integrity_file` with `SQLITE_OPEN_READ_ONLY` and
    /// `PRAGMA query_only = ON` (mirroring `HistoryReader::open_file`, `history.rs:53-64`), so this
    /// method never writes, VACUUMs or repairs anything. It always targets `preview_database_path`,
    /// independent of `use_preview`: when the released database is selected, the check still
    /// inspects only the preview copy and the returned text makes that explicit (ADR-06: the
    /// released database is read-only and no write-side repair belongs in this preview build).
    pub fn run_integrity_check(&mut self) -> Result<String, String> {
        let path = self.preview_database_path.clone();
        let report = check_integrity_file(&path)
            .map_err(|error| format!("integrity check failed: {error}"))?;
        let scope = if self.use_preview {
            "preview database (read-only check)"
        } else {
            "preview database only; released database is read-only under ADR-06 and is never written or repaired here"
        };
        let text = if report.ok {
            format!("{scope}: database integrity ok")
        } else {
            format!(
                "{scope}: database integrity problems:\n{}",
                report.messages.join("\n")
            )
        };
        self.last_action = Some(text.clone());
        Ok(text)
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
        self.detail_draft.begin(&id, &text, false);
        Ok(())
    }

    pub fn cancel_detail_edit(&mut self) {
        self.detail_draft.cancel();
    }

    /// Persists the draft through the same write funnel as the other actions, then refreshes the
    /// list/detail so the new title and body are visible immediately.
    pub fn save_detail_edit(&mut self) -> Result<(), String> {
        let Some(id) = self.detail_draft.active_id().map(str::to_owned) else {
            return Err("no detail being edited".into());
        };
        let text = self.detail_draft.editor.text.clone();
        let result = self
            .ensure_writable()?
            .edit_text(&id, &text)
            .map_err(|error| error.to_string());
        self.report(result);
        self.cancel_detail_edit();
        self.refresh();
        Ok(())
    }

    /// F28: save the current detail as a brand-new row. `WriteStore::save_as_new` skips capture
    /// dedup with a UUID-style unique id suffix, so saving an unchanged body creates a second
    /// entry instead of merging onto the source row. The source is the current selection's full
    /// detail (title + text), not the bounded list preview. `ensure_writable` is the ADR-06 hard
    /// gate: the released read-only database is never written. Reports through `last_action`,
    /// refreshes the list and closes the overlay detail panel.
    pub fn save_detail_as_new(&mut self) -> Result<(), String> {
        // Gate first: even with no selection, the read-only view must refuse before selection
        // logic can mask the reason (same ordering as `delete_permanently_selected`).
        if let Err(error) = self.ensure_writable() {
            self.report(Err(error.clone()));
            return Err(error);
        }
        let id = match self.selected_id() {
            Ok(id) => id,
            Err(error) => {
                self.report(Err(error.clone()));
                return Err(error);
            }
        };
        let (title, text) = self
            .detail
            .as_ref()
            .map(|detail| (detail.title.clone(), detail.text.clone()))
            .unwrap_or_default();
        let result = {
            let store = self.ensure_writable()?;
            store
                .save_as_new(&id, &title, &text)
                .map(|_| ())
                .map_err(|error| error.to_string())
        };
        match &result {
            Ok(()) => self.last_action = Some("saved detail as new item".into()),
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        self.close_detail();
        result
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
        self.title_draft.begin(&id, &title, false);
        Ok(())
    }

    pub fn cancel_title_edit(&mut self) {
        self.title_draft.cancel();
    }

    /// Persists the renamed title through `WriteStore::rename_title`, which flags the title as
    /// custom so a later re-capture keeps it, then refreshes the list/detail like the body editor.
    pub fn save_title_edit(&mut self) -> Result<(), String> {
        let Some(id) = self.title_draft.active_id().map(str::to_owned) else {
            return Err("no title being edited".into());
        };
        let title = self.title_draft.editor.text.clone();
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
        self.auto_retention_after_capture();
        Ok(())
    }

    /// F44 preview gate: reuse the `capture_test` write path with a caller-supplied source name,
    /// but first check it against the ignored-application patterns. This is an honest *rule-model*
    /// demo only — the preview has no OS capture thread, so nothing is intercepted at the system
    /// level; a real password-manager window can still fill the OS clipboard here.
    ///
    /// An ignored source short-circuits with a status message and performs **no** database write.
    /// An allowed source goes through exactly the same `store.capture` + `refresh` as `capture_test`.
    /// `capture_test` itself is kept untouched (fixed "rune-preview" source) so existing tests and
    /// the toolbar demo keep their original behaviour.
    pub fn run_capture_with_source(&mut self, source: &str) -> Result<(), String> {
        if is_ignored(source, &self.ignored_apps) {
            self.last_action = Some(format!("ignored source: {source}"));
            return Ok(());
        }
        let store = self.ensure_writable()?;
        let text = format!("Rune preview capture {}", now_ms());
        let outcome = store
            .capture(&text, source, false)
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
        self.auto_retention_after_capture();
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
        self.clear_selection_cascade();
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

    /// F27: hard-delete the selected row, skipping the recycle bin (发布版"直接删除") and also
    /// usable from the recycle bin view ("彻底删除"). `ensure_writable` is the ADR-06 hard gate:
    /// the released read-only database can never reach `delete_permanently`, which destroys rows.
    /// The soft-delete / restore paths above are left untouched. Reported through `last_action`
    /// and refreshed like the other write actions; the view layer owns the entry point (button /
    /// context menu) and decides whether to surface a confirmation first.
    pub fn delete_permanently_selected(&mut self) -> Result<(), String> {
        // ADR-06 gate first: even with no selection, the read-only view must refuse a destructive
        // request before any selection logic can mask the reason.
        if let Err(error) = self.ensure_writable() {
            self.report(Err(error.clone()));
            return Err(error);
        }
        let id = match self.selected_id() {
            Ok(id) => id,
            Err(error) => {
                self.report(Err(error.clone()));
                return Err(error);
            }
        };
        let result = self.ensure_writable().and_then(|store| {
            store
                .delete_permanently(&id)
                .map_err(|error| error.to_string())
        });
        match &result {
            Ok(()) => {
                self.last_action = Some(format!("permanently deleted {id} from preview"));
                self.clear_selection_cascade();
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        result
    }

    /// F27: empty the preview's recycle bin — hard-delete every `deleted = 1` row and return the
    /// number removed (发布版"清空回收站"). Same ADR-06 gate as every other destructive action:
    /// `ensure_writable` refuses while the released database is selected. Live rows (favorites
    /// included) are never touched; only the preview store's recycled rows disappear. Reported
    /// and refreshed in one place; the view layer owns the confirm button / menu entry.
    pub fn empty_recycle_bin(&mut self) -> Result<u32, String> {
        let result = self
            .ensure_writable()
            .and_then(|store| store.empty_recycle_bin().map_err(|error| error.to_string()));
        match &result {
            Ok(removed) => {
                self.last_action = Some(format!(
                    "emptied recycle bin: {removed} permanently deleted from preview"
                ));
                self.clear_selection_cascade();
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        result
    }

    /// F-multi batch operations. Each one walks the stable-id set and calls the same single-row
    /// `WriteStore` path used by the toolbar buttons, then refreshes exactly once. Failures never
    /// abort the batch: every id is attempted and the action bar reports success/failure counts.
    /// An empty selection is a no-op with an explicit message rather than a silent write.
    fn batch_write(
        &mut self,
        label: &str,
        mut action: impl FnMut(&WriteStore, &str) -> Result<(), String>,
    ) {
        if self.selected_ids.is_empty() {
            self.last_action = Some(format!("{label}: no rows selected"));
            return;
        }
        // Writable gate shared with the single-row paths (ADR-06: never the released DB).
        if self.ensure_writable().is_err() {
            self.report(Err("switch to the preview database before writing".into()));
            return;
        }
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        let mut ok = 0usize;
        let mut failed = 0usize;
        for id in &ids {
            // Re-borrow the store per id; `action` is an FnMut so it can capture per-row state.
            match action(self.store.as_ref().expect("writable gate checked"), id) {
                Ok(()) => ok += 1,
                Err(_) => failed += 1,
            }
        }
        self.clear_selection_cascade();
        self.refresh();
        self.last_action = Some(format!(
            "{label}: {ok} ok, {failed} failed ({} selected)",
            ids.len()
        ));
    }

    pub fn delete_selected_ids(&mut self) {
        self.batch_write("delete", |store, id| {
            store.soft_delete(id).map_err(|error| error.to_string())
        });
    }

    /// F27: batch hard-delete of the checked ids, skipping the recycle bin. Reuses `batch_write`
    /// so the same ADR-06 writable gate, per-id failure tolerance and single refresh apply; only
    /// the underlying store action differs from `delete_selected_ids`.
    pub fn delete_permanently_selected_ids(&mut self) {
        self.batch_write("permanent delete", |store, id| {
            store
                .delete_permanently(id)
                .map_err(|error| error.to_string())
        });
    }

    pub fn toggle_favorite_selected_ids(&mut self) {
        // Compute the desired state per row from the currently loaded list (a favorite toggle is
        // not idempotent, unlike delete/restore), then apply the same `set_favorite` write path.
        let targets: Vec<(String, bool)> = self
            .rows
            .iter()
            .filter(|row| self.selected_ids.contains(&row.id))
            .map(|row| (row.id.clone(), !row.is_favorite))
            .collect();
        self.batch_write("favorite", move |store, id| {
            let favorite = targets
                .iter()
                .find(|(target, _)| target == id)
                .is_none_or(|(_, favorite)| *favorite);
            store
                .set_favorite(id, favorite)
                .map_err(|error| error.to_string())
        });
    }

    pub fn restore_selected_ids(&mut self) {
        self.batch_write("restore", |store, id| {
            store.restore(id).map_err(|error| error.to_string())
        });
    }

    /// Copies the text of each checked row to one clipboard text, newest-first queue order. Rows
    /// whose detail cannot be loaded are counted as failures but do not cancel the rest. This is
    /// a read-only batch action: it uses the same database path as the single-row copy, not the
    /// writable store, so it needs no preview switch.
    pub fn copy_selected_ids(&mut self, tx: &mut rune::Tx) {
        if self.selected_ids.is_empty() {
            self.last_action = Some("copy: no rows selected".into());
            return;
        }
        let path = if self.use_preview {
            &self.preview_database_path
        } else {
            &self.database_path
        };
        let mut parts = Vec::new();
        let mut failed = 0usize;
        for id in self.selected_ids.iter() {
            match HistoryReader::open_file(path).and_then(|reader| reader.detail(id)) {
                Ok(Some(detail)) => parts.push(detail.text),
                Ok(None) => failed += 1,
                Err(_) => failed += 1,
            }
        }
        let copied = parts.len();
        if copied > 0 {
            let text = parts.join("\n");
            tx.copy_then(text, |_: &mut State, _, _| {});
        }
        self.last_action = Some(format!("copy: {copied} ok, {failed} failed"));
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

    /// F50: writes one numeric theme token into the active theme pack and persists the token map.
    /// Validation goes through `NumberTokens::apply`, the same gate the view uses when resolving
    /// tokens for a frame, so a non-finite or non-positive value is rejected instead of producing
    /// an invisible font or a zero-height row. Unknown keys are rejected as well: a typo must not
    /// silently accumulate dead entries in the pack. The pack's colour map and JSON editor text
    /// are left untouched; only `numbers` and its store mirror change.
    pub fn set_number_token(&mut self, key: &str, value: f32) -> Result<(), String> {
        if !valid_number_token(key, value) {
            return Err(format!("invalid number token: {key}={value}"));
        }
        self.settings
            .theme_pack
            .numbers
            .insert(key.to_owned(), value);
        self.persist_number_tokens()
    }

    /// Persists the numeric token map under `NUMBER_TOKENS_KEY` through the preview settings
    /// store's atomic temp-file rename. A failure is reported to the settings status bar by the
    /// caller; the in-memory pack still carries the edit so the current frame renders correctly.
    fn persist_number_tokens(&mut self) -> Result<(), String> {
        let mut map = serde_json::Map::new();
        for (key, value) in &self.settings.theme_pack.numbers {
            map.insert(key.clone(), serde_json::json!(value));
        }
        self.settings
            .values
            .set(NUMBER_TOKENS_KEY, serde_json::Value::Object(map));
        self.settings.save()
    }

    /// Restores numeric token overrides written by `set_number_token`. Malformed values are
    /// skipped rather than aborting startup; each accepted key is checked through the same
    /// `NumberTokens::apply` gate used at render time.
    fn load_number_tokens(&mut self) {
        let Some(value) = self.settings.values.values.get(NUMBER_TOKENS_KEY) else {
            return;
        };
        let Some(entries) = value.as_object() else {
            return;
        };
        let mut accepted = std::collections::BTreeMap::new();
        for (key, value) in entries {
            let Some(number) = value.as_f64() else {
                continue;
            };
            let number = number as f32;
            if valid_number_token(key, number) {
                accepted.insert(key.clone(), number);
            }
        }
        self.settings.theme_pack.numbers = accepted;
    }

    /// Drops the image preview and its worker pool. Called whenever the selection is cleared by a
    /// path that does not go through `refresh_image_preview` (filter change, delete, DB toggle).
    fn clear_image_preview(&mut self) {
        self.media.preview_image = None;
        self.media.image_status = None;
        self.media.image_cache = None;
    }

    /// Clears the whole selection cascade in one place: the single-row index, the batch id set,
    /// the loaded detail and its overlay flag, the parsed file entries, and the image preview.
    /// Every path that drops the current selection must use this so no branch can forget one of
    /// the fields (the query-failure and single-row delete paths used to leave `selected` and
    /// `selected_ids` populated respectively).
    fn clear_selection_cascade(&mut self) {
        self.selected = None;
        self.selected_ids.clear();
        self.detail = None;
        self.detail_open = false;
        self.media.files.clear();
        self.clear_image_preview();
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
        self.clear_selection_cascade();
        self.refresh();
    }

    /// F24: toggles the tag-chip filter. Pressing the active tag's chip again clears the filter;
    /// pressing a different tag switches to it. Each change resets selection and refreshes the
    /// list, matching `set_filter`'s cascade semantics.
    pub fn toggle_tag_filter(&mut self, tag: &str) {
        let tag = tag.trim();
        if tag.is_empty() {
            return;
        }
        let next = if self.tag_filter.as_deref() == Some(tag) {
            None
        } else {
            Some(tag.to_owned())
        };
        if next == self.tag_filter {
            return;
        }
        self.tag_filter = next;
        self.clear_selection_cascade();
        self.refresh();
    }

    /// F24: removes the active tag filter. No-op when none is set.
    /// Reserved for an explicit "clear filter" UI control; the current chip UI clears the filter
    /// by pressing the active chip again (`toggle_tag_filter`), so no production caller exists yet.
    #[allow(dead_code)]
    pub fn clear_tag_filter(&mut self) {
        if self.tag_filter.take().is_some() {
            self.clear_selection_cascade();
            self.refresh();
        }
    }

    /// F24: read-only view of the active tag filter, for the view to mark the active chip.
    pub fn tag_filter(&self) -> Option<&str> {
        self.tag_filter.as_deref()
    }

    /// True when the trimmed text differs from the last query actually applied. Comparing the
    /// trimmed values (not the raw `TextEdit`) is what removes the no-op leading/trailing-space
    /// queries agent-165 flagged: `'x'` and `' x '` are the same database query.
    fn query_changed(&self) -> bool {
        self.applied_query != self.search.text.trim()
    }

    /// Called by the per-frame `poll`. Records a newly changed query with its first-seen time and
    /// returns true only when that text has held still for `SEARCH_DEBOUNCE`. Continued edits
    /// *restart* the window (`query_changed_at` is refreshed only when the trimmed text differs
    /// from `pending_query`), so a burst of N keystrokes collapses into a single `refresh()`.
    /// No blocking: this only reads `Instant::now()` and compares strings; the expensive DB work
    /// stays in the caller, and only on the one frame where the quiet period expires.
    fn query_settled(&mut self, now: Instant) -> bool {
        if !self.query_changed() {
            self.pending_query = None;
            self.query_changed_at = None;
            return false;
        }
        let trimmed = self.search.text.trim();
        let restarted = self.pending_query.as_deref() != Some(trimmed);
        if restarted {
            self.pending_query = Some(trimmed.to_owned());
            self.query_changed_at = Some(now);
        }
        let changed_at = self
            .query_changed_at
            .expect("pending query has a timestamp");
        now.duration_since(changed_at) >= SEARCH_DEBOUNCE
    }

    /// F14: prepend a newly applied query to the recent-search pool. Dedup is case-insensitive
    /// (matching `search-history.ts:57-61`), so re-running "Rust" after "rust" moves the single
    /// entry to the front rather than duplicating it; blank terms are ignored. The list is capped
    /// at `SEARCH_HISTORY_LIMIT` (20), newest first. Pure over `self.search_history`, so the rule
    /// is unit-tested directly without touching the database or the UI.
    fn push_search_history(&mut self, term: &str) {
        let term = term.trim();
        if term.is_empty() {
            return;
        }
        let key = term.to_lowercase();
        self.search_history
            .retain(|entry| entry.to_lowercase() != key);
        self.search_history.insert(0, term.to_owned());
        self.search_history.truncate(SEARCH_HISTORY_LIMIT);
    }

    /// F14: read-only view of recent applied queries for `suggestion_panel`'s history pool. The
    /// released app persists this list in localStorage; this preview intentionally keeps it in
    /// memory only (no file writes outside the preview settings store), so it resets on restart.
    pub fn search_history(&self) -> &[String] {
        &self.search_history
    }

    /// F55: load the optional local `data_root/conf/latest.json` manifest once at startup.
    ///
    /// This is a *local file read only*: there is no network check, download or installer in the
    /// preview. A missing file is normal (`"no local manifest"`); a present-but-malformed file is
    /// reported through `update_status` and leaves `update_manifest` as `None` without panicking.
    /// `Manifest::load` parses and validates (semver version, https asset URLs, hex sha256, unique
    /// targets), so a hand-edited bad file can never produce a half-valid manifest.
    fn load_local_update_manifest(&mut self) {
        let path = std::path::Path::new(&self.data_root)
            .join("conf")
            .join("latest.json");
        if !path.is_file() {
            self.update_manifest = None;
            self.update_status = Some("no local manifest".into());
            return;
        }
        match Manifest::load(&path) {
            Ok(manifest) => {
                self.update_status = Some(format!("local manifest v{}", manifest.version));
                self.update_manifest = Some(manifest);
            }
            Err(error) => {
                self.update_manifest = None;
                self.update_status = Some(format!("local manifest rejected: {error}"));
            }
        }
    }
}

impl SettingsState {
    /// Opens the shared text editor on one text setting. The inventory default is used when the
    /// field has never been overridden; the editor is bound to `TextEdit` in the view, so IME
    /// composition works without a per-field input widget.
    pub fn begin_text_edit(&mut self, id: &str, current: &str) {
        self.text_draft.begin(id, current, true);
    }

    pub fn cancel_text_edit(&mut self) {
        self.text_draft.cancel();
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

/// Runs the three env/arg early-exit modes that must precede every GUI side effect, in the same
/// order as before: health API, headless export, then `--cli`. Returns `true` when the mode
/// handled the launch and `main` must return; `false` means continue into the normal GUI path.
/// Failures keep their original stderr message and `process::exit(1)` — they never fall through.
fn run_pre_gui_exits() -> bool {
    // Opt-in minimal loopback health API (see api.rs). Runs before every GUI side effect.
    if std::env::var_os("CLIPBOARD_RUNE_API_HEALTH").is_some() {
        api::serve_health(); // diverges (`-> !`): the health server runs until the process ends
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
        return true;
    }

    // `--cli` runs a read-only command without touching the GUI, config or single-instance lock.
    if let Some(args) = cli::extract_cli_args() {
        if let Err(error) = cli::run(&args) {
            eprintln!("clipboard-rune cli failed: {error}");
            std::process::exit(1);
        }
        return true;
    }

    false
}

fn main() {
    if run_pre_gui_exits() {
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

    let (settings_window, float_window) = build_secondary_windows(&mut app, headless);

    let mut state = State::new(
        config.clone(),
        source.display().to_string(),
        paths.data_root().to_path_buf(),
        &paths,
    );
    state.settings.load();
    // F50: restore numeric theme tokens written by the appearance font sliders after the store
    // has been validated. The same key is a plain settings-store value, so validation keeps it.
    state.load_number_tokens();
    // F05: hydrate the source-mapping rules from the settings store after validation has cleaned
    // it. Uses a separate key from `capture.sourceMapping` so the inventory's read-only validation
    // cannot drop the persisted rules.
    state.load_source_rules();
    // F27: hydrate the direct-delete switch from the same validated settings store.
    state.load_direct_delete();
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

/// Registers the two M4 secondary windows that share `State` with the main window. Rune keeps
/// them live-synced, and closing either leaves the app and the other windows alive (three windows
/// coexist). Both are hidden on a normal launch; headless gates need them visible so `--script`
/// can address their controls by key. Returns the settings and float handles in that order.
fn build_secondary_windows(
    app: &mut App<State>,
    headless: bool,
) -> (rune::WindowHandle, rune::WindowHandle) {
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

    (settings_window, float_window)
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

/// Called at the start of every frame. Re-run the query only once the search text has held still
/// for `SEARCH_DEBOUNCE`; a `wake_after` keeps the event loop alive until the quiet period expires
/// even if the user stops typing, so the last edit is always applied. Non-blocking: no `sleep`,
/// no timer thread and no result cache — `refresh()` runs on exactly one frame per settled edit.
fn poll(state: &mut State, _seconds: f64, tx: &mut rune::Tx) -> bool {
    let now = Instant::now();
    if state.query_settled(now) {
        state.refresh();
        return true;
    }
    // Keep the loop alive until the quiet period expires, even if the user stopped typing. A
    // fresh keystroke restarts `query_changed_at`, so Rune collapses the repeated asks into the
    // latest deadline; no timer thread and no per-frame DB work.
    if let Some(changed_at) = state.query_changed_at {
        tx.wake_after(SEARCH_DEBOUNCE.saturating_sub(now.duration_since(changed_at)));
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
        // F13: Ctrl/Cmd+F focuses the detail-pane find input. Guarded by `detail_open` so a closed
        // panel leaves the chord to Rune's own handlers; checked before Escape so the find key is
        // claimed even while the overlay's focus trap is active.
        _ if event.is_command('f') && state.detail_open => {
            tx.focus_when_shown("m5-detail-find-input", true);
            true
        }
        // F31: Escape peels one layer at a time — detail overlay, then multi-selection, then
        // the active list filter, and only on a completely pristine main view closes the window.
        // The detail overlay's own `on_escape` (view.rs detail_overlay) also calls close_detail,
        // so both paths are idempotent (close_detail merely clears the flag).
        Key::Escape => {
            if state.detail_open {
                state.close_detail();
            } else if !state.selected_ids.is_empty() {
                state.clear_selected_ids();
            } else if state.active_filter != HistoryFilterKind::All {
                state.set_filter(HistoryFilterKind::All);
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
        // Ctrl/Cmd+A checks every loaded row; the state (not a view-local copy) is the source of
        // truth, so the badge and the batch buttons act on exactly what is highlighted.
        _ if event.is_command('a') => {
            state.select_all_ids();
            true
        }
        // Delete / Backspace (USER_GUIDE:95,102). With a multi-selection, Delete batch-deletes
        // those ids while Backspace only clears the selection (the released app separates the
        // two). With no multi-selection both keep the original single-row behaviour.
        // F27 (USER_GUIDE:121): when the direct-delete switch is on AND the writable preview store
        // is active, Delete hard-deletes (skips the recycle bin) instead of soft-deleting. The
        // ADR-06 gate is honored because the hard-delete methods call `ensure_writable` themselves;
        // with the released (read-only) database active the switch is ignored and soft-delete is
        // still refused by that gate rather than silently writing anywhere.
        Key::Delete | Key::Backspace => {
            if !state.selected_ids.is_empty() && event.key == Key::Backspace {
                state.clear_selected_ids();
            } else if !state.selected_ids.is_empty() {
                if state.direct_delete && state.use_preview {
                    state.delete_permanently_selected_ids();
                } else {
                    state.delete_selected_ids();
                }
            } else {
                let result = if state.direct_delete && state.use_preview {
                    state.delete_permanently_selected()
                } else {
                    state.delete_selected()
                };
                state.report(result);
            }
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
            // Ctrl/Cmd+G toggles the favourite: batch when rows are checked, single row otherwise
            // (USER_GUIDE:59,97,120).
            if state.selected_ids.is_empty() {
                if let Err(error) = state.toggle_favorite_selected() {
                    state.last_action = Some(format!("favorite failed: {error}"));
                }
            } else {
                state.toggle_favorite_selected_ids();
            }
            true
        }
        // USER_GUIDE:99 — Space / Ctrl+E open the detail panel when a row is selected. Rune
        // delivers a bare Space as Key::Text(" ") with no modifiers; Ctrl/Cmd+E arrives as
        // Key::Command('e'). Both reuse select()'s open path (detail_open + load_detail), but do
        // NOT re-select: an already-loaded detail is left untouched. Guard Space against any
        // modifier so Alt+Space (window menu), Ctrl+Space, Shift+Space and Cmd-Space stay with
        // Rune's handlers. With no selection the chord falls through (false) to Rune.
        _ if ((matches!(&event.key, Key::Text(text) if text == " ")
            && event.mods == rune::Mods::default())
            || event.is_command('e'))
            && state.selected.is_some() =>
        {
            let id = state
                .selected
                .and_then(|index| state.rows.get(index))
                .map(|row| row.id.clone());
            if let Some(id) = id {
                state.load_detail(&id);
                state.detail_open = true;
            }
            true
        }
        // Ctrl/Cmd+1..9 quick-copy row N, the full USER_GUIDE:104 contract ("快速复制列表前 9
        // 条"): digit '1'..='9' maps to 0-based row 0..=8 with the same copy_then payload and
        // out-of-range reporting as the original 1..5 branch. Filter switching stays on Alt+1..7
        // (USER_GUIDE:92,110), so the two modifier groups never overlap.
        Key::Command(digit)
            if event.mods.cmd && !event.mods.shift && ('1'..='9').contains(&digit) =>
        {
            let index = (digit as usize) - ('1' as usize); // 0-based row index, 0..=8
            if let Some(row) = state.rows.get(index) {
                // The release copies the item's text; `preview` is the bounded text shown on the
                // list row, so that is the payload (not the title).
                let text = row.preview.clone();
                tx.copy_then(text, move |state: &mut State, result, _| {
                    if result.is_err() {
                        state.last_action = Some("error: clipboard copy failed".into());
                    } else {
                        state.last_action = Some(format!("copied row {}", index + 1));
                    }
                });
            } else {
                // Claim the chord even with no such row so it cannot fall through to another
                // branch; a silent no-op would look like a dead shortcut.
                state.last_action = Some(format!("no row {}", index + 1));
            }
            true
        }
        // Alt+1..7 switch all seven toolbar groups (USER_GUIDE:92,110: All / Text / Links /
        // Images / Files / Favorite / Recycle), closing through the existing set_filter. Rune
        // delivers Alt+digit as Key::Text with only mods.alt set (see rune-edit keys.rs:24 and
        // keys_tests.rs:167), so match that shape and keep Cmd/Ctrl/Logo chords out of the way.
        Key::Text(ref digit)
            if event.mods.alt
                && !event.mods.cmd
                && !event.mods.ctrl
                && !event.mods.logo
                && matches!(digit.as_str(), "1" | "2" | "3" | "4" | "5" | "6" | "7") =>
        {
            let filter = match digit.as_str() {
                "1" => HistoryFilterKind::All,
                "2" => HistoryFilterKind::Text,
                "3" => HistoryFilterKind::Links,
                "4" => HistoryFilterKind::Images,
                "5" => HistoryFilterKind::Files,
                "6" => HistoryFilterKind::Favorite,
                "7" => HistoryFilterKind::Recycle,
                _ => HistoryFilterKind::All, // guarded by the matches! above
            };
            state.set_filter(filter);
            true
        }
        // USER_GUIDE:91 — Alt+← / Alt+→ step the previous / next toolbar group, wrapping at the
        // ends of the same seven-filter order used by Alt+1..7 (USER_GUIDE:92,110). Reuses
        // set_filter, so selection/filter cascade and refresh behave identically to the digit
        // chords. Bare Left/Right are left unclaimed for Rune's own handlers (the ↑↓ group above
        // only claims Up/Down); the Alt guard keeps the two paths distinct.
        Key::Left | Key::Right
            if event.mods.alt && !event.mods.cmd && !event.mods.ctrl && !event.mods.logo =>
        {
            const FILTERS: [HistoryFilterKind; 7] = [
                HistoryFilterKind::All,
                HistoryFilterKind::Text,
                HistoryFilterKind::Links,
                HistoryFilterKind::Images,
                HistoryFilterKind::Files,
                HistoryFilterKind::Favorite,
                HistoryFilterKind::Recycle,
            ];
            let current = FILTERS
                .iter()
                .position(|kind| *kind == state.active_filter)
                .unwrap_or(0);
            let next = if event.key == Key::Right {
                (current + 1) % FILTERS.len()
            } else {
                (current + FILTERS.len() - 1) % FILTERS.len()
            };
            state.set_filter(FILTERS[next]);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// F50: a token set through `State::set_number_token` must reach `theme_pack.numbers` (the map
    /// `view::number_tokens` reads), survive a persist/reload cycle through the settings store,
    /// and drive `NumberTokens::apply` afterwards. Invalid and unknown tokens must be refused so
    /// no dead/invisible value can reach a frame.
    #[test]
    fn number_token_set_persists_and_applies() {
        let scratch = test_support::scratch("number-token-set");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state
            .set_number_token("font-size-cardTitle", 18.0)
            .expect("valid token is accepted");
        assert_eq!(
            state.settings.theme_pack.numbers.get("font-size-cardTitle"),
            Some(&18.0)
        );
        assert!(
            state.set_number_token("density", 0.0).is_err(),
            "non-positive values are rejected"
        );
        assert!(
            state.set_number_token("font-size-unknown", 12.0).is_err(),
            "unknown keys are rejected"
        );

        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_number_tokens();
        assert_eq!(
            reloaded
                .settings
                .theme_pack
                .numbers
                .get("font-size-cardTitle"),
            Some(&18.0),
            "token survived the settings-store round trip"
        );
        let mut tokens = tokens::NumberTokens::default();
        tokens
            .apply(&reloaded.settings.theme_pack.numbers)
            .expect("apply number tokens");
        assert_eq!(tokens.font_size_card_title, 18.0);
        let _ = std::fs::remove_dir_all(paths.data_root());
    }

    /// Valid local manifest bytes reusing the core crate's known-good sample shape.
    fn valid_manifest_bytes() -> Vec<u8> {
        let mut bytes = b"{\"version\":\"2.0.0-rune.1\",\"prerelease\":true,\"notes\":\"preview notes\",\"assets\":[{\"target\":\"windows-x86_64\",\"url\":\"https://example.com/app.exe\",\"sha256\":\"".to_vec();
        bytes.extend_from_slice("a".repeat(64).as_bytes());
        bytes.extend_from_slice(b"\",\"size_bytes\":1024}]}");
        bytes
    }

    #[test]
    fn local_update_manifest_loads_and_reports_its_version() {
        let root = test_support::scratch("update-manifest-valid");
        std::fs::create_dir_all(root.join("conf")).expect("conf dir");
        std::fs::write(
            root.join("conf").join("latest.json"),
            valid_manifest_bytes(),
        )
        .expect("write manifest");
        let state = State::new(
            PreviewConfig::default(),
            String::new(),
            root.clone(),
            &Paths::resolve(None, None),
        );
        let manifest = state.update_manifest.as_ref().expect("manifest loaded");
        assert_eq!(manifest.version, "2.0.0-rune.1");
        assert_eq!(manifest.notes, "preview notes");
        assert_eq!(
            state.update_status.as_deref(),
            Some("local manifest v2.0.0-rune.1")
        );
    }

    #[test]
    fn local_update_manifest_missing_degrades_honestly() {
        let root = test_support::scratch("update-manifest-missing");
        let state = State::new(
            PreviewConfig::default(),
            String::new(),
            root.clone(),
            &Paths::resolve(None, None),
        );
        assert!(state.update_manifest.is_none());
        assert_eq!(state.update_status.as_deref(), Some("no local manifest"));
    }

    #[test]
    fn local_update_manifest_malformed_does_not_panic() {
        let root = test_support::scratch("update-manifest-malformed");
        std::fs::create_dir_all(root.join("conf")).expect("conf dir");
        std::fs::write(root.join("conf").join("latest.json"), b"not json {")
            .expect("write malformed manifest");
        let state = State::new(
            PreviewConfig::default(),
            String::new(),
            root.clone(),
            &Paths::resolve(None, None),
        );
        assert!(state.update_manifest.is_none());
        assert!(
            state
                .update_status
                .as_deref()
                .is_some_and(|status| status.starts_with("local manifest rejected:")),
            "malformed file is rejected, not silently accepted: {:?}",
            state.update_status
        );
    }

    #[test]
    fn text_editor_is_reused_and_cleared_between_fields() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        assert!(state.settings.text_draft.active_id().is_none());

        state
            .settings
            .begin_text_edit("capture.sensitive-patterns", "first");
        assert_eq!(
            state.settings.text_draft.active_id(),
            Some("capture.sensitive-patterns")
        );
        assert_eq!(state.settings.text_draft.editor.text, "first");

        // Re-entering the same field must not discard in-progress typing.
        state.settings.text_draft.editor = TextEdit::new("typing in progress");
        state
            .settings
            .begin_text_edit("capture.sensitive-patterns", "first");
        assert_eq!(state.settings.text_draft.editor.text, "typing in progress");

        state.settings.begin_text_edit("another.field", "second");
        assert_eq!(state.settings.text_draft.active_id(), Some("another.field"));
        assert_eq!(state.settings.text_draft.editor.text, "second");

        state.settings.cancel_text_edit();
        assert!(state.settings.text_draft.active_id().is_none());
        assert!(state.settings.text_draft.editor.text.is_empty());
    }

    #[test]
    fn detail_title_and_settings_drafts_are_independent() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.detail_draft.begin("row-a", "body", false);
        state.title_draft.begin("row-b", "title", false);
        state.settings.text_draft.begin("field-c", "setting", true);

        // editor_mut borrows one instance; the other two keep their own text and ids.
        *state.detail_draft.editor_mut() = TextEdit::new("body typed");
        assert_eq!(state.detail_draft.active_id(), Some("row-a"));
        assert_eq!(state.detail_draft.editor.text, "body typed");
        assert_eq!(state.title_draft.active_id(), Some("row-b"));
        assert_eq!(state.title_draft.editor.text, "title");
        assert_eq!(state.settings.text_draft.active_id(), Some("field-c"));
        assert_eq!(state.settings.text_draft.editor.text, "setting");

        // Cancelling one owner never cancels the others.
        state.detail_draft.cancel();
        assert!(state.detail_draft.active_id().is_none());
        assert!(state.detail_draft.editor.text.is_empty());
        assert_eq!(state.title_draft.active_id(), Some("row-b"));
        assert_eq!(state.settings.text_draft.active_id(), Some("field-c"));
    }

    #[test]
    fn draft_reentry_policy_resets_detail_but_preserves_settings() {
        // Detail/title pass preserve=false: re-entering the same id resets to loaded text.
        let mut detail = DraftEdit::default();
        detail.begin("id", "initial", false);
        detail.editor = TextEdit::new("typed");
        detail.begin("id", "fresh", false);
        assert_eq!(detail.editor.text, "fresh");
        assert_eq!(detail.active_id(), Some("id"));

        // A different id always starts fresh, regardless of the flag.
        detail.begin("other", "other text", false);
        assert_eq!(detail.active_id(), Some("other"));
        assert_eq!(detail.editor.text, "other text");

        // Settings pass preserve=true: same id keeps in-progress typing.
        let mut settings = DraftEdit::default();
        settings.begin("id", "initial", true);
        settings.editor = TextEdit::new("typed");
        settings.begin("id", "fresh", true);
        assert_eq!(settings.editor.text, "typed");
        settings.begin("other", "other text", true);
        assert_eq!(settings.active_id(), Some("other"));
        assert_eq!(settings.editor.text, "other text");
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
        state.applied_query = state.search.text.trim().to_owned();
        assert!(!state.query_changed(), "no change: no query");
        state.search.text = "hello".into();
        assert!(
            state.query_changed(),
            "changed text still needs a query (now after the debounce quiet period)"
        );
    }

    /// F14: recent queries dedup case-insensitively, newest first, and blank terms are ignored.
    #[test]
    fn search_history_dedups_case_insensitively_and_skips_blank() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        assert!(state.search_history().is_empty(), "default pool is empty");

        state.push_search_history("Rust");
        state.push_search_history("go");
        state.push_search_history(" rust "); // trims + dedups the earlier "Rust"
        state.push_search_history(""); // blank is ignored
        state.push_search_history("   "); // whitespace-only is ignored

        assert_eq!(
            state.search_history(),
            &["rust".to_owned(), "go".to_owned()],
            "case-insensitive re-entry moves the single term to the front"
        );
    }

    /// F14: the recent-query pool is capped at `SEARCH_HISTORY_LIMIT` (20), keeping the newest.
    #[test]
    fn search_history_is_capped_at_twenty() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        for i in 0..(SEARCH_HISTORY_LIMIT + 5) {
            state.push_search_history(&format!("term-{i}"));
        }
        let history = state.search_history();
        assert_eq!(history.len(), SEARCH_HISTORY_LIMIT);
        assert_eq!(history.first().unwrap(), "term-24");
        assert_eq!(history.last().unwrap(), "term-5");
    }

    /// The core 300 ms guarantee: a single keystroke must NOT query on the next frame, and must
    /// query once the text has held still for the full window. Uses injected `Instant`s (no
    /// `sleep`, no frame loop), so the result is deterministic on any machine.
    #[test]
    fn search_query_is_debounced_by_300ms() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        let start = Instant::now();
        state.search.text = "hello".into();

        assert!(!state.query_settled(start), "first frame: no query");
        assert!(state.query_changed(), "the edit is still pending");
        assert!(
            !state.query_settled(start + SEARCH_DEBOUNCE - Duration::from_millis(1)),
            "299 ms after the edit: still no query"
        );
        assert!(
            state.query_settled(start + SEARCH_DEBOUNCE),
            "exactly 300 ms after the edit: query now settles"
        );

        // Applying the query clears the pending state, so the same text never re-fires.
        state.refresh();
        state.search.text = "hello".into();
        assert!(
            !state.query_settled(start + SEARCH_DEBOUNCE + Duration::from_millis(1)),
            "no pending query after one was applied"
        );
    }

    /// Continuous typing restarts the window: every fresh keystroke keeps the query pending, and
    /// only the last one is applied once 300 ms of quiet have elapsed. This is the N -> 1 collapse.
    #[test]
    fn rapid_edits_restart_the_debounce_window() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        let start = Instant::now();
        for (index, text) in ["h", "he", "hel", "hell", "hello"].iter().enumerate() {
            state.search.text = (*text).into();
            let at = start + Duration::from_millis(100 * index as u64);
            assert!(
                !state.query_settled(at),
                "keystroke {text} at {} ms must not query yet",
                100 * index
            );
        }
        let last_edit = start + Duration::from_millis(400);
        assert!(
            !state.query_settled(last_edit + SEARCH_DEBOUNCE - Duration::from_millis(1)),
            "299 ms after the last keystroke: still pending"
        );
        assert!(
            state.query_settled(last_edit + SEARCH_DEBOUNCE),
            "300 ms after the last keystroke: exactly one query settles"
        );
    }

    /// Agent-165's trim finding: changing only leading/trailing whitespace must not be treated as
    /// a new query (the SQL is identical), even mid-debounce.
    #[test]
    fn whitespace_only_edits_do_not_restart_or_trigger_a_query() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        let start = Instant::now();
        state.search.text = "hello".into();
        assert!(!state.query_settled(start), "first edit starts the timer");

        state.search.text = " hello ".into();
        assert!(
            !state.query_settled(start + Duration::from_millis(200)),
            "padding whitespace does not restart the 300 ms window"
        );
        assert!(
            state.query_settled(start + SEARCH_DEBOUNCE),
            "the original text still settles at 300 ms"
        );
        state.refresh();
        assert_eq!(
            state.applied_query, "hello",
            "stored value is the trimmed query"
        );

        // After a query is applied, a pure whitespace change is a no-op, not a new query.
        state.search.text = "  hello   ".into();
        assert!(
            !state.query_changed(),
            "trimmed text equals the applied query: no redundant refresh"
        );
    }

    #[test]
    fn toolbar_filter_maps_to_storage_kinds() {
        assert_eq!(HistoryFilterKind::All.storage_kind(), None);
        assert_eq!(HistoryFilterKind::Text.storage_kind(), Some("text"));
        assert_eq!(HistoryFilterKind::Links.storage_kind(), Some("link"));
        assert_eq!(HistoryFilterKind::Images.storage_kind(), Some("image"));
        assert_eq!(HistoryFilterKind::Files.storage_kind(), Some("file"));
        // F26: Favorite cuts across every kind (storage_kind None) but is NOT a deleted-rows view.
        assert_eq!(HistoryFilterKind::Favorite.as_str(), "Favorite");
        assert_eq!(HistoryFilterKind::Favorite.storage_kind(), None);
        assert!(!HistoryFilterKind::Favorite.include_deleted());
        assert!(HistoryFilterKind::Recycle.include_deleted());
    }

    /// F11: the injected local UTC offset is parsed strictly and always falls back to the UTC
    /// frame. Tested through the pure helper so parallel tests never race on `std::env::set_var`.
    #[test]
    fn tz_offset_minutes_parsing_falls_back_to_utc() {
        assert_eq!(parse_tz_offset_minutes(Some("480".into())), 480);
        assert_eq!(parse_tz_offset_minutes(Some("-300".into())), -300);
        assert_eq!(parse_tz_offset_minutes(Some("  60  ".into())), 60);
        assert_eq!(parse_tz_offset_minutes(None), 0);
        assert_eq!(parse_tz_offset_minutes(Some(String::new())), 0);
        assert_eq!(parse_tz_offset_minutes(Some("not-a-number".into())), 0);
        assert_eq!(parse_tz_offset_minutes(Some("1.5".into())), 0);
    }

    /// F11: refresh() goes through the offset-aware query even with the default offset. This
    /// captures the wiring (offset 0 + a real `now_ms`), while the core UT proves offset 0 returns
    /// exactly the same rows as the old `list_filtered`; a non-date query is unaffected.
    #[test]
    fn refresh_uses_offset_aware_query_without_regression() {
        let scratch = test_support::scratch("refresh-offset-query");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.capture_test().expect("capture one row");
        // A plain (non-date) query must still list the row with offset 0. `capture_test` stores
        // text "Rune preview capture <ms>", so "preview" matches its body.
        state.search.text = "preview".into();
        state.refresh();
        assert_eq!(state.rows.len(), 1, "non-date query unchanged at offset 0");
        assert!(state.history_error.is_none());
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

    /// F26: switching to the Favorite filter narrows the live list to favorite rows only,
    /// exercising the `favorite_only` argument refresh() forwards to list_filtered.
    #[test]
    fn favorite_filter_lists_only_favorite_rows() {
        let scratch = test_support::scratch("favorite-filter");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.capture_test().expect("first capture");
        std::thread::sleep(std::time::Duration::from_millis(2)); // distinct now_ms() text/hash
        state.capture_test().expect("second capture");
        assert_eq!(state.rows.len(), 2, "two rows before filtering");
        // Mark exactly one row favorite through the same store path the UI uses.
        let favorite_id = state.rows[0].id.clone();
        state
            .store
            .as_ref()
            .expect("preview store")
            .set_favorite(&favorite_id, true)
            .expect("favorite one row");

        state.set_filter(HistoryFilterKind::Favorite);
        assert_eq!(state.active_filter, HistoryFilterKind::Favorite);
        assert_eq!(state.rows.len(), 1, "only the favorite row is listed");
        assert_eq!(state.rows[0].id, favorite_id);

        // Returning to All restores both rows.
        state.set_filter(HistoryFilterKind::All);
        assert_eq!(state.rows.len(), 2);
    }

    /// F24: the tag-chip filter toggles on a same tag, switches on a different one, and ignores a
    /// blank tag. Selection is reset on every real change, matching `set_filter`'s cascade.
    #[test]
    fn tag_filter_toggle_and_clear_reset_selection() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        assert_eq!(state.tag_filter(), None);
        state.selected = Some(0);
        state.selected_ids.insert("row".into());

        state.toggle_tag_filter("work");
        assert_eq!(state.tag_filter(), Some("work"));
        assert!(state.selected.is_none());
        assert!(state.selected_ids.is_empty());

        // Same tag again clears; blank tags are inert.
        state.selected = Some(0);
        state.toggle_tag_filter(" work ");
        assert_eq!(state.tag_filter(), None, "same tag trims and toggles off");
        assert!(state.selected.is_none());
        state.toggle_tag_filter("   ");
        assert_eq!(state.tag_filter(), None, "blank tag is ignored");

        state.toggle_tag_filter("home");
        assert_eq!(state.tag_filter(), Some("home"));
        state.toggle_tag_filter("work");
        assert_eq!(state.tag_filter(), Some("work"), "a different tag switches");
        state.clear_tag_filter();
        assert_eq!(state.tag_filter(), None);
        // Clearing again is a no-op.
        state.clear_tag_filter();
        assert_eq!(state.tag_filter(), None);
    }

    /// F24: the refresh-time filter narrows freshly queried core rows to those carrying the active
    /// tag. Exact, case-sensitive, and a no-op when no tag is active.
    #[test]
    fn filter_rows_by_active_tag_is_exact_and_case_sensitive() {
        let tagged = |id: &str, tags: &[&str]| HistoryRow {
            id: id.into(),
            kind: "text".into(),
            title: id.into(),
            preview: String::new(),
            source_app: "fixture".into(),
            is_favorite: false,
            created_at_ms: 0,
            last_used_at_ms: 0,
            size_bytes: 0,
            tags: tags.iter().map(|tag| (*tag).into()).collect(),
        };
        let rows = vec![
            tagged("a", &["work", "urgent"]),
            tagged("b", &["home"]),
            tagged("c", &[]),
        ];

        let ids =
            |rows: Vec<HistoryRow>| -> Vec<String> { rows.into_iter().map(|row| row.id).collect() };
        assert_eq!(
            ids(filter_rows_by_tag(rows.clone(), None)),
            vec!["a", "b", "c"],
            "no active tag keeps every row"
        );
        assert_eq!(
            ids(filter_rows_by_tag(rows.clone(), Some("work"))),
            vec!["a"]
        );
        assert_eq!(
            ids(filter_rows_by_tag(rows.clone(), Some("WORK"))),
            Vec::<String>::new(),
            "match is case-sensitive"
        );
        assert_eq!(
            ids(filter_rows_by_tag(rows, Some("missing"))),
            Vec::<String>::new()
        );
    }

    /// F31: Escape peels one layer at a time — detail overlay, multi-selection, active filter —
    /// before the window-close branch. Each step is independently observable without window
    /// plumbing; the final close_window branch is covered by the existing on_key claim assertions.
    #[test]
    fn escape_cascades_detail_selection_then_filter() {
        let scratch = test_support::scratch("escape-cascade");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        let mut tx = rune::Tx::default();
        let escape = || KeyEvent::from(Key::Escape);

        // Layer 1: open detail closes first, leaving filter/selection untouched.
        state.detail_open = true;
        state.selected_ids.insert("a".into());
        state.active_filter = HistoryFilterKind::Images;
        assert!(on_key(&mut state, &escape(), &mut tx));
        assert!(!state.detail_open, "detail overlay dismissed");
        assert_eq!(
            state.selected_ids.len(),
            1,
            "selection survives detail close"
        );
        assert_eq!(state.active_filter, HistoryFilterKind::Images);

        // Layer 2: multi-selection clears next.
        assert!(on_key(&mut state, &escape(), &mut tx));
        assert!(state.selected_ids.is_empty(), "selection cleared");
        assert_eq!(
            state.active_filter,
            HistoryFilterKind::Images,
            "filter survives"
        );

        // Layer 3: non-All filter resets to All (set_filter also refreshes).
        assert!(on_key(&mut state, &escape(), &mut tx));
        assert_eq!(state.active_filter, HistoryFilterKind::All);

        // Layer 4 would call tx.close_window(); just assert the key is still claimed.
        assert!(on_key(&mut state, &escape(), &mut tx));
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
                tags: Vec::new(),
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
                tags: Vec::new(),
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

        // Ctrl+1..9 quick-copy row N (USER_GUIDE:104, full 9-row contract); filter stays on
        // Alt+1..7. The copy callback is deferred to a later frame, so with a bare Tx we assert
        // the chord is claimed and the filter unchanged; the out-of-range branch is observable
        // via last_action.
        let filter_before = state.active_filter;
        for digit in ['1', '2', '3', '4', '5', '6', '7', '8', '9'] {
            assert!(on_key(&mut state, &command_key(digit, false), &mut tx));
            assert_eq!(
                state.active_filter, filter_before,
                "Ctrl+{digit} must not change filter"
            );
        }
        // Rows 3..9 are absent in this fixture, so the extended digits must report the gap
        // instead of being silently unclaimed (the row 1..2 branch schedules a copy callback).
        for digit in ['3', '4', '5', '6', '7', '8', '9'] {
            assert!(on_key(&mut state, &command_key(digit, false), &mut tx));
            let expected = format!("no row {}", digit.to_digit(10).unwrap());
            assert_eq!(
                state.last_action.as_deref(),
                Some(expected.as_str()),
                "Ctrl+{digit} out-of-range report"
            );
        }
        // Ctrl+Shift+1 is a different chord and must not be claimed.
        assert!(!on_key(&mut state, &command_key('1', true), &mut tx));

        // Alt+1..7 switch all seven toolbar groups (USER_GUIDE:92,110). Rune delivers Alt+digit
        // as Key::Text with only mods.alt set (rune-edit keys.rs:24, keys_tests.rs:167).
        let alt_key = |digit: &str| KeyEvent {
            key: Key::Text(digit.into()),
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        for (digit, expected) in [
            ("1", HistoryFilterKind::All),
            ("2", HistoryFilterKind::Text),
            ("3", HistoryFilterKind::Links),
            ("4", HistoryFilterKind::Images),
            ("5", HistoryFilterKind::Files),
            ("6", HistoryFilterKind::Favorite),
            ("7", HistoryFilterKind::Recycle),
        ] {
            assert!(on_key(&mut state, &alt_key(digit), &mut tx));
            assert_eq!(state.active_filter, expected, "Alt+{digit}");
        }
        // A Cmd/Ctrl-modified digit is the Command chord path, not the Alt path; a bare digit
        // and Alt+8 (no eighth group) stay unclaimed.
        assert!(!on_key(&mut state, &alt_key("8"), &mut tx));
        assert!(!on_key(
            &mut state,
            &KeyEvent {
                key: Key::Text("1".into()),
                mods: rune::Mods::default(),
            },
            &mut tx
        ));

        // Alt+← / Alt+→ step through the same seven-filter order with wrap-around
        // (USER_GUIDE:91), reusing set_filter. The last Alt+7 left us on Recycle; ← goes to
        // Favorite, → returns to Recycle, and ← from All wraps to Recycle.
        let alt_arrow = |key: Key| KeyEvent {
            key,
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        assert!(on_key(&mut state, &alt_arrow(Key::Left), &mut tx));
        assert_eq!(state.active_filter, HistoryFilterKind::Favorite, "Alt+Left");
        assert!(on_key(&mut state, &alt_arrow(Key::Right), &mut tx));
        assert_eq!(state.active_filter, HistoryFilterKind::Recycle, "Alt+Right");
        state.set_filter(HistoryFilterKind::All);
        assert!(on_key(&mut state, &alt_arrow(Key::Left), &mut tx));
        assert_eq!(
            state.active_filter,
            HistoryFilterKind::Recycle,
            "Alt+Left wraps at All"
        );
        // A bare Right stays unclaimed (Rune's own handlers own it); it must not change filter.
        state.set_filter(HistoryFilterKind::All);
        assert!(!on_key(&mut state, &KeyEvent::from(Key::Right), &mut tx));
        assert_eq!(state.active_filter, HistoryFilterKind::All, "bare Right");

        // Unknown chords remain unclaimed so Rune's own handlers can use them.
        assert!(!on_key(&mut state, &command_key('z', false), &mut tx));
    }

    #[test]
    fn on_key_ctrl_f_routes_to_detail_find_only_while_open() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        let mut tx = rune::Tx::default();

        // A closed panel leaves Ctrl+F to Rune's own handlers.
        assert!(!on_key(&mut state, &command_key('f', false), &mut tx));

        // With the overlay open, the chord is claimed before Escape's peel layer, so detail stays
        // open. `Tx::focus_when_shown` schedules focus of the find input on the next commit.
        state.detail_open = true;
        assert!(on_key(&mut state, &command_key('f', false), &mut tx));
        assert!(
            state.detail_open,
            "Ctrl+F must not close the detail overlay"
        );
        // `Key::Command` carries a lowercase letter by contract (rune-edit/keys.rs:290-299);
        // `is_command` lowercases only its query argument, and `mods.shift` does not affect the
        // match. A shifted lowercase F still routes to the find input.
        assert!(
            on_key(&mut state, &command_key('f', true), &mut tx),
            "mods.shift does not affect is_command matching"
        );
    }

    #[test]
    fn on_key_space_and_ctrl_e_open_detail() {
        let scratch = test_support::scratch("on-key-open-detail");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        assert!(!state.rows.is_empty(), "capture produced a row");
        state.select(0);
        // select() already opens the overlay; close it so the chord's effect is observable.
        state.close_detail();
        assert!(!state.detail_open, "detail closed before chord");
        let mut tx = rune::Tx::default();

        let space = KeyEvent {
            key: Key::Text(" ".into()),
            mods: rune::Mods::default(),
        };
        assert!(on_key(&mut state, &space, &mut tx));
        assert!(state.detail_open, "Space opens the detail panel");
        assert!(state.detail.is_some(), "Space reloads the selected detail");

        state.close_detail();
        assert!(on_key(&mut state, &command_key('e', false), &mut tx));
        assert!(state.detail_open, "Ctrl+E opens the detail panel");

        // A modified Space belongs to Rune's window-menu / other chords.
        state.close_detail();
        let alt_space = KeyEvent {
            key: Key::Text(" ".into()),
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        assert!(
            !on_key(&mut state, &alt_space, &mut tx),
            "Alt+Space unclaimed"
        );
        assert!(!state.detail_open);

        // With no selection the chord falls through instead of opening an empty panel.
        state.close_detail();
        state.selected = None;
        assert!(!on_key(&mut state, &space, &mut tx));
        assert!(!state.detail_open);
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

    /// F27 (USER_GUIDE:121): with the direct-delete switch on in the writable preview store,
    /// Delete hard-deletes (skips the recycle bin) for both the single-row and the batch path.
    /// With the switch off, or in the released read-only view, the original soft-delete applies.
    #[test]
    fn direct_delete_switch_routes_delete_to_permanent_removal() {
        let scratch = test_support::scratch("direct-delete");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        let mut tx = rune::Tx::default();

        // Default: switch off, single-row Delete soft-deletes into the recycle bin.
        assert!(!state.direct_delete(), "default is recycle bin on");
        state.use_preview = true;
        state.capture_test().expect("capture row");
        state.select(0);
        assert!(on_key(&mut state, &KeyEvent::from(Key::Delete), &mut tx));
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("recycle bin")),
            "switch off still soft-deletes: {:?}",
            state.last_action
        );
        let stats = state.store.as_ref().expect("store").stats().expect("stats");
        assert_eq!(stats.deleted_items, 1, "row is in the recycle bin");
        state.empty_recycle_bin().expect("clean slate");

        // Switch on: single-row Delete hard-deletes.
        state.set_direct_delete(true);
        assert!(state.direct_delete());
        std::thread::sleep(std::time::Duration::from_millis(2)); // distinct capture hash
        state.capture_test().expect("capture second row");
        state.select(0);
        assert!(on_key(&mut state, &KeyEvent::from(Key::Delete), &mut tx));
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("permanently deleted")),
            "switch on hard-deletes: {:?}",
            state.last_action
        );
        let stats = state.store.as_ref().expect("store").stats().expect("stats");
        assert_eq!(stats.total_items, 0, "row is gone, not recycled");

        // Batch path: switch on hard-deletes both checked ids.
        let store = state.store.as_ref().expect("store");
        let a = store.capture("batch-a", "test", false).expect("a").id;
        let b = store.capture("batch-b", "test", false).expect("b").id;
        state.refresh();
        state.toggle_selected_id(&a);
        state.toggle_selected_id(&b);
        assert!(on_key(&mut state, &KeyEvent::from(Key::Delete), &mut tx));
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("permanent delete: 2 ok")),
            "batch hard-delete reported: {:?}",
            state.last_action
        );
        let stats = state.store.as_ref().expect("store").stats().expect("stats");
        assert_eq!(stats.total_items, 0, "both rows hard-deleted");
        assert_eq!(stats.deleted_items, 0, "none landed in recycle bin");

        // Read-only view: the switch alone never grants write permission — the hard-delete path
        // still refuses through the ADR-06 `ensure_writable` gate.
        state.use_preview = false;
        state.set_direct_delete(true);
        let error = state
            .delete_permanently_selected()
            .expect_err("switch does not bypass the writable gate");
        assert!(
            error.contains("preview database"),
            "ADR-06 gate holds: {error}"
        );
        let stats = state.store.as_ref().expect("store").stats().expect("stats");
        assert_eq!(
            stats.total_items, 0,
            "no row written or deleted in read-only view"
        );
    }

    /// F27: the switch round-trips through the settings store under its independent key.
    #[test]
    fn direct_delete_persists_and_hydrates() {
        let scratch = test_support::scratch("direct-delete-persist");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.direct_delete());
        state.set_direct_delete(true);

        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_direct_delete();
        assert!(reloaded.direct_delete(), "switch survives a restart");
        assert_eq!(
            reloaded
                .settings
                .values
                .get(DIRECT_DELETE_KEY, &serde_json::json!(false)),
            serde_json::json!(true)
        );
    }

    #[test]
    fn multi_selection_uses_stable_ids_and_select_all() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = vec![
            HistoryRow {
                id: "row-a".into(),
                kind: "text".into(),
                title: "A".into(),
                preview: "a".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 1,
                tags: Vec::new(),
            },
            HistoryRow {
                id: "row-b".into(),
                kind: "text".into(),
                title: "B".into(),
                preview: "b".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 2,
                last_used_at_ms: 2,
                size_bytes: 1,
                tags: Vec::new(),
            },
        ];
        assert!(state.selected_ids().is_empty());
        state.toggle_selected_id("row-a");
        assert!(state.is_selected_id("row-a"));
        state.toggle_selected_id("row-b");
        assert_eq!(state.selected_ids().len(), 2);
        // Toggle again removes; no duplicate ids.
        state.toggle_selected_id("row-a");
        assert!(!state.is_selected_id("row-a"));
        assert_eq!(state.selected_ids().len(), 1);
        // Ctrl+A checks every loaded row, irrespective of order.
        state.select_all_ids();
        assert_eq!(state.selected_ids().len(), 2);
        assert!(state.is_selected_id("row-a") && state.is_selected_id("row-b"));
        state.clear_selected_ids();
        assert!(state.selected_ids().is_empty());
    }

    #[test]
    fn batch_delete_walks_the_checked_ids_and_clears_them() {
        let scratch = test_support::scratch("batch-delete");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        // Seed two distinct rows directly through the store: `capture_test` stamps text with
        // milliseconds and two rapid calls can hash-collide into a single row.
        let store = state.store.as_ref().expect("preview store");
        let a = store
            .capture("batch-a", "test", false)
            .expect("capture a")
            .id;
        let b = store
            .capture("batch-b", "test", false)
            .expect("capture b")
            .id;
        state.refresh();
        let ids: Vec<String> = state.rows.iter().map(|row| row.id.clone()).collect();
        assert!(
            ids.contains(&a) && ids.contains(&b),
            "seeded rows are listed"
        );
        state.toggle_selected_id(&a);
        state.toggle_selected_id(&b);

        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("delete: 2 ok, 0 failed")),
            "batch reported: {:?}",
            state.last_action
        );
        assert!(
            state.selected_ids().is_empty(),
            "selection cleared after batch"
        );
        // The deleted rows are gone from the live list (now in the recycle bin).
        assert!(!state.rows.iter().any(|row| row.id == a));
        assert!(!state.rows.iter().any(|row| row.id == b));
    }

    #[test]
    fn batch_delete_empty_selection_is_a_noop() {
        let scratch = test_support::scratch("batch-empty");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("no rows selected")),
            "empty batch: {:?}",
            state.last_action
        );
    }

    /// The selection cascade must leave neither `selected` nor `selected_ids` populated after a
    /// failed query or a single-row delete. Both branches used to forget one field: the query
    /// failure left `selected` set, and `delete_selected` left `selected_ids` populated.
    #[test]
    fn failed_query_and_delete_clear_both_selection_fields() {
        let scratch = test_support::scratch("cascade-clear");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Seed a real row through the preview store, then select it and check a second id so both
        // selection fields are non-empty before the delete.
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        assert!(!state.rows.is_empty(), "capture produced a row");
        state.select(0);
        state.toggle_selected_id("extra-checked-id");
        assert!(state.selected.is_some());
        assert!(!state.selected_ids.is_empty());

        // Single-row delete goes through the cascade and clears both fields.
        state
            .delete_selected()
            .expect("soft-delete the selected row");
        assert!(state.selected.is_none(), "delete clears the index");
        assert!(
            state.selected_ids.is_empty(),
            "delete clears the batch id set"
        );

        // Now force the query-failure branch: a zero-byte file is a valid read-only SQLite
        // database, so `open_file` succeeds but `list_filtered` fails with "no such table".
        // Repopulate both fields, point the released-DB path at that file, and switch back.
        state.selected = Some(0);
        state.toggle_selected_id("extra-checked-id");
        state.use_preview = false;
        let broken = test_support::scratch("cascade-clear-broken-db").join("clipboard.sqlite3");
        std::fs::create_dir_all(broken.parent().expect("file has a parent"))
            .expect("create broken-db directory");
        std::fs::write(&broken, b"").expect("create empty sqlite file");
        state.database_path = broken;
        state.refresh();
        assert!(state.history_error.is_some(), "query failure is reported");
        assert!(state.selected.is_none(), "query failure clears the index");
        assert!(
            state.selected_ids.is_empty(),
            "query failure clears the batch id set"
        );
    }

    #[test]
    fn batch_delete_counts_mixed_success_and_failure() {
        let scratch = test_support::scratch("batch-mixed");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.capture_test().expect("one real row");
        let real_id = state.rows[0].id.clone();
        // One real id plus one nonexistent id: the batch attempts both and sums 1 ok / 1 failed.
        state.toggle_selected_id(&real_id);
        state.toggle_selected_id("definitely-missing-id");
        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("delete: 1 ok, 1 failed")),
            "mixed batch: {:?}",
            state.last_action
        );
        assert!(state.selected_ids().is_empty());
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
                tags: Vec::new(),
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
                tags: Vec::new(),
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
    ///
    /// Shared by the default-token and token-override variants below: both build the same 10k
    /// fixture, warm the layout caches, and time one steady-state frame against the same 16 ms
    /// budget. `number_overrides` is installed into `state.settings.theme_pack.numbers` — the
    /// same path `view::number_tokens` reads at render time — before any frame runs.
    fn assert_10k_frame_budget_with_numbers(number_overrides: BTreeMap<String, f32>) {
        use std::time::Instant;

        use rune::{Env, Runtime};

        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.settings.theme_pack.numbers = number_overrides;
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
                tags: Vec::new(),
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

    #[test]
    fn ten_thousand_rows_stay_within_a_frame_budget() {
        assert_10k_frame_budget_with_numbers(BTreeMap::new());
    }

    /// F50 closure: the same 10k budget must still hold when the theme pack overrides density and
    /// card font sizes — the exact tokens that drive row height (`60 * density`) and card text.
    /// Without this variant the pure-function UT in `tokens.rs` never proves the overridden path
    /// stays inside the frame budget.
    #[test]
    fn ten_thousand_rows_stay_within_a_frame_budget_with_number_overrides() {
        let mut overrides = BTreeMap::new();
        overrides.insert("density".to_owned(), 2.0_f32);
        overrides.insert("font-size-cardTitle".to_owned(), 20.0_f32);
        assert_10k_frame_budget_with_numbers(overrides);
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

    /// F51: entering the preview view fills the statistics snapshot with real whole-database
    /// counts and the preview DB file's byte length, both taken off the render path in `refresh()`.
    /// The released read-only view must never publish a preview-store count as its own.
    #[test]
    fn refresh_store_stats_fills_snapshot_and_preview_db_size() {
        let scratch = test_support::scratch("store-stats-snapshot");
        let data_root = scratch.join("data-root");
        let paths = Paths::resolve(None, Some(data_root.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        // Default read-only view: no snapshot yet, even though the preview store has rows.
        assert!(state.stats_snapshot.is_none());
        // F51: the byte probe is a pure metadata read in either view, and State::new already
        // opened the preview store (creating its database file), so the size is available.
        assert!(state.db_file_size_bytes.is_some());

        // Seed the preview store while still in the released view.
        let store = WriteStore::open(paths.data_root()).expect("open preview store");
        let first = store
            .capture("alpha", "test", false)
            .expect("capture alpha");
        let beta = store.capture("beta", "test", true).expect("capture beta");
        store.soft_delete(&beta.id).expect("soft delete beta");
        store.set_favorite(&first.id, true).expect("favorite alpha");

        // Switching to preview drives refresh() -> refresh_store_stats().
        state.toggle_preview().expect("switch to preview database");
        let snapshot = state.stats_snapshot.expect("snapshot filled in preview");
        assert_eq!(
            snapshot.total_items, 2,
            "whole-database count, not page size"
        );
        assert_eq!(snapshot.deleted_items, 1, "soft-deleted row counted");
        assert_eq!(snapshot.favorite_items, 1, "favorite row counted");
        let db_len = std::fs::metadata(&state.preview_database_path)
            .expect("preview db exists")
            .len();
        assert_eq!(
            state.db_file_size_bytes,
            Some(db_len),
            "byte length of the preview database file"
        );
        assert!(db_len > 0, "a real SQLite file has a non-zero header");

        // A later refresh keeps the snapshot consistent after a further write.
        store
            .capture("gamma", "test", false)
            .expect("capture gamma");
        state.refresh();
        assert_eq!(
            state.stats_snapshot.expect("snapshot").total_items,
            3,
            "snapshot reflects the new whole-database count"
        );
    }

    /// F51: the released (read-only) view never overwrites the preview statistics snapshot with
    /// its own counts. The file byte length is a pure metadata read, so the released view may show
    /// the file it is actually listing, while a missing file degrades the probe to `None` instead
    /// of inventing a size. Both keep the "not measured / unavailable" honesty of the card.
    #[test]
    fn refresh_store_stats_keeps_preview_snapshot_limited_to_preview() {
        let scratch = test_support::scratch("store-stats-released-view");
        let data_root = scratch.join("data-root");
        let paths = Paths::resolve(None, Some(data_root.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        let store = WriteStore::open(paths.data_root()).expect("open preview store");
        store
            .capture("alpha", "test", false)
            .expect("capture alpha");

        // Prime the snapshot in preview mode.
        state.toggle_preview().expect("switch to preview database");
        let preview_snapshot = state.stats_snapshot.expect("preview snapshot");
        assert_eq!(preview_snapshot.total_items, 1);

        // Switching back to the released read-only view must not overwrite the preview snapshot.
        state
            .toggle_preview()
            .expect("switch back to released database");
        assert!(!state.use_preview);
        assert_eq!(state.stats_snapshot, Some(preview_snapshot));
        // The byte probe is a pure metadata read: in the released view it reflects that file.
        let released_file = scratch.join("released.sqlite3");
        std::fs::write(&released_file, b"not a real database").expect("write released stub");
        state.database_path = released_file.clone();
        state.refresh_store_stats();
        assert_eq!(
            state.db_file_size_bytes,
            Some(std::fs::metadata(&released_file).unwrap().len())
        );

        // A missing file degrades the size probe to None, not a fabricated number, in either view.
        let missing = scratch.join("missing.sqlite3");
        state.database_path = missing.clone();
        state.refresh_store_stats();
        assert_eq!(
            state.db_file_size_bytes, None,
            "missing file -> unavailable"
        );
        state.use_preview = true;
        state.preview_database_path = missing.clone();
        state.refresh_store_stats();
        assert_eq!(
            state.db_file_size_bytes, None,
            "missing preview file -> unavailable"
        );
    }

    /// ADR-06 gate: the destructive cleanup refuses to run while the released (read-only)
    /// database is selected. No row can be deleted because `ensure_writable` rejects first.
    #[test]
    fn apply_retention_refuses_the_read_only_released_database() {
        let scratch = test_support::scratch("retention-read-only");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.use_preview, "default view is the released database");
        let error = state.apply_retention().expect_err("must refuse to write");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_none_or(|text| text.contains("error:")),
            "the error is reported through last_action"
        );
    }

    /// Manual wiring: the stored Storage Limits values are passed to `enforce_retention` and the
    /// actual deleted count is reported. `max-item-count` is tightened below the two captures so
    /// the age pass (30-day default) cannot be the cause of deletion.
    #[test]
    fn apply_retention_deletes_preview_rows_and_reports_count() {
        let scratch = test_support::scratch("retention-preview");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.capture_test().expect("capture first row");
        state.capture_test().expect("capture second row");
        state
            .settings
            .values
            .set("storage.max-item-count", serde_json::json!(1));
        assert_eq!(state.rows.len(), 2, "two rows before cleanup");

        let removed = state.apply_retention().expect("retention applied");
        assert_eq!(removed, 1, "one row over the cap is hard-deleted");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("1 permanently deleted")),
            "the count is reported through last_action"
        );
        assert_eq!(state.rows.len(), 1, "the list refreshes after deletion");
    }

    /// F08: a successful preview capture automatically applies retention using the same stored
    /// SettingsStore values as the manual button, keeps the capture status in `last_action`, and
    /// does not run when the released (read-only) database is the active view.
    #[test]
    fn capture_auto_applies_retention_in_preview_only() {
        let scratch = test_support::scratch("capture-auto-retention");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        // Keep the cap above the default 10_000 so the first captures are not evicted. Tighten
        // to 1 only after seeding a row, then capture again to trigger the auto pass.
        state.use_preview = true;
        state.capture_test().expect("seed row");
        std::thread::sleep(std::time::Duration::from_millis(2)); // distinct now_ms() text/hash
        state.capture_test().expect("second row");
        state
            .settings
            .values
            .set("storage.max-item-count", serde_json::json!(1));
        assert_eq!(
            state.rows.len(),
            2,
            "two rows before the triggering capture"
        );

        state
            .capture_test()
            .expect("capture that triggers auto retention");
        assert_eq!(
            state.rows.len(),
            1,
            "auto retention hard-deleted the excess"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("captured") && text.contains("retention:")),
            "capture status is preserved and retention reported: {:?}",
            state.last_action
        );

        // Read-only view: auto retention must not even attempt to write.
        state.use_preview = false;
        let before = state.last_action.clone();
        // toggle_preview-style capture is gated by ensure_writable, so call the auto helper
        // directly to prove the use_preview guard short-circuits.
        state.auto_retention_after_capture();
        assert_eq!(
            state.last_action, before,
            "no write/status change in read-only view"
        );
    }

    /// F44 preview gate: an ignored source sets `last_action` and writes nothing; an allowed
    /// source goes through the same write path as `capture_test`. No OS interception is implied.
    #[test]
    fn run_capture_with_source_gates_ignored_and_allows_normal() {
        let scratch = test_support::scratch("ignored-capture");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        // `State::new` loaded the released database into `rows` while still in read-only
        // view. Re-read against the freshly created (empty) preview store so the list below
        // reflects only the preview database this test writes to, not the user's real history.
        state.refresh();
        assert!(
            state.rows.is_empty(),
            "preview store starts empty: {:?}",
            state.rows
        );
        assert!(
            state.ignored_apps().iter().any(|app| app == "1Password"),
            "seeded from the release's password-manager defaults"
        );

        // A password manager is ignored: no row written, explicit status.
        state
            .run_capture_with_source("1Password")
            .expect("ignored source is not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: 1Password")
        );
        assert!(state.rows.is_empty(), "ignored capture performs no write");

        // A normal source is allowed and writes through the same path as capture_test.
        state
            .run_capture_with_source("Notepad")
            .expect("allowed source writes");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured")),
            "allowed capture reports an id: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "allowed source wrote one row");
        // Path normalization: a full path with extension is also ignored.
        state
            .run_capture_with_source(r"C:\Tools\KeePass.exe")
            .expect("ignored by normalized path");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: C:\\Tools\\KeePass.exe")
        );
        assert_eq!(state.rows.len(), 1, "second ignored capture wrote nothing");
    }

    /// F52: a healthy preview database is reported as ok. The check opens only the preview path
    /// read-only, so it works even while the released (read-only) database is the active view.
    #[test]
    fn run_integrity_check_reports_ok_on_a_healthy_preview_database() {
        let scratch = test_support::scratch("integrity-check");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.use_preview, "default view is the released database");

        // The preview store is created on State::new; one capture proves the file is a valid DB.
        state.use_preview = true;
        state.capture_test().expect("capture into preview");
        state.use_preview = false;

        let text = state.run_integrity_check().expect("integrity check ok");
        assert!(
            text.contains("database integrity ok"),
            "ok reported: {text}"
        );
        assert!(
            text.contains("preview database only"),
            "scope is explicit even when the released DB is active: {text}"
        );
        assert_eq!(
            state.last_action.as_deref(),
            Some(text.as_str()),
            "the result is surfaced through last_action"
        );
    }

    /// F27: the single-row hard delete refreshes the list, clears the selection cascade, reports
    /// through `last_action`, and is gated by ADR-06 — the released read-only DB is refused.
    #[test]
    fn delete_permanently_selected_hard_deletes_and_respects_the_writable_gate() {
        let scratch = test_support::scratch("perm-selected");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view: the gate must refuse before any row can be touched.
        let error = state
            .delete_permanently_selected()
            .expect_err("must refuse in read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );

        // Preview view: seed one row and hard-delete it through the State method.
        state.use_preview = true;
        state.capture_test().expect("capture into preview");
        assert_eq!(state.rows.len(), 1);
        state.select(0);
        state.delete_permanently_selected().expect("hard delete");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("permanently deleted")),
            "reported: {:?}",
            state.last_action
        );
        assert!(state.selected.is_none(), "selection cascade cleared");
        assert_eq!(state.rows.len(), 0, "list refreshed after hard delete");
        let stats = state
            .store
            .as_ref()
            .expect("preview store")
            .stats()
            .expect("stats");
        assert_eq!(stats.total_items, 0, "row is gone, not soft-deleted");
    }

    /// F27: emptying the recycle bin returns the count of removed rows, keeps live rows, reports
    /// and refreshes, and is gated by ADR-06 like every other destructive action.
    #[test]
    fn empty_recycle_bin_removes_only_deleted_rows_and_respects_the_writable_gate() {
        let scratch = test_support::scratch("empty-bin-state");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view: refuse before touching the store.
        let error = state
            .empty_recycle_bin()
            .expect_err("must refuse in read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );

        state.use_preview = true;
        let store = state.store.as_ref().expect("preview store");
        let live = store.capture("keep", "test", false).expect("live row").id;
        let trash = store.capture("trash", "test", false).expect("trash row").id;
        store.soft_delete(&trash).expect("soft delete trash");

        let removed = state.empty_recycle_bin().expect("empty bin");
        assert_eq!(removed, 1);
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("emptied recycle bin: 1")),
            "reported: {:?}",
            state.last_action
        );
        assert_eq!(
            state.rows.len(),
            1,
            "only the live row survives the refresh"
        );
        assert_eq!(state.rows[0].id, live);
        let stats = state
            .store
            .as_ref()
            .expect("preview store")
            .stats()
            .expect("stats");
        assert_eq!(stats.total_items, 1);
        assert_eq!(stats.deleted_items, 0);
    }

    /// F28: the ADR-06 gate refuses "save as new" while the released (read-only) database is
    /// selected. No row can be written because `ensure_writable` rejects before any selection
    /// logic or store call.
    #[test]
    fn save_detail_as_new_refuses_the_read_only_released_database() {
        let scratch = test_support::scratch("save-as-new-read-only");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.use_preview, "default view is the released database");

        let error = state
            .save_detail_as_new()
            .expect_err("must refuse to write in read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("error:")),
            "the error is reported through last_action: {:?}",
            state.last_action
        );
    }

    /// F28: in the preview store "save as new" creates a second live row with the source title
    /// and text (bypassing capture dedup), refreshes the list, reports through `last_action` and
    /// closes the overlay detail panel.
    #[test]
    fn save_detail_as_new_creates_a_second_row_in_preview() {
        let scratch = test_support::scratch("save-as-new-preview");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture the source row into preview");
        assert_eq!(state.rows.len(), 1);
        let source_id = state.rows[0].id.clone();
        state.select(0);
        assert!(state.detail.is_some(), "detail loaded for the source row");
        assert!(state.detail_open, "selection opens the overlay detail");
        let source = state.detail.as_ref().expect("source detail");
        let source_title = source.title.clone();
        let source_text = source.text.clone();

        state
            .save_detail_as_new()
            .expect("save source detail as a new row");

        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("saved detail as new")),
            "reported: {:?}",
            state.last_action
        );
        assert!(!state.detail_open, "overlay detail panel is closed");
        assert_eq!(state.rows.len(), 2, "a second live row was created");
        let new_id = state
            .rows
            .iter()
            .find(|row| row.id != source_id)
            .map(|row| row.id.clone())
            .expect("new row has a distinct id");
        assert_ne!(new_id, source_id, "save-as-new bypasses dedup");
        let detail = state
            .store
            .as_ref()
            .expect("preview store")
            .stats()
            .expect("stats");
        assert_eq!(detail.total_items, 2);
        // The new row carries the source title and text verbatim.
        state.select_by_id(&new_id);
        let new_detail = state.detail.as_ref().expect("new row detail");
        assert_eq!(new_detail.title, source_title);
        assert_eq!(new_detail.text, source_text);
    }

    /// F05: the arbitrary rule form routes through the existing CRUD + persist funnel. The domain
    /// path appends a domain rule, the keyword path a keyword rule; both clear the drafts on a
    /// successful save so the next "Add rule" starts empty, and a blank save is a no-op.
    #[test]
    fn source_rule_edit_save_routes_through_crud_and_persists() {
        let scratch = test_support::scratch("source-rule-edit-save");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(state.source_rules().is_empty());

        // Domain path (default flag).
        state.begin_source_rule_edit(false);
        assert!(!state.source_rule_keyword);
        state.source_pattern_draft.editor = TextEdit::new(" docs.example.com ");
        state.source_replacement_draft.editor = TextEdit::new(" Docs ");
        assert!(state.save_source_rule_edit(), "domain save succeeds");
        assert_eq!(state.source_rules().len(), 1);
        assert_eq!(state.source_rules()[0].match_pattern, "docs.example.com");
        assert_eq!(state.source_rules()[0].replacement, "Docs");
        assert_eq!(state.source_rules()[0].kind, SourceRuleKind::Domain);
        assert!(state.source_pattern_draft.active_id().is_none());
        assert!(state.source_replacement_draft.active_id().is_none());

        // Persistence really reached disk: a fresh state over the same root reloads the rule.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_source_rules();
        assert_eq!(reloaded.source_rules().len(), 1);
        assert_eq!(reloaded.source_rules()[0].replacement, "Docs");
        assert!(
            reloaded
                .settings
                .values
                .values
                .contains_key(SOURCE_RULES_KEY)
        );

        // Keyword path via the toggle.
        state.begin_source_rule_edit(false);
        state.toggle_source_rule_kind();
        assert!(state.source_rule_keyword);
        state.source_pattern_draft.editor = TextEdit::new("pull request");
        state.source_replacement_draft.editor = TextEdit::new("GH PRs");
        assert!(state.save_source_rule_edit(), "keyword save succeeds");
        assert_eq!(state.source_rules().len(), 2);
        assert_eq!(state.source_rules()[1].kind, SourceRuleKind::Keyword);
        assert_eq!(state.source_rules()[1].replacement, "GH PRs");

        // Blank input is refused and leaves the drafts open for retry.
        state.begin_source_rule_edit(false);
        assert!(!state.save_source_rule_edit(), "blank drafts are refused");
        assert_eq!(state.source_rules().len(), 2, "no rule appended");
        assert!(
            state.source_pattern_draft.active_id().is_some(),
            "draft stays open after a refused save"
        );
    }

    /// F05: cancel clears both drafts without touching the rules; the two drafts are independent
    /// State-owned editors and never share text with detail/title/settings drafts.
    #[test]
    fn source_rule_edit_cancel_and_drafts_are_independent() {
        let mut state = State::placeholder_init();
        state.begin_source_rule_edit(false);
        state.source_pattern_draft.editor = TextEdit::new("pattern typed");
        state.source_replacement_draft.editor = TextEdit::new("replacement typed");
        state.detail_draft.begin("row", "body", false);
        state.title_draft.begin("row", "title", false);

        state.cancel_source_rule_edit();
        assert!(state.source_pattern_draft.active_id().is_none());
        assert_eq!(state.source_pattern_draft.editor.text, "");
        assert!(state.source_replacement_draft.active_id().is_none());
        assert_eq!(state.source_replacement_draft.editor.text, "");
        assert!(state.source_rules().is_empty(), "cancel never adds a rule");
        // Other drafts keep their own text and ids.
        assert_eq!(state.detail_draft.editor.text, "body");
        assert_eq!(state.title_draft.editor.text, "title");

        // Typing one field does not bleed into the other.
        state.begin_source_rule_edit(true);
        state.source_pattern_draft.editor = TextEdit::new("only pattern");
        assert!(state.source_rule_keyword);
        assert_eq!(state.source_pattern_draft.editor.text, "only pattern");
        assert_eq!(state.source_replacement_draft.editor.text, "");
        state.source_replacement_draft.editor = TextEdit::new("only replacement");
        assert_eq!(state.source_pattern_draft.editor.text, "only pattern");
        assert_eq!(
            state.source_replacement_draft.editor.text,
            "only replacement"
        );

        // A save with drafts closed is a no-op (defensive: the UI hides the form when closed).
        state.cancel_source_rule_edit();
        assert!(!state.save_source_rule_edit());
        assert!(state.source_rules().is_empty());
    }

    /// F05: CRUD keeps insertion order, rejects blank input and out-of-range removal, and the
    /// resolver sees the very same ordered slice the view renders.
    #[test]
    fn source_rule_crud_respects_order_and_rejects_blank_input() {
        let mut state = State::placeholder_init();
        assert!(state.source_rules().is_empty());

        assert!(state.add_source_rule(" example.com ", " Example "));
        assert!(state.add_source_keyword_rule("pull request", "GH PRs"));
        assert!(!state.add_source_rule("  ", "blank pattern"));
        assert!(!state.add_source_rule("valid.com", "  "));
        assert_eq!(state.source_rules().len(), 2, "blank rules never persisted");
        assert_eq!(state.source_rules()[0].match_pattern, "example.com");
        assert_eq!(state.source_rules()[0].replacement, "Example");
        assert_eq!(state.source_rules()[0].kind, SourceRuleKind::Domain);
        assert_eq!(state.source_rules()[1].kind, SourceRuleKind::Keyword);

        // First hit wins over the later rule, matching the released resolver.
        assert_eq!(
            clipboard_core::source_map::resolve_source("docs.example.com", state.source_rules()),
            "Example"
        );

        assert!(
            !state.remove_source_rule(9),
            "out-of-range index is a no-op"
        );
        assert_eq!(state.source_rules().len(), 2);
        assert!(state.remove_source_rule(0));
        assert_eq!(state.source_rules().len(), 1);
        assert_eq!(state.source_rules()[0].replacement, "GH PRs");
        assert!(state.remove_source_rule(0));
        assert!(state.source_rules().is_empty());
    }

    /// F05: rules survive a persist/reload round-trip through the settings store, including the
    /// `kind` discriminator and insertion order. Uses a scratch data root so no real profile is
    /// touched; the key is deliberately separate from the read-only `capture.sourceMapping` field.
    #[test]
    fn source_rules_persist_and_reload_in_order() {
        let scratch = test_support::scratch("source-rules");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        assert!(state.add_source_rule("example.com", "Example"));
        assert!(state.add_source_keyword_rule("pull request", "GH PRs"));
        state.persist_source_rules().expect("persist rules");

        // A fresh state over the same data root loads the same rules from disk.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_source_rules();
        assert_eq!(reloaded.source_rules().len(), 2);
        assert_eq!(reloaded.source_rules()[0].match_pattern, "example.com");
        assert_eq!(reloaded.source_rules()[0].kind, SourceRuleKind::Domain);
        assert_eq!(reloaded.source_rules()[1].match_pattern, "pull request");
        assert_eq!(reloaded.source_rules()[1].kind, SourceRuleKind::Keyword);
        assert_eq!(
            clipboard_core::source_map::resolve_source(
                "Fix a PULL REQUEST",
                reloaded.source_rules()
            ),
            "GH PRs"
        );
    }

    /// F05: a malformed or hand-edited persisted value never breaks startup; bad entries are
    /// skipped and valid ones are kept in order.
    #[test]
    fn malformed_persisted_source_rules_are_skipped() {
        let mut state = State::placeholder_init();
        state.settings.values.set(
            SOURCE_RULES_KEY,
            serde_json::json!([
                { "matchPattern": "example.com", "replacement": "Example", "kind": "domain" },
                { "matchPattern": "broken", "replacement": "Missing kind" },
                { "matchPattern": "x", "replacement": "y", "kind": "unknown-kind" },
                { "matchPattern": "  ", "replacement": "Blank", "kind": "domain" },
                "not-an-object"
            ]),
        );
        state.load_source_rules();
        assert_eq!(state.source_rules().len(), 1);
        assert_eq!(state.source_rules()[0].replacement, "Example");
    }

    /// F23: global tag rename/delete wrappers enforce the ADR-06 writable gate, rename drafts
    /// are independent of other editors, and both report the affected row count.
    #[test]
    fn global_tag_crud_wrappers_gate_and_count() {
        let scratch = test_support::scratch("tag-crud-state");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view: no editor can even be opened for a rename.
        assert!(
            state.begin_tag_rename("work").is_err(),
            "ADR-06 gate refuses before the draft opens"
        );
        assert!(state.tag_draft.active_id().is_none());

        state.use_preview = true;
        let store = state.store.as_ref().expect("preview store");
        let a = store.capture("alpha", "test", false).expect("a").id;
        let b = store.capture("beta", "test", false).expect("b").id;
        store.add_tag(&a, "work").expect("tag a");
        store.add_tag(&b, "work").expect("tag b");

        state.begin_tag_rename("work").expect("open draft");
        assert_eq!(state.tag_draft.active_id(), Some("work"));
        assert_eq!(state.tag_draft.editor.text, "work");
        state.tag_draft.editor = TextEdit::new("job");
        assert_eq!(state.save_tag_rename().expect("rename"), 2);
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("renamed tag work → job: 2")),
            "reported: {:?}",
            state.last_action
        );
        assert!(state.tag_draft.active_id().is_none(), "draft cleared");
        assert_eq!(
            state
                .store
                .as_ref()
                .expect("store")
                .all_tags()
                .expect("tags"),
            vec!["job"]
        );

        assert_eq!(state.delete_tag_global("job").expect("delete"), 2);
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("deleted tag job: 2")),
            "reported: {:?}",
            state.last_action
        );
        assert!(
            state
                .store
                .as_ref()
                .expect("store")
                .all_tags()
                .expect("tags")
                .is_empty()
        );
    }
}
