# Project-wide UI Style and Theming

This is the authoritative style reference for reusable project UI. Read it before any markup or CSS change. Local exceptions listed in `niche_ui_style.md` are not approved patterns and must not be copied into new work.

## Contents

- [Style source-of-truth order](#style-source-of-truth-order)
- [Approved main-page visual language](#approved-main-page-visual-language)
- [Theme color contract](#theme-color-contract)
- [Global font and display variables](#global-font-and-display-variables)
- [Settings semantic metrics](#settings-semantic-metrics)
- [Shared settings primitives](#shared-settings-primitives)
- [CSS ownership decision](#css-ownership-decision)
- [Form and control conventions](#form-and-control-conventions)
- [Fixed layer order](#fixed-layer-order)
- [Style change gate](#style-change-gate)

## Style source-of-truth order

1. The approved main page in `src/routes/+page.svelte` and `ClipboardCard.svelte` defines the product's visual language.
2. `src/lib/types/clipboard.ts::{DARK_THEME_COLORS,LIGHT_THEME_COLORS}` defines preset values.
3. `src/lib/utils/settings/theme.ts::applyThemeColors` defines the ThemeColors 闂?CSS-variable mapping.
4. `src/app.css` provides root defaults, global reset, font variables, focus/accessibility rules. The root `src/routes/+layout.svelte` imports both it and shared settings CSS.
5. `src/lib/styles/settings-shared.css` owns reusable child-panel primitives.
6. `StorageSettingsDialog.svelte` owns settings-shell layout; lazy child panels own their storage/OCR/statistics styles.
7. Component-scoped CSS owns only component-specific layout/visual behavior.

When these disagree, inspect the rendered target and current code, fix the narrow source of divergence, and update this reference if the approved rule changes.

## Approved main-page visual language

Preserve these characteristics unless the task explicitly requests a redesign:

- Dense desktop utility layout with one continuous neutral surface, subtle borders, compact spacing, and restrained radii.
- Neutral surfaces from the selected light/dark palette, with high-legibility primary text and progressively quieter secondary, muted, and faint text.
- Blue `--accent` for product/focus emphasis, blue `--selection-color` for selection/current state, and semantic success/danger/warning colors for status ink (see the semantic text tokens below).
- Large, lightweight, borderless search input at the top; compact icon/text filters and icon-only window actions below it.
- History cards are transparent at rest, use `--hover-bg` on hover/focus, and mix selection color into the selected+checked state. Do not turn every row into a permanently elevated card.
- Card content hierarchy: title — optional preview — source/time/actions metadata. Keep truncation, card-layout sizing (`card*`/`search*` settings), and virtual-scroll measurement aligned. Image previews are a transparent, border-only box (no inset scrim); the hover fullscreen chip uses a frosted `--surface-bg` mix, never a fixed dark overlay.
- Status bar is a low-contrast footer separated by one subtle border; popovers/context surfaces are elevated with a border plus shadow.
- Text selection is a 42% `--selection-color` wash with `--text-primary` ink (`::selection` in `app.css`, matching `CodeEditor`); code surfaces (`.code-content`, `.md-code`) keep `--code-fg` instead. Do not put white text on the translucent wash.
- Motion is short and functional. Respect the global reduced-motion rule.

Do not broadly restyle the main page as part of a settings task. Inspect it to borrow the language, not to make opportunistic changes.

## Theme color contract

User-authored CSS is an explicit opt-in override of the approved default design.
`src/app.html` declares `clipboard-custom-overrides` before any built-in layers.
`utils/settings/custom-css.ts` uses browser CSSOM, adds importance to style declarations (not
keyframes/font descriptors), including `CSSNestedDeclarations` inside/after nested
conditional rules, and emits one sheet inside that layer. Important layer order
is reversed, so these declarations outrank built-in unlayered styles and normal inline
theme variables even when a lazy component loads later. Do not put built-in styles in
this reserved layer. Keep imports excluded and the existing CSP intact.

The root layout applies changes to every window and reserves Ctrl/Cmd+Shift+F12 while
enabled to disable CSS without deleting the source. Do not implement this override by
regex-appending importance, rewriting every DOM inline style, or widening network policy.
Browser/user-agent and inline-important/transition rules retain their native cascade
semantics; see `docs/CUSTOM_CSS.md`.

The current `ThemeColors` interface has 20 semantic values:

| CSS variable          | ThemeColors key    | Purpose                                                        |
| --------------------- | ------------------ | -------------------------------------------------------------- |
| `--bg-app`            | `bg`               | main-window shell background (see the single-layer rule below) |
| `--bg-settings`       | `settingsBg`       | settings window shell background                               |
| `--accent`            | `accent`           | product/focus accent                                           |
| `--text-primary`      | `textPrimary`      | primary content                                                |
| `--text-secondary`    | `textSecondary`    | secondary content                                              |
| `--text-muted`        | `textMuted`        | descriptions/metadata                                          |
| `--text-faint`        | `textFaint`        | lowest-emphasis text/icons                                     |
| `--placeholder-color` | `placeholderColor` | placeholders                                                   |
| `--border-color`      | `border`           | regular borders                                                |
| `--border-subtle`     | `borderSubtle`     | dividers/quiet borders                                         |
| `--card-bg`           | `cardBg`           | card/elevated controls                                         |
| `--surface-bg`        | `surfaceBg`        | popovers/panels                                                |
| `--statusbar-bg`      | `statusBarBg`      | footer/status bar                                              |
| `--hover-bg`          | `hoverBg`          | hover and quiet selected surfaces                              |
| `--input-bg`          | `inputBg`          | inputs and inset surfaces                                      |
| `--selection-color`   | `selectionColor`   | selection/current state                                        |
| `--success-color`     | `successColor`     | successful state                                               |
| `--danger-color`      | `dangerColor`      | destructive/error state                                        |
| `--warning-color`     | `warningColor`     | caution/emphasis states                                        |
| `--scrollbar-color`   | `scrollbarColor`   | scroll thumb                                                   |

Static (non-theme-mapped) accent/scrim/shadow tokens live alongside in `app.css` `:root`: `--favorite-color` (favorite star/filter accent; follows the resolved scheme — light `#9a6b00`, dark `#e2c05d`, mirroring `defaultIconColor("star", …)` in `src/lib/types/clipboard.ts` and locked by `scripts/theme-contrast.test.mjs`), `--modal-scrim` / `--modal-scrim-filter` (shared modal scrim consumed by the global `dialog::backdrop` rule and div-based overlays; full-screen shells keep stronger local scrims), and `--shadow-float` (elevated floating-surface shadow shared by dialogs, context menus, and the find bar).

Filled controls with white labels (primary/danger buttons, checked checkbox, selected calendar day) use `--selection-solid` / `--danger-solid` and their `-hover` variants instead of `--selection-color` / `--danger-color` directly. They derive from the user's tokens: dark palettes (`:root[data-theme-scheme="dark"]`, set by `theme-init.js` and `applyThemeColors` from the resolved palette) deepen them with `color-mix(… 80%/82%, #000000)` so white text keeps AA contrast, and hover deepens the solid further — never use `filter: brightness()` on a filled white-text control, it lowers contrast.

Semantic text and icon ink uses `--success-text` / `--danger-text` / `--warning-text`: light palettes resolve them to the (AA-tuned) `--*-color` presets, dark palettes mix 75% white so tinted feedback backgrounds stay legible. Use these for `color`; keep the raw `--success-color` / `--danger-color` / `--warning-color` tokens for borders, fills, dots, and tint backgrounds. Do not mix semantic colors with white in component CSS for text — that was unreadable in light mode (warning fell to 1.5:1). The light presets are `success #237233`, `danger #bd2828`, `warning #8a5300` and must stay aligned in `LIGHT_THEME_COLORS`, `app.css`, and `static/theme-init.js`.

The low-emphasis text tokens are also AA on the surfaces they paint: light `textMuted #5c5c5c`, `textFaint #6b6b6b`, `placeholderColor #6b6b6b`; dark `textFaint #909090`, `placeholderColor #8a8a8a`. Use `--text-muted` (never `--text-faint`) for status-bar copy; `--text-faint` is for the lowest-emphasis text and icons only. `scripts/theme-contrast.test.mjs` locks these preset ratios and the alignment of `LIGHT_THEME_COLORS`/`DARK_THEME_COLORS` with `app.css` root defaults and `static/theme-init.js` — update all three sources together.

Use these variables for reusable surfaces, text, borders, controls, and status states. Derive translucency with `color-mix` instead of inventing parallel shades.

Literal colors are acceptable only for content-defined rendering where theme semantics are not the source of meaning, such as syntax token colors, media backdrops, forced-colors overrides, or intentionally fixed source/category tones. Those cases are niche and must be reviewed/documented rather than generalized.

The optional color-icon mode (`general.colorIcons`) resolves `generalSettings.iconColors[name] ?? defaultIconColor(name, scheme)`. `DEFAULT_ICON_COLORS` in `src/lib/types/clipboard.ts` is the built-in palette; the amber family (`star`, `filter`, `edit`, `pause`) additionally has light-scheme overrides in `LIGHT_ICON_COLOR_OVERRIDES` because the dark-palette yellow drops below 3:1 on light surfaces. The scheme comes from the reactive `themeScheme` store (`utils/settings/theme.ts`, updated by `applyThemeColors` and seeded from `data-theme-scheme`), so `AppIcon` and the icon-color picker re-resolve live on settings and system-theme changes. User overrides win in every scheme. Turning `colorIcons` off restores `currentColor`; `Toolbar` filter icons no longer hard-code per-tab hues, so monochrome mode inherits the button color. Icons inside semantic containers (`CardDateDialog`'s warning-tinted date badge, checkboxes) pass `mono` so the container's CSS `color` applies. See `niche_ui_style.md` for the open review question about the remaining palette families.

## Global font and display variables

| Variable                  | Current default            | Use                                                                                                                                                                   |
| ------------------------- | -------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `--font-ui-family`        | mono stack (see `app.css`) | interface font family; set only by `applyUiFontToDocument` from the `general.uiFontFamily` setting (`mono` \| `system`); code previews keep their dedicated mono font |
| `--font-size-base`        | `14px`                     | general UI/body                                                                                                                                                       |
| `--font-size-small`       | `calc(secondary + 1px)`    | compact controls/badges (resolves to 12px at defaults)                                                                                                                |
| `--font-size-secondary`   | `11px`                     | metadata/descriptions                                                                                                                                                 |
| `--font-size-tiny`        | `10px`                     | smallest notes                                                                                                                                                        |
| `--font-size-cardTitle`   | `13px`                     | card title                                                                                                                                                            |
| `--font-size-cardPreview` | `11px`                     | card preview                                                                                                                                                          |

`settings-bootstrap.ts` applies these and the 20 theme variables at startup. Live settings panels must update the same contract; do not create alternate variable names for the same meaning. Cross-window live preview of `uiFontFamily` rides the dedicated `settings-font-changed` event (same channel as the font sizes).

First paint: `applyThemeColors` snapshots colors and mode into `localStorage`
(`THEME_CACHE_KEY`, `THEME_MODE_CACHE_KEY`). Synchronous `static/theme-init.js`
retains explicit palettes, but re-resolves system mode using the current
`prefers-color-scheme`, including a fresh profile or blocked/corrupt storage.
The app.html/app.css fallbacks are light with a dark media override. Keep both
cache keys, preset palettes and all 20 variable mappings aligned. The hydrated
settings store remains authoritative. Root/panel listeners release on teardown;
automatic code highlighting and browser controls follow the resolved palette.
The focused theme and mounted-layout UTs cover these contracts, including
palette parity; they do not replace native platform visual verification.

In system mode, the main window starts hidden and is revealed only after the
frontend has hydrated the resolved theme, because it is always transparent with
no native backdrop and the CSS backdrop owns its colour. Bootstrap updates
opaque native backdrops on theme changes for the settings window (`settingsBg`)
and float panel (`bg`). Native preference delivery and first-frame composition
require platform checks.

The native window needs the same treatment, because no CSS can cover the gap between `show()` and the first webview frame. Do not give a transparent window an opaque `backgroundColor`: tao paints that brush with `FillRect` (alpha ignored), so `#00000000` still erases the client area solid black, and without any brush the unpainted surface flashes white. Instead: the config main window is `create: false`, and `src-tauri/src/lib.rs` **always** builds it with `transparent(true)` and **no creation-time brush** (`builder.background_color` is never called). That surface is the crux: `tauri-runtime-wry` creates a softbuffer surface for every transparent window and `draw_surface` fills it with the builder colour, discarding alpha (`unwrap_or(0)` paints black). Because it sits _below_ the webview it defeats WebView2's per-pixel transparency — the CSS backdrop composites against this surface instead of the desktop, so a light backdrop is mathematically indistinguishable from an opaque one and the opacity slider looks dead. Seeding the brush only when the _saved_ backdrop was opaque fixed the default case but still froze the slider for the whole session whenever the app started opaque (transparency 100%, an effect, or text-dimmed opacity) and was later made translucent; accepting one white frame before the webview paints keeps the slider live. Never create this window opaque or write a native backdrop afterwards: the transparency decision is fixed at controller creation (`set_background_color` promotes any non-zero alpha to 255 and cannot be undone), so a window built opaque ignores `windowTransparency` for its whole life and only a restart — which rebuilds from saved config — appears to apply the slider. Creation time is what matters: WebView2 only drops its initial white surface when the default background is set while the controller is created — the settings window's creation-time `backgroundColor` is why it never flashes, while `Window.setBackgroundColor` / `Webview.setBackgroundColor` from the page are applied too late and still flash white. The float panel is built at runtime with `transparent(true)`, so `revealFloatPanel` seeds both surfaces with the resolved `bg` before `show()`. Reveal timing: the backend `show`s the window directly (`platform::restore_main_window`) and the window reappears on its last painted WebView2 surface. Do not suspend the hidden webview (`TrySuspend`) to save memory: WebView2 cannot render for a hidden window, so the `Resume` it needs re-creates the composition surface and repaints only after the window is already visible — that is the one-frame content flash a light theme makes obvious. The main window also receives `WS_CLIPCHILDREN` at creation (`platform::enable_child_clipping`): tao's `WM_ERASEBKGND` fills the entire client rectangle with the background brush and tao does not set that style, so otherwise a show or repaint can cover the WebView2 child with the backdrop for one frame. Runtime native backdrops are **settings/float only**: `applyNativeBackdrop` never touches the main window, because `Webview.setBackgroundColor(null)` resolves to opaque white in tauri-runtime-wry (`webview.set_background_color(color.map(Into::into).unwrap_or((255, 255, 255, 255)))`), so one page-driven write freezes that webview opaque and makes `windowTransparency` look dead until a restart recreates the window. CSS alone owns main-window translucency. Only `settings-bootstrap`-applied post-hydration colors may be cached — applying the store before the load gate resolves would snapshot placeholder defaults.

## Backdrop translucency: exactly one painted layer

`settings-bootstrap.ts` publishes the window transparency as concrete factors on
`--window-opacity-mix`, `--window-opacity-glass` and `--window-opacity-shell`.
Only **one** element may paint `--bg-app` with one of them. Two translucent
layers composite their alphas (`1 - (1 - a)^2`), so the slider value stops being
the alpha that reaches the desktop: with `body` and `.app-shell` both at 60% the
effective alpha was 84% and the lower half of the range read as "the slider did
nothing". `.app-shell` owns the main window's backdrop colour; `body` keeps only
the top highlight gradient. When adding a full-bleed surface, check whether it
paints a backdrop colour before the shell already does.

Note the WebView2 limit behind this: the page can only composite against the
webview surface, not the desktop, unless the window itself uses
DirectComposition. Zeroing every CSS layer's alpha leaves the default WebView2
background showing rather than the desktop.

## Settings semantic metrics

`StorageSettingsDialog.svelte` defines the settings scope variables consumed by shell and child panels:

| Variable                                                                           | Standard fallback/use                           |
| ---------------------------------------------------------------------------------- | ----------------------------------------------- |
| `--settings-page-title-size`                                                       | base + 4px; standalone panel `h2`               |
| `--settings-heading-size`                                                          | base - 1px; card/section heading                |
| `--settings-description-size`                                                      | secondary size; descriptions and breadcrumb     |
| `--settings-note-size`                                                             | tiny size; notes/counts                         |
| `--settings-control-size`                                                          | secondary size; buttons/inputs/select/list rows |
| `--settings-feedback-size`                                                         | description size                                |
| `--settings-feedback-radius`                                                       | 7px                                             |
| `--settings-card-radius`                                                           | 9px                                             |
| `--settings-control-radius`                                                        | 6px                                             |
| `--settings-icon-radius`                                                           | 7px                                             |
| `--settings-close-size` / `--settings-close-radius` / `--settings-close-font-size` | 28px / 7px / 19px                               |

Use a semantic setting variable when it fits. A raw metric is acceptable for a genuinely component-specific geometry (for example a color swatch or circular knob), not as a second spelling of an existing setting token.

## Shared settings primitives

`settings-shared.css` currently owns:

- standalone `header`, `.eyebrow`, `h2`, header description, and `.close-button`;
- `.settings-scroll` scroll container;
- `.setting-card`, `.toggle-card`, `.setting-heading`, `.setting-icon`, `.heading-inline`, `.value-label`; `.setting-icon` is the shared icon tile — outline only (`1px var(--border-color)`, transparent background) instead of the old gray `--hover-bg` block. The settings-shell and About brand tiles mirror that treatment. Sidebar primary-nav rows stay transparent at rest (only hover/active paint a surface).
- `.setting-heading` `padding-bottom: 6px` is the reserved gap to content that follows the heading inside the same card (slider/textarea/list below). It must be neutralized whenever the heading is the card's only stacked content or last rendered element, otherwise the card renders bottom-heavy (or off-center when the container is a centered row). Covered globally by `.toggle-card .setting-heading` (centered control rows) and `.setting-card > .setting-heading:last-child` (heading-only cards, and cards whose follower is conditionally absent, e.g. idle `BackgroundOperationStatus`). Centered rows that wrap the heading in an extra element (`.transfer-row`, `.stats-metric-heading`, `.preset-heading-row`) opt out via rules in this file. Any new card pattern that ends with its heading or centers a heading in a row must add the same opt-out. Card-heading markup itself is centralized in `EntryHeading.svelte` (wrapper + icon tile + label/description, with `class`/`textClass`/`descClass`/`children`/`trailing` passthroughs); do not hand-roll it in panels, and remember that heading elements therefore cannot be reached by panel-scoped selectors — style them here or through the panels' `:global()` pattern.
- Resting settings controls are border-only: `.settings-dialog` scopes `--input-bg: transparent`, so inputs, selects, toggle tracks, inset tiles and textareas that consume `var(--input-bg)` (including shared `SearchField`, `ColorField`, `DatePicker`) lose their gray fill without per-panel edits. Quiet buttons and icon/avatar tiles use a transparent rest state and paint `--hover-bg` only on hover; slider rails and the sidebar usage track keep `--hover-bg` because they are fills, not backgrounds.
- `.toggle-switch`, `.toggle-knob` and active/disabled states;
- `.popover-surface` shared dropdown popover visual primitive (used by both settings and the main page): `z-index: 100`, `width: max-content`, `max-width: calc(100vw - 16px)`, `1px var(--border-color)` border, `8px` radius, `--surface-bg`, `0 8px 28px` shadow; plus shared `button`/`:hover`/`.selected`/`:disabled` states (`--text-secondary`/`--text-primary`, `--hover-bg`, `--selection-color` + 8% mix, `7px 12px` padding). Option buttons wrap their label in a `<span>` that fills the button's content box (`flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis`) and align via `text-align`: `center` by default, `right` when the list-level `.text-overflow` class is present. Overflowing labels are truncated by `alignDropdownOptionText()` (`src/lib/utils/settings/dropdown.ts`): it measures each label span's `scrollWidth` against `clientWidth` (falling back to the button), cuts the text at a character boundary to fit and appends `闁炽儺娉? then the list-level `text-align: right`makes the truncated result flush right exactly like the fitting options - no hard clipping, so no half character ever shows at the cut point. The full label is stored in the button's`title`for hover. The function runs on open and on option-list changes (both settings`CustomSelect`and main-page dropdowns); spans are re-created per open, so truncation always starts from the full text. The DatePicker calendar popover does not call it, so its grid/footer buttons (direct text nodes, no label spans) are unaffected. Because`width: max-content`is what sizes the popover to its longest item, do not force an inline`width` on the popover (it would override the natural size and freeze the width at a stale value). Dropdown popover widths stay content-based (`width: max-content`), capped at `150px`- the truncation threshold beyond which`alignDropdownOptionText()`cuts labels - so short lists (e.g. a two-character date option) render at their natural width instead of stretching. Each surface keeps its own positioning: settings`.custom-select-popover`adds`position: fixed`with JS-computed`top`/`left`plus an inline`min-width`=`max(trigger width, content width)`capped at`150px`(so the list never collapses below its trigger),`max-width: 150px`, `max-height: 240px`, `overflow-x: hidden`+`overflow-y: auto`; the main-page `.dropdown-popover`(source app/date/tag filters) keeps`position: absolute; top: calc(100% + 4px); right: 0; min-width: 100%; max-width: 150px; overflow: hidden` on its relative wrapper, so the list's minimum width equals the trigger button's FIXED width (`width: 80px`on`.filter-dropdown-btn`; the label truncates with ellipsis via `.dropdown-label { min-width: 0; max-width: 80px; overflow: hidden; text-overflow: ellipsis }`) - the list never renders narrower than the button, short lists are not stretched beyond the button width, and 150px remains the cap where truncation kicks in. Because`width: max-content`sizes the popover to its longest item, do not force an inline`width`or a CSS`min-width` of 150px on the popover - it would freeze the natural size and stretch short lists.
- `.settings-select` shared control/button base (input look: custom arrow, hover/focus/disabled states). Settings dropdowns must use the `CustomSelect.svelte` component, not native `<select>`/`<option>`; the trigger keeps the closed `.settings-select` look, opening into the shared `.popover-surface` described above.
- `.setting-actions-row` is the shared action-button group: a wrapping flex row that right-aligns its buttons by default (`justify-content: flex-end`, `gap: 10px`), used under a card's heading/fields (backup, custom CSS, background operation status). Do not override it per panel just to re-align a button group; a `.settings-state` line inside the row fills the remaining space and leaves the trailing button at the right edge.
- `.setting-card-row` action-button rules target direct child buttons only, so nested `CustomSelect` triggers and popover options retain the same shared dropdown styling as the theme selector. Per-use select classes may change control dimensions (for example the `64px` unit selector), but must not redefine the trigger or list visual treatment.
- `.transparency-slider` including WebKit and Firefox tracks/thumbs;
- `.settings-feedback` success/error states;
- `.settings-state` loading/unavailable placeholder state (centered muted text), `.readonly-hint` (muted note under disabled color settings), `.visually-hidden` (offscreen label), `.auto-save-note`, and the default pointer cursor for buttons;
- `.restart-note` for restart-required notices in general-settings cards;
- `.settings-warning-note` for an inline warning paragraph (`role="alert"`, `--warning-color`/`--warning-text` on a tinted `--surface-bg` with `--settings-feedback-radius`), used when a sync action is blocked pending explicit confirmation;
- `.settings-platform-note` for a muted note stating that the running OS cannot honor a setting — the capture panel's polling caveat, the keyboard panel's missing global-shortcut backend, and the sensitive-content panel's Windows-only clipboard auto-clear all use it. It is shared because multiple panels need the same rule; a second panel-local copy of that note style is the duplication this class exists to prevent.

`src/routes/+layout.svelte` imports this file globally. New child panels must rely on these primitives and add only their panel-specific layout. `LayoutSettingsPanel.svelte` is the cleanest minimal example. `GeneralSettingsPanel.svelte`, `FontSizeSettingsPanel.svelte`, `ThemeSettingsPanel.svelte`, and `KeyboardSettingsPanel.svelte` demonstrate scoped extensions.

Legacy/local duplication has been removed from the ignored-app panel (it now uses shared header, scroll, feedback, toggle, and card primitives); remaining shell-local rules are density/input-reset modifiers recorded in `niche_ui_style.md` and are not a license to copy shared rules.

## CSS ownership decision

Before adding a rule, place it at the narrowest correct stable level:

- Theme color or global accessibility/reset 闂?`app.css`, `ThemeColors`, presets, and `theme.ts` together.
- Global scrollbar treatment (thin width, themed thumb via `--scrollbar-color`) 闂?`app.css` on the universal `*` selectors; components only add scrollability, never per-scope scrollbar rules. The `.filters` row is the intentional exception (hidden scrollbar).
- Shared settings card/control/feedback primitive 闂?`settings-shared.css`.
- Settings navigation and shell layout 闂?`StorageSettingsDialog.svelte`.
- One reusable component's unique layout 闂?that component's scoped `<style>`.
- One-off content visualization 闂?scoped style plus a note in `niche_ui_style.md` if it does not follow the general theme contract.

Do not use a parent scoped selector to style inside a child Svelte component. Pass props/classes or move the shared rule into a global/shared stylesheet.

## Form and control conventions

- Toggle card: label/icon/description on the left, switch or compact control on the right in one row.
- Slider card: heading/value on one row, unwrapped `input[type="range"].transparency-slider` below, and `--slider-pct` updated from the current value.
- Number input: use textfield appearance and hide WebKit spin buttons.
- Select: remove the native arrow only when the replacement affordance and theme behavior are deliberately handled; use settings control size/radius/colors.
- Feedback: use `.settings-feedback` with `.success`; keep it dismissible by time and accessible through appropriate live/status semantics.
- Buttons, inputs, textareas, selects, links, `tabindex` elements and ARIA role controls (`button`/`tab`/`option`/`menuitem`/`switch`/`checkbox`/`combobox`) share the global `:focus-visible` ring in `src/app.css` (with a `forced-colors` variant). Never suppress it with component-level `outline: none`/`0`; components may add border/background focus state on top of the ring.

## Fixed layer order

| Layer                         | Current z-index |
| ----------------------------- | --------------- |
| settings backdrop             | 50              |
| detail backdrop/panel         | 51 / 52         |
| image viewer overlay/controls | 200 / 201       |
| main search suggestion panel  | 110             |
| context menu                  | 9999            |

Dropdown popovers use a local stacking context around 100. Check the complete stacking context before changing a value; do not solve one overlap by arbitrary escalation.

## Style change gate

1. Identify whether the task changes the main page, settings, or a niche surface.
2. Inspect the target plus sibling components that use the same primitive.
3. Confirm token/ownership placement using this reference.
4. Search for duplicate selectors and raw colors/metrics before adding new declarations.
5. Keep markup hierarchy, keyboard focus, overflow, narrow-window behavior, and reduced/high-contrast behavior intact.
6. Run `npm run check` and `npm run build`.
7. Perform rendered/runtime comparison in dark and light/custom theme when the change affects theme-facing UI; test the target window size and a narrow size.
8. Record a new niche exception in `niche_ui_style.md` rather than treating it as a general rule.
9. Run the documentation currency gate before commit.
