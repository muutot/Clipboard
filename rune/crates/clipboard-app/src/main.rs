//! Rune preview build of Clipboard Desktop (milestones M0–M5 are cumulative).
//!
//! The released app's SQLite database is opened read-only (`clipboard_core::history`) for the
//! main list, search, detail and keyboard path. On top of that M0 shell sit the layers added by
//! later milestones: M2 capture/mutation against a preview-owned writable store, M3 settings and
//! theme-pack editing, M4 tray/global shortcut plus secondary windows, and M5 rich-content detail
//! previews. History reads never write to the released app's data.

#![forbid(unsafe_code)]

mod api;
mod app;
mod cli;
mod palette;
mod rich;
mod secondary;
mod strings;
#[cfg(test)]
mod test_support;
mod tokens;
mod view;

use chrono::{Local, Offset};
use clipboard_core::PreviewConfig;
use clipboard_core::history::{HistoryDetail, HistoryRow};
use clipboard_core::history_write::{StoreStats, WriteStore};
use clipboard_core::ocr::OcrResult;
use clipboard_core::settings::SettingsStore;
use clipboard_core::settings_inventory::SettingsInventory;
use clipboard_core::settings_registry::{STATISTICS_TAB_MEMORY, nav_groups};
use clipboard_core::settings_search::SearchIndex;
use clipboard_core::source_map::SourceRule;
use clipboard_core::update::Manifest;
use tokens::ThemePack;

pub(crate) use app::setup::run_export;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune::{AppHandle, Image, ImageCache, TextEdit, Waker};

/// Reverse-DNS identifier for the preview build (ADR-06).
const APP_ID: &str = "com.clipboard.desktop.rune";

/// F79: window key of the float secondary window. Shared by `app::setup` (spec construction) and
/// `app::settings_state` (`on_placement` guard) so a placement sampled for another window can
/// never overwrite the float's persisted position. Mirrors the literal `"float"` used by
/// `build_secondary_windows` and by the tray shortcuts.
pub(crate) const FLOAT_WINDOW_KEY: &str = "float";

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
/// F11: name of the optional local UTC offset injected into date-phrase queries. A caller
/// (user/CI) can still supply it as `CLIPBOARD_RUNE_TZ_OFFSET_MINUTES` (minutes east of UTC,
/// e.g. 480 for Asia/Shanghai) to override auto-detection. When absent or malformed, the app
/// falls back to the machine's current local UTC offset via chrono's safe `Local` API.
///
/// The local offset is a *fixed* value sampled at query time: there is no DST table, matching
/// core's `parse_relative_date_at` semantics (`core/history.rs:518,521`, fixed-offset window).
/// chrono is a direct dependency (`clipboard-app/Cargo.toml:23`), so this stays pure Rust with no
/// `unsafe` despite the crate-level `#![forbid(unsafe_code)]` (line 9).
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
/// F44: settings-store key for the user-editable ignored-application list. Deliberately NOT the
/// inventory field `capture.ignored-applications` (`control: "custom"`, read-only in the released
/// settings UI): a dedicated key survives `SettingsInventory::validate_store` and keeps the user's
/// additions across launches while the 163-field inventory stays read-only about it. ADR-06 keeps
/// the write in the preview data root, never the released config.
pub(crate) const IGNORED_APPS_KEY: &str = "capture.ignoredApps";
/// F50: settings-store key for numeric theme tokens edited by the appearance font sliders.
/// Deliberately not an inventory field id: `SettingsInventory::validate_store` would treat it as
/// an unknown key (kept), but a dedicated key keeps the token map separate from the 163-field
/// settings schema and from the JSON theme editor's in-memory pack.
const NUMBER_TOKENS_KEY: &str = "theme.numberTokens";

