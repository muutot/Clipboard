# General Settings Fields, Defaults, and Ranges

Sources of truth:

- Type shape: `src/lib/types/clipboard.ts::GeneralSettings`
- Frontend defaults: `src/lib/services/settings/defaults.ts`; normalization: `src/lib/services/settings/normalize.ts` (both re-exported from `services/settings.ts`)
- Typed backend fields/defaults: `src-tauri/src/config/types.rs::GeneralConfig`
- Persistence flow: `services/settings.ts` with the localStorage fallback in `services/settings/storage.ts`, plus Tauri `get_general_settings` / `set_general_settings`

Do not update this table from UI labels alone. Verify the type, default, normalizer, Rust config, and actual consumer.

Desktop edits persist as nested field patches rather than whole snapshots, preserving unrelated changes from other windows. Arrays replace as a unit; optional clears use `null`. Failed saves retain newer pending edits, and `flush()` includes changes arriving during post-save refresh. See `services.md` and `data-contracts.md` for the queue and IPC contracts.

Separate Clipboard instances coordinate complete configuration saves with an OS
file lock and loaded-file revision. A stale instance's save fails with a restart
instruction instead of overwriting another instance's privacy/storage preferences.
Its local setting/runtime state remains at the last accepted value; reopening a
WebView panel alone does not reload the backend store. See the configuration
write-concurrency contract in `data-contracts.md`.

Turning `windowOpacityAffectsText` off restores the main window's native alpha to 100%, while retaining `windowTransparency` for CSS background opacity. Saving another setting while text opacity was already off does not enable native layered alpha. The transition decision and opacity bounds have unit coverage; Windows/macOS/Linux use their respective native adapters, with macOS/Linux execution and visual composition still requiring platform verification.

## Contents

