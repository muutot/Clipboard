# Settings Shell and Panel Patterns

Read this file and `css-theming.md` before changing settings markup or CSS.

## Contents

- [Navigation and ownership](#navigation-and-ownership)
- [Approved shell hierarchy](#approved-shell-hierarchy)
- [Child panel contract](#child-panel-contract)
- [Settings state pattern](#settings-state-pattern)
- [Canonical card patterns](#canonical-card-patterns)
- [Feedback and asynchronous state](#feedback-and-asynchronous-state)
- [Settings search](#settings-search)
- [Shared versus panel-specific CSS](#shared-versus-panel-specific-css)
- [Form details](#form-details)
- [New or changed setting checklist](#new-or-changed-setting-checklist)

## Navigation and ownership

`StorageSettingsDialog.svelte` is the parent shell for modal and standalone settings. Its primary categories and current secondary sections are:

| Primary category | Secondary sections / implementation                                                                                                                                                                                                                                                                                                                                                                                                             |
| ---------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| General          | General (language, launch-at-startup/close-to-tray, recycle bin, notifications, title bar) → `GeneralGeneralSettingsPanel`; Window → `GeneralWindowSettingsPanel`; Search → `GeneralSearchSettingsPanel`; Items → `GeneralItemsSettingsPanel`; API (local loopback API toggle, endpoint, token copy/reset) → `LocalApiSettingsPanel`                                                                                                            |
| Appearance       | Theme, Font (interface + card sub-tabs; interface also carries the search-box font size), Layout (card metrics + detail display mode), Icons → `ThemeSettingsPanel`, `FontSizeSettingsPanel`, `LayoutSettingsPanel`, `IconColorsSettingsPanel`                                                                                                                                                                                                  |
| Capture          | Filter (ignored apps, max file copy / text capture size) → `IgnoredAppsSettingsPanel`; Web source (domain/title-keyword display-name mapping rules) → `SourceMappingSettingsPanel`; Sensitive content (local-only mode, sensitive patterns, recording pause/indefinite, timed 15/30/60 minutes and one-shot skip next, Windows clipboard auto-clear 1/5/15/30 minutes) → `SensitiveContentSettingsPanel`; Icon cache → `IconCacheSettingsPanel` |
| Tags             | Manage tags → `TagManagementSettingsPanel`; Auto-tag rules → `TagRulesSettingsPanel`                                                                                                                                                                                                                                                                                                                                                            |
| Storage          | Paths → `StoragePathsPanel`; Limits (retention, item count, recycle bin, clear active history and empty recycle bin) → `StorageLimitsPanel`; Tools (search index, database repair, import/export, portable backup, scheduled local encrypted backup) → `StorageToolsPanel`                                                                                                                                                                      |
| Cloud            | Secondary tabs Cloud (off/S3, endpoint/prefix/credentials, encryption, plaintext-upload confirmation, auto/manual sync with skipped-resource count), Advanced (immutable segment and resource limits), and S3 (endpoint/region/bucket/credentials, plus the destructive namespace-rotation section — `<dialog>` confirm with a new-password field, wrapped in the shared `BackgroundOperationStatus` for the Sync-kind operation) → `SyncPanel` |
| Keyboard         | Global, Item, Quick, Switch → `KeyboardSettingsPanel` with category prop                                                                                                                                                                                                                                                                                                                                                                        |
| OCR              | Single current section → `OcrSettingsPanel`                                                                                                                                                                                                                                                                                                                                                                                                     |
| Statistics       | Storage, Performance, Memory → `StatisticsSettingsPanel`                                                                                                                                                                                                                                                                                                                                                                                        |
| About            | Version, executable-path location, configurable update source dropdown, update check (`check_for_update`), a developer-tools toggle (`devtoolsShortcutEnabled` gates the F12 shortcut), and local-only diagnostic ZIP export (`about.diagnostics`) → `AboutSettingsPanel`                                                                                                                                                                       |

The left sidebar retains primary categories. The right content pane owns global settings search, item counts, breadcrumb, secondary row, description, and the selected panel. `StorageSettingsDialog` initializes `activeSection` from a validated `?section=` route query (`settingsSectionFromSearch`), so a freshly created settings window can land directly on a section such as `ocr`. In the standalone desktop window it also listens for `settings-navigate-section` (`{ section }`); a valid section clears settings search and switches to that section, which lets main-window actions focus an already-open settings window at the requested panel.

The Theme panel also carries the code highlight theme selector (`theme.codeTheme`,
`GeneralSettings.codeTheme`). The value is a frontend-only field (persisted through the
Rust config's flattened `extra` map, no dedicated Rust struct field) validated and applied by
`utils/content/code-theme.ts`: "auto" resolves against the app palette (luminance of
`themeColors.bg` for custom presets) into one of the concrete `[data-code-theme="…"]`
scopes defined in `app.css`.

The app theme selector offers system/dark/light/custom. System is the default;
its readonly colors follow the current OS preference without saving each change.
Selecting a mode merges mode, palette and active-preset clear as one store edit.
Switching from system to custom starts from the currently displayed palette.
The panel owns and releases its system-appearance listener. Editing a custom color or using the Dark/Light reset clears `activePresetId` because those actions no longer represent the named preset; applying, creating, or overwriting a preset still sets or preserves its active state.

Appearance also includes the `custom_css` secondary section, implemented by the lazy
`CustomCssSettingsPanel`. Its searchable card is `appearance.custom-css`; the parent
owns its title/breadcrumb, as with other appearance panels.

Cloud Advanced's resource-reference selector keeps the `off`/`referenceScan`/`manifest`
config values. Its shared `settings-platform-note` explains that v1 retains resource bodies
to protect concurrent publication; the selected modes check references and prune obsolete
manifests, not unused resource files. Keep this limitation visible beside the selector.

`src/lib/settings-navigation.ts::SETTINGS_NAV_GROUP_DEFINITIONS` is the shell navigation source of truth. It defines section/statistics-tab types, category order/icons, default targets, secondary-tab order, translated labels, section title/description keys, and breadcrumb behavior; the sidebar, secondary row, and settings-search paths resolve from that module. Update the descriptor plus settings-search item metadata together when a section is added, renamed, or moved.

## Approved shell hierarchy

Use one parent-owned hierarchy:

```text
breadcrumb + item count + optional close button
secondary row (tabs, or one current-section label)
one small description line
scrolling setting cards / panel-specific board
feedback overlay when needed
```

The breadcrumb and description use `--settings-description-size`; secondary section labels and card headings use `--settings-heading-size`, derived from the interface base size (`base - 1px`) and deliberately independent of `--font-size-cardTitle` so the user's card-font setting cannot resize settings shell headings. Do not add a second page title inside a child when the parent owns the header. On short windows the sidebar keeps brand/search/footer fixed while `.settings-primary-nav` scrolls, and the secondary tab row wraps instead of clipping overflowing labels.

The standalone settings window is undecorated, so its content header is also a window drag surface: `.settings-section-header` gets `data-tauri-drag-region="deep"` (blank space, breadcrumb, and description drag the window; Tauri's drag script still skips clickable children such as the secondary tabs, close button, and tag search). Apply it only when `standalone` is true, because the embedded modal shares this component and must not drag the main window from its header. The sidebar keeps its bare `data-tauri-drag-region`, which only responds to direct clicks on the aside.

The keyboard configuration card ("独立快捷键配置") is not a shell-level element; it renders inside `KeyboardSettingsPanel.svelte` as the first card of the Global tab (with `data-settings-search-id="keyboard.config-file"`), keeping the parent hierarchy above authoritative.

## Child panel contract

```svelte
<script lang="ts">
  interface Props {
    onclose: () => void;
    showHeader?: boolean;
  }

  let { onclose, showHeader = true }: Props = $props();
</script>

{#if showHeader}
  <header>...</header>
{/if}

<div class="settings-scroll">...</div>
```

Render every child from `StorageSettingsDialog` with `showHeader={false}`. Conditional removal must happen in the child; a parent scoped selector cannot reliably hide a descendant component's scoped header.

Every child panel — including the four General section panels, `StorageLimitsPanel`, `StorageToolsPanel`, `StatisticsSettingsPanel`, `AboutSettingsPanel`, and `IconCacheSettingsPanel` — is a cached dynamic import declared in `src/lib/components/settings/lazy-panels.ts` and awaited by `StorageSettingsDialog`, so its component code and scoped CSS loads on first visit; retain the shared loading/error states, concrete import types, and settings-search mount polling when adding another lazy panel. Lazy panels that show loading/unavailable states use the shared `.settings-state` rule from `settings-shared.css`.

`StorageSettingsDialog` owns one request generation for storage status. Its initial shell load and the statistics-panel refreshes can overlap, so only the newest request may publish a snapshot or finish the loading state; otherwise a late older reply can roll record counts, category totals, and byte sizes backward. `StorageLimitsPanel` separately guards its per-kind statistics: initial loads, event-driven refreshes, and delete-time snapshots share one generation, and an older batch failure cannot replace a newer snapshot or availability state.

`StatisticsSettingsPanel` must derive its active tab before effect dependencies. The lazy wrapper rewrites the full props record when status changes; reading raw props inside the refresh and memory effects restarted those effects after each reply and created an unbounded status-request loop.

`StorageSettingsDialog` closes on Escape via a bubble-phase `window` keydown listener, but only when the keystroke is not owned by a nested layer: it ignores already-prevented events and events whose target sits inside `input`/`textarea`/`select`/contenteditable or an open `dialog[open]`. Inline editors and dialogs that consume Escape themselves must still stop it from reaching that listener — `TagRow` rename inputs and `ThemeSettingsPanel` preset name inputs call `stopPropagation()` on Escape, `ConfirmDialog` and `SyncPanel`'s rotate dialog stop keydown propagation on their `<dialog>`, and the capture-phase consumers (keyboard shortcut recording in `KeyboardSettingsPanel`, the icon replace modal in `IconCacheSettingsPanel`, `CustomSelect`/`DatePicker`/tag color popovers) keep using `stopImmediatePropagation`. `StorageSettingsDialog.test.ts`, `TagManagementSettingsPanel.test.ts`, `ThemeSettingsPanel.test.ts`, and `ConfirmDialog.test.ts` lock these paths.

`LayoutSettingsPanel.svelte` is the minimal structure reference because it uses shared styles without a local style block. Use other panels only for their genuinely specific controls.

## Settings state pattern

```typescript
let s = $state($generalSettings);

$effect(() => {
  const unsubscribe = generalSettings.subscribe((value) => {
    s = value;
  });
  return unsubscribe;
});

function change<K extends keyof GeneralSettings>(key: K, value: GeneralSettings[K]) {
  generalSettings.updateSetting(key, value);
}
```

Do not mutate nested store state in place and assume persistence will notice. Create a new nested object/array and pass it through `updateSetting` or `merge`.

Use `generalSettings.flush()` before a close/restart boundary when the UI must guarantee that the latest debounced write reached the backend.

### Never bind a control to an async placeholder default

Every settings panel is a lazy import that `StorageSettingsDialog` destroys and recreates on each section switch, so a value fetched in a mount `$effect` is re-fetched on every visit. A control seeded with a hardcoded default (`$state(false)`, `$state(90)`, `$state("")`) and corrected after the fetch resolves will flash the wrong value on **every** visit — and an animated control (`.toggle-switch`, `.transparency-slider`) visibly animates the correction. Use one of the two approved hydration patterns instead:

- **Shared store (preferred for app-global config):** load once into a module-level writable store in the owning service (`generalSettings`, `windowConfig`) and subscribe in the panel. The value is ready before first paint and cached across remounts. Keep `ensureLoaded()` idempotent and `update()` optimistic with rollback on failure.
- **Load gate:** while the async value is pending, render the shared `.settings-state` line (e.g. `storage.readingConfig`) instead of the control, then render the control with the real value once it resolves. This is what `KeyboardSettingsPanel`, `TagManagementSettingsPanel`, `IconCacheSettingsPanel`, `IgnoredAppsSettingsPanel`, `OcrSettingsPanel`, `StorageLimitsPanel`, `SyncPanel`, `SensitiveContentSettingsPanel`, `TagRulesSettingsPanel`, `LocalApiSettingsPanel`, and `AutoBackupPanel` do for backend-loaded config.

A rejected or empty configuration response must keep the load gate closed. `OcrSettingsPanel`, history limits in `StorageLimitsPanel`, the file-copy limit in `IgnoredAppsSettingsPanel`, `TagRulesSettingsPanel`, `SourceMappingSettingsPanel`, and `AutoBackupPanel` show the shared failure state with an explicit retry; readiness is set only after successful hydration. Tag-rule and source-mapping saves remain unavailable until their authoritative lists load because an empty fallback would overwrite stored rules. Late results after unmount are ignored. History retry preserves the independent per-kind deletion board and hydrates all three policy fields before edits can submit them. OCR task polling never reloads editable detection thresholds.

Do not fetch per mount and correct later. When only part of a panel is async, gate just the affected control (or the smallest wrapping block) so the rest stays visible.

Read-only local-only hints (About, OCR and Sync panels) are the one exception to the per-mount fetch rule: they are not controls, load `getPrivacySettings()` once per mount when `isTauriRuntime()` is true, stay hidden until it resolves, and ignore failures. Actions stay enabled and rely on `isLocalOnlyBlockedError` (in `services/capture.ts`) to map a backend local-only block to the localized `localOnly.*` copy instead of showing the raw backend error.

### Size entries must keep the byte value and the display value in sync

A size control (`SizeEntry`) holds two values: the display number plus unit, and the byte value that is actually persisted. `onchange`/`onblur` persists the byte value, so a `set` callback that only writes the display value silently saves a stale number (this shipped as a real bug in `SyncPanel`). Every `set` must recompute the byte value from the display input, every unit change must recompute it from the new unit, and `persist` must clamp the byte value to the backend's window and refresh the display so the input shows what was stored. The backend setter remains the authoritative clamp (e.g. `MIN/MAX_SYNC_RESOURCE_BYTES`, `MIN/MAX_FILE_COPY_SIZE_BYTES`).

## Canonical card patterns

### Toggle/control card

Card-heading markup is centralized: `EntryHeading.svelte` renders the whole `.setting-heading` (wrapper, optional icon tile with `iconSize` default 17, label, description, optional `descClass`/`textClass`/`class` passthroughs, `children` inline trailing element, `trailing` direct flex child). Do not hand-roll `<div class="setting-heading">` in panels; new headings must go through `EntryHeading` so shared padding/centering rules keep a single DOM source.

```svelte
<section class="setting-card toggle-card">
  <EntryHeading icon="..." {label} desc={description} />
  <button class="toggle-switch" class:active={enabled} role="switch" aria-checked={enabled}>
    <span class="toggle-knob"></span>
  </button>
</section>
```

A select, segmented language control, number input, or compact action group may replace the toggle while preserving the same left/right hierarchy.

`.setting-heading` `padding-bottom: 6px` is the gap to content that follows the heading inside the card. Cards whose heading has no follower — heading-only cards, centered control rows — must neutralize it or the card renders bottom-heavy/off-center. The shared `.toggle-card .setting-heading` and `.setting-card > .setting-heading:last-child` rules cover the standard patterns; a new centered-row or heading-only variant adds a `padding-bottom: 0` opt-out in `settings-shared.css` (see `.transfer-row`, `.stats-metric-heading`, `.preset-heading-row` and the rule text in `css-theming.md`). Because headings render inside `EntryHeading`, these opt-outs must be global rules, not panel-scoped selectors.

### Slider card

```svelte
<section class="setting-card">
  {#snippet children()}
    <span class="value-label">{value}px</span>
  {/snippet}
  <EntryHeading icon="..." {label} desc={description} inline {children} />
  <input
    type="range"
    class="transparency-slider"
    style:--slider-pct={percentage}
    oninput={handler}
  />
</section>
```

Do not wrap the range input merely for styling. Initialize/update `--slider-pct` from value/min/max so the filled track is correct on first render and after external store changes.

## Feedback and asynchronous state

Tags history, portable backups and sync share `BackgroundOperationStatus`. Keep its
cancel button outside disabled form fieldsets so a running operation remains cancellable.
Use the process-wide operation snapshot as well as local pending state to disable starts
across panel remounts/windows. Mounted polling stops on teardown; work continues in the
backend until completion or explicit cancellation.

- Use `.settings-feedback`; add `.success` for success and default to error styling otherwise.
- Clear feedback with a timer whose cleanup is retained when the component can unmount or messages can be replaced. `dispose()` is terminal: later `show()`/`clear()` calls are ignored and must not schedule another timer.
- Disable controls or show a saving/loading state during commands that cannot safely overlap.
- Per-kind permanent deletion in StorageLimitsPanel owns its confirmation signal.
  The clear-history and empty-recycle-bin actions share the same panel signal and
  lifetime guard: clear-history wording follows `general.useRecycleBin` (soft move
  with `confirm.delete` vs permanent removal with `confirm.permanentDelete`);
  empty-recycle-bin always asks with `confirm.permanentDelete`. Both buttons disable
  while either cleanup request is in flight, successful clears refresh per-kind
  statistics, and a zero count reports the "nothing to clear" message instead.
  Unmount cancels only that request; delayed statistics/acceptance cannot submit
  deletion after teardown. Already submitted work completes in the backend, and
  late results do not refresh the disposed panel or report feedback.
- Ownership-marker enabling in StoragePathsPanel also owns its confirmation
  signal and checks lifetime after acceptance. The local busy guard covers the
  confirmation as well as the write; cancellation remains retryable. Teardown
  does not cancel already submitted marker writes, but ignores their late feedback.
- Import capacity warnings use `maxItems` and `pendingTruncation` from the same
  completed `ImportSummary`. Every completed result replaces the warning snapshot,
  so zero risk removes an older warning; cancellation or rejection retains it.
- About's latest-update check and current-version notes use separate result/error
  state. Only a latest check reports up-to-date. A dialog request generation keeps
  older responses from replacing the most recently requested presentation, and
  close invalidates pending dialog opens; neither operation disables the other.
- About's diagnostic export owns one in-flight save/export and reports through
  shared feedback. Cancelling the save dialog invokes no backend command; teardown
  suppresses late dialog/backend results and skips feedback while still clearing
  in-flight state only for the mounted panel.
- Roll optimistic switches back when the backend save or OS synchronization fails.
- Privacy pause hydration subscribes before fetching status and ignores a snapshot when a newer pause event has arrived. Event payloads are validated `{paused, pauseUntilMs, skipNextCapture}` objects; a failed initial status read retains a retry gate; teardown suppresses late loads and releases even a late listener registration. The column card keeps the toggle switch as its first button, then offers timed pause buttons (15/30/60 minutes via `pause_privacy_for`) and a one-shot skip-next toggle (`set_skip_next_capture`); status text shows active, paused, or `Paused until HH:MM`, and timed-pause expiry clears it through the shared event.
- `SensitiveContentSettingsPanel` keeps pattern drafts separate from saved privacy settings. A save response updates only the submitted field; pattern normalization replaces the editor only if its text is unchanged since submission. Toggling local-only must never reset the pattern draft. The panel describes the always-on built-in detectors (Luhn card numbers, common API key prefixes, JWTs) and exposes the editable supplementary regex list. The auto-clear clipboard select (`capture.auto-clear-clipboard`, options off/1/5/15/30 minutes) renders only after the privacy load gate resolves, persists through `setPrivacySettings({ autoClearClipboardMinutes })`, updates only that field from the response, and keeps the previous value on failure. It is disabled while saving or outside the desktop runtime and, on non-Windows desktops, shows the shared `.settings-platform-note` explaining that automatic clearing is Windows-only.
- `LocalApiSettingsPanel` gates all three cards on `get_local_api_settings` and shows a retry on load failure. The toggle calls `set_local_api_enabled` and only updates endpoint/state after success; failure keeps the previous state and reports feedback. Token copy uses `writeClipboardText`; reset owns an `AbortSignal` for its confirmation dialog, cancels the confirmation on unmount, keeps the old token on failure, and ignores late load/toggle/reset results after teardown.
- Keep restart-required state explicit for path/config changes that do not apply live.
- StoragePathsPanel's editable data-directory draft survives older configure or
  restore replies. The next-launch summary always reflects the saved response;
  the input adopts its normalized path only while the submitted draft is unchanged.
- Path-save completion in StoragePathsPanel checks lifetime before updating
  panel state or shared feedback, including failures. Teardown leaves already
  submitted directory/configuration work in the backend.
- History-limit saves in StorageLimitsPanel check lifetime before publishing
  failure feedback. One save stays in flight while later edits coalesce into a
  latest snapshot, so an older completion cannot overwrite newer fields; teardown
  lets an already submitted backend write finish without presenting its result
  in the next settings section.
- StorageToolsPanel database repair and search-index rebuild use the same
  lifetime boundary: teardown ignores late success/failure state and shared
  feedback, while the already submitted backend operation continues.
- TransferPanel import/export and its nested BackupPanel create/preview/restore
  actions follow that lifetime boundary as well: teardown discards late format
  loads, preview state, warnings and shared success/failure feedback without
  cancelling work already submitted. BackupPanel validates encrypted create
  password/confirmation locally, clears password state after create/validate/
  restore and on unmount, and drops an encrypted preview when its restore
  password changes. Only the backup file is encrypted; local history, index,
  previews and restore staging in the managed folder stay plaintext.
- `AutoBackupPanel` (`storage.auto-backup`, rendered by `TransferPanel` after
  `BackupPanel`) gates all controls on `get_export_config` with the shared
  reading/failure+retry states and keeps its `export-config-changed` listener
  registered before the initial load; teardown releases even a late listener
  registration and ignores late load/save/run results. Controls auto-save
  through `set_export_config` via one FIFO queue: enable, interval and keep-count
  changes save immediately, directory and password inputs save on blur/Enter,
  the folder picker saves the chosen path, and blank password input keeps the
  stored password. The password is write-only (placeholder reflects
  `hasPassword`, cleared after a successful save unless edited again) and the
  backend never returns it. Enabling validates a non-empty directory and a
  stored or drafted password locally before saving; backend save failures map
  stable messages to localized feedback and roll back only drafts still equal
  to the submitted values while keeping the password draft. “Back up now” saves
  pending edits first, calls `run_auto_backup_now` through the shared Backup
  operation slot, reports `backup.autoRunSuccess` with size and path, and
  reloads config on success or failure so last-run status is current. Worker
  events refresh only `saved` run metadata, leaving unsaved drafts untouched;
  the last run line shows success/failed plus mapped failure detail, and the
  next run line shows while enabled.
- IconCacheSettingsPanel applies the same boundary to cache listing, deletion,
  replacement and the image picker. A dialog that resolves after teardown must
  not start a replacement from the disposed panel.
- SyncPanel checks its lifetime after config load/save, connection test,
  manual sync and namespace rotation. Teardown suppresses late shared feedback,
  local status writes and post-rotation reload work; backend operations already
  submitted still run to completion. A save queued but not started after
  teardown is skipped. It registers its `sync-run-finished` listener before the
  initial config load and unregisters it on destroy; events arriving after
  teardown are ignored. An automatic-run event updates the run status, pending
  and skipped counters and reports localized success/partial/failure/cancelled
  feedback; a manual-run event only refreshes those fields because
  `handleSyncNow` owns that feedback. While the provider is S3 without a stored
  or drafted encryption password, a confirmation toggle (`sync.plaintext-confirm`)
  controls `allowPlaintextUpload`; Sync Now stays disabled and a warning note is
  shown until it is enabled, and the backend's plaintext rejection maps to the
  same localized note. Last-run skipped resources appear in the Sync Now card
  with a note pointing at the Advanced image/file limits.
- OcrSettingsPanel applies the same late-result boundary to detection saves,
  model application and engine changes, including their failure reloads and
  parent feedback. All three writes pass through one panel-local FIFO; detection
  saves snapshot the current thresholds only when their turn starts, so rapid
  changes cannot race or restore an older value. Its 2-second task poll uses a
  separate in-flight flag, so polling cannot suppress the full status reload that
  follows a model apply, install, or engine change; the poll also avoids writing
  its busy flag after teardown. Overlapping full refreshes use a generation
  counter: only the newest request may publish configuration/status, report a
  failure, or clear loading, so an older snapshot cannot replace the saved state.
  Its failed-task list loads only when the failed count changes (not on every
  2s poll), has its own generation/lifetime guard, keeps the list on retry
  failure, clears it when the count reaches zero, and suppresses late list/retry
  results after teardown. Retry All remains available even when the list load
  failed.
- SourceMappingSettingsPanel also checks its lifetime after initial load, save
  and authoritative refresh. It hydrates the editor only from the refreshed
  shared cache and publishes success/failure feedback only while mounted.
- SyncPanel serializes every config save, including saves requested by a
  connection test or manual sync. The backend rejects an overlapping
  `set_sync_config` while a sync operation holds the process lock, so queued
  snapshots must be written in order and the later action must wait for them.
  Credential inputs clear only the draft submitted by that request; a newer S3
  secret or encryption password typed while it is in flight remains for the next save.
- Database repair feedback uses the shared English/Chinese storage keys with
  placeholders, including page/free counts, integrity diagnostics and errors;
  do not concatenate English UI text inside the panel.
- State a platform limitation in the panel, not only in the README. Read the authoritative
  `get_runtime_info` capability (`capabilities.globalShortcut`,
  `capabilities.quickPaste`) rather than inferring from `operatingSystem`:
  the capability is what the backend actually compiled, and it is the field
  `platform_info.rs::capabilities_for` keeps honest. Default the flag to
  "supported" and narrow it once the answer arrives — native support flags describe the compiled backend; Wayland global shortcuts
  can become available only after portal authorization. `KeyboardSettingsPanel`
  uses `globalShortcutUnsupported` in the Global category and
  `quickPasteUnsupported` in the Item category (the quick-paste action's category).
  Refresh runtime info when revisiting the panel rather than caching a denied portal state forever.
- Hydrate async-loaded values before the control renders (shared store or load gate); never leave a placeholder default in the control. See [Never bind a control to an async placeholder default](#never-bind-a-control-to-an-async-placeholder-default).

## Settings search

`src/lib/settings-search.ts` owns searchable setting-card metadata and targets; `src/lib/settings-navigation.ts` owns the target types and navigation paths; `src/lib/components/settings/settings-search-controller.svelte.ts` owns the dialog's query state, filtered result list, card lookup, and highlight jump. When adding, renaming, or moving a setting card:

1. update the panel and translations;
2. update settings-search metadata/section routing;
3. ensure the target card exposes searchable text through its heading/description/label;
4. for cards whose heading text cannot reliably match the search title (generic/renamed labels, cards outside `.settings-scroll`, or panel-level targets), set `data-settings-search-id` on the card to the search item id — `findElement` in `src/lib/components/settings/settings-search-controller.svelte.ts` prefers this id lookup, then falls back to heading/text matching, then to the section header;
5. verify result navigation selects the correct section and highlights the intended element;
6. update item count/search result behavior if the card uses a nonstandard container.

Panels that render cards only after async/conditional data (e.g. keyboard config, statistics metrics, tags) are handled by a retry poll in `openResult`; keep the target card mounted while loading so it is locatable.

The three Cloud tabs (`sync_cloud`, `sync_advanced`, `sync_s3`) are indexed in `settings-search.ts` through `sync.*` entries (`sync.provider`, `sync.encryption`, `sync.auto-sync`, `sync.auto-interval`, `sync.now`, `sync.resource-gc`, `sync.segment-max-entries`, `sync.max-image-bytes`, `sync.max-file-bytes`, `sync.test-connection`, `sync.endpoint`, `sync.remote-path`, `sync.s3-region`, `sync.s3-bucket`, `sync.s3-access-key`, `sync.s3-secret-key`, `sync.rotate`), each pointing at the tab that renders it. `SyncPanel` tags the matching cards via the entry components' `searchId` prop or `data-settings-search-id`; `SyncPanel.test.ts` locks the id set per tab and `settings-search.test.ts` locks section routing plus English/Chinese alias matching.

Panels with internal sub-tabs drive the visible sub-tab from dialog-owned state so a search jump lands on the right one:
`StatisticsSettingsPanel` receives `activeTab`, and `FontSizeSettingsPanel` receives `fontSection` plus
`onselectfontsection`. The matching sub-tab travels on `SettingsSearchTarget` (`statisticsTab`, `fontSection`),
`resolveSettingsSearchItems` must forward it, and `openSettingsSearchResult` must apply it before locating the
target; otherwise the jump opens the panel's default sub-tab and the highlight misses.

## Shared versus panel-specific CSS

Shared base classes belong in `settings-shared.css`, which is imported globally by `src/routes/+layout.svelte` for both modal and standalone settings, as well as shared main-page controls. Panel-specific examples include theme color inputs/presets, keyboard binding chips, font numeric inputs, general sort-rule controls, and the ignored-app transfer board.

Reuse the `ColorField.svelte` component for the color-picker + HEX text pair instead of copying the two inputs and their validation into another panel; pass `compact` for the icon-color row sizing. The `.readonly-hint` note belongs in `settings-shared.css`.

Search inputs use the shared `SearchField.svelte` component: pass `width` for a fixed-size field (tag management), `margin` for the ignored-app transfer columns, or `sidebar` + `fill` + `clearLabel`/`onclear` for the settings-shell search; do not restyle the field locally. The `.visually-hidden` label rule and search-field styles live in `settings-shared.css`/the component.

Before adding CSS:

1. search `settings-shared.css`, the parent shell, and sibling panels for the same primitive;
2. use existing `--settings-*` and theme variables;
3. avoid redefining header/card/toggle/slider/feedback rules in a child;
4. if an existing child duplicates them, do not copy the duplication—record or address it as a narrow refactor;
5. test standalone and parent-composed rendering when `showHeader` or sizing is affected.

## Form details

- Hide number spin buttons when the control is visually a plain value field.
- HTML `min`/`max` attributes never block typed values: clamp numeric state at
  save time (before the invoke) so the input shows the value actually
  persisted, and keep the backend setter as the authoritative clamp.
- Use the shared `CustomSelect.svelte` component for all dropdowns; do not use native `<select>`/`<option>`. Pass `value`, `options` (`{value,label,disabled?}`), and `onchange`; pass a `className` for per-use layout, and adapt the trigger button when a layout override previously targeted `.settings-select` (use `:global()` + `.settings-select` descendant in a component scope).
- Use `DatePicker.svelte` for date fields; do not use native `<input type="date">` (its picker language follows the webview/OS rather than the app locale).
- Keep tabular numeric labels stable and non-shrinking.
- Let long labels/paths/numbers shrink, wrap, or ellipsize without overflowing the card.
- Use semantic status colors through variables and `color-mix`.

## New or changed setting checklist

1. Update `GeneralSettings`, defaults, normalizer/range, nested cloning, and browser migration behavior.
2. Update Rust `GeneralConfig` explicitly when backend behavior/defaults should be typed; do not rely on flattened extras accidentally.
3. Add/update panel UI using the approved shell and shared primitives.
4. For any value loaded from the backend, hydrate before render using a shared store or a load gate; do not seed a control with a placeholder default that the fetch later overwrites.
5. Apply live document/window/worker behavior or clearly mark restart-required behavior.
6. Update English, Chinese, and typed i18n shape.
7. Update settings-search metadata.
8. Add tests for normalization/persistence and backend behavior.
9. Update `settings-reference.md`, `data-contracts.md`, and style references when applicable.
10. Run static/build checks plus rendered dark/light/custom and narrow-window verification when visual.