/// Maps an appearance font-slider inventory id to the `NumberTokens::apply` key that the view's
/// `number_tokens` reads at render time. All six font sliders now have a `NumberTokens` slot,
/// including `font.search` (`font-size-search`); `font.family` is a select, not a number token.
/// Keys are the exact kebab-prefixed strings in `tokens.rs::NumberTokens::apply`.
fn number_token_key(field_id: &str) -> Option<&'static str> {
    match field_id {
        "font.base" => Some("font-size-base"),
        "font.search" => Some("font-size-search"),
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
        "font-size-search",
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

/// Strictly parses an injected offset: a trimmed integer means the caller explicitly overrode
/// auto-detection; anything else (`None`/blank/malformed) is `None` so the caller falls back to
/// the local offset. Pure over its input so UTs never touch the racy process environment.
fn parse_tz_offset_minutes_strict(raw: Option<String>) -> Option<i64> {
    raw.and_then(|value| value.trim().parse::<i64>().ok())
}

/// Resolves the effective local UTC offset (minutes east of UTC): a valid env value wins; when the
/// env is unset or malformed the `local_provider` supplies the machine's current offset. Pure over
/// its inputs, so UTs inject a stub provider instead of depending on the host timezone or env.
fn effective_tz_offset_from(raw: Option<String>, local_provider: impl FnOnce() -> i64) -> i64 {
    parse_tz_offset_minutes_strict(raw).unwrap_or_else(local_provider)
}

/// Production entry point used by `refresh()`: env override first, otherwise chrono's safe local
/// offset. `FixedOffset::local_minus_utc()` returns *seconds*, hence the `/ 60` to minutes; no
/// `unsafe`, no FFI, so it is compatible with `#![forbid(unsafe_code)]`.
fn effective_tz_offset_minutes() -> i64 {
    effective_tz_offset_from(std::env::var(TZ_OFFSET_ENV).ok(), || {
        i64::from(Local::now().offset().fix().local_minus_utc() / 60)
    })
}

/// F56 follow-up: env keys that a user or CI can set to declare a locale. Windows native apps
/// normally set none of these (the UI language comes from `GetUserDefaultUILanguage`, not from
/// `LANG`), so on a stock Chinese Windows this probe legitimately finds nothing; see the FFI
/// follow-up in the handoff report. Kept first so an explicit locale always wins over the default.
const LANGUAGE_ENV_KEYS: [&str; 3] = ["LC_ALL", "LC_MESSAGES", "LANG"];

/// F56 follow-up: resolves the effective interface language from the configured value.
///
/// - An explicit tag is resolved by primary subtag: any `zh`/`zh-*` variant → `"zh-CN"`,
///   `en`/`en-*` → `"en"`. The value is normalized (not passed through) so an unknown/invalid tag
///   from a hand-edited config falls back to English, matching the three-option inventory select
///   (`settings-inventory.json:394` = `system`/`zh-CN`/`en`).
/// - `system` resolves to `"zh-CN"` when an env locale or the injected `detected` hint is Chinese,
///   otherwise to `"en"`. Both `raw_env` and `detected` are parameters (not OS calls) so UTs are
///   pure and the crate's `#![forbid(unsafe_code)]` stays intact. Production passes the OS hint
///   from `clipboard_core::platform::ui_language_hint` and reads `LANG`/`LC_*` for CI overrides.
/// - Comparison is ASCII case-insensitive on the primary subtag, so `LANG=zh_CN.UTF-8`,
///   `LC_ALL=ZH-hans` and `LANG=EN_us` all resolve as expected. The first non-empty env key wins;
///   when none is set the OS hint decides, and when that is also absent the result is English.
fn effective_language_from(
    configured: &str,
    detected: Option<&str>,
    raw_env: Option<&str>,
) -> String {
    let primary = |tag: &str| {
        tag.split(['-', '_'])
            .next()
            .unwrap_or(tag)
            .to_ascii_lowercase()
    };
    let configured = configured.trim();
    if !configured.eq_ignore_ascii_case("system") {
        return if primary(configured) == "zh" {
            "zh-CN".to_owned()
        } else {
            // `en`, unknown and invalid values all fall back to English.
            "en".to_owned()
        };
    }
    if let Some(raw) = raw_env.filter(|raw| !raw.trim().is_empty()) {
        return if primary(raw) == "zh" {
            "zh-CN".to_owned()
        } else {
            "en".to_owned()
        };
    }
    if detected.is_some_and(|hint| primary(hint) == "zh") {
        "zh-CN".to_owned()
    } else {
        "en".to_owned()
    }
}

/// Production entry point: first declared env locale, then the OS UI-language hint from
/// `clipboard-core`'s safe wrapper (`GetUserDefaultUILanguage` on Windows), then English.
fn effective_language(configured: &str) -> String {
    let env = LANGUAGE_ENV_KEYS
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|raw| !raw.trim().is_empty()));
    effective_language_from(
        configured,
        clipboard_core::platform::ui_language_hint(),
        env.as_deref(),
    )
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
    /// Two-level navigation state (release parity), kept separate from the legacy flat `section`
    /// route so existing search/detail entry points keep working unchanged. All three start at 0:
    /// first primary group, its first secondary tab, and the storage statistics sub-tab.
    pub settings_group: usize,
    pub settings_tab: usize,
    pub statistics_tab: u8,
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
    // ADR-06: single source of truth for whether the preview root is distinct from the released
    // root. Mirrors `Paths::writable_ok()` at construction time; `save()` fails closed when this
    // is false so a collapsed-root override can never write settings under the released root.
    writable_ok: bool,
    /// One reusable editor for text settings; `text_draft` also carries the active field id.
    /// A single editor avoids one `TextEdit` per field while still using Rune's native IME binding.
    text_draft: DraftEdit,
}

