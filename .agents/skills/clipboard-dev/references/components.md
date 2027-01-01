# Frontend Components

Read each component's current `Props` interface before changing a call site. This reference records ownership and invariants, not an exhaustive signature snapshot.

## Main workflow components

### `ClipboardCard.svelte`

Active list rows may be summaries (`contentLoaded: false`). Editing awaits the route's
hydration before initializing its draft; paste/detail hydrate through their owners, while
native default text/link copy reads the complete record directly in the backend.
Format actions use `hasHtml` so omitted rich-text bodies do not hide an available operation.
A first drag of a summary cancels and requests hydration; retry uses complete plain/HTML data.

Owns one list item: text/link/image/file rendering, source metadata, quick/content actions, context-menu actions, inline editing, favorite/delete/restore/copy/detail/plain-paste/format-paste/clean-paste/transform callbacks, card layout, and measurement reporting. Text/link context menus also include a `transform` submenu (trim, strip URL tracking parameters, JSON format, Base64/URL encode/decode, uppercase/lowercase) that emits `ontransform(id, operation)` through the same controlled callback path. Quick-action detection, its kind-deduped display list, and the date popover live in `src/lib/components/card/quick-actions.svelte.ts`.

Key contracts:

- The route owns collection state and persistence decisions; the card emits controlled callbacks keyed by item ID.
- Favorite, title, tag, soft-delete and restore saves use the route's shared `item-mutations.ts` queue.
  Pending field edits project over confirmed metadata/membership; same-row writes (including
  batch favorite/soft-delete/restore) are ordered, while disjoint rows can save concurrently. Failure
  removes its own pending edit instead of restoring an older optimistic snapshot.
  Canonical records from events and accepted list/search pages supersede sent
  edits, including same-valued fields; unsent local intents remain projected.
  Membership is confirmed only by explicit deleted/restored IDs or the accepted
  page's active/bin query. Content DTOs omit that receiver-owned flag. Failed
  restores clear paging suppression and reselect only still-recycled rows;
  failed deletes reselect only still-loaded active rows. Permanent/hard removals
  keep their independently scoped removal snapshots.
- During bulk selection, `HistoryList` derives each selected row's 1-based position from
  `selectionOrder(selectedIds)` and passes it as `selectIndex`; `ClipboardCard` renders that
  insertion-order position as a non-interactive paste-order badge (primary-text numeral on a 22% selection tint, so it stays AA in both palettes). The main route's shift-click
  range builds that `Set` through `utils/store/selection-range.ts::shiftSelectionIds`, which walks
  from the click anchor toward the shift-clicked row (both ends inclusive) and clamps an anchor
  older than the live filtered list. Upward ranges therefore number from the anchor downward
  (6..1 down the list), while downward ranges number 1..N; bulk copy/paste consume the same
  insertion order. Mounted coverage lives in `routes/main-shift-selection.test.ts`.
- Inline editing is authoritative on the route's single `editingId` plus its draft, both passed down through
  `HistoryList` as the `editingId` and `editDraft` props. The card derives its open state from
  `editingId === item.id && editDraft != null` and reports keystrokes through `oneditingdraftchange`, so two
  cards can never both edit and the uncommitted draft survives the card unmounting (filter change, virtual
  scroll) instead of being discarded with the component. Saving, cancelling, save-as-new, and Escape all
  clear the route draft together.
- Async editor entry has a request generation: a late hydration cannot replace
  a newer editor/draft or reopen one after cancel/unmount. Save completion closes
  only the editor generation it started with, retaining a newer draft while still
  applying the successful saved record's own update.
  Save replies patch the record only while the immutable row captured at save
  entry remains current. A later content event or saved edit owns its body/hash
  and media paths; the older reply must not replace them. Desktop save commands
  broadcast the canonical record, including changes skipped by this reply guard.
- `onheightchange` plus `heightMeasurementKey` feed virtual scrolling. Re-measure whenever visible content, card layout metrics, action/meta visibility, title state, or line limits can alter height.
- Resource previews use `convertFileSrc`; source app icons are resolved from the managed `iconsDir` store using the icon key, not an arbitrary full path.
- Card action order and context-menu behavior must stay aligned. Reuse the same callback path rather than creating a second implementation. Exception: while the card is in inline-edit mode and the editor has a text selection, the context-menu `copy` writes that selection to the clipboard (`writeClipboardText` + toast) instead of emitting `oncopy(item.id)`; with no selection it still emits `oncopy`.
- Image/file copy, detail, fullscreen, save-as and first drag attempts may target an unmaterialized remote record. The route owns the async materialization decision; the card calls the controlled `oncopy`/`ondetail`/`onimagefullscreen`/`onsave` callbacks, and an initial drag without a local path calls `onmaterialize`, cancels that drag, and succeeds when the user retries. Hover/focus must not fetch the body resource.
- Double-clicking a card calls `ondblclickpaste(item.id)` when the `doubleClickPaste` prop is true (route-side smart paste: format/plain text, image, file), otherwise it falls back to `ondetail`. Keep this toggle in sync with the `general.doubleClickPaste` setting.
- A mouse click must leave keyboard ownership on the card `div` (`role="option"`, `tabindex="-1"`), never on the full-size `.card-select` overlay `<button>`. `handleCardSelect` refocuses the card under `suppressFocusSelect` so the resulting `onfocus` does not re-run `onselect` (it would clobber the shift-click anchor). Otherwise `isActivatableKeyboardTarget` reads the focused button as an activatable control and Space/Enter activate it instead of firing the item shortcuts, so "click a row, press Space" never opens the detail panel.
- Card layout dimensions come from `GeneralSettings` (the `card*`/`search*` fields are the always-on default sizing), and must remain aligned with `virtual-scroll.ts` and route height calculations.
- Tag chips share the title/file text line (right-aligned, `flex: 0 0 auto`), so adding tags does **not** add a new row and must not change card height. Chips render through the shared `TagChip.svelte` component (compact + hover-reveal remove); right-click `Add tag` toggles an inline input; a chip's `×` removes the tag via `onsavetags`; clicking a chip calls `ontoggleTagFilter`; right-clicking a chip calls `oneditTag(tag)` so the route can open `TagEditDialog` for that tag. Keep tag height changes out of `estimatedCardHeight`.

The main search view always follows backend sort rules. Capture/content/membership changes and completed background indexing invalidate its request generations; usage does so only for a last-used sort rule. Desktop copy hooks do not directly promote search/cache IDs.

### Float panel row operations

The float route reads immediately for fast startup, then refreshes after all three
history listener registrations settle. This recovers capture, mutation and import
changes missed before the native listeners became active. Registration failures
are logged and still permit the refresh; teardown releases late registrations and
prevents further reads. Request generations discard an older first-load snapshot.
Mounted route UTs delay the actual event-registration promises to cover that gap.

Float deletion follows `generalSettings.useRecycleBin`: soft delete while enabled, direct active-record deletion while disabled, using the same services and backend favorite protection as the main route. Failed or rejected deletions retain the row and show failure feedback.

Favorite and delete success replies patch/remove only the immutable row captured
at request entry, while it remains current. Backend commands broadcast before
replying; later events, reloads or completed actions own the newer row, so an old
reply cannot undo a subsequent favorite change or hide a restored record.
Favorite IPC rejections and false results show the same localized failure toast
and retain the current row for retry; click dispatch must not leak a rejected promise.

`src/routes/float/+page.svelte` tracks in-flight copy and copy/paste actions with a reactive set of item IDs. Each row remains disabled until its own request completes; starting or finishing another row's operation must not release that guard. The default `copyPaste` click action hides the panel through its own `WebviewWindow` handle once `pasteClipboardItem` returns a non-`failed` outcome, and stops `Escape` (unless already handled) the same way; a `failed` paste keeps the panel open for retry. The mounted route tests in `src/routes/float/float-page.test.ts` cover concurrent completion, cross-window history reconciliation, and both hide/keep-open outcomes.

The `detail` click action shows the main window and sends `clipboard-open-detail` with the view record. The main route reuses its detail/materialization path even when that record is absent from its current history filter; opening details must never overwrite the clipboard. `src/routes/main-detail.test.ts` mounts the real main route and verifies that a float-only record opens without being added to history.

Pending detail hydration keeps a request-scoped snapshot for float-only records;
capture/item/tag events update it, and delete/invalidation events cancel it even
before it enters the item store. Known rows are reconciled against their latest
store value: hydration adds body fields only when the returned hash matches and
preserves newer metadata/full content. A removed row cannot be reinserted by a
late response. Closing, switching requests and unmounting invalidate completion.
Media materialization replaces a record only while its original immutable store
object remains current; an intervening edit/deletion discards the response and
leaves the current row available for retry. Mounted tests exercise delayed text
and media responses with edits, favorites, deletion and float-only events.

### `CardActions.svelte`