- [Nested settings](#nested-settings)
- [Compact-mode settings](#compact-mode-settings)
- [General scalar/enum settings](#general-scalarenum-settings)
- [Theme and sort structures](#theme-and-sort-structures)
- [Related but separate settings](#related-but-separate-settings)
- [Backend representation caveat](#backend-representation-caveat)
- [Settings update checklist](#settings-update-checklist)

## Nested settings

| Field                       | Default | Normalized range/values |
| --------------------------- | ------- | ----------------------- |
| `fontSizes.base`            | `14`    | 11–20                   |
| `fontSizes.secondary`       | `11`    | 9–16                    |
| `fontSizes.tiny`            | `10`    | 8–13                    |
| `fontSizes.cardTitle`       | `13`    | 10–20                   |
| `fontSizes.cardPreview`     | `11`    | 8–16                    |
| `display.showSecondaryText` | `true`  | boolean                 |
| `display.maxTextLines`      | `3`     | 1–12                    |
| `display.pageSize`          | `100`   | 50–500                  |
| `display.searchPageSize`    | `100`   | 50–500                  |

`display.searchPageSize` is additionally clamped to `searchPageSizeLimit` during normalization. Changing the candidate cap refreshes the active search and invalidates its sorted cache in either direction. Reducing `searchCacheSize` trims the spare frontend cache immediately.

`searchDebounceMs` controls the first-page search trigger and is a frontend-only
setting (persisted through the Rust config's flattened `extra` map; no typed
backend member). A nonzero value is the delay after typing before the automatic
query; `0` switches to manual mode where typing does not query and the search
box's Enter commits the query through `commitSearch`. Changing it re-runs the
search effect via `searchSettingsKey` without a restart.

## Card layout settings

There is no layout-mode toggle: these fields are the always-on card/search sizing knobs. They were renamed from the historical `compact*` keys; the Rust config keeps serde aliases, so an existing `settings.json` written with old `compact*` keys still loads (values re-save under the new names).

Every card kind shares one estimator contract: the `*Height` fields are content heights, and `cardPaddingTop`/`cardPaddingBottom` expand the estimated card height externally (image, text, file, and edit estimates alike). `cardTextHeight`/`cardTallTextHeight` were recalibrated from whole-card to content-height semantics (defaults 44 → 42); values saved under the old semantics stay loadable and only drift by the saved padding until the ResizeObserver measurement corrects them.

| Field                | Default | Normalized range |
| -------------------- | ------- | ---------------- |
| `cardPaddingTop`     | `3`     | 0–20             |
| `cardPaddingBottom`  | `3`     | 0–20             |
| `cardGap`            | `2`     | 0–20             |
| `cardTextHeight`     | `42`    | 36–90            |
| `cardTallTextHeight` | `42`    | 42–100           |
| `cardImageHeight`    | `80`    | 64–200           |
| `searchHeight`       | `30`    | 28–56            |
| `cardBorderRadius`   | `5`     | 0–20             |

`LayoutSettingsPanel` (labeled "Layout" in the UI) exposes eight sliders. Custom-title text/link cards share the same text estimate as normal text cards (single-line title + clamped preview + meta row); the former dedicated `cardCustomTitleHeight` base was removed because a user-fixed height cannot track the rendered content and left an empty band inside pinned cards. Stale `cardCustomTitleHeight` keys in old `settings.json` are absorbed by the Rust config `extra` map and ignored.

`searchFontSize` is a top-level scalar grouped with the card/search knobs but rendered on the font panel's interface tab (search item id `font.search`), not in the layout panel; see the general scalar table below.

## General scalar/enum settings

| Field                         | Type/allowed values                            | Default      | Range when numeric                                                                                                                                                                            |
| ----------------------------- | ---------------------------------------------- | ------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `language`                    | `"system"`, `"zh-CN"`, `"zh-TW"` or `"en"`     | `"system"`   | `system` resolves from the OS UI locale (`get_os_locale`), falling back to the webview `navigator.language`; `zh-Hant`/`zh-TW`/`zh-HK`/`zh-MO` map to `zh-TW`, other `zh` variants to `zh-CN` |
| `uiFontFamily`                | `"mono"` or `"system"`                         | `"mono"`     | —                                                                                                                                                                                             |
| `windowTransparency`          | number                                         | `95`         | 60–100                                                                                                                                                                                        |
| `windowEffect`                | `"off"`, `"acrylic"`, or `"mica"`              | `"off"`      | —                                                                                                                                                                                             |
| `windowOpacityAffectsText`    | boolean                                        | `false`      | —                                                                                                                                                                                             |
| `pinCopiedToTop`              | boolean                                        | `true`       | —                                                                                                                                                                                             |
| `useRecycleBin`               | boolean                                        | `true`       | —                                                                                                                                                                                             |
| `pasteCleaningEnabled`        | boolean                                        | `false`      | —                                                                                                                                                                                             |
| `doubleClickPaste`            | boolean                                        | `true`       | —                                                                                                                                                                                             |
| `onboardingCompleted`         | boolean                                        | `false`      | —                                                                                                                                                                                             |
| `maxTextCaptureBytes`         | number (bytes)                                 | `500_000`    | 10000–10000000                                                                                                                                                                                |
| `showToastNotifications`      | boolean                                        | `true`       | —                                                                                                                                                                                             |
| `rememberWindowPosition`      | boolean                                        | `false`      | —                                                                                                                                                                                             |
| `alwaysOnTop`                 | boolean                                        | `false`      | —                                                                                                                                                                                             |
| `useSystemTitleBar`           | boolean                                        | `false`      | —                                                                                                                                                                                             |
| `theme`                       | `"system"`, `"dark"`, `"light"`, or `"custom"` | `"system"`   | System mode follows `prefers-color-scheme`; missing preference information means light. Explicit saved choices are preserved.                                                                 |
| `imageFullscreenMode`         | `"overlay"` or `"desktop"`                     | `"overlay"`  | —                                                                                                                                                                                             |
| `viewerBackdropOpacity`       | number                                         | `92`         | 0–100                                                                                                                                                                                         |
| `searchSuggestionMode`        | `"off"`, `"panel"`, or `"inline"`              | `"off"`      | —                                                                                                                                                                                             |
| `searchHistoryEnabled`        | boolean                                        | `false`      | —                                                                                                                                                                                             |
| `clearSearchOnBlur`           | boolean                                        | `false`      | —                                                                                                                                                                                             |
| `clearSearchOnBlurSeconds`    | number (seconds)                               | `5`          | 1–3600; the panel slider covers 1–60                                                                                                                                                          |
| `searchPlaceholder`           | string                                         | `""`         | trimmed, ≤80 chars; empty = use localized default text (`app.searchPlaceholder`)                                                                                                              |
| `searchFontSize`              | number                                         | `20`         | 10–24                                                                                                                                                                                         |
| `cardActionsDisplay`          | `"hover"` or `"always"`                        | `"hover"`    | —                                                                                                                                                                                             |
| `quickCopyBadgeAlwaysVisible` | boolean                                        | `true`       | —                                                                                                                                                                                             |
| `showSettingsCloseButton`     | boolean                                        | `true`       | —                                                                                                                                                                                             |
| `detailDisplayMode`           | `"overlay"` or `"split"`                       | `"overlay"`  | —                                                                                                                                                                                             |
| `groupDisplayMode`            | `"iconText"`, `"iconOnly"`, or `"textOnly"`    | `"iconText"` | —                                                                                                                                                                                             |
| `pageSizeLimit`               | number                                         | `500`        | 500–6000                                                                                                                                                                                      |
| `searchPageSizeLimit`         | number                                         | `500`        | 50–1000                                                                                                                                                                                       |
| `searchCacheSize`             | number                                         | `500`        | 200–2000                                                                                                                                                                                      |
| `searchCacheEviction`         | `"fifo"` or `"lru"`                            | `"fifo"`     | —                                                                                                                                                                                             |
| `searchDebounceMs`            | number (milliseconds)                          | `300`        | 0–1000; 0 = manual mode, typing does not search and Enter triggers it                                                                                                                         |
| `searchIndexSyncMode`         | `"lazy"` or `"background"`                     | `"lazy"`     | —                                                                                                                                                                                             |
| `updateSource`                | `"github"` or `"gitcode"`                      | `"gitcode"`  | —                                                                                                                                                                                             |
| `colorIcons`                  | boolean                                        | `true`       | —                                                                                                                                                                                             |
| `devtoolsShortcutEnabled`     | boolean                                        | `false`      | —                                                                                                                                                                                             |
| `iconColors`                  | `IconColors` map (hex strings)                 | `{}`         | keys limited to `ICON_NAMES`; values must be `#rrggbb`/`#rrggbbaa`                                                                                                                            |
| `loadTolerance`               | number                                         | `100`        | 50–500                                                                                                                                                                                        |
| `logLevel`                    | `"error"`, `"warn"`, `"info"`, or `"debug"`    | `"info"`     | —                                                                                                                                                                                             |
| `localApiEnabled`             | boolean                                        | `true`       | —; persists the startup/listener switch, applied live through `set_local_api_enabled`                                                                                                         |

Native opacity now applies on Windows/macOS/Linux. When `windowOpacityAffectsText` is false, native alpha resets to 100% and CSS controls only backgrounds. `windowEffect` retains its stored off/acrylic/mica values: macOS maps the latter two to Sidebar/UnderWindowBackground materials; Linux X11 requests compositor blur, while Wayland needs compositor configuration. Native window updates run on the main thread and follow the resolved app theme (custom backgrounds included). The panel asks `get_window_effect_capabilities` for platform support, disables unsupported options, shows `general.windowEffectUnsupportedNote` when the saved value cannot apply, and reports a failed `window-effect-result` through `onfeedback` while turning that option off.

History capacity changes apply immediately: a larger cap resumes pagination, a smaller cap trims history references while retaining search/detail records. Per-page size changes apply to subsequent requests; an in-flight response is compared against its original request size.

## Theme and sort structures

`customCssEnabled` defaults to false and `customCss` to an empty string; both are explicit
Rust `GeneralConfig` fields. Code is preserved verbatim up to 65,536 UTF-16 units. The
frontend normalizer ignores malformed/oversized values without truncating a rule; backend
saves reject over-limit input before changing memory or disk. Disabling preserves code.
The Custom CSS panel stages a draft until Save and apply, then uses the existing patch/flush
and cross-window event flow. See `docs/CUSTOM_CSS.md` for cascade and recovery semantics.

| Field             | Default                                        | Contract                                                                                                                    |
| ----------------- | ---------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `themeColors`     | copy of `LIGHT_THEME_COLORS`                   | 20 validated hex colors; filled by normalization, retained for explicit palettes, ignored while resolving system appearance |
| `customPresets`   | `[]`                                           | array of named `ThemePreset` objects with valid colors                                                                      |
| `activePresetId`  | `undefined`                                    | string only when a named preset is active                                                                                   |
| `searchSortRules` | `[{ field: "lastUsedAt", direction: "desc" }]` | fields: createdAt, lastUsedAt, title, size, kind, favorite; direction asc/desc                                              |

See `css-theming.md` for the full ThemeColors → CSS variable contract.

## Related but separate settings

`savedSearches` defaults to `[]` and uses the frontend-only flattened config contract
like theme presets. Normalization keeps at most 50 unique IDs/names, 80-character names,
4096-character queries, known group/date/sort values, and copies all nested sort rules.
Each saved search retains query, group, tag, source, relative date ID and sorting. The main
toolbar opens `SavedSearchDialog`; saving the same name replaces it while retaining its ID.
Writes use the shared patch/flush/event flow, with explicit retry for persistence failures.
Relative dates resolve when applied, so saved “yesterday” does not freeze a timestamp.
Portable backups carry saved searches as metadata; `config/saved_searches.rs` mirrors the
same bounds/defaults in Rust, and restore merges backup entries after local ones by ID/name
(see `data-contracts.md` Portable backups).

`WindowConfig` is retrieved/saved by separate commands and currently defaults to launch-at-startup false, close-to-tray true, and single-instance true. The frontend mirrors it in the shared `windowConfig` store (`settings.ts`), loaded once at startup, so the General panel toggles render the real value without a load animation. Position is stored in the same backend window config group. `window.floatPanelBounds` stores the float panel's last outer bounds; the float page saves them after drag/resize/hide/close and restore clamps them onto the nearest monitor work area (see `backend-architecture.md`).

Self-start changes keep the config mutex through the native registration and save.
`platform/autostart.rs::persist_autostart` reads the actual registration, applies the
requested value before persisting, and restores that actual value if the save fails.
Registration failure leaves the stored preference unchanged; rollback failure reports
both errors. Startup reconciliation still uses `sync_autostart`. UTs use temporary
ConfigStore files and a controlled registration adapter, not the real OS registration.

History/storage/OCR/privacy/export settings are separate Rust config groups and settings commands. Keyboard bindings remain in `conf/keyboard.json`. Do not add their fields to `GeneralSettings` merely because the controls appear in the same settings window.

## Backend representation caveat

`GeneralConfig` explicitly types a core subset of the frontend settings and flattens unknown keys. Fields such as theme colors/presets, detail/card display options, search sort/cache policy, and load tolerance can survive through the flattened map without being explicit Rust members.

`onboardingCompleted` is a frontend-only flattened flag, same as `doubleClickPaste`: the main route opens the onboarding overlay on first desktop run while it is false and writes it through the normal patch/flush flow when the guide is finished or skipped; the General panel's "Replay" entry emits `onboarding-replay-requested` instead of clearing the flag, so the overlay can be reopened without a state reset. Browser preview never writes it (the flag is only persisted in the Tauri runtime).

The float panel click actions (`floatPanelLeftClick` / `floatPanelRightClick` / `floatPanelMiddleClick`) are frontend-owned flattened fields (`"none" | "copy" | "copyPaste" | "favorite" | "detail" | "delete"`). Their defaults in `src/lib/services/settings/defaults.ts` are `copyPaste` for the left button and `none` for the middle/right buttons; the route falls back to `copyPaste` when a legacy config carries no left-click value. A successful `copyPaste` click hides the float panel after delivery; a failed paste leaves it open for retry.

`search_index_sync_mode` is an explicit `GeneralConfig` member (`"lazy"`/`"background"`, default `"lazy"`) because the backend startup wiring and the search command read it for typed behavior. `ConfigStore::search_index_sync_mode()` returns `SearchIndexSyncMode`. Changing the mode applies live. Settings serialize worker transitions, decide the mode from the merged incoming patch/full setting, prepare a worker before saving, and retain the old mode on spawn/save failure. The patch is re-resolved after preparation to preserve unrelated changes. Searches inspect the actual running worker and fall back to lazy draining when none is alive.

`update_source` is an explicit `GeneralConfig` member (`"github"`/`"gitcode"`, default `"gitcode"`) with a typed `UpdateSource` in `config/types.rs`. `ConfigStore::update_source()` returns `UpdateSource`, and the About-panel `check_for_update` reads it per call, so switching the dropdown applies immediately without a restart. GitCode latest-version checks scan the release list and select the highest stable SemVer tag.

`max_text_capture_bytes` is an explicit `GeneralConfig` member (`u64` bytes, default `500_000`) because the capture loop reads it per iteration for typed behavior. `ConfigStore::max_text_capture_bytes()` clamps to 10000–10000000. At startup `CaptureState::new` receives the value into an `Arc<AtomicU64>`; `set_general_settings` also pushes the saved value into the capture state, so a slider change applies immediately without a restart. The capture loop truncates plain text above this limit on a UTF-8 boundary and marks the record truncated (with `originalSizeBytes`); HTML/RTF fragments above the limit are not stored, while a rich-only capture below the limit stores a derived plain-text fallback.

`log_level` is an explicit `GeneralConfig` member (`"error"`/`"warn"`/`"info"`/`"debug"`, default `"info"`) with a typed `LogLevel` in `logging.rs`; unknown values parse as `Info`. `lib.rs` applies it after config load and `set_general_settings` re-applies it live, so the dropdown changes the diagnostic verbosity without a restart. See `backend-architecture.md`.

`local_api_enabled` is an explicit `GeneralConfig` member (`bool`, default `true`; legacy configs load as enabled) because startup and the settings panel read it for typed behavior. `lib.rs` starts the loopback listener only when it is true. The General → API panel does not route through the debounced general-settings patch: it calls `set_local_api_enabled`, which persists the flag before starting/stopping the listener and rolls the persisted flag back on a failed transition, then emits `general-settings-changed`. `reset_local_api_token` rotates the token file and live credential together. See `backend-architecture.md` and `data-contracts.md`.

When backend startup, validation, or native behavior needs one of these fields, add a typed Rust field with a default and tests instead of parsing it opportunistically from `extra`.

## Export settings

Scheduled local encrypted backups live in the separate `export.autoBackup` config group (`ConfigStore` + `get_export_config`/`set_export_config`/`run_auto_backup_now`), not in `GeneralSettings`. Defaults come from `AutoBackupConfig::default`; the legacy `scheduleAutoExport` key is ignored and preserved through flattened extras, with no migration or auto-enable.

| Field                             | Type             | Default | Range / normalization                     | Description                                                                                                                                                  |
| --------------------------------- | ---------------- | ------- | ----------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `export.autoBackup.enabled`       | `bool`           | `false` | boolean                                   | Run an encrypted local backup on the configured interval; enabling requires a directory and password                                                         |
| `export.autoBackup.intervalHours` | `u32`            | `24`    | `1`/`6`/`12`/`24`/`72`/`168`              | Allowed presets only; any other stored or submitted value normalizes to `24`                                                                                 |
| `export.autoBackup.directory`     | `Option<String>` | `None`  | absolute path; trimmed, blank → `None`    | Destination folder; created on first run; an existing non-directory path is rejected                                                                         |
| `export.autoBackup.keepCount`     | `u32`            | `3`     | 1–20                                      | Number of scheduled backups kept in the folder; older matching files are rotated after a successful run                                                      |
| `export.autoBackup.password`      | `Option<String>` | `None`  | non-empty, ≤1,024 UTF-8 bytes; write-only | Encrypts each backup; stored protected through `platform/secret_store` (`export.autoBackup.password`) and never returned; blank input keeps the stored value |
| `export.autoBackup.enabledAtMs`   | `Option<i64>`    | `None`  | epoch ms (auto-managed)                   | Schedule anchor set on disabled→enabled, cleared on disable                                                                                                  |
| `export.autoBackup.lastRunMs`     | `Option<i64>`    | `None`  | epoch ms (auto-managed)                   | Last completed or failed run; used as the schedule anchor when present                                                                                       |
| `export.autoBackup.lastStatus`    | `Option<String>` | `None`  | `success`/`failed` (unknown → `None`)     | Outcome of the last run                                                                                                                                      |
| `export.autoBackup.lastPath`      | `Option<String>` | `None`  | path (auto-managed)                       | Backup file written by the last successful run                                                                                                               |
| `export.autoBackup.lastError`     | `Option<String>` | `None`  | diagnostic text (auto-managed)            | Failure detail of the last failed run; never contains the password                                                                                           |

`get_export_config` returns the camelCase `AutoBackupConfigInfo` projection with `hasPassword` and `nextRunMs` instead of the password; `nextRunMs` is `lastRunMs ?? enabledAtMs` plus the interval while enabled and `null` while disabled (an enabled schedule without an anchor reports the current time as due immediately). `AutoBackupPanel` (`storage.auto-backup`) gates its controls on that load, auto-saves changes through `set_export_config` with a FIFO queue, keeps the password write-only, validates enable prerequisites locally, and refreshes last/next run status from `export-config-changed` without overwriting unsaved drafts. The manual “Back up now” action saves pending edits first and runs through the shared Backup background-operation slot.

## Sync settings

These defaults come from `SyncConfig::default` and are also the values serialized for a fresh `conf.json`; `get_sync_config` returns the complete effective policy so the settings UI does not have to reconstruct missing backend fields.

| Field                           | Type             | Default           | Range                      | Description                                                                                                                                          |
| ------------------------------- | ---------------- | ----------------- | -------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `sync.autoSync`                 | `bool`           | `false`           | boolean                    | Enable auto-sync on clipboard change                                                                                                                 |
| `sync.autoSyncIntervalSecs`     | `u64`            | `300`             | 10–86400                   | Auto-sync interval in seconds; clamped on read as well as write so a hand-edited `conf.json` cannot overflow the worker's interval comparison        |
| `sync.segmentMaxEntries`        | `u32`            | `512`             | 16–10000                   | Maximum coalesced mutations in one immutable v1 segment                                                                                              |
| `sync.resourceGcMode`           | string           | `"off"`           | off/referenceScan/manifest | Remote resource reference-check strategy; unknown values normalize to `off`                                                                          |
| `sync.maxSyncImageBytes`        | `u64`            | `5242880` (5MB)   | 0–                         | Max image size to sync (0=disabled)                                                                                                                  |
| `sync.maxSyncFileBytes`         | `u64`            | `10485760` (10MB) | 0–                         | Max file size to sync (0=disabled)                                                                                                                   |
| `sync.remotePath`               | `Option<String>` | `clipboard-sync`  | —                          | Object-key prefix containing the isolated v1 namespace                                                                                               |
| `sync.s3Region`                 | `Option<String>` | `us-east-1`       | —                          | S3 signing region                                                                                                                                    |
| `sync.s3Bucket`                 | `Option<String>` | `None`            | —                          | S3 bucket name                                                                                                                                       |
| `sync.s3AccessKey`              | `Option<String>` | `None`            | —                          | S3 access key                                                                                                                                        |
| `sync.s3SecretKey`              | `Option<String>` | `None`            | —                          | S3 secret key (write-only; `hasS3SecretKey` flag returned)                                                                                           |
| `sync.syncPassword`             | `Option<String>` | `None`            | —                          | Optional password encrypting v1 metadata packs (write-only; `hasSyncPassword` flag returned)                                                         |
| `sync.allowPlaintextUpload`     | `bool`           | `false`           | boolean                    | Explicit opt-in allowing uploads without an encryption password; Sync Now is blocked and the auto worker skips until set or a password is configured |
| `sync.lastSyncMs`               | `Option<i64>`    | `None`            | —                          | Last attempted sync timestamp (auto-managed)                                                                                                         |
| `sync.lastSyncStatus`           | `Option<String>` | `None`            | —                          | Last sync status (auto-managed)                                                                                                                      |
| `sync.lastSyncSkippedResources` | `u64`            | `0`               | —                          | Resources skipped by the last successful/partial run (auto-managed; surfaced with the Advanced image/file limits note)                               |

`sync.resourceGcMode` defaults to `off`. `referenceScan` decodes surviving checkpoints, snapshots, and segments; `manifest` uses checkpoint sidecars with the same reference-scan fallback. Both retain all v1 resource bodies because concurrent reuse and publication cannot be fenced against deletion. They only prune an absent checkpoint's sidecar below the verified head generation. The settings note explains that unused files remain stored. The value is read per run, so changing it applies on the next manual or automatic sync.

`SyncProvider` has only `off` and `s3`. The settings UI exposes no WebDAV, remote-backup list,
download, verification, compaction, baseline, or oplog controls. `segmentMaxEntries` bounds local
memory per incremental pack; it is not a mutable-log rollover policy.

## Settings update checklist

1. Change the TypeScript interface and related unions.
2. Change `DEFAULT_GENERAL_SETTINGS`.
3. Change normalizer validation/range and nested clone behavior.
4. Change `GeneralConfig` and backend behavior when the backend needs typed access.
5. Add/update UI and settings-search metadata.
6. Apply the value live or mark restart-required.
7. Update English, Chinese, and typed i18n shape.
8. Test defaults, old-config normalization, persistence, cross-window events, and the consumer.
9. Update this reference, `data-contracts.md`, and style references if applicable.