impl SettingsState {
    /// Clamped primary group index into `nav_groups()`. An out-of-range value reads as the first
    /// group instead of letting a caller index past the table.
    pub fn settings_group(&self) -> usize {
        if self.settings_group < nav_groups().len() {
            self.settings_group
        } else {
            0
        }
    }

    /// Pure setter for the primary group index: out-of-range values become `0`. It never touches
    /// the legacy `section` route or the secondary tab index — callers decide how to sync them.
    pub fn set_settings_group(&mut self, index: usize) {
        self.settings_group = if index < nav_groups().len() { index } else { 0 };
    }

    /// Clamped secondary tab index within the current (itself clamped) primary group.
    pub fn settings_tab(&self) -> usize {
        let limit = nav_groups()
            .get(self.settings_group())
            .map_or(0, |group| group.tabs.len());
        if self.settings_tab < limit {
            self.settings_tab
        } else {
            0
        }
    }

    /// Pure setter for the secondary tab index, clamped to the current group's tab count; an
    /// out-of-range value (or an invalid current group) becomes `0`.
    pub fn set_settings_tab(&mut self, index: usize) {
        let limit = nav_groups()
            .get(self.settings_group())
            .map_or(0, |group| group.tabs.len());
        self.settings_tab = if index < limit { index } else { 0 };
    }

    /// Clamped statistics sub-tab index (`0` storage / `1` performance / `2` memory), used only by
    /// the statistics group. Anything else fails closed to `0`.
    pub fn statistics_tab(&self) -> u8 {
        if self.statistics_tab <= STATISTICS_TAB_MEMORY {
            self.statistics_tab
        } else {
            0
        }
    }