The card's hover-revealed action row plus the quick-copy shortcut badge. Props: `item`, `index`, `quickCopyBadgeAlwaysVisible`, `contentActions` (the deduped quick actions), `dateViewIso` (for the date popover's `aria-expanded`), `canEdit`, `canRestore`, and `onquickaction`/`onrunaction`/`onsaveas` callbacks. It owns the `.actions`/`.actions button`/`.shortcut` base styles; `ClipboardCard` keeps the reveal/visibility rules (`.clip-card:hover :global(.actions)` etc.) and the narrow-width `:global(.actions) { display: none }` because they key off card state. The action-id union lives in `types/clipboard.ts` (`CARD_ACTION_IDS`/`CardActionId`) so the row and the card's context-menu handler stay in sync. The delete button (and the context menu's destructive delete item in `ClipboardCard.svelte`) is hidden for active favorites but stays available for recycled rows (`!item.favorite || item.deleted`), because a favorite in the recycle bin must still be permanently deletable as a single row. Button hover uses `--warning-text` and the favorite button's `.active` state uses `--favorite-color` (the built-in colored star resolves the same theme-aware value through `AppIcon`). The quick-copy badge prints the built-in `Ctrl+1`-`Ctrl+9` default chords (the literal Control key on every platform) instead of the macOS Cmd glyph; it is a static label and does not follow a rebind of `quickCopy<N>`.

### `CardDateDialog.svelte`

The date quick-action popover. Props: `dateView` (`{isoDate, formattedDate, label}` or null) and `ondismiss`. It owns the `<dialog>` element and opens/closes reactively from `dateView` (so the parent only sets the payload), plus backdrop-click/Escape/close-button dismissal. The card no longer holds the dialog ref or a `tick()` dance.

### Height calculation contract

Card height for virtual-scroll positioning and fixed-height rendering is governed by a **single canonical function** in `+page.svelte`:

```
estimatedCardHeight(item)   →  total occupied height (content + cardGap)
cardHeightFor(item)  →  estimatedCardHeight(item) - cardGap   (CSS height for compact cards)
virtualHeightFor(item)      →  measuredCardHeights[item.id] ?? estimatedCardHeight(item)
```

Rules:

- **`estimatedCardHeight`** is the single source of truth. It handles all item kinds (text, link, image, file). The returned value always includes `cardGap`.
- **`cardHeightFor`** delegates to `estimatedCardHeight - cardGap`. Do not add independent logic to this function.
- **`virtualHeightFor`** is the virtual-scroll estimator. It checks `measuredCardHeights` (populated by `ClipboardCard`'s `onheightchange` ResizeObserver) first, then falls back to `estimatedCardHeight` (or `editHeight` for the card being edited).
- Any future height-affecting change (new item kind, new layout option, layout metric) must be implemented in `estimatedCardHeight` only. The other functions will stay consistent automatically.
- `itemHeight()` in `virtual-scroll.ts` is a shared helper used internally by `estimatedCardHeight` for text/image formula computation. It must match the card formula so that `estimatedCardHeight - cardGap` equals the CSS height set on `ClipboardCard`. All kinds share one contract: the `*Height` settings are content heights and `cardPaddingTop`/`cardPaddingBottom` expand the estimated card height externally.

### `DetailPanel.svelte`

OCR polling maps both full text and original-image `OcrTextBlock[]` into the item store.
The optional `searchQuery` prop highlights matching blocks in `DetailImagePreview`.
`DetailOcrTab` owns a selection of block indices, resets it when records/blocks change,
and copies selected blocks in engine reading order. `OcrImageOverlay` aligns clamped
percentage rectangles with the actual image box; no coordinates are recomputed from thumbnails.
Polling observes the scalar OCR status as well as item ID, so manual regeneration restarts
polling after a terminal result. Engines without blocks keep the plain-text fallback.

Owns overlay/split detail rendering, resource metadata display, OCR status/actions, detected-content actions, code/Markdown preview, editing, rename/duplicate/save-as-new, file actions, and copy/plain-paste/format-paste/clean-paste callbacks. In overlay (modal) mode it traps Tab focus via `#lib/utils/keyboard/focus` (`trapTabFocus`) and restores focus to the trigger element on close; split mode deliberately does neither.

Image fullscreen is delegated to `ImageFullscreenOverlay.svelte` via the `onimagefullscreen` callback; DetailPanel no longer owns the fullscreen viewer or WebviewWindow lifecycle.

DetailPanel subcomponents (split out of the 2100+ line panel):

- `DetailEditActions.svelte` — the save / save-as-new / cancel row shared by the code, markdown and plain-text edit modes. Props: `onsave`, `onsaveasnew`, `oncancel`; owns its scoped styles.
- `DetailOcrTab.svelte` — the OCR tab: regenerate/copy actions, status dot, result `<pre>`, pending/failed/empty states. Props: `item`, `onocrupdate`. Owns the regeneration request, the transient feedback message and its timer, and routes OCR patches through `onocrupdate` so all four item copies stay in sync.
- `DetailFilePreview.svelte` — the file preview: multi-file tree, single text-file content preview, loading/failed/unavailable states, and the fallback icon/name/size. Props: `item`. Its `utils/content/file-preview.ts` loader requests a 512 KiB prefix plus one truncation byte via Range and caps retained stream bytes even when Range is ignored. Path/type changes and unmount abort pending fetch/read work; unrelated item edits preserve the current request. Empty-file 416 responses are recognized by `Content-Range: bytes */0`.
- `DetailDetailsTab.svelte` — the details tab: metadata rows, file metadata + multi-file selector, image/resource paths, raw metadata `<details>`, and the special-marker list with filters. Props: `item`, `kindLabel`. Owns marker extraction, formatting helpers, the selected file index and the marker filter; the `.ocr-badge` rules live here with the details row that uses them.
- `DetailTagsTab.svelte` — the tags tab: the add input/`+` pinned as the tab's first row, then one `TagChip` row per tag with a trailing remove button and an empty state. The column fills the panel's scroll body (`.tags-tab { height: 100% }`) so the add control never scrolls away and only `.tags-list` scrolls (`flex: 1; min-height: 0; overflow-y: auto; align-content: start` keeps short lists hugging the input). Props: `item`, `tagColors`, `onsavetags`. Owns the tag draft and calls `onsavetags(id, tags)` (full replacement); reads/writes `item.tags`.
- `DetailImagePreview.svelte` — the image preview (image or dimension placeholder) with the hover fullscreen button. Props: `item`, optional `onimagefullscreen`.

Key contracts:

- `item` may be null and `mode` is `overlay` or `split`.
- Detail content saves capture record ID, edit session and raw draft. Success
  closes only that unchanged draft/session; switching records, cancel/reopen,
  or later typing preserves the new draft. All content-edit entry/cancel paths
  share the same session counter. The mounted probe verifies delayed saves and
  normal completion; these guards do not change the panel's visual structure.
- Async OCR listeners must be unregistered when the item changes, the panel closes, or the component is destroyed.
- Keep resource metadata parsing consistent with `services/clipboard/mapping.ts` and backend `resource_metadata.rs`.
- The manual code-language override lives in `metadata_json.codeLanguage` (written by `set_item_code_language`, parsed by `parseCodeLanguage` in `mapping.ts`). The editor language dropdown starts from the stored value and reports changes through `oncodelanguagechange(id, language|null)`; `null`/empty clears the key, and read-only `CodePreview` applies the same override.
- The detail panel tabs are Preview / Details / Tags, plus OCR only for `kind === "image"` rows (OCR is captured from clipboard images, so text/link/file rows have no meaningful OCR state and must not show the tab). The Tags tab (`DetailTagsTab`) is a second-level group of the panel, not a row inside the Details tab: one `TagChip` per row with a remove button plus an inline add input above the list that calls `onsavetags(id, tags)` (full replacement). It reads/writes `item.tags`.
- All three edit modes (code, Markdown, plain text) use the shared `CodeEditor.svelte` (contenteditable with line numbers, live syntax highlighting via the highlight.js-backed tokenizer in `utils/content/code-tokenize.ts`, caret-line highlight via the backdrop, `EditableContextMenu` on right-click, and a persistent WRAP toggle — the gutter measures per-line offsets so numbers stay aligned in wrap mode; a trailing break is mirrored with a display-only zero-width space (`normalizeTrailingBreak`) so Enter at the end renders its line box immediately, and the gutter/backdrop count it via `content.split("\n")`; fills the detail body edge-to-edge via `.edit-fill` negative margins — no inline preview pane); code mode passes `onlanguagechange` so the toolbar language chip becomes a manual selector (AUTO + the display names mapped to highlight.js grammars in `code-tokenize.ts`) — Markdown and plain-text edit sessions offer the same selector, defaulting to `markdown`/`text` and honoring the stored per-item override; when no override exists Markdown passes `language="markdown"`, plain text `language="text"` — both map to `plaintext`, so plain prose gets no code highlighting.
- The preview action row (`.detail-actions`: copy / copy-path / locate / open-folder / copy-filename / plain|format|clean paste) is hidden while `editing`, so the editor plus its save/save-as-new/cancel row are the only controls shown.

`CodeEditor` owns its trailing-break marker as a separate non-editable, aria-hidden
span. Content extraction excludes only that node by identity; real U+200B characters
in the draft or pasted text are preserved. Initial caret placement ends before the
marker, and continuing a trailing line removes the display node without saving its
character. The mounted detail tests cover real-character retention, continuation,
and the existing trailing-line display behavior; native browser composition and
undo still require runtime checks.
Copy/cut selections use the same display-node ownership: `CodeEditor` supplies
`EditableContextMenu`'s optional `readSelectedText(range)` projection and intercepts
native copy/cut only when its owned marker is selected. It writes clean plain text;
native cut prefers the browser's undo-aware delete command with a selected-range
fallback. Ordinary editors and selections keep their existing behavior. Failed
context-menu writes retain the draft. The focused editor UTs verify output, real
U+200B retention and selected deletion; native clipboard/undo remain runtime gates.

`CodePreview` bounds tokenization/rendering at `FILE_PREVIEW_LIMIT` UTF-16 code
units, cutting back to a line boundary where possible. Whenever it omits content,
it renders the localized `detail.codePreviewTruncated` status in the existing
`.code-truncated` style. Its notice says partial preview without promising a byte
count; the full detail body remains available to copy/edit owners. Mounted tests
cover the exact cap, omission, locale changes and notice removal on shorter content.

Find-in-detail searches preview text while excluding `data-find-ignore` subtrees.
`FindBar` marks its whole control surface, and `CodePreview` marks line numbers,
language and truncation labels. The DOM highlighter must not mutate/count these
Svelte-owned labels. Mounted tests cover numeric code searches, language labels
and requerying a digit present only in the previous match counter.
Literal queries use Unicode case-insensitive matching on original DOM text so
length-changing lowercase mappings (such as U+0130) cannot shift highlight offsets.
Regex metacharacters are escaped; queries remain literal. Mounted tests verify
exact highlighted strings, repeated dotted-I matches and unchanged source text.
Inline DOM nodes within one rendered block are searched as one text run. Code
lines declare `data-find-block`; paragraph/list/heading/pre/div boundaries and
breaks/media separate runs. A phrase split by syntax or Markdown spans counts
once and gives each fragment the same `data-find-match` ID; navigation highlights
the whole group and scrolls its first fragment. The ordered match/part scan avoids
comparing every match with every node. Mounted tests cover phrase navigation,
wrap-around and separation of distinct code lines/paragraphs.

### `TagEditDialog.svelte`

Modal edit dialog for a single tag, opened from the main route by right-clicking a tag chip on a `ClipboardCard` (`oneditTag`). Props: `tag: string`, `color: string` (current registry color, empty when none), `onclose: () => void`. It lets the user rename the tag (Enter commits, conflict-checked against `listAllTags()`) and pick a color from an 8-column swatch grid (two rows): row 1 holds 8 presets, row 2 holds 7 presets plus a final custom `<input type="color">` picker — 15 shared presets total (kept in sync with `TagManagementSettingsPanel`, whose compact per-tag row opens a `.popover-surface` color popover holding the same 15 presets plus an identical custom `<input type="color">` swatch). The custom color is stored per tag (`setTagColor(tag, value)`), not shared; the custom swatch renders the current tag's own custom color when one is set, otherwise a rainbow gradient, and the hidden input defaults to the tag's current hex (or `#5c7cfa`). Clicking the already-active preset clears the tag's color (toggle, matching the settings panel), so no separate "none" swatch exists. All actions call the tag-management commands in `services/clipboard.ts` (`renameTag`, `setTagColor`) and then emit `tags-changed` with the same `TagsChangedPayload` contract the settings tag panel uses, so the route's existing `tags-changed` listener reconciles items, filters, and colors. Tag deletion stays in the settings tag panel; this dialog has no delete button. The dialog is a native `<dialog>` with `showModal()`, closed via Escape, backdrop click, or the close button; its name field is the title row (no separate header) so the modal stays compact.

Main-route Escape order (all of it inside `utils/keyboard/keyboard-actions.ts::resolveKeyAction`, which the route's single `svelte:window onkeydown` handler runs): an already-prevented press, card inline editing, image fullscreen, the tag edit/saved-search dialog, or an open card context menu owns the keyboard (the route returns `none`), then a focus in the detail panel's editor (that surface keeps the key), then bulk selection (cleared via the `clear-selection` action, the same handler as the Backspace binding; editable targets such as the search box are exempt so they clear their query first), then the detail panel (closed by `DetailPanel`'s own window handler), then an active `tagFilter` (cleared via `toggleTagFilter`), then window hide. The route has no capture-phase keydown listener: a capture-phase selection clear and the bubble-phase hide branch both ran off one keystroke, which is exactly the "Escape exits multi-select and hides the window" bug, so the whole chain lives in the decision table where it is unit-tested.

Main-route group switching and navigation are configurable: the route loads `conf/keyboard.json` (via `getKeyboardConfig`) on mount and on window focus, and applies the backend's `keyboard-config-changed` broadcast as soon as the settings window saves (older in-flight reads are discarded by a request id). `filterShortcutBindings` maps each `switchFilter<N>` action to `filters[N-1]` (default `Alt+<N>`); `navigationBindings` maps `moveSelectionUp`/`moveSelectionDown` (default `ArrowUp`/`ArrowDown`) and `switchFilterNext`/`switchFilterPrev` (default `Alt+Arrowright` and `Alt+Arrowleft`; `Tab` stays native for focus navigation) to the matching handlers; `toggleFloatPanel` (canonical default from `keyboard-defaults.json`, empty disables) opens the float panel through the same pure decision table. Both are matched with `shortcutMatchesEvent`, so the settings panel's "切换" group actually drives runtime behavior (an action configured to empty disables that binding). An absent action falls back to its default. Filter-tab `title` hints show the first configured `switchFilter<N>` binding; see `data-contracts.md` for the canonical shortcut format and `hotkey-architecture.md` for the registries and add-shortcut flow.

Item-action shortcuts (copy/delete/favorite/tag/detail/save/select-all; canonical defaults `Ctrl/⌘` + `C`/`D`/`G`/`T`/`E`/`S`/`A`, plus `Space`; `Enter` belongs to the `quickPaste` action and resolves to `quick-paste`/`bulk-paste` before this block; favorite's old Ctrl+F default moved to Ctrl+G and is migrated on load) are resolved by the pure `utils/keyboard/keyboard-actions.ts::resolveKeyAction` table against the user's configured chords (route `itemShortcutBindings`, absent falls back to `keyboard-defaults.json`, empty disables; unit-tested in `keyboard-actions.test.ts`) and executed by the route's `executeKeyAction` switch. Priority order inside the table is load-bearing when custom chords overlap. Editable targets (search box, detail editor, dialog inputs, contenteditable) return `none` before the item-action block, so item chords never fire while typing: Ctrl+C copies the selected text natively and Ctrl+D/G/E/T/S stay native editor keys (the former `isItemActionShortcut` punch-through list is gone). The `quick-paste` and `Space` branches additionally skip when `isActivatableKeyboardTarget(event.target)` matches (`button, a, link, select, summary, label`, plus `role="tab"/"menuitem"/"button"/"link"/"checkbox"`) so native controls keep their keyboard activation, and the plain (unmodified) `quick-paste` chord additionally keeps Enter native inside editable targets; history cards keep theirs because they are divs with `role="option"`, which is deliberately absent from that selector. The target guards live in `utils/keyboard/keyboard.ts` (`isEditableKeyboardTarget`, `isActivatableKeyboardTarget`), covered by `keyboard.test.ts`.

`TagEditDialog` serializes rename and color saves in submission order. Each rename
captures its submitted draft, reads the confirmed source name when its turn starts,
and emits that immutable old/new pair after success; later typing retains its draft.
Color writes wait for earlier renames and use their confirmed name. Closing the
dialog cancels queued work and pending read-only conflict checks, while already
sent successful mutations still broadcast to other windows without late UI feedback.
A zero affected-record count remains a valid registry-color rename. Mounted
`TagEditDialog.test.ts` verifies these cases with synthetic IPC and events.
Rejected, false and null color-save results retain the confirmed swatch and show
the localized save-failed toast while mounted. They emit no success event and
leave the queue available for retry; late failures after closure have no UI feedback.

### `ImageFullscreenOverlay.svelte`

Shared fullscreen image viewer for both in-app overlay and desktop Fullscreen API modes. Renders at `z-index: 200` with zoom, pan, drag, double-click reset, and Escape/close-button dismissal. Uses `window.addEventListener("keydown", ..., true)` in capture phase with `stopPropagation` to intercept Escape before other handlers.

Key contracts:

- Props: `filePath: string`, `opacity: number` (0–1), optional `mode: "overlay" | "desktop"` (default `"overlay"`), `onclose: () => void`.
- Owns all viewer state (zoom, pan, drag), keyboard/fullscreen listeners, desktop `requestFullscreen()`, and cleanup on unmount.
- Overlay mode uses the configured translucent backdrop and constrains the image to `90vw`/`90vh`; desktop mode uses a solid black backdrop and `100vw`/`100vh`.
- Close paths: Escape key (capture phase), X button (`onclick`), desktop `fullscreenchange`, or a failed fullscreen request. There is no backdrop-click-to-close.

### Desktop fullscreen viewer (`+page.svelte`)

When `imageFullscreenMode` is `"desktop"`, `handleImageFullscreen` synchronously mounts `ImageFullscreenOverlay` with `mode="desktop"` so its `requestFullscreen()` remains in the initiating user gesture. The route owns only the selected file/mode state; the component owns desktop viewer interaction and Fullscreen API cleanup.

### `OnboardingOverlay.svelte` (`components/onboarding/`)

First-run teaching overlay, mounted by the main route while `onboardingOpen` is true (z-index 300/301: above the image viewer, below the context menu). Props: `onclose` only; every dismissal path (finish, skip, close button, Escape) reports through it, and the route's `completeOnboarding` persists `generalSettings.onboardingCompleted` in the Tauri runtime. The six steps are data-driven from `onboarding.steps` (welcome/search/cards/organize/privacy/power, each `{title, desc, points[]}`), so a content change is a locale edit, not a markup change.

Contracts:

- The overlay owns the whole keyboard while open: its container `onkeydowncapture` handles Escape (prevented and propagation-stopped so the route cannot also hide the window), ArrowLeft/ArrowRight step navigation, and Tab trapping through the shared `utils/keyboard/focus.ts::trapTabFocus`; Enter stays with the focused footer button. Independently, the route passes `hasOnboarding: onboardingOpen` into `resolveKeyAction`, which returns `none` for every key while it is set — keep the two guards in sync.
- First-run visibility is desktop-only and reads the persisted flag in `onMount`; the root layout `load()` already awaited `generalSettings.initialize()`, so the store is hydrated and the default `false` cannot replay the guide on every launch. Browser preview never shows it.
- Replay comes from the settings General panel's custom entry (`general.replay-onboarding`, `variant: "column"`), which emits the frontend-only `onboarding-replay-requested` event; the main route opens the overlay and shows/focuses its window because the settings window may cover or the main window may be hidden. Replay does not clear the completion flag.
- Styles are component-scoped and use the semantic theme variables plus the UpdateDialog primary-button pattern (`--selection-solid` fill, `--selection-solid-hover` hover); the backdrop is a literal translucency like `DetailPanel`'s. Do not add a second onboarding surface to the settings shell.

### `ContextMenu.svelte`

Renders viewport-bounded menu items with `id`, label, icon, destructive state, and disabled state. It closes on Escape or outside click and dispatches `onaction(id)`. An item with `children` renders as a parent entry (chevron indicator) whose submenu opens immediately on hover and is placed to the right of the parent, flipping to the left near the right viewport edge; clicking a child dispatches `onaction(child.id)` and closes the menu. It currently does not implement arrow-key item navigation; do not document or rely on that behavior without implementing and testing it. Open visibility is reported through `services/context-menu.ts::trackContextMenuOpen` (an `$effect` in `ClipboardCard`, so every close path balances) and the main route subscribes via `onContextMenuOpenChanged` to yield Escape while a menu is open — a window-level `stopPropagation` cannot do this because the route's earlier-registered bubble handler runs regardless.

### `AppContextMenu.svelte` (global right-click layer)

Mounted once by the root `+layout.svelte`, so every window (main, settings, float) shares it. It owns the `window`-level `contextmenu` listener: when no component already handled the event (`event.defaultPrevented`), it calls `preventDefault()` so WebView2 never paints its native copy-link/print/inspect menu, closes any open app menu through `notifyContextMenuOpened()`, then opens the themed `EditableContextMenu` for an `input`/`textarea`/`contenteditable` target, a copy-only `ContextMenu` for a non-collapsed text selection, or nothing. Surfaces with their own menu (`ClipboardCard`, `TagChip`, `DetailPanel` textareas, `CodeEditor`, float rows) prevent the default first, so this layer leaves them alone; a new custom-menu surface must keep doing so. Open visibility is tracked through `trackContextMenuOpen`, keeping the main route's Escape-yield contract and the settings/float windows' Escape handling working. The selection copy path uses `writeClipboardText` + toast; there is no second clipboard implementation.

### `BulkBar.svelte`

Bulk-paste completion consumes the shared service's explicit `PasteOutcome`.
Only delivery confirmed as `pasted` counts toward success; clipboard-only fallback
and failures retain their rows for retry. Single-row copy fallback still has its
existing feedback. The real-service mounted controller regression covers write
rejection, target rejection/unavailability, and successful delivery in selection order.

Multiselection action bar extracted from the main route. Renders nothing when `selectedCount` is 0. Props: `selectedCount`, `allSelectedFavorites`, `canTag`, plus `ondeselect`/`oncopy`/`onpasteall`/`ondelete`/`onfavorite`/`ontags` callbacks. Renders a "共 {count} 项" / "{count} items total" lead line followed by actions: copy, paste-all, delete, favorite/unfavorite, and add-tags (the add-tags button renders only when `canTag` is true; button text has no per-button count). Owns its `.bulk-bar` scoped styles (moved verbatim from the route; no parent selectors or page-scope element rules touch it). The route keeps the selection and bulk-operation implementations; the bar only presents them. Its copy action runs the route's `bulkCopy`, which builds the payload through `planBulkCopy` (`utils/bulk-actions.ts`): text/link rows contribute their full content and image/file rows contribute their source path or multi-file path list, never the display title alone, and the success toast counts only rows that actually contributed. The `onpasteall` button drives the route's `bulkPasteAll`: it hydrates the selection, merges every row into one clipboard payload through `planBulkPaste` (single newline separator, media rows as path text, HTML fragments concatenated when any row is rich), and delivers it to the previous application with one native paste under a single batch lease, then clears the selection and reports how many rows contributed. The add-tags action opens `BulkTagDialog`; `canTag` requires a non-empty loaded selection whose rows are all active (deleted rows hide the button and make the `bulk-tag` key action a no-op). i18n labels resolve internally via `messages`/`resolvePath`, matching other panels.

### `BulkTagDialog.svelte` (`components/common/`)

Native modal dialog opened by the route's BulkBar add-tags action or the `bulk-tag` key action (default `Ctrl+T` while rows are selected). Props: `selectedCount` (snapshotted when opened so clearing the selection on success cannot flash a zero count), `tagColors` (draft-chip accents), `onapply(tags) => Promise<boolean>`, and `onclose`. It loads existing tags through `listAllTags()` for clickable suggestions sorted by count descending then name; suggestions filter case-insensitively against the input and selecting one clears the input. Typed input commits through the Add button or form submit into removable `TagChip` drafts, and clicking Apply includes any pending non-empty input. Apply is disabled when no tags are pending; while awaiting `onapply` it shows the applying label and blocks close/Escape/backdrop dismissal. A resolved `false` or rejection keeps the draft open for retry; a resolved `true` calls `onclose`. All keydowns stop propagating so the route's global shortcuts do not fire while the dialog is open; `oncancel`, Escape, the close button, and backdrop clicks close when idle. Styling uses semantic theme variables and the UpdateDialog primary-button pattern.

### `StatusBar.svelte`

Main-route status footer extracted with its scoped styles. Props: `resultSummary`, `runtimeLabel`, and `statusMessage`. The footer renders three children in this fixed order: the runtime label (`.status-left`), the status message (`.status-msg`), and the record count (`.result-count`). The count is the only dynamically loaded text in the bar — it grows while more records page in and it is replaced by the "searching" summary during an index search — so it is pinned to the trailing edge where a width change only moves its own leading edge; on the left it used to push the runtime label and the status message along with it. Its label is `status.recordCount` ("记录数: {count}" / "Records: {count}"). The main-toggle shortcut hint chip was removed, so `app.shortcutHint` and the `toggleHint` prop no longer exist. Two deliberate cross-scope exceptions live in the component: `:global(.app-shell.split-detail) > .status-bar` for split-mode spanning and the 660px narrow-window rules (page-scoped selectors cannot reach component internals; the compiler flags them as unused if left in the route).

### `Toolbar.svelte`

Main-route filter toolbar: filter tabs, source/date dropdowns, and pin/settings actions. Props are values + callbacks (`filters`, `activeFilter`, `filterShortcutBindings`, `onselectfilter`, `sourceApps`, `sourceAppFilter`, `onsourceapp`, `dateFilter`, `dateFilterOptions`, `ondatefilter`, `onsettings`); dropdown open/search state, truncation effects, and the pin toggle (via the global `generalSettings` store) live inside. Escape closes an open dropdown via a component-level `svelte:window onkeydowncapture` that `stopImmediatePropagation`s the press so the route's Escape chain (bulk-clear, hide-window) stays out of the same keystroke, then refocuses the toggle. Owns its full style block verbatim plus the same two cross-scope exceptions as `StatusBar.svelte` (split-detail spanning, 660px rules). The route keeps list/pagination invalidation behind the callbacks; the toolbar drag region (`data-tauri-drag-region` + empty-space `startDragging`) stays on the component root. Filter icons render their theme-aware palette color in colored mode and inherit the tab's CSS color in monochrome mode (no fixed per-tab hue overrides).

### `HistoryList.svelte`

`SavedSearchDialog.svelte` is opened by the toolbar's optional `onsavedsearches` action.
It owns name editing, save/replace/rename/delete, pending-save errors and retry; the route
applies the full saved state and owns query/filter/pagination effects. Its native dialog
contains keyboard events, traps focus, restores the trigger on close, and uses semantic
theme colors. The compact saved-search button remains available below 660px.

### `ConfirmDialog.svelte` + `services/ui/confirm.svelte.ts`

Themed replacement for `window.confirm`: `confirmDialog({ title, message, confirmLabel?, cancelLabel?, danger? })` returns a `Promise<boolean>`; the module (`confirm.svelte.ts`, runes singleton) holds the pending request and `settleConfirm()` resolves it. The `<ConfirmDialog />` host renders a native `<dialog>` (Escape/backdrop settle as cancel; a newer request cancels the stale caller's promise instead of hanging it; keydown propagation stops at the dialog so a host window's Escape handler such as the settings shell does not also fire) and must be mounted once per window that wants confirmations — the settings route root (`routes/settings/+page.svelte`) and the main route (`routes/+page.svelte`). Callers: `StoragePathsPanel` (ownership-marker enable), `StorageLimitsPanel` (per-kind data deletion, `danger: true` with the `confirm.delete` label), the main route's single recycle-bin permanent delete (`permanentlyDeleteItem`, `confirm.permanentDeleteMessage`), and the bulk controller's `bulkPermanentDelete` / permanent rows inside `bulkDelete` (`confirm.permanentDeleteMessage` for one row, `confirm.permanentDeleteBulkMessage` for several; both use `confirm.permanentDelete` with `danger: true`). A cancelled confirmation leaves the row(s), selection and store untouched; the main page re-checks that the row is still recycled before running the optimistic removal. `ConfirmDialog.test.ts` covers resolve/cancel/replace paths with a jsdom `showModal` stub; `routes/main-removal.test.ts` stubs `showModal` too and covers the cancel path, recycled-favorite deletion and restore-failure copy; `controllers.test.ts` covers the bulk confirmation wording and cancel path.

StorageLimitsPanel owns its per-kind deletion confirmation with an AbortSignal.
Teardown cancels only that panel's pending dialog; delayed statistics cannot open
a dialog or replace a newer confirmation after unmount. The panel checks lifetime
again after acceptance and before submitting permanent deletion. Already submitted
deletion remains backend-owned, while late results trigger no panel refresh or
feedback. Mounted StorageLimitsPanel tests use the real confirmation singleton,
host and storage wrappers with synthetic IPC; they do not delete user data.

StoragePathsPanel similarly owns its ownership-marker enable confirmation.
Its busy guard covers confirmation and writing; teardown cancels only its own
dialog, and acceptance checks lifetime before submitting the marker change.
Already submitted marker writes remain backend-owned; late results produce no
panel state/feedback. Mounted ownership tests use the real confirmation host and
storage wrapper with synthetic IPC, without changing user directories or markers.

### `HistoryList.svelte` ownership

Main-route history list (`.history-panel`): the section shell, the virtual/non-virtual `ClipboardCard` loop (rendered through one `historyCard` snippet), and the empty state. Props are the list state (`items` = visible page slice, `hasItems` = filtered-result count > 0, `useVirtualScroll`, `virtualList`, `indexById`, `currentTime`, `selectedIds`, `selectedId`, `splitDetail`), the card layout values from `GeneralSettings`, `cardHeightFor`/`cardLayoutSignature`, `tagColors`/`tagAddSignal` (the latter is `{ seq, itemId } | null` from the route: the targeted card receives `seq`, every other card receives `0`, so the press stays an edge for exactly one card), `panelLabel`/`emptyTitle`/`emptyHint`, and the same controlled callbacks as `ClipboardCard`. The list-vs-empty-state branch must use `hasItems`, never `items.length`: the virtual page slice is empty until the container is measured, so keying the branch off it would render the empty state forever and never mount the scroll element to be measured. The scroll element is exposed via `bind:listEl` so the route keeps `historyListEl` for scroll reset and container measurement; `onscroll`/`onheightchange` stay route-side. The route's split-detail grid rule uses `:global(*:last-child)` because the target is the child `DetailPanel` root — a plain scoped selector gets pruned as unused once the first grid child is itself a component. That grid declares explicit `minmax(0, 1fr) auto` rows and `minmax(0, 1fr) clamp(360px, 42%, 520px)` columns, so `HistoryList` fills row 1, `BulkBar` sits in row 2 of column 1 (wrapping its buttons on narrow splits), and the inline `DetailPanel` spans both rows in column 2.

### `SearchHeader.svelte`

Main-route search bar: the draggable header, search input, inline suggestion hint, suggestion listbox, clear button, and brand icon. Presentational with controlled callbacks — the route keeps `query` (bindable), the input element (`bind:inputEl`, for global-keydown detection and focus shortcuts), all suggestion derivation, and the keydown/blur/focus/input handlers. `handleSearchInputKeydown` delegates to `utils/search/search-input-actions.ts` (Backspace/Enter/Escape plus Tab/ArrowRight accepting the inline suggestion and ArrowUp/ArrowDown moving the suggestion highlight while the listbox has options); with no listbox options and no inline hint, ArrowUp/ArrowDown instead move the list selection (ArrowLeft/ArrowRight stay on caret movement); the global table's `focus-search-type` fallback is what implements type-to-search. The resolver and the global table both treat `event.isComposing || event.keyCode === 229` as IME-owned and return `none`, and `SearchHeader` itself owns a composition gate: the input uses one-way `value={query}` (not `bind:value`) plus internal `composing` state, so intermediate composition text never updates `query`/`oninput`; `compositionend` publishes the final text once through the same `oninput` path (mounted `SearchHeader.test.ts` pins it). Props: `query`, `inputEl`, `placeholder`, `autocomplete`, `height`, `fontSize`, `showSuggestions`, `activeOptionIndex`, `historyOptions`, `suggestionOptions`, `inlineSuggestionSuffix` (null hides the hint), plus `onfocus`/`oninput`/`onblur`/`onkeydown`/`onchoose`/`onclear`. Static labels resolve internally via `messages`/`resolvePath`; it owns its full style block and the `:global(.app-shell.split-detail) > .search-header` split-detail spanning exception.

## Content preview/editing

| Component                    | Responsibility                                                                                                                                                                                                                                          | Important boundary                                                                                                                                                                                                                                                                                                                                                                                              |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `CodePreview.svelte`         | Read-only syntax coloring via the shared highlight.js-backed tokenizer in `utils/content/code-tokenize.ts` (fast regex language detection + `hljs.highlight` full-text pass split into per-line tokens)                                                 | Highlighting uses the `highlight.js/lib/common` bundle (no async grammar loading); tokens carry raw text and must stay escaped through Svelte rendering; output is capped at `FILE_PREVIEW_LIMIT`                                                                                                                                                                                                               |
| `CodeEditor.svelte`          | Controlled `contenteditable` editor with line numbers, a transparent-text highlight backdrop (token mirror layer) for real-time coloring while typing, a language override dropdown, and a WRAP toggle (`localStorage` key `clipboard.codeEditor.wrap`) | Normalizes newlines, handles Tab/Enter (Shift+Enter always breaks at the current line end), paste, reports all edits through `oncontentchange`; backdrop mirrors editor geometry exactly (font/padding/white-space/tab-size); IME composition hides the backdrop and restores opaque text; oversized drafts skip the backdrop; right-click opens the shared `EditableContextMenu.svelte` instead of the OS menu |
| `EditableContextMenu.svelte` | Themed cut/copy/paste/select-all menu shown on right-click in an editable (`<textarea>`/`<input>`/contenteditable); used by `DetailPanel` textareas, `CodeEditor`, and the global `AppContextMenu` layer                                                | Snapshot the contenteditable DOM range while opening (the menu button steals focus); text fields keep `selectionStart/End` across blur; Paste reads `readClipboardText()`; mutations dispatch `input` so `bind:value`/`oninput` stay in sync                                                                                                                                                                    |
| `MarkdownPreview.svelte`     | Small local Markdown-to-HTML renderer used by `DetailPanel` and `UpdateDialog`. No external markdown dependency — keeps bundle size minimal.                                                                                                            | Sanitize generated HTML and restrict URL schemes; do not introduce raw untrusted HTML paths. When reusing in a new surface, override `.markdown-body` via `:global()` to adapt the dark niche palette to the host theme.                                                                                                                                                                                        |
| `FindBar.svelte`             | Detail-panel find bar (Ctrl+F signal from the main route): query input, `n/m` counter, prev/next/close buttons; exposes `focusInput()`                                                                                                                  | Enter/Shift+Enter navigate, Escape is left to `DetailPanel`'s window handler; positioned absolutely inside the `position: relative` `.preview-section` and styled from theme variables only                                                                                                                                                                                                                     |
| `find-highlight.ts`          | DOM text-node walker applying/removing `mark[data-find-match]` matches over any rendered preview (plain text, code tokens, Markdown `{@html}`)                                                                                                          | Callers must `unwrapMatches` before re-running `wrapMatches` (the only duplicate-mark guard); mark styling requires `:global()` since the elements are runtime DOM insertions                                                                                                                                                                                                                                   |

These preview surfaces have niche palettes recorded in `niche_ui_style.md`; do not use them as project-wide theme examples.

`EditableContextMenu` captures its action's element, original field value and
selection or owned DOM range before awaiting clipboard I/O. Its parent closes
the menu immediately on action; reading a nullable `menu.target` prop getter
after that await throws even though the editable itself still exists. Normal
menu closure must not cancel the edit. Delayed mutations require a connected,
still-focused target with unchanged content and selection; changed drafts or a
different focus retain the user's later state. Contenteditable snapshots include
collapsed carets and stay inside the original target. Successful cut/caret edits
dispatch `input` for bound state; a copied selection that can no longer be safely
cut reports copy success. Mounted `AppContextMenu.test.ts` covers actual menu
closure, text fields, contenteditable ranges, stale selections/content/focus and
the existing global menu routing with controlled clipboard/browser commands.

## Settings composition

### `StorageSettingsDialog.svelte`

This is the settings shell and an integration hotspot. It owns:

- modal versus standalone sizing;
- primary navigation, global settings search, result targeting, breadcrumb, secondary row, description, count, and optional close button; the search mechanics it wires in (query state, filtered results, card lookup, highlight jump) live in `src/lib/components/settings/settings-search-controller.svelte.ts`; the tags manage tab renders its tag filter box (`tagSearch`, passed to `TagManagementSettingsPanel`) beside the tab buttons in the multi-tab `.settings-subnav-row` as well as in the single-tab header row, so it stays reachable now that Tags has a second tab (`StorageSettingsDialog.test.ts` locks this);
- the typed `settings-navigation.ts::SETTINGS_NAV_GROUP_DEFINITIONS` descriptor that drives primary buttons, secondary tabs, active-group matching, section title/description metadata, and breadcrumb resolution; section state reuses its `SettingsSection`/`StatisticsTab` types rather than declaring a parallel union;
- composition of child settings panels with `showHeader={false}`;
- every child panel — including the four General section panels — dynamically imported on first visit with cached module promises and shared loading/error states, so their JavaScript and scoped CSS stay out of the initial settings chunk; the section→panel descriptor table itself lives in `src/lib/components/settings/lazy-panels.ts`;
- composition of storage, OCR, statistics/performance/memory, icon management, database/search tools, data import/export, and restart-required flows through lazy child panels;
- `SyncPanel` composition for S3-only v1 configuration, connection testing, encryption, automatic/manual sync, immutable-segment sizing, and resource limits; no remote-backup or compaction UI remains;
- the lazy `AboutSettingsPanel` section: app version, an update-source dropdown (GitHub/GitCode, persisted via `updateSource`), update check via `checkForUpdate()`/`update.ts`, with up-to-date/available/error states, and local-only diagnostic ZIP export; when an update is available with release notes, a compact "View Details" button opens `UpdateDialog` to render the notes as markdown;
- the `--settings-*` semantic metrics consumed by child panels.

Do not treat its long scoped style block as a copy template. Use `settings-shared.css` and `settings-panels.md` for approved reusable primitives.

### Child settings panels

`KeyboardSettingsPanel` translates structured shortcut conflicts through the
current locale and the action registry (including numbered quick-copy labels).
Rejected saves retain the existing binding chips and allow another recording.
Its mounted tests cover both languages, custom identifiers and malformed failures.
It also reads `RuntimeInfo.capabilities` and shows the shared platform note when
global shortcuts or quick paste have no working backend on the running platform.

`StoragePathsPanel` gates resource-path inputs on `getStorageConfig`, using persisted overrides (including changes awaiting restart); `StorageStatus` supplies active-path placeholders only. Saving one input preserves the loaded other value. Explicit restore-defaults sends two nulls, and failed saves retain the draft. Inputs are disabled during save, and late initialization after unmount is ignored.

The data-directory field remains editable during configure/restore requests.
Successful replies always update the saved next-launch summary, but normalize
the input only if its submitted draft is unchanged. Later typing survives the
reply and can be submitted next; the pending summary describes saved state,
not the still-unsaved draft. Mounted path tests delay both save and restore.

Submitted data-directory and resource-path saves remain backend-owned after
teardown, but their late success/failure no longer updates the disposed panel
or its shared feedback. Mounted path tests cover both save channels and outcomes.

`CustomCssSettingsPanel.svelte` is the lazy Appearance → Custom CSS section. It waits for
shared settings initialization, retains an unsaved draft across external updates and offers
explicit save/apply, discard, example and clear actions. The enable switch keeps saved code.
Its subscription belongs to `onMount`: reading and writing the draft inside an effect-owned
immediate subscription can create a reactive update loop. Shared cards, controls and feedback
remain authoritative; only the monospace editor geometry is scoped locally.

| Component                              | Focus                                                                                                                                                                                                                                                                                                                                                    | Extra routing props                                                                                                                                         |
| -------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GeneralGeneralSettingsPanel.svelte`   | Language, launch-at-startup/close-to-tray (via the shared `windowConfig` store), recycle bin, toast notifications, system title bar, settings close button, log level (`logLevel` select)                                                                                                                                                                | none beyond shell props                                                                                                                                     |
| `GeneralWindowSettingsPanel.svelte`    | Window transparency/effect, text opacity, position memory, float panel position, desktop fullscreen, viewer backdrop opacity                                                                                                                                                                                                                             | `onfeedback` (via lazy-panels); queries window-effect capabilities and listens to `window-effect-result` to disable unsupported effects and report failures |
| `GeneralSearchSettingsPanel.svelte`    | Search suggestions, history, placeholder, sort rules, page size, search cache, index sync mode                                                                                                                                                                                                                                                           | none beyond shell props                                                                                                                                     |
| `GeneralItemsSettingsPanel.svelte`     | Card actions display, group display mode, quick-copy badge, pin-copied-to-top, paste cleaning, double-click paste, page size/limit, secondary text, max text lines                                                                                                                                                                                       | none beyond shell props                                                                                                                                     |
| `LocalApiSettingsPanel.svelte`         | Loopback API enable/disable switch with live running state, endpoint display, read-only token copy and confirmed reset                                                                                                                                                                                                                                   | `onfeedback(message, success)`                                                                                                                              |
| `ThemeSettingsPanel.svelte`            | System/dark/light/custom modes and named preset CRUD                                                                                                                                                                                                                                                                                                     | none beyond shell props                                                                                                                                     |
| `IconColorsSettingsPanel.svelte`       | Color-icon toggle and per-icon color grid                                                                                                                                                                                                                                                                                                                | none beyond shell props                                                                                                                                     |
| `FontSizeSettingsPanel.svelte`         | Interface and card font controls                                                                                                                                                                                                                                                                                                                         | internal `interface`/`card` subview; emits `settings-font-changed`                                                                                          |
| `LayoutSettingsPanel.svelte`           | Card layout dimensions (labeled "Layout" in the UI) plus the detail display mode (overlay/split)                                                                                                                                                                                                                                                         | relies entirely on shared CSS                                                                                                                               |
| `KeyboardSettingsPanel.svelte`         | Multiple shortcuts per action and recording; owns the keyboard config-file card as the first card of the `"system"` (Global) category; cards are rendered from `src/lib/keyboard-registry.ts`, so a new registry row appears with no panel edits                                                                                                         | `category`: `"system"`, `"item"`, `"quick"`, or `"switch"`; `configPath`                                                                                    |
| `IgnoredAppsSettingsPanel.svelte`      | Discovered apps, ignore list, app icons                                                                                                                                                                                                                                                                                                                  | optional `iconsDir`                                                                                                                                         |
| `SensitiveContentSettingsPanel.svelte` | Recording pause toggle, local-only mode toggle, sensitive-content regex editor                                                                                                                                                                                                                                                                           | none beyond shell props                                                                                                                                     |
| `OcrSettingsPanel.svelte`              | OCR engine/model selection, download+install progress, detection sliders, task status (2s polling), failed-task list with single/batch retry                                                                                                                                                                                                             | `onfeedback(message, success)`                                                                                                                              |
| `StoragePathsPanel.svelte`             | Data-directory migration, custom image/file roots, an always-visible ownership-marker toggle (`setResourceOwnership`), directory tree, restart prompts                                                                                                                                                                                                   | `status: StorageStatus`, `onfeedback`                                                                                                                       |
| `TransferPanel.svelte`                 | Export/import formats, content-type and date filters, import truncation warning                                                                                                                                                                                                                                                                          | `onfeedback`, `onadjustlimit()`                                                                                                                             |
| `SyncPanel.svelte`                     | One component serves all three sync tabs: Cloud (`tab="cloud"`: provider, encryption, auto-sync/interval, sync-now), Advanced (`tab="advanced"`: resource GC, segment max entries, image/file size limits), and S3 (`tab="s3"`: connection test, endpoint/prefix/region/bucket/credentials, namespace rotation); every card carries a `sync.*` search id | `tab?: "cloud" \| "advanced" \| "s3"`, `onfeedback`                                                                                                         |
| `TagManagementSettingsPanel.svelte`    | Tag list with search, inline rename, two-step delete, color popover; reloads on `tags-changed`                                                                                                                                                                                                                                                           | `onclose`, `showHeader`, `tagSearch`, `ontagSearchChange`                                                                                                   |
| `TagRulesSettingsPanel.svelte`         | Auto-tag editor (regex/source/type → tags; sample preview, read-only history preview and additive apply; explicit save via `setAutoTagRules`); uses the shared `createFeedback` factory                                                                                                                                                                  | `onclose`, `showHeader`                                                                                                                                     |

Every child panel accepts `onclose` and optional `showHeader`. The parent must render it with `showHeader={false}` so headers are removed from the DOM rather than hidden across Svelte style scopes.

`TagManagementSettingsPanel` handles rejected rename/delete/color commands and
unsuccessful results with the existing localized save-failed feedback. Failed writes
retain confirmed tag names/colors and delete confirmation for retry and emit no
`tags-changed` success event. Rename/delete accept zero affected records because
registry-only mutations can still succeed; only null means no backend result.
Late failures after teardown create no feedback timer. Its mounted tests use the
real clipboard service wrappers with synthetic Tauri IPC; native database and
multi-window delivery remain separate verification surfaces.

Tag list reads distinguish a successful empty array from null/rejected IPC.
Failed initial loads or refreshes show the shared failure/retry state instead
of an empty registry or permanent spinner; confirmed rows remain retained in
memory until successful reload. Reads after teardown do no IPC, and pending
results do not change a destroyed panel. The panel's test covers both initial
and refresh failures, retry and a genuinely empty successful response.

Only the most recently started tag list request owns rows, error and loading
state. Older successful or failed snapshots are ignored, including their
`finally` completion, so an old read cannot restore a renamed/deleted row,
hide a valid newer list behind an error or expose rows while its replacement
is still pending. Mounted tests deliver out-of-order list replies through the
panel's actual `tags-changed` listener. This is request ownership, not a
distributed tag transaction guarantee.

The tag management panel allows one local registry mutation at a time.
`TagRow`'s optional `busy` prop disables rename, color and delete controls and
sets `aria-busy`; the panel also guards handlers before dispatch so forced
events cannot start an overlapping write. The guard covers all rows because
rename changes their shared registry, and releases in `finally` on success or
failure. Mounted tests cover repeated submissions, retry after rejection and
delayed color replies versus the accepted backend value. This guard is local
to the mounted panel; it is not a lock across desktop windows or sync peers.

Every received `tags-changed` event refreshes the tag registry, including events
received while this panel's own success emission is pending. Do not suppress
all events around a local emit: another window can commit during that interval,
and a color save has no other guaranteed reload. Existing load generations
resolve overlapping refresh replies. The mounted event test delays a local
emit and delivers a separate rename event through the actual listener; real
desktop event transport remains outside this controlled IPC test.

`GeneralSettingsPanel` has been split into the four single-section General panels (`GeneralGeneralSettingsPanel`, `GeneralWindowSettingsPanel`, `GeneralSearchSettingsPanel`, `GeneralItemsSettingsPanel`), so no settings panel remains eager. Every panel is dispatched through the homogenized descriptor table in `src/lib/components/settings/lazy-panels.ts` (`createLazyPanelRegistry`) plus the single `{#await lazyPanels.load(activeSection)}` block in `StorageSettingsDialog`: each descriptor maps its section ids onto a cached dynamic import and a render-time props builder, so adding a lazy panel means appending one descriptor instead of copying an await block. The registry takes a host of getters and setters, so its props builders read and write dialog-owned state without the dialog handing that state over. Settings-search result navigation already polls for asynchronously mounted cards.

`StatisticsSettingsPanel.svelte` is the lazy child for the Statistics category. The shell passes `activeTab` (`StatisticsTab`), `status`, `loading`, `onrefreshStatus`, and `onclose`; the panel owns performance metrics, memory diagnostics, browser-memory snapshots, debounced event refreshes, and the 3-second memory polling, cleaning up listeners and intervals on unmount. Startup metrics expose total startup, database-open, and search-initialization durations; schema setup is included in database-open time rather than reported as a separate migration phase. The memory view leads with process-group private resident memory as the whole-app physical-footprint metric, keeps the shared-page-inclusive process-group working set as an explicitly labeled diagnostic when supported, and shows both values per process. A missing per-process metric renders as an em dash rather than zero, while a group-wide private-resident value falls back to the explicitly labeled working set. The OCR model card never presents an engine that is not in effect: a configured PP-OCR variant whose model files are missing renders as "no engine selected · model files not installed", an installed variant renders as `engine / variant · installed`, and an external engine such as Tesseract renders without a PP-OCR variant. A metric card gives its space to the value, not to the description: `.stats-metric-value` is `flex: 0 0 auto` with `white-space: nowrap` (the same no-shrink rule as the shared `.value-label`), so a value never wraps while `.stats-metric-heading` (`min-width: 0`) yields the width and the description wraps instead. It reuses the shared `.settings-state` empty state, so the statistics-only styles live in the panel while the empty-state rule stays in `settings-shared.css`.

`AboutSettingsPanel.svelte` is the lazy child for the About category. The shell keeps loading `appVersion`/`appExecutablePath` for the sidebar brand and passes them in; the panel owns the update-source select, release-notes/update checks, and `UpdateDialog` state, plus its scoped about styles. Moving the update service and dialog out of the shell keeps them out of the initial settings chunk.

The About panel keeps the latest-check result separate from current-version notes
and the displayed dialog result. Only `check_for_update` can assert up-to-date;
`get_release` never implies that. The last started user action owns dialog contents,
and closing cancels pending dialog presentation. Older check results may still
update their own check status, while older notes cannot replace the current dialog.
Each operation has independent error feedback, so a successful prior check cannot
hide a notes failure. Mounted tests use real update wrappers with controlled IPC.

The About panel also owns the `about.diagnostics` card: it opens the native save dialog for `clipboard-diagnostics.zip`, calls `exportDiagnosticBundle`, and reports the output path/size or failure through `onfeedback`. One export stays in flight, cancelling the save dialog calls no backend, and dialog/backend results arriving after unmount are ignored. This is a local write only; no telemetry or upload path exists.

`IconCacheSettingsPanel.svelte` is the lazy child for the Capture → Icon cache section. It receives `iconsDir` and an `onfeedback(message, success)` callback (the shell owns the shared feedback banner and auto-clear timer) and owns the icon list, selection, delete/replace flows, and the replace modal. Deleting an icon is refused by the backend while any stored record still references that icon file; replacing it remains the way to change a live icon. Its scoped `svelte:window` keydown handler stops Escape propagation while the replace modal is open so the shell dialog stays open, matching the previous shell-level behavior.

## Shared utility components

`BackgroundOperationStatus.svelte` displays phase, optional row counts or per-transfer
bytes, and a cancel button using shared `setting-actions-row`, `settings-state` and
`settings-action-btn` primitives. Tags, backup and sync panels own mounted operation
monitors and disable duplicate submissions while their backend slot is active.
Cancelling disables the button until the run settles; no percentage is invented when
the total is unknown. The status component adds no CSS or main-page styling.

| Component               | Contract                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| ----------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `AppIcon.svelte`        | Typed `IconName` union, SVG uses `currentColor`, optional size/stroke/fill. When the `general.colorIcons` setting is enabled it renders each icon with a per-icon color instead of `currentColor`, resolving `generalSettings.iconColors[name] ?? defaultIconColor(name, scheme)` where `scheme` comes from the reactive `themeScheme` store (`utils/settings/theme.ts`). The built-in palette is `DEFAULT_ICON_COLORS` with `LIGHT_ICON_COLOR_OVERRIDES` for the amber favorite/warning family (both in `src/lib/types/clipboard.ts`), so `star`/`filter`/`edit`/`pause` deepen in light mode; the icon-color picker uses the same helper. Pass the boolean `mono` to force `currentColor` for that instance regardless of `colorIcons` (used by state-driven checkboxes whose `.check-mark` visibility is toggled via CSS `color`, and semantic containers such as `CardDateDialog`'s warning-tinted date badge). The `IconName` union is defined in `types/clipboard.ts::ICON_NAMES`, not in this component; add new icon names there and extend the rendering branch here together.                                                                                                                                                                                                                                                                                                                                      |
| `Checkbox.svelte`       | Shared checkbox visual (hidden native input + unified `.check-mark` box). Props: `checked`, `onchange(checked)`, `disabled`, `size` (box px, default 15), `ariaLabel`, `onclick`. Renders a `mono` check icon; checked state uses `--selection-color` fill with a white check; focus-visible outline and disabled opacity are built in. Consumers wrap it in their own `<label>` for layout/positioning and must not define per-site `.check-mark` styles.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `Toast.svelte`          | Global toast subscriber, respects `showToastNotifications`, animates leaving entries. Producers call `showToast` in `services/toast.ts`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `DatePicker.svelte`     | Locale-aware calendar popover used by the storage export date range. Props: `value: string` (`YYYY-MM-DD` or `""`), `onchange(value)`, `ariaLabel`, `disabled`. Month/weekday names and display format come from the app `locale` via `Intl`; weeks start Monday for `zh-CN` and Sunday for `en`/`zh-TW`; Chinese locales use narrow weekday labels. Replaces native `<input type="date">` (whose picker language follows the webview/OS, not the app locale). Opens into a `position: fixed` popover with the shared `.popover-surface` visual and `resolveFixedPopoverPosition()` end alignment; closes on outside click/scroll/Escape.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `CustomSelect.svelte`   | All settings dropdowns use this shared component; see its `Props` interface for `value`/`options`/`onchange`/`className`. Native `<select>`/`<option>` is not allowed in settings. Fixed dropdowns use `resolveFixedPopoverPosition()` from `src/lib/utils/settings/dropdown.ts`; use start alignment for trigger-left popovers and end alignment for trigger-right dropdowns/calendars rather than copying viewport clamp math.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `TagColorPicker.svelte` | Shared tag preset/custom color grid used by both `TagEditDialog` and tag management settings. It owns preset toggling, custom-color validation/fallback, swatch visuals, and the canonical `TAG_COLOR_PRESETS` source in `src/lib/data/tag-colors.ts`; callers only persist the emitted color. `size` and `gap` adjust the two approved compact layouts without copying CSS.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `TagChip.svelte`        | Shared tag chip used by `ClipboardCard` (compact, hover-reveal remove, click toggles tag filter, right-click opens `TagEditDialog`) and `DetailPanel` (standard size, always-visible remove). Props: `tag`, optional `accent` color, optional `onremove`, `hoverReveal`, `compact`, `removeAriaLabel`, and optional `onclick`/`oncontextmenu` callbacks. Owns the accent-color chip visual and remove-button behavior so surfaces only configure interaction/size. Accent chips keep the raw `--tag-accent` for the border/wash but mix 35% accent into `--text-primary` for the label (and on hover) so pale presets stay readable; `scripts/theme-contrast.test.mjs` checks every preset in both palettes.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `TagRow.svelte`         | Shared tag management settings row used by `TagManagementSettingsPanel`: color-dot trigger (opens the shared color popover), rename input (Enter commits, Escape resets via `onreset` and calls `stopPropagation()` so a host window's Escape handler does not also fire), separator, count, and two-step delete. Props: `tag`, `confirmDelete`, `colorPopoverOpen`, `ontoggleColorPopover(name, event)`, `oncommitRename`, `oncommitDelete`, `onreset`. Owns the row/trigger/input/delete styles; the parent keeps popover positioning.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `ColorField.svelte`     | Shared color picker + HEX text input pair used by theme and icon-color settings. Props: `value`, `onchange(value)`, `disabled`, optional `compact` (smaller picker/text sizing used by icon colors), `colorAriaLabel`, and `hexAriaLabel`. Owns the shared `/^#[0-9a-fA-F]{0,8}$/` HEX validation and focus/disabled styling; the readonly hint paragraph is a shared `.readonly-hint` rule in `settings-shared.css`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `SearchField.svelte`    | Shared search input (search icon + borderless text field) used by the settings sidebar, tag management, and ignored-app panels. Props: `value`, `oninput(value)`, `placeholder`, `ariaLabel`, optional `width`/`margin`, `id`, `autocomplete`, `spellcheck`, `labelFor` (renders a visually-hidden label), `clearLabel` + `onclear` (renders the clear button while `value` is non-empty), `fill`, and `sidebar` (compact pill used by the settings shell). Owns the input look, clear affordance, and default flex sizing so panels only configure layout variants.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `SettingEntry.svelte`   | Generic settings row/card renderer. Takes a `SettingEntryConfig` union prop (`number`/`size`/`slider`/`toggle`/`select`/`text`/`heading`/`custom`, defined in `src/lib/types/settings-entry.ts`) and renders the approved shared card/row markup with the shared `--settings-*` primitives. Configs carry `get`/`set` (and `getUnit`/`setUnit` for `size`) plus optional `oninput`/`onchange`/`onblur`, so panels describe a row declaratively instead of duplicating markup. Panels keep `desc`-style copy and `aria-label`s in the config; localize at the call site. `size` entries reuse `SIZE_UNIT_OPTIONS` from `src/lib/utils/content/size.ts`. The `text`/`custom` types accept a `settings-action-btn`-style action (via `actionLabel`/`actionVisible`/`onaction`), e.g. a reset or add button in the heading. The `custom` type renders the card shell (icon + heading + optional search id) and injects bespoke child `{@render}` content via the `children` snippet, so panels with a bespoke body (sort-rule board, segmented language control, privacy pause) keep their shell shared without duplicating markup. `custom` `variant` is `"toggle"` (control to the right) or `"column"` (content below the heading). Shared row layout, number controls, unit selects, and action buttons live in `settings-shared.css`; this component keeps only its custom-column and text-input exceptions scoped locally. |
| `UpdateDialog.svelte`   | Modal dialog for update availability, opened from the About section when `updateResult.updateAvailable` is true and `releaseNotes` exist. Props: `result: UpdateInfo`, `onclose: () => void`. Renders release notes via `MarkdownPreview` (zero-dependency local renderer — no new package needed). Uses native `<dialog>` with `showModal()`, closes on Escape, backdrop click, or close button. Contains "Go to Download" link (opens `releaseUrl` externally) and a "Close" button. The dialog body reuses `MarkdownPreview` with overridden `.markdown-body` styles to adapt to the settings surface theme.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |

## Component change checklist

`CustomSelect` moves focus to its selected enabled option when opened. Arrow keys and Home/End navigate enabled options without changing the value; Enter/Space use the option buttons' native activation. Escape, picking an option, or clicking the backdrop returns focus to the trigger. Tab closes the popup and continues from that trigger, avoiding focus loss when option DOM nodes disappear. Options stay outside the page's normal Tab sequence; the listbox itself is programmatically focusable for an all-disabled list. Mounted component tests verify focus restoration and disabled-option navigation.

`MarkdownPreview.svelte` delegates its supported Markdown subset to `utils/content/markdown.ts`. The renderer recognizes source blocks before escaping and renders inline tokens once; generated HTML is never parsed again. Fenced and inline code stay literal, list wrappers accept formatted items, consecutive quote lines share a blockquote, and image alt attributes are escaped directly from source. Raw HTML is escaped and URLs retain the explicit scheme allowlist. `MarkdownPreview.test.ts` mounts the real component to check DOM structure, exact code text, attributes, and unsafe URLs; the renderer is not a complete CommonMark implementation.

- Update all call sites when props/callbacks change.
- Preserve focus, Escape, and outside-click ordering across route, detail, context menu, dialogs, and windows.
- Clean up store subscriptions, Tauri event listeners, observers, timers, and WebviewWindow references.
- Update i18n dictionaries and types together for user-visible strings.
- For visual changes, read `css-theming.md`; for settings, also read `settings-panels.md`.
- Update this reference when component ownership or a durable interaction contract changes.

BackupPanel.svelte is composed by TransferPanel in storage tools. It uses shared settings cards/actions, shows validated record/resource counts, requires preview before restore and surfaces retention adjustment. Its independent operation state blocks repeated submissions; no native calls run in browser preview. A format `CustomSelect` defaults to encrypted `.clipbackup` with create-password and confirmation fields (non-empty and match validated before opening the save dialog) and an explicit unencrypted legacy ZIP option; privacy notes state that only the backup file is protected and that restore stages plaintext in the managed folder. Preview first calls `inspectResourceBackup`: ZIP files preview immediately, encrypted files show a restore-password field and an explicit validate button before preview/restore. Changing the restore password clears an encrypted preview; create, validate and restore clear the relevant password state on success, failure, cancellation and unmount. Authentication failures map to the localized `backup.authFailed` message instead of surfacing raw backend text.

TransferPanel keeps the last completed ImportSummary as its warning snapshot. Both
the item limit and pending truncation count come from that same response; a later
completed import with zero pending truncation removes the warning, including partial
imports. Cancelled dialogs and rejected imports retain the last completed result.
StorageToolsPanel does not separately fetch history configuration for this warning.
Mounted TransferPanel tests include the real StorageToolsPanel composition and
controlled import/dialog responses; they do not prove native retention cleanup.

The main route delegates pagination to controllers/history.svelte.ts, debounced search and search paging/cache updates to controllers/search.svelte.ts, selection and bulk optimistic outcomes to controllers/bulk.svelte.ts, and mounted native settings/geometry listeners to controllers/window-lifecycle.ts. Controllers receive the same ItemStoreView; none owns another record map. Rune factories must be constructed during component initialization. Read dependencies through getters to preserve reactivity. History/search invalidate request generations on destroy. History also rejects later page-load/invalidation callbacks; main startup skips initial reads when listener registration finishes after unmount. The window listener scope also disposes registrations that finish after unmount. The route retains presentation, keyboard routing, detail/editor and per-item interactions. Mounted controller and route tests cover state/persistence races.

Main-page card measurement uses card-measurements.ts: immutable item identity is the cache key (WeakMap), with separate normal/split estimates and an input-object key for geometry settings. Identity tokens replace full-body signature scans and avoid collisions when edited text has the same length. Font loading clears the cache; edit line counts are computed once. Equal height arrays retain identity so virtual positions do not rebuild after a change that leaves geometry unchanged. The per-list height scan is still O(n), but unchanged rows avoid text normalization/canvas work. Record updates must continue replacing objects through the item store; in-place mutations violate both reactivity and measurement caching.

### Foreign IDs and keyboard card lookup

The main route uses `utils/keyboard/keyboard.ts::findItemElement` for selected-card focus and scroll lookup. It compares data-id attributes exactly across rendered cards rather than interpolating imported IDs into CSS selectors. Quotes, backslashes, brackets and Unicode remain legitimate IDs; offscreen virtual rows retain the existing scroll/tick fallback. Mounted route UTs cover ArrowDown/ArrowUp focus with special IDs. No card markup, style or storage ID format changes are needed.

Main saveItem materializes media, then requests get_clipboard_item_save_capability before opening the native destination chooser, including when materialization returns no resourcePath. External or missing sources produce localized explanatory feedback rather than a silent early return; managed save retains its post-dialog authorization. Mounted route tests cover absent paths, refusing the chooser and the managed flow. Windows native verification (2026-11-11) covered the managed save dialog, overwrite confirmation, and the localized external/missing-source feedback; symlink and path-escape native checks remain blocked by the missing `SeCreateSymbolicLinkPrivilege` and are covered only by temporary-file tests.

Markdown remote images become localized text placeholders at render time, without creating img src/srcset requests. Only asset: and HTTP(S) asset.localhost without credentials/ports render as images; unsafe schemes retain escaped alt text. Inline recursion carries the privacy label, and locale changes re-render the preview. CSP is unchanged; no remote fetch/consent/cache flow is provided. Component UTs prove DOM output, while native request/CSP observation remains unverified.