    /// Pure setter for the statistics sub-tab index; values above `2` become `0`.
    pub fn set_statistics_tab(&mut self, index: u8) {
        self.statistics_tab = if index <= STATISTICS_TAB_MEMORY {
            index
        } else {
            0
        };
    }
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
    /// Stored as the *effective* tag at construction time: `system` is resolved once from the OS
    /// locale hint / environment (see `effective_language_from`), so `strings::get` never has to
    /// fall back to English for the released default. Explicit tags are preserved verbatim.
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
    /// F18 Step ①: fullscreen image viewer open flag. Session-only (not persisted), like
    /// `detail_open`. A view reads this alongside `media.preview_image` to mount the root-last
    /// overlay; selection changes that drop the image leave it set but render it closed.
    image_fullscreen: bool,
    /// F18 Step ②: fullscreen image zoom factor, clamped to `0.5..=4.0` in 0.25 steps by the
    /// overlay's `+ / - / Reset` buttons and the wheel handler. Session-only, reset to 1.0 when
    /// the overlay closes. Kept in State (not a `Live`) so headless frames need no live plumbing.
    image_zoom: f32,
    /// F18 Step ③: fullscreen image pan offset in window points, applied via `El::offset` on the
    /// zoomed image. Session-only like `image_zoom`; reset to (0, 0) on close and on each fresh
    /// mount. During a drag the handler writes `base + (drag.dx, drag.dy)`, where `base` is the pan
    /// captured on `Phase::Down` in `Drag::data_xy` — `dx/dy` are cumulative from the press, so
    /// the base must never be re-added per frame.
    image_pan: (f32, f32),
    /// F16: detail display mode, hydrated from the dedicated preview settings-store key
    /// `general.detailDisplayMode` (Tauri parity: `general.detailDisplayMode`, options
    /// `overlay`/`split`, default `overlay`). `"split"` enables the two-column list+detail grid
    /// when the window is wide enough; any other value keeps the overlay panel. The camelCase key
    /// is deliberately distinct from the inventory field `general.detail-display-mode`,
    /// which `SettingsInventory::validate_store` treats as read-only.
    pub detail_display_mode: String,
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
    /// The preview's `run_capture_with_source` gate reads this directly (`write.rs:725`), so adding
    /// a pattern here takes effect on the very next capture; there is no OS capture thread here.
    /// Persisted under `IGNORED_APPS_KEY` through the preview settings store and rehydrated at startup.
    ignored_apps: Vec<String>,
    /// F44: State-owned carrier for the "ignored applications" text input in the Capture settings
    /// card. Rune's `text_input.on_edit` must bind a State-owned `TextEdit` — a view-local
    /// thread-local would be a fake control that cannot type. The Add button reads this draft,
    /// trims it, appends it through `add_ignored_app` and clears it on success. Separate from every
    /// other draft so typing never leaks across fields.
    pub ignored_app_input: TextEdit,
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
    /// F37 Windows OCR: result slot written by the recognition worker, read on the render path.
    /// `None` means no recognition has finished for the current selection. Wrapped in `Arc<Mutex>`
    /// so the worker can publish without touching `State` or UI.
    pub(crate) ocr_result: Arc<Mutex<Option<OcrResult>>>,
    /// F37 Windows OCR: true while a recognition worker is in flight; the OCR tab renders a
    /// "Recognising…" status instead of a stale result.
    pub(crate) ocr_busy: bool,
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
    /// F59 GUI arbitrary-date export: Rune's `text_input.on_edit` must bind State-owned `TextEdit`
    /// fields, so the From/To inputs each get their own carrier. The authoritative draft text is
    /// mirrored into `view::chrome`'s thread_local `EXPORT_FROM_DRAFT`/`EXPORT_TO_DRAFT` on every
    /// input change; these fields only carry typing/caret, never persisted. Same per-field lesson
    /// as `detail_draft`/`title_draft`/`source_*_draft` (agent-115/199).
    pub export_from_edit: TextEdit,
    pub export_to_edit: TextEdit,
    /// F67: custom-name input for the theme-preset save row. Rune's `text_input.on_edit` must bind
    /// a State-owned `TextEdit`, so the "Custom preset name" field binds here (a view-local
    /// thread-local would be a fake control). The "Save as named" button reads this draft, trims and
    /// validates it, persists the active `theme_pack` through `save_theme_preset`, and clears the
    /// draft on success. Separate from every other draft so typing never leaks across fields.
    pub theme_preset_name_edit: TextEdit,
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
    /// F25 UI: free-text auto-tag rule form drafts. Each field is a dedicated `DraftEdit` so
    /// pattern, tag, source app and content kind bind independent `TextEdit`s (agent-115/199's
    /// per-field lesson); none shares text or cancel state with the detail, title, settings,
    /// source-rule or tag drafts. All start empty and are consumed by a single "Add rule" button
    /// through `add_auto_tag_rule_with_conditions`.
    pub auto_tag_pattern_draft: DraftEdit,
    pub auto_tag_tag_draft: DraftEdit,
    /// F25 UI: optional rule conditions. Blank source/kind means a wildcard (`None`).
    pub auto_tag_source_draft: DraftEdit,
    pub auto_tag_kind_draft: DraftEdit,
    /// F55: locally loaded `data_root/conf/latest.json` manifest, if one is present and valid.
    /// This is a *local file only*: the preview has no network check, download or installer, so a
    /// manifest here never means "an online update is available". Populated at startup by
    /// `load_local_update_manifest`; `None` with an `update_status` explains every failure path.
    pub update_manifest: Option<Manifest>,
    /// F58 six-step guide: `None` = overlay closed; `Some(0..6)` = the visible step of the
    /// first-run walkthrough. State-owned (shared by main and settings windows) so "Replay
    /// onboarding" reopens it live and Skip/finish closes it on the next frame, replacing the old
    /// view-local `ONBOARDING_DISMISSED` thread_local that required a window restart to re-arm.
    onboarding_step: Option<usize>,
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
    /// F18 Step ④: a high-resolution image handle held only while the fullscreen overlay is
    /// open. The cache keeps only `Weak` references, so dropping this handle releases the decoded
    /// mip pixels; `preview_image` (320pt) keeps serving detail and the fullscreen gate.
    pub fullscreen_image: Option<Image>,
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

fn main() {
    // F-timing: record the process-entry instant before any setup work. The matching ready mark
    // fires at the end of `State::new` (app/history.rs), giving an honest `main()` → state-ready
    // startup duration. This is the Rune preview's own `Instant` timing — local-only, never
    // uploaded, and not equivalent to the released Tauri build's telemetry.
    clipboard_core::perf::begin_startup();
    app::setup::run();
}

#[cfg(test)]
mod tests {
    use super::effective_language_from;
    use crate::{State, test_support};
    use clipboard_core::{Paths, PreviewConfig};

    /// A fresh preview state for navigation-state tests; no released database is opened (ADR-06).
    fn nav_test_state() -> State {
        let scratch = test_support::scratch("settings-nav");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        State::new(PreviewConfig::default(), String::new(), scratch, &paths)
    }

    /// Explicit configured tags are normalized to the dictionary tags; unknown/blank values from
    /// a hand-edited config fall back to English regardless of the OS hint or env locale.
    #[test]
    fn effective_language_normalizes_explicit_configured_tags() {
        for (configured, expected) in [
            ("zh-CN", "zh-CN"),
            ("zh", "zh-CN"),
            ("ZH_hans", "zh-CN"),
            ("en", "en"),
            ("en-US", "en"),
            ("fr", "en"),
            ("", "en"),
            ("nonsense/../../x", "en"),
        ] {
            // Even a Chinese OS hint + Chinese env must not override an explicit setting.
            assert_eq!(
                effective_language_from(configured, Some("zh"), Some("zh_CN.UTF-8")),
                expected,
                "configured={configured}"
            );
        }
    }

    /// `system` follows the OS hint when no env locale is set; an explicit env locale wins over
    /// the OS hint; no hint at all falls back to English.
    #[test]
    fn effective_language_resolves_system_from_hint_and_env() {
        assert_eq!(effective_language_from("system", Some("zh"), None), "zh-CN");
        assert_eq!(
            effective_language_from("system", Some("zh-CN"), None),
            "zh-CN"
        );
        assert_eq!(effective_language_from("system", Some("en"), None), "en");
        assert_eq!(effective_language_from("system", None, None), "en");
        // Env overrides the OS hint and accepts separator/case variants.
        assert_eq!(
            effective_language_from("system", Some("en"), Some("zh_CN.UTF-8")),
            "zh-CN"
        );
        assert_eq!(
            effective_language_from("system", Some("zh"), Some("EN_us")),
            "en"
        );
        assert_eq!(
            effective_language_from("system", Some("zh"), Some("fr_FR")),
            "en"
        );
        // Blank env is treated as absent and falls through to the OS hint.
        assert_eq!(
            effective_language_from("system", Some("zh"), Some("   ")),
            "zh-CN"
        );
        // Whitespace/case around `system` itself still resolves.
        assert_eq!(
            effective_language_from(" SYSTEM ", Some("zh"), None),
            "zh-CN"
        );
    }

    /// Fresh states start on group 0 / tab 0 / statistics storage tab, and the legacy flat section
    /// route stays at 0 — the two navigation models coexist until the display layer is wired.
    #[test]
    fn settings_nav_state_starts_at_first_group_and_tab() {
        let state = nav_test_state();
        assert_eq!(state.settings.settings_group, 0);
        assert_eq!(state.settings.settings_tab, 0);
        assert_eq!(state.settings.statistics_tab, 0);
        assert_eq!(state.settings.settings_group(), 0);
        assert_eq!(state.settings.settings_tab(), 0);
        assert_eq!(state.settings.statistics_tab(), 0);
        assert_eq!(state.settings.section, 0);
    }

    /// Setters fail closed on out-of-range indices and never rewrite the legacy `section` field.
    #[test]
    fn settings_nav_setters_clamp_and_leave_section_untouched() {
        let mut state = nav_test_state();
        let section_before = state.settings.section;

        state.settings.set_settings_group(usize::MAX);
        assert_eq!(
            state.settings.settings_group(),
            0,
            "bad group falls back to first"
        );
        // Group 8 is statistics (three tabs); group 9 (about) has only one tab.
        state.settings.set_settings_group(8);
        assert_eq!(state.settings.settings_group(), 8);
        state.settings.set_settings_tab(2);
        assert_eq!(state.settings.settings_tab(), 2);

        state.settings.set_settings_group(9);
        state.settings.set_settings_tab(4);
        assert_eq!(
            state.settings.settings_tab(),
            0,
            "tab clamps to the shorter group"
        );
        state.settings.set_settings_tab(usize::MAX);
        assert_eq!(state.settings.settings_tab(), 0);

        state.settings.set_statistics_tab(2);
        assert_eq!(state.settings.statistics_tab(), 2);
        state.settings.set_statistics_tab(3);
        assert_eq!(state.settings.statistics_tab(), 0);
        state.settings.set_statistics_tab(u8::MAX);
        assert_eq!(state.settings.statistics_tab(), 0);

        assert_eq!(
            state.settings.section, section_before,
            "legacy route is untouched"
        );
    }

    /// Getters also clamp raw out-of-range field values, so a direct field write can never make a
    /// downstream `nav_groups()[group].tabs[tab]` lookup panic.
    #[test]
    fn settings_nav_getters_clamp_raw_fields() {
        let mut state = nav_test_state();
        state.settings.settings_group = 99;
        state.settings.settings_tab = 99;
        state.settings.statistics_tab = 255;
        assert_eq!(state.settings.settings_group(), 0);
        assert_eq!(state.settings.settings_tab(), 0);
        assert_eq!(state.settings.statistics_tab(), 0);
    }

    /// The result always matches one of the two dictionary languages, so `State::language` can
    /// never leave the 56-key i18n table's covered set.
    #[test]
    fn effective_language_system_returns_a_dictionary_language() {
        for detected in [None, Some("zh"), Some("en"), Some("fr")] {
            for env in [None, Some("zh-CN"), Some("en_US"), Some("fr_FR")] {
                let resolved = effective_language_from("system", detected, env);
                assert!(
                    matches!(resolved.as_str(), "zh-CN" | "en"),
                    "resolved={resolved}, detected={detected:?}, env={env:?}"
                );
            }
        }
    }
}
