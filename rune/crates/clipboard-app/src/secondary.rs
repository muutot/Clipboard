//! M4 secondary windows: settings and float panel.
//!
//! Both are `SharedWindowSpec<State>`: Rune keeps their state in sync with the main window and
//! closing one does not close the app (see `SharedWindowSpec` docs in the pinned revision). This
//! is the Rune equivalent of the released app's three WebviewWindows, without a WebView.
//!
//! Settings layout mirrors `StorageSettingsDialog.svelte`: a 168 px left navigation tree with a
//! search field and section groups, a parent-owned right detail header (breadcrumb, count,
//! section tabs, description) over a scrolling card list, and a status bar. All M3 typed editors
//! and handlers are preserved.

use clipboard_core::config::{AutostartPlan, AutostartStatus};
use clipboard_core::settings_registry::SectionEntry;
use rune::tok::type_;
use rune::{
    Cx, El, FileDialogOptions, Key, KeyEvent, ScrollSpec, Tx, col, edit_access, el, row, text,
    text_input,
};

use crate::State;
use crate::palette::Palette;

const NAV_WIDTH: f32 = 168.0;
const NAV_ROW_HEIGHT: f32 = 26.0;
const NAV_GROUP_HEIGHT: f32 = 22.0;

/// Factory for an extra settings card mounted by `detail_pane`.
type CardFactory = fn(&State, Palette) -> El;

/// Extra cards mounted by `detail_pane` for the few sections that need more than the generated
/// inventory fields (theme pack editor, autostart/retention/integrity actions, ignored-app demo).
/// One lookup replaces the per-id if-else chain; adding a section card is one table row here.
const EXTRA_CARDS: &[(&str, CardFactory)] = &[
    ("custom_css", theme_pack_card),
    ("general_general", autostart_info_card),
    ("storage_limits", retention_action_card),
    ("storage_tools", integrity_check_card),
    ("storage_tools", export_info_card),
    ("capture", ignored_apps_card),
    ("tags_rules", auto_tag_rules_info_card),
];

/// Settings window view: the 29-section registry on the left, the selected panel's typed
/// controls on the right. Sections with no typed settings yet still have a route; their panel
/// says so honestly.
pub fn settings_view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let entries = clipboard_core::settings_registry::sections();
    let selected = state.settings.section.min(entries.len().saturating_sub(1));
    let current = &entries[selected];
    // One filtered list drives both the nav and the detail pane's empty state, so the two can
    // never disagree about whether the current query matched anything.
    let visible = matching_nav_entries(state, entries);
    let search_empty = !state.settings.query.text.trim().is_empty() && visible.is_empty();

    col()
        .key("settings-root")
        .w_full()
        .h_full()
        .fill(palette.bg_settings)
        .child(top_bar(state, palette))
        .child(
            row()
                .key("settings-main")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(0.0)
                .child(nav_pane(state, &visible, selected, palette))
                .child(detail_pane(state, current, palette, search_empty)),
        )
        .child(settings_status_bar(state, palette))
}

/// Registry sections visible for the current query. The predicate is the pre-existing nav filter
/// (hit section ids from the search index, then literal id/label fallback); it is only moved here
/// so the nav and the empty state share one result. With an empty query every section is visible.
fn matching_nav_entries<'a>(
    state: &State,
    entries: &'a [SectionEntry],
) -> Vec<(usize, &'a SectionEntry)> {
    let query = state.settings.query.text.trim();
    let lower = query.to_ascii_lowercase();
    let hits = if query.is_empty() {
        None
    } else {
        Some(state.settings.index.matching_sections(query))
    };
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            hits.as_ref().is_none_or(|ids| {
                ids.iter().any(|id| id == entry.id)
                    || entry.id.contains(&lower)
                    || entry.label.to_ascii_lowercase().contains(&lower)
            })
        })
        .collect()
}

/// Top drag band: a small brand tile and a wide search field, mirroring the released settings
/// window's brand + sidebar search but kept in one window-wide drag header.
fn top_bar(state: &State, palette: Palette) -> El {
    let searching = !state.settings.query.text.is_empty();
    row()
        .key("settings-title")
        .window_drag()
        .w_full()
        .h(48.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], palette.border_subtle)
        .child(
            el().key("settings-brand")
                .size(20.0, 20.0)
                .radius(9.0)
                .fill(palette.accent),
        )
        .child(
            col()
                .key("settings-brand-text")
                .gap(1.0)
                .child(
                    text("Clipboard")
                        .key("settings-heading")
                        .font(type_::TITLE)
                        .color(palette.text_primary),
                )
                .child(
                    text(state.t("toolbar.settings"))
                        .key("settings-subheading")
                        .font(type_::LABEL)
                        .color(palette.text_faint),
                ),
        )
        .child(el().key("settings-title-spacer").grow(1.0))
        .child(
            text_input(&state.settings.query, type_::LABEL)
                .key("settings-search")
                .label("Search settings")
                // Tauri `StorageSettingsDialog.svelte:363` passes a placeholder via
                // `SearchField.svelte:53`; en.ts:563 is "Search every setting".
                // `text_input` sets the input cold state, so `El::placeholder` paints.
                .placeholder("Search every setting", palette.text_faint)
                .w(220.0)
                .h(28.0)
                .px(10.0)
                .radius(6.0)
                .fill(palette.input_bg)
                .color(palette.text_primary)
                .on_edit(edit_access(|state: &mut crate::State| {
                    &mut state.settings.query
                })),
        )
        .child(if searching {
            row()
                .key("settings-search-clear")
                .role("button")
                .label("Clear settings search")
                .size(20.0, 20.0)
                .center()
                .radius(10.0)
                // Tauri `SearchField.svelte:119-139` `.search-clear` is
                // transparent at rest and paints `--hover-bg` only on hover.
                .fill(rune::Color::TRANSPARENT)
                .hover_fill(palette.hover_bg)
                .on_press(|state: &mut crate::State| state.settings.query.clear())
                .child(text("×").font(type_::LABEL).color(palette.text_muted))
        } else {
            el().key("settings-search-clear-hidden")
        })
}

fn nav_pane(
    state: &State,
    visible: &[(usize, &SectionEntry)],
    selected: usize,
    palette: Palette,
) -> El {
    // `visible` is the filtered list from `matching_nav_entries`, already promoted under the
    // right group headings. Searching only narrows the tree — it never opens a section (Tauri
    // `StorageSettingsDialog.svelte:501-523` shows a separate result list and keeps nav state).
    let mut children: Vec<El> = Vec::new();
    let mut last_section: Option<clipboard_core::settings::Section> = None;
    let searching = !state.settings.query.text.trim().is_empty();
    for &(index, entry) in visible {
        if last_section != Some(entry.section) {
            // A group heading that survived filtering is a hit group. Promote its colour from
            // text-faint to text-muted while searching, mirroring the way Tauri's sidebar keeps
            // matching groups visible under their heading (StorageSettingsDialog.svelte:377-386).
            children.push(
                row()
                    .key(format!("nav-group-{}", entry.section.as_str()))
                    .w_full()
                    .h(NAV_GROUP_HEIGHT)
                    .px(5.0)
                    .center_y()
                    .child(
                        text(entry.section.as_str().to_ascii_uppercase())
                            .font(type_::LABEL)
                            .color(if searching {
                                palette.text_muted
                            } else {
                                palette.text_faint
                            }),
                    ),
            );
            last_section = Some(entry.section);
        }
        let active = index == selected;
        children.push(
            row()
                .key(format!("nav-{}", entry.id))
                .role("button")
                .label(entry.label)
                .checked(active)
                .w_full()
                .h(NAV_ROW_HEIGHT)
                .px(10.0)
                .center_y()
                .radius(6.0)
                .fill(if active {
                    palette.hover_bg
                } else {
                    // Tauri: `.settings-primary-nav button { background: transparent }` over the
                    // `--surface-bg` sidebar, so match the sidebar surface at rest.
                    palette.surface_bg
                })
                .on_press(move |state: &mut State| state.settings.section = index)
                .child(text(entry.label).font(type_::LABEL).color(if active {
                    // Tauri active rows use `--text-primary`, not the product accent.
                    palette.text_primary
                } else {
                    palette.text_secondary
                })),
        );
    }
    if children.is_empty() {
        children.push(
            text("No matching sections")
                .key("nav-empty")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .wrap(),
        );
    }

    col()
        .key("settings-nav")
        .w(NAV_WIDTH)
        .min_w(0.0)
        .min_h(0.0)
        .gap(2.0)
        // Tauri `.settings-sidebar`: `padding: 16px 12px 13px`.
        .px(12.0)
        .pt(16.0)
        .pb(13.0)
        .fill(palette.surface_bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], palette.border_subtle)
        .child(
            col()
                .key("settings-nav-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children(children),
        )
        .child(rule(palette))
        .child(
            text("↑↓ select · Enter open · Esc close")
                .key("settings-nav-hint")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .wrap(),
        )
}

fn detail_pane(state: &State, entry: &SectionEntry, palette: Palette, search_empty: bool) -> El {
    // Every registry id has an inventory section; the generated 163-field inventory is the single
    // source of truth for the detail pane. An empty section is intentional (info only), not a
    // signal to fall back to the small hand-written registry.
    let fields = state
        .settings
        .inventory
        .section(entry.id)
        .map(|section| section.settings.clone())
        .unwrap_or_default();
    debug_assert!(
        !fields.is_empty(),
        "registry id '{}' has no matching inventory section",
        entry.id
    );
    let field_count = fields.len();

    col()
        .key("settings-detail")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(0.0)
        .child(
            col()
                .key("settings-detail-header")
                .w_full()
                .gap(6.0)
                // Tauri `.settings-section-header`: `padding: 13px 18px 12px`.
                .px(18.0)
                .pt(13.0)
                .pb(12.0)
                .child(
                    row()
                        .key("settings-breadcrumb-row")
                        .w_full()
                        .center_y()
                        .child(
                            text(format!(
                                "{} / {}",
                                entry.section.as_str(),
                                entry.label
                            ))
                            .key("settings-breadcrumb")
                            .font(type_::SECTION)
                            .color(palette.text_primary),
                        )
                        .child(el().key("settings-breadcrumb-spacer").grow(1.0))
                        .child(
                            text(if search_empty {
                                "No settings matched".into()
                            } else {
                                format!("{field_count} settings")
                            })
                            .key("settings-count")
                            .font(type_::LABEL)
                            .color(palette.text_faint),
                        ),
                )
                .child(
                    text(format!("Batch · {}", entry.batch.as_str()))
                        .key("settings-section-subtitle")
                        .font(type_::LABEL)
                        .color(palette.text_muted),
                ),
        )
        .child(rule(palette))
        .child(
            col()
                .key("settings-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(8.0)
                // Tauri `.settings-scroll`: `padding: 14px 18px 48px`.
                .px(18.0)
                .pt(14.0)
                .pb(48.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                // Tauri `StorageSettingsDialog.svelte:518-522` shows `.settings-search-empty`
                // with the query when the result list is empty; the Rune tree has a single detail
                // pane, so the equivalent empty state replaces the section's cards here.
                .child(if search_empty {
                    col()
                        .key("settings-search-empty")
                        .w_full()
                        .gap(6.0)
                        .px(10.0)
                        .py(14.0)
                        .center()
                        .radius(6.0)
                        .fill(palette.card_bg)
                        .border(1.0, palette.border_color)
                        .border_dash(4.0, 3.0)
                        .child(
                            // Tauri en.ts:569 `settingsSearchNoResults` = "No settings match
                            // “{query}”"; interpolate the trimmed query the same way.
                            text(format!(
                                "No settings match \"{}\"",
                                state.settings.query.text.trim()
                            ))
                            .key("settings-search-empty-title")
                            .font(type_::LABEL)
                            .color(palette.text_muted)
                            .wrap(),
                        )
                        .child(
                            text("Try a shorter term or clear the search box.")
                                .key("settings-search-empty-hint")
                                .font(type_::LABEL)
                                .color(palette.text_faint)
                                .wrap(),
                        )
                } else {
                    el().key("settings-search-empty-hidden")
                })
                .children(
                    if search_empty {
                        Vec::new()
                    } else {
                        fields
                            .iter()
                            .map(|field| field_row(state, field, palette))
                            .collect::<Vec<El>>()
                    },
                )
                // One table lookup replaces the old id-specific if branches and their hidden
                // placeholders; `filter` (rather than `find`) lets one section mount more than
                // one extra card — `storage_tools` now has both integrity check and export info.
                // Search-empty keeps all extra cards unmounted as before.
                .children(
                    if search_empty {
                        Vec::new()
                    } else {
                        EXTRA_CARDS
                            .iter()
                            .filter(|(id, _)| *id == entry.id)
                            .map(|(_, card)| card(state, palette))
                            .collect::<Vec<El>>()
                    },
                )
                .child(if search_empty {
                    el().key("settings-note-hidden")
                } else {
                    text(if field_count == 0 {
                        "This section has no editable settings in the preview."
                    } else {
                        "Click a control to edit its value; changes are validated and saved immediately under the preview data root."
                    })
                    .key("settings-note")
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .wrap()
                }),
        )
}

fn settings_status_bar(state: &State, palette: Palette) -> El {
    let total = state.settings.inventory.sections.len();
    row()
        .key("settings-status")
        .w_full()
        .h(30.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(palette.statusbar_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], palette.border_subtle)
        .child(
            el().key("settings-status-dot")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(palette.success),
        )
        .child(
            text(format!("{total} sections registered"))
                .key("settings-status-text")
                .font(type_::LABEL)
                .color(palette.text_faint),
        )
        .child(el().key("settings-status-spacer").grow(1.0))
        .child(
            text(state.settings.theme_status.as_deref().unwrap_or(""))
                .key("settings-status-message")
                .font(type_::LABEL)
                .color(palette.text_muted),
        )
}

fn rule(palette: Palette) -> El {
    el().key("settings-rule")
        .w_full()
        .h(1.0)
        .fill(palette.border_subtle)
}

fn small_button(
    key: impl Into<String>,
    label: &str,
    palette: Palette,
    action: impl Fn(&mut crate::State) + 'static,
    accent: bool,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(6.0)
        // Tauri quiet action buttons (`.settings-action-btn`,
        // settings-shared.css:221-245) are transparent at rest and paint
        // `--hover-bg` on hover; only the accent variant is filled.
        .fill(if accent {
            palette.accent
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(if accent {
            palette.accent
        } else {
            palette.hover_bg
        })
        .border(
            1.0,
            if accent {
                palette.accent
            } else {
                palette.border_color
            },
        )
        .on_press(action)
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.text_primary))
}

fn small_button_tx(
    key: impl Into<String>,
    label: &str,
    palette: Palette,
    action: impl Fn(&mut crate::State, &mut Tx) + 'static,
    accent: bool,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(6.0)
        // Same transparent rest / hover-fill rule as `small_button`.
        .fill(if accent {
            palette.accent
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(if accent {
            palette.accent
        } else {
            palette.hover_bg
        })
        .border(
            1.0,
            if accent {
                palette.accent
            } else {
                palette.border_color
            },
        )
        .on_press_tx(action)
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.text_primary))
}

/// How many recent rows the float panel lists. The released float page calls
/// `loadClipboardHistory(100, 0)` (`src/routes/float/+page.svelte:81`), so the preview mirrors
/// that page size; `State.rows` is already ordered by `last_used_at_ms DESC`, so the first N
/// entries are exactly the recent items. No new `State` field or reload path is needed.
const FLOAT_ROW_LIMIT: usize = 100;

/// Float panel: a narrow always-on-top window showing the recent clipboard rows as a scrollable
/// list. The released float window (`+page.svelte`) is a header over a scrollable card list where
/// clicking a row copies it; this is the Rune equivalent, backed entirely by the shared
/// `State.rows`. Each row reuses the main window's card language (`view.rs::history_row`):
/// transparent at rest, accent when selected, radius 7, `6/8/4` padding, BODY/SECTION text.
pub fn float_view(state: &State, cx: &mut Cx<State>) -> El {
    let palette = state.palette(cx.system_dark());
    let rows: Vec<El> = state
        .rows
        .iter()
        .take(FLOAT_ROW_LIMIT)
        .enumerate()
        .map(|(index, row)| float_row(state.selected == Some(index), row, palette))
        .collect();

    col()
        .key("float-root")
        .w_full()
        .h_full()
        .gap(0.0)
        .fill(palette.bg_app)
        .child(
            row()
                .key("float-title")
                .window_drag()
                .w_full()
                .h(24.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], palette.border_subtle)
                .child(
                    text("Quick clipboard")
                        .key("float-heading")
                        .font(type_::SECTION)
                        .color(palette.text_muted),
                )
                .child(el().key("float-title-spacer").grow(1.0))
                .child(
                    el().key("float-dot")
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(palette.accent),
                ),
        )
        .child(
            col()
                .key("float-list")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(4.0)
                .pt(4.0)
                .pb(4.0)
                .gap(4.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children(if rows.is_empty() {
                    vec![
                        text("No history yet.")
                            .key("float-empty")
                            .font(type_::LABEL)
                            .color(palette.text_muted),
                    ]
                } else {
                    rows
                }),
        )
}

/// One float row. A press selects the row (loading its full detail through the existing
/// `State::select_by_id`) and copies that detail text with `Tx::copy_then` — the released float
/// page's default left-click action (`docs/USER_GUIDE.md:134`). Both are existing methods, so no
/// new state or platform API is introduced here.
fn float_row(selected: bool, row: &clipboard_core::history::HistoryRow, palette: Palette) -> El {
    let id = row.id.clone();
    col()
        .key(format!("float-row-{}", row.id))
        .role("button")
        .label(format!("{}, {}", row.title, row.preview))
        .w_full()
        // Match the main card: Tauri `ClipboardCard` is transparent at rest, paints `--hover-bg`
        // on hover/focus and mixes the selection colour into the selected surface.
        .px(8.0)
        .pt(6.0)
        .pb(4.0)
        .gap(2.0)
        .radius(7.0)
        .fill(if selected {
            palette.accent.alpha(0.14)
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(palette.hover_bg)
        .press_fill(palette.hover_bg)
        .border(
            1.0,
            if selected {
                palette.accent.alpha(0.70)
            } else {
                rune::Color::TRANSPARENT
            },
        )
        .hover_border(palette.border_color)
        .clip_rounded(7.0)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            state.select_by_id(&id);
            let Some(text) = state.detail.as_ref().map(|detail| detail.text.clone()) else {
                return;
            };
            tx.copy_then(text, |_: &mut State, _, _| {});
        })
        .child(float_text(&row.title, type_::BODY, palette.text_primary))
        .child(float_text(
            &row.preview,
            type_::SECTION,
            palette.text_secondary,
        ))
}

/// One-line, ellipsised row text with the same BODY/SECTION hierarchy as the main card. Embedded
/// whitespace is flattened to single spaces so a wrapped title cannot paint over the next row.
fn float_text(content: &str, style: rune::tok::TextStyle, color: rune::Color) -> El {
    text(float_line(content))
        .font(style)
        .color(color)
        .truncate()
}

fn float_line(content: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;

    let mut chars = content.chars();
    let needs_flatten = chars.any(|ch| ch.is_whitespace() && ch != ' ')
        || content.starts_with(' ')
        || content.ends_with(' ')
        || content.contains("  ");
    if !needs_flatten {
        return Cow::Borrowed(content);
    }
    let mut flattened = String::with_capacity(content.len());
    let mut pending_space = false;
    for ch in content.chars() {
        if ch.is_whitespace() {
            pending_space = !flattened.is_empty();
        } else {
            if pending_space {
                flattened.push(' ');
                pending_space = false;
            }
            flattened.push(ch);
        }
    }
    Cow::Owned(flattened)
}

/// Validate a candidate through the field's schema before touching the store. The status bar is
/// the shared feedback surface for the settings window, so both validation and persistence errors
/// are reported there without changing `State` or silently dropping the edit.
fn commit_value(
    state: &mut State,
    field: &clipboard_core::settings_inventory::FieldDef,
    candidate: serde_json::Value,
) {
    let value = match field.validate(&candidate) {
        Ok(value) => value,
        Err(error) => {
            state.settings.theme_status = Some(error);
            return;
        }
    };
    state.settings.values.set(field.id.clone(), value);
    match state.settings.save() {
        Ok(()) => state.settings.theme_status = None,
        Err(error) => state.settings.theme_status = Some(format!("save failed: {error}")),
    }
}

/// The two inventory placeholders that are already mounted as dedicated cards in `detail_pane`
/// (or intentionally omitted from the preview) must not render a second card. Returns the hidden
/// element for those ids; `capture.sourceMapping` is deliberately excluded because it needs its
/// replacement explanation card in the main flow.
fn hidden_placeholder(field_id: &str) -> Option<El> {
    match field_id {
        // The real Ignored Applications UI is the dedicated card mounted by `detail_pane` in the
        // `capture` section. Hide this inventory placeholder so the section does not show two cards.
        "capture.ignored-applications" => {
            Some(el().key("field-capture-ignored-applications-hidden"))
        }
        // The read-only integrity check is mounted as `integrity_check_card` in `storage_tools`.
        // Hide this inventory placeholder: its "check and attempt repairs" label overstates the
        // preview, which only runs PRAGMA integrity_check and never repairs or vacuums.
        "storage.database-maintenance" => {
            Some(el().key("field-storage-database-maintenance-hidden"))
        }
        _ => None,
    }
}

/// Read-only `info`/`custom` rows are rendered as an explicit label/badge pair instead of an editor.
fn info_field_row(field: &clipboard_core::settings_inventory::FieldDef, palette: Palette) -> El {
    setting_card_with(
        &format!("field-{}", field.id),
        row()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .center_y()
            .child(
                text(&field.label)
                    .font(type_::BODY)
                    .color(palette.text_primary)
                    .min_w(0.0)
                    .grow(1.0)
                    .wrap(),
            )
            .child(
                text(if field.control == "info" {
                    "info"
                } else {
                    "action"
                })
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0),
            ),
        palette,
    )
}

/// F51: read-only statistics card for every `statistics.*` info field. Each card reports a
/// different *real* preview fact where one exists — the loaded history list and its per-kind
/// counts — and says "Preview: not measured" for fields whose telemetry the preview never
/// collects. No timing, memory or database-file-size numbers are fabricated. One card is still
/// rendered per field so the section count and search hits stay intact.
fn statistics_info_card(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    let status = state
        .history_error
        .as_deref()
        .or(state.last_action.as_deref())
        .unwrap_or("none");
    let count_kind = |kind: &str| state.rows.iter().filter(|row| row.kind == kind).count();
    // (primary value, provenance). Storage values come only from `state.rows`, which is the
    // currently loaded/filtered list (capped at PAGE_SIZE), never the whole database. Every other
    // group is explicitly unmeasured because this preview has no telemetry probes wired.
    let (value, provenance): (String, String) = match field.id.as_str() {
        "statistics.storage.total-records" => (
            format!("Loaded history rows: {}", state.rows.len()),
            format!("Last status: {status}"),
        ),
        "statistics.storage.text" => (
            format!("Loaded text rows: {}", count_kind("text")),
            "Counted from loaded rows (filtered, cap 500).".to_owned(),
        ),
        "statistics.storage.links" => (
            format!("Loaded link rows: {}", count_kind("link")),
            "Counted from loaded rows (filtered, cap 500).".to_owned(),
        ),
        "statistics.storage.images" => (
            format!("Loaded image rows: {}", count_kind("image")),
            "Counted from loaded rows (filtered, cap 500).".to_owned(),
        ),
        "statistics.storage.files" => (
            format!("Loaded file rows: {}", count_kind("file")),
            "Counted from loaded rows (filtered, cap 500).".to_owned(),
        ),
        "statistics.storage.database" | "statistics.storage.search-index" => (
            "Preview: not measured".to_owned(),
            "No file-size probe in this preview.".to_owned(),
        ),
        id if id.starts_with("statistics.performance.") => (
            "Preview: not measured".to_owned(),
            "No timing probe in this preview.".to_owned(),
        ),
        id if id.starts_with("statistics.memory.") => (
            "Preview: not measured".to_owned(),
            "No memory probe in this preview.".to_owned(),
        ),
        _ => (
            "Preview: not measured".to_owned(),
            "No local data source for this field.".to_owned(),
        ),
    };
    setting_card_with(
        &format!("field-{}", field.id),
        col()
            .key(format!("statistics-body-{}", field.id))
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .child(
                text(&field.label)
                    .font(type_::BODY)
                    .color(palette.text_primary)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                text(value)
                    .key(format!("statistics-rows-{}", field.id))
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                text(provenance)
                    .key(format!("statistics-status-{}", field.id))
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(
                text("Preview-only counts; not a live performance monitor. The released app's telemetry is not wired here.")
                    .key(format!("statistics-note-{}", field.id))
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .min_w(0.0)
                    .wrap(),
            ),
        palette,
    )
}

/// The editable text field's active editor: input plus Save/Cancel on their own row.
fn text_edit_row(
    id: &str,
    label: &str,
    cancel_label: &'static str,
    draft: &rune::TextEdit,
    schema: clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    // Two rows: the input fills the editor column, and Save/Cancel sit on their own
    // right-aligned row. The editor column grows into the space left by the label
    // instead of taking 100% of the card width: a fixed-width input plus inline
    // buttons overflowed the detail pane at 720x560 (and worse at 520x400), pushing
    // the buttons outside the scroll viewport. `.min_w(0.0)` lets the column shrink
    // below its content width at narrow window sizes.
    col()
        .key(format!("{id}-text-edit"))
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(
            text_input(draft, type_::BODY)
                .key(format!("{id}-text-input"))
                .label(label)
                .w_full()
                .h(28.0)
                .on_edit(|state: &mut crate::State| state.settings.text_draft.editor_mut()),
        )
        .child(
            row()
                .key(format!("{id}-text-actions"))
                .w_full()
                .gap(6.0)
                .justify_end()
                .child(
                    small_button_tx(
                        format!("{id}-text-save"),
                        "Save", // no dictionary key for "Save"
                        palette,
                        move |state: &mut State, _| {
                            let typed = state.settings.text_draft.editor.text.clone();
                            commit_value(state, &schema, serde_json::Value::String(typed));
                            state.settings.cancel_text_edit();
                        },
                        true,
                    )
                    .h(26.0)
                    .px(8.0),
                )
                .child(
                    small_button(
                        format!("{id}-text-cancel"),
                        cancel_label,
                        palette,
                        |state: &mut State| state.settings.cancel_text_edit(),
                        false,
                    )
                    .h(26.0)
                    .px(8.0),
                ),
        )
}

/// Build the control for one editable field. Each branch keeps the original key, label, styling,
/// and handler clones; only the surrounding function boundary moved.
fn field_editor(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    value: &serde_json::Value,
    palette: Palette,
) -> El {
    let id = field.id.clone();
    let label = field.label.clone();
    let schema = field.clone();
    match field.control.as_str() {
        "toggle" => {
            let on = value.as_bool().unwrap_or(false);
            let text_value = if on { "On" } else { "Off" };
            let id = id.clone();
            let schema = schema.clone();
            row()
                .key(format!("{id}-toggle"))
                .role("button")
                .label(format!("{label}: {text_value}"))
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .center()
                .radius(5.0)
                .fill(if on {
                    palette.accent
                } else {
                    palette.surface_bg
                })
                .on_press_tx(move |state: &mut State, _| {
                    let next = !state
                        .settings
                        .values
                        .get(&id, &serde_json::json!(false))
                        .as_bool()
                        .unwrap_or(false);
                    commit_value(state, &schema, serde_json::json!(next));
                })
                .child(
                    text(text_value)
                        .font(type_::LABEL)
                        .color(palette.text_primary),
                )
        }
        "select" => {
            let current = value.as_str().unwrap_or("").to_owned();
            let options = field.options.clone();
            let id = id.clone();
            let schema = schema.clone();
            row()
                .key(format!("{id}-select"))
                .role("button")
                .label(format!("{label}: {current}"))
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .center()
                .radius(5.0)
                // Tauri `.settings-select` (settings-shared.css:335-350) is a
                // 1px `--border-color` border over `--input-bg`, which the
                // settings shell scopes to transparent
                // (StorageSettingsDialog.svelte:575). A solid `surface_bg`
                // fill made this read as a button instead of a field.
                .fill(rune::Color::TRANSPARENT)
                .border(1.0, palette.border_color)
                .on_press_tx(move |state: &mut State, _| {
                    if options.is_empty() {
                        return;
                    }
                    let current = state
                        .settings
                        .values
                        .get(&id, &serde_json::json!(options[0].clone()))
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    let next = options
                        .iter()
                        .position(|option| *option == current)
                        .map_or(options[0].clone(), |index| {
                            options[(index + 1) % options.len()].clone()
                        });
                    commit_value(state, &schema, serde_json::Value::String(next));
                })
                .child(text(current).font(type_::LABEL).color(palette.text_primary))
        }
        "slider" | "number" => {
            let number = value.as_f64().unwrap_or(0.0);
            // The inventory only records bounds the released panel declared. Fallbacks are the
            // conservative preview defaults (step 10, range 0..1000), not invented source ranges;
            // FieldDef::validate still clamps to the declared bounds when they exist.
            let step = field.step.unwrap_or(10.0);
            let min = field.min.unwrap_or(0.0);
            let max = field.max.unwrap_or(1000.0);
            let id_minus = id.clone();
            let id_plus = id.clone();
            let schema_minus = schema.clone();
            let schema_plus = schema;
            row()
                .key(format!("{id}-number"))
                .role("spinbutton")
                .label(format!("{label}: {number}"))
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(
                    row()
                        .key(format!("{id}-minus"))
                        .role("button")
                        .label("Decrease")
                        .min_w(24.0)
                        .h(24.0)
                        .px(8.0)
                        .center()
                        .radius(5.0)
                        // Number steppers are settings controls too: transparent
                        // at rest like the shell's `--input-bg`, not a solid
                        // `surface_bg` button (same rule as `.settings-select`).
                        .fill(rune::Color::TRANSPARENT)
                        .border(1.0, palette.border_color)
                        .on_press_tx(move |state: &mut State, _| {
                            let current = state
                                .settings
                                .values
                                .get(&id_minus, &serde_json::json!(min))
                                .as_f64()
                                .unwrap_or(min);
                            let next = (current - step).max(min);
                            commit_value(state, &schema_minus, serde_json::json!(next));
                        })
                        .child(text("−").font(type_::LABEL).color(palette.text_primary)),
                )
                .child(
                    text(format!("{number}"))
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    row()
                        .key(format!("{id}-plus"))
                        .role("button")
                        .label("Increase")
                        .min_w(24.0)
                        .h(24.0)
                        .px(8.0)
                        .center()
                        .radius(5.0)
                        // Transparent stepper rest state, matching the minus
                        // button above (Tauri `--input-bg: transparent`).
                        .fill(rune::Color::TRANSPARENT)
                        .border(1.0, palette.border_color)
                        .on_press_tx(move |state: &mut State, _| {
                            let current = state
                                .settings
                                .values
                                .get(&id_plus, &serde_json::json!(min))
                                .as_f64()
                                .unwrap_or(min);
                            let next = (current + step).min(max);
                            commit_value(state, &schema_plus, serde_json::json!(next));
                        })
                        .child(text("+").font(type_::LABEL).color(palette.text_primary)),
                )
        }
        "color" => {
            let current = value.as_str().unwrap_or("").to_owned();
            let id = id.clone();
            let action_id = id.clone();
            let schema = schema.clone();
            row()
                .key(format!("{id}-color"))
                .role("button")
                .label(format!("{label}: {current}"))
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .gap(6.0)
                .center()
                .radius(5.0)
                // Same border-only control treatment as select/number:
                // transparent `--input-bg` over the card, not a solid tile.
                .fill(rune::Color::TRANSPARENT)
                .border(1.0, palette.border_color)
                .on_press_tx(move |state: &mut State, _| {
                    let current = state
                        .settings
                        .values
                        .get(&action_id, &serde_json::json!(""))
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    let next = next_preset_color(&current);
                    commit_value(state, &schema, serde_json::Value::String(next.into()));
                })
                .child(
                    el().key(format!("{id}-swatch"))
                        .size(14.0, 14.0)
                        .radius(3.0)
                        .fill(parse_color_or(&current, palette.accent)),
                )
                .child(
                    text(current)
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .min_w(0.0)
                        .truncate(),
                )
        }
        "path" => {
            let current = value.as_str().unwrap_or("").to_owned();
            let schema = schema.clone();
            let display = if current.is_empty() {
                "Not set".to_owned()
            } else {
                current.clone()
            };
            row()
                .key(format!("{id}-path"))
                .role("button")
                .label(format!("{label}: {display}"))
                .grow(1.0)
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .gap(8.0)
                .center()
                .radius(5.0)
                // Tauri path rows (`.dir-input-row input`, settings-shared.css:709-721)
                // are bordered over transparent `--input-bg`, not solid tiles.
                .fill(rune::Color::TRANSPARENT)
                .border(1.0, palette.border_color)
                .on_press_tx(move |_: &mut State, tx: &mut Tx| {
                    let options = FileDialogOptions {
                        title: "Select a folder".into(),
                        ..Default::default()
                    };
                    let schema = schema.clone();
                    tx.open_folder(options, move |state: &mut State, result, _| match result {
                        Ok(Some(path)) => commit_value(
                            state,
                            &schema,
                            serde_json::Value::String(path.to_string_lossy().into_owned()),
                        ),
                        Ok(None) => {}
                        Err(error) => {
                            state.settings.theme_status = Some(format!("dialog failed: {error}"))
                        }
                    });
                })
                .child(
                    text(display)
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text("Browse…")
                        .font(type_::LABEL)
                        .color(palette.accent)
                        .min_w(0.0),
                )
        }
        "text" => {
            if state.settings.text_draft.active_id() == Some(id.as_str()) {
                text_edit_row(
                    &id,
                    &label,
                    state.t("confirm.cancel"),
                    &state.settings.text_draft.editor,
                    schema,
                    palette,
                )
            } else {
                let id = id.clone();
                let current = value.as_str().unwrap_or("").to_owned();
                row()
                    .key(format!("{id}-text"))
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(if current.is_empty() {
                            "Not set"
                        } else {
                            &current
                        })
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                    )
                    .child(
                        small_button(
                            format!("{id}-text-edit"),
                            "Edit",
                            palette,
                            move |state: &mut State| state.settings.begin_text_edit(&id, &current),
                            false,
                        )
                        .h(26.0)
                        .px(8.0),
                    )
            }
        }
        _ => row().key(format!("{id}-value")).grow(1.0).min_w(0.0).child(
            text(format!("{value}"))
                .font(type_::LABEL)
                .color(palette.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        ),
    }
}

/// The shared two-column card body: label + control type on the left, editor on the right.
fn field_card_body(
    field: &clipboard_core::settings_inventory::FieldDef,
    editor: El,
    palette: Palette,
) -> El {
    row()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .center_y()
        .child(
            col()
                .key(format!("{}-label", field.id))
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(&field.label)
                        .font(type_::BODY)
                        .color(palette.text_primary)
                        .truncate(),
                )
                .child(
                    text(field.control.clone())
                        .font(type_::LABEL)
                        .color(palette.text_faint)
                        .truncate(),
                ),
        )
        .child(editor.w(0.0).grow(1.0).min_w(0.0))
}

/// Renders one field from the generated 163-field inventory. Read-only `info`/`custom` fields are
/// shown as text; editable fields use a type-appropriate editor backed by that field's schema.
fn field_row(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    // `capture.sourceMapping` is an inventory-only placeholder: it is replaced by a card that
    // lists the rules actually loaded in `State` plus an honest editing-limit note (see
    // `source_mapping_info_card`), not hidden — keep that distinction from `hidden_placeholder`.
    if field.id == "capture.sourceMapping" {
        return source_mapping_info_card(state, field, palette);
    }
    if let Some(hidden) = hidden_placeholder(&field.id) {
        return hidden;
    }
    // F51: every `statistics.*` field is a read-only info placeholder. Route them to one honest
    // card backed by data the preview actually has (the loaded history rows and the last reported
    // error/action) instead of the generic "info" badge. No CPU/memory/telemetry numbers are
    // invented: the released app's performance monitor is not connected to this build.
    if field.id.starts_with("statistics.") {
        return statistics_info_card(state, field, palette);
    }
    // F23: the released app's `listAllTags` inventory is rendered here as a read-only tag list.
    // Keep the inventory field (and its search hit) intact instead of hiding it behind a badge.
    if field.id == "tags.manage" {
        return tags_manage_card(state, field, palette);
    }
    if !field.is_editable() {
        return info_field_row(field, palette);
    }
    let default = field.default.clone().unwrap_or(serde_json::json!(null));
    let value = state.settings.values.get(&field.id, &default);
    let editor = field_editor(state, field, &value, palette);
    setting_card_with(
        &format!("field-{}", field.id),
        field_card_body(field, editor, palette),
        palette,
    )
}

/// Pluralised count line for the read-only tag inventory (kept pure for a focused UT).
fn tag_count_label(count: usize) -> String {
    format!("{count} tag{} in use", if count == 1 { "" } else { "s" })
}

/// F23: read-only global tag inventory for the `tags.manage` placeholder.
///
/// The released app's TagManagementSettingsPanel loads `listAllTags()` (one row per distinct tag,
/// with rename/delete/colour actions) from the shared preview store. The Rune `State` **does** own
/// the preview `WriteStore`, so the list is real data rather than a fabricated CRUD surface: this
/// card reads `WriteStore::all_tags()` (the cross-item DISTINCT inventory) and shows every tag.
/// Missing/unavailable store and an empty inventory are distinct, honest states. Rename, delete
/// and recolour remain unimplemented — the settings window has no write path for them and the
/// detail side already shows per-item tags as chips, so no fake controls are mounted here.
fn tags_manage_card(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    let (description, tags): (&str, Vec<String>) = match state.store.as_ref() {
        None => (
            "Tag management requires a preview store; none is open in this session.",
            Vec::new(),
        ),
        Some(store) => match store.all_tags() {
            Ok(tags) => ("", tags),
            Err(_) => (
                "The preview tag inventory could not be read right now.",
                Vec::new(),
            ),
        },
    };

    let mut body = col()
        .key("tags-manage-body")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(
            text(&field.label)
                .font(type_::BODY)
                .color(palette.text_primary)
                .truncate(),
        );

    if !description.is_empty() {
        body = body.child(
            text(description)
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        );
    }

    if tags.is_empty() {
        if description.is_empty() {
            body = body.child(
                text("No tags are in use yet. Tags added to preview items appear here.")
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .min_w(0.0)
                    .wrap(),
            );
        }
    } else {
        body = body.child(
            text(tag_count_label(tags.len()))
                .font(type_::LABEL)
                .color(palette.text_muted),
        );
        for tag in tags {
            body = body.child(
                text(tag)
                    .font(type_::LABEL)
                    .color(palette.text_primary)
                    .min_w(0.0)
                    .truncate(),
            );
        }
    }

    body = body.child(
        text("Rename, delete and recolour are not available in the preview. Tags on individual items are shown as chips in the detail view.")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .min_w(0.0)
            .wrap(),
    );

    setting_card_with("field-tags.manage", body, palette)
}

/// Theme pack editor for `custom_css`: a JSON token editor with Apply / Export actions, extracted
/// from the old inline `detail_pane` branch so every extra card has the same helper shape.
fn theme_pack_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "theme-pack-editor",
        col()
            .key("theme-pack-body")
            .w_full()
            .gap(8.0)
            .child(
                text("Theme pack (JSON) — no CSS selectors, only token names")
                    .font(type_::LABEL)
                    .color(palette.text_muted),
            )
            .child(
                text_input(&state.settings.theme_json, type_::BODY)
                    .key("theme-json")
                    .label("Theme pack JSON")
                    .w_full()
                    .h(120.0)
                    .px(10.0)
                    .radius(5.0)
                    .fill(palette.input_bg)
                    .color(palette.text_primary)
                    .on_edit(edit_access(|state: &mut crate::State| {
                        &mut state.settings.theme_json
                    })),
            )
            .child(
                row()
                    .key("theme-actions")
                    .w_full()
                    .gap(8.0)
                    .child(small_button(
                        "theme-apply",
                        "Apply",
                        palette,
                        |state: &mut crate::State| state.settings.apply_theme_json(),
                        true,
                    ))
                    .child(small_button_tx(
                        "theme-export",
                        "Export",
                        palette,
                        |state: &mut crate::State, tx: &mut Tx| {
                            state.settings.export_theme_json(tx)
                        },
                        false,
                    )),
            )
            .child(
                text(state.settings.theme_status.as_deref().unwrap_or(""))
                    .key("theme-status")
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .wrap(),
            )
            // F67 (named theme preset library): `SettingsState` only keeps one active
            // `ThemePack` plus the JSON/status (`main.rs:99-116`), and `tokens.rs` only
            // loads/saves a pack from an explicit path (`tokens.rs:302-316`). There is no
            // stored-pack directory scan or list API, so a browser here would be fiction.
            .child(
                text("Saved theme packs are loaded by name; a preset browser is not available in the preview.")
                    .key("theme-presets-note")
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .min_w(0.0)
                    .wrap(),
            ),
        palette,
    )
}

/// F25: read-only explanation card for the released app's auto-tag rule feature. The released build
/// tags captures by matching an ordered list of user rules (regex `pattern` + source/kind
/// conditions), edited in Tags → Auto-tag rules. The Rune preview ships the pure rule engine in
/// `clipboard-core::auto_tag` (`TagRule` / `MatchKind` / `apply_rules`, case-insensitive Contains /
/// Prefix), but `State` carries no rule set and there is no rule editor or SettingsStore wiring, so
/// no rule count is claimed. This card states that limit honestly instead of faking a rule list.
fn auto_tag_rules_info_card(_state: &State, palette: Palette) -> El {
    info_card(
        "auto-tag-rules-info",
        "auto-tag-rules-info-body",
        "Auto-tag rules",
        "Release supports automatic tagging by regex / keyword rules. The Rune preview's rule engine is available in core; no rule editor in this preview.",
        4.0,
        palette,
    )
}

/// `capture.sourceMapping` card: a minimal rule manager over the rules already loaded in `State`.
///
/// The released build edits web-source rename rules (domain / title keyword / name) in Capture →
/// Web source settings. This preview owns the same ordered rule model (`State::source_rules`,
/// `add_source_rule`, `add_source_keyword_rule`, `remove_source_rule`, `persist_source_rules`), so
/// the card lists the real rules currently in effect instead of claiming none exist. There are no
/// text-entry draft fields here (the detail editor has no free-form TextEdit in this build), so
/// this is a *preset* manager, not a full editor: two fixed demo buttons add well-known rules and
/// each row has a remove button. Arbitrary pattern/replacement text is still edited by the released
/// app — that limit is stated in the card body.
fn source_mapping_info_card(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    use clipboard_core::source_map::SourceRuleKind;

    let rules = state.source_rules();
    let description = format!(
        "{} rule{} in effect (first match wins). Full text editing lives in the released app's \
         Capture → Web source settings; the demo buttons below add fixed presets here.",
        rules.len(),
        if rules.len() == 1 { "" } else { "s" }
    );
    let rows = if rules.is_empty() {
        col()
            .key("source-mapping-rules-empty")
            .w_full()
            .min_w(0.0)
            .child(
                text("No rules loaded — source names are shown raw.")
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .min_w(0.0)
                    .wrap(),
            )
    } else {
        col()
            .key("source-mapping-rules-list")
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .children(rules.iter().enumerate().map(|(index, rule)| {
                let kind = match rule.kind {
                    SourceRuleKind::Domain => "domain",
                    SourceRuleKind::Keyword => "keyword",
                };
                row()
                    .key(format!("source-mapping-rule-{index}"))
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .child(
                        text(format!(
                            "{kind}: {} → {}",
                            rule.match_pattern, rule.replacement
                        ))
                        .key(format!("source-mapping-rule-{index}-label"))
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                    )
                    .child(small_button(
                        format!("source-mapping-rule-{index}-remove"),
                        "Remove",
                        palette,
                        move |state: &mut crate::State| {
                            if state.remove_source_rule(index) {
                                let _ = state.persist_source_rules();
                                state.last_action = Some("source mapping rule removed".into());
                            }
                        },
                        false,
                    ))
            }))
    };
    setting_card_with(
        &format!("field-{}", field.id),
        info_card_parts(&field.label, &description, palette)
            .key("source-mapping-info-body")
            .gap(4.0)
            .child(rows)
            .child(
                row()
                    .key("source-mapping-demo-buttons")
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .child(small_button(
                        "source-mapping-demo-domain",
                        "Add demo domain rule",
                        palette,
                        |state: &mut crate::State| {
                            if state.add_source_rule("docs.example.com", "Docs") {
                                let _ = state.persist_source_rules();
                                state.last_action = Some("demo domain rule added".into());
                            }
                        },
                        false,
                    ))
                    .child(small_button(
                        "source-mapping-demo-keyword",
                        "Add demo keyword rule",
                        palette,
                        |state: &mut crate::State| {
                            if state.add_source_keyword_rule("pull request", "GH PRs") {
                                let _ = state.persist_source_rules();
                                state.last_action = Some("demo keyword rule added".into());
                            }
                        },
                        false,
                    )),
            )
            .child(
                text(state.last_action.as_deref().unwrap_or(""))
                    .key("source-mapping-demo-status")
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            ),
        palette,
    )
}

/// Shared title/description column for the info-style cards. Callers that add buttons or status
/// lines keep their own `col()` and append those children after this content.
fn info_card_parts(title: &str, description: &str, palette: Palette) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(
            text(title)
                .font(type_::BODY)
                .color(palette.text_primary)
                .truncate(),
        )
        .child(
            text(description)
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
}

/// A read-only info card: `setting_card_with` around the shared title/description column.
/// `gap` preserves the original spacing of each caller (4 for source mapping, 2 for autostart).
fn info_card(
    key: &str,
    body_key: &str,
    title: &str,
    description: &str,
    gap: f32,
    palette: Palette,
) -> El {
    setting_card_with(
        key,
        info_card_parts(title, description, palette)
            .key(body_key)
            .gap(gap),
        palette,
    )
}

/// Read-only explanation of the F77 autostart decision (§12.1). The persisted
/// `general.launch-at-startup` preference is the only input; `AutostartStatus::Unknown`
/// is used on purpose because core never queries the OS (that belongs to the platform
/// layer), so we describe the mechanism and the intended action without claiming the
/// real registration state. This is text only — it never writes any system setting.
fn autostart_info_card(state: &State, palette: Palette) -> El {
    let enabled = state
        .settings
        .values
        .get("general.launch-at-startup", &serde_json::json!(false))
        .as_bool()
        .unwrap_or(false);
    let plan = AutostartPlan::describe(enabled, AutostartStatus::Unknown, std::env::consts::OS);
    let preference = if enabled { "On" } else { "Off" };
    // `Unknown` makes `needs_change` false by design (config.rs:303-306): an undeterminable
    // OS state conservatively plans no immediate write. The plan's `command_hint` still states
    // the intended registration action from the preference, which is the useful part here.
    // Be explicit that the preview never queries the OS and never writes a system setting.
    let change = if plan.needs_change {
        "A registration change is needed."
    } else {
        "No registration change is decided here (OS state is not queried in the preview)."
    };
    let description = format!(
        "Preference: {preference}. {change} Intended action: {}. Mechanism: {}.",
        plan.command_hint, plan.location_description
    );

    info_card(
        "autostart-info",
        "autostart-info-body",
        "Autostart registration",
        &description,
        2.0,
        palette,
    )
}

/// F44 ignored-application preview card. Lists the seeded ignore patterns read-only and offers
/// two demo buttons that run `State::run_capture_with_source`, so the gate can be observed without
/// editing the list. This is deliberately a *rule-model preview only*: there is no OS capture
/// thread in Rune, so nothing is intercepted at the platform layer.
fn ignored_apps_card(state: &State, palette: Palette) -> El {
    let apps = state.ignored_apps().join(", ");
    let description = format!("Currently ignored: {apps}");
    setting_card_with(
        "ignored-apps-preview",
        info_card_parts("Ignored applications (preview gate)", &description, palette)
            .key("ignored-apps-body")
            .gap(6.0)
            .child(
                text(
                    "Preview gate only; OS-level app-name interception requires the platform layer.",
                )
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
            )
            .child(
                row()
                    .key("ignored-apps-demo-buttons")
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .child(small_button(
                        "ignored-apps-demo-1password",
                        "1Password",
                        palette,
                        |state: &mut crate::State| {
                            let _ = state.run_capture_with_source("1Password");
                        },
                        false,
                    ))
                    .child(small_button(
                        "ignored-apps-demo-notepad",
                        "Notepad",
                        palette,
                        |state: &mut crate::State| {
                            let _ = state.run_capture_with_source("Notepad");
                        },
                        false,
                    )),
            )
            .child(
                text(state.last_action.as_deref().unwrap_or(""))
                    .key("ignored-apps-demo-status")
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            ),
        palette,
    )
}

/// Storage Limits action card (F08). The two steppers above only persist values; this explicit
/// button is the sole trigger for the destructive cleanup, so a single stepper increment can never
/// delete data. Feedback comes from `State::last_action`, the shared status surface also used by
/// the main window.
fn retention_action_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "retention-apply",
        info_card_parts(
            "Apply retention now",
            "Permanently deletes old, non-favorite rows from the preview database only. \\
             Favorites and the recycle bin are exempt. The released database is read-only \\
             under ADR-06 and is never touched. Run manually so changing a limit with the \\
             steppers does not silently delete history.",
            palette,
        )
        .key("retention-apply-body")
        .gap(6.0)
        .child(small_button(
            "retention-apply-button",
            "Apply retention now",
            palette,
            |state: &mut crate::State| {
                // Errors are reported through `last_action` by `apply_retention` itself.
                let _ = state.apply_retention();
            },
            false,
        ))
        .child(
            text(state.last_action.as_deref().unwrap_or(""))
                .key("retention-apply-status")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F52 Storage Maintenance action card. This is a **read-only check**, not a repair: it opens the
/// preview database with `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` and runs
/// `PRAGMA integrity_check`. It never writes, VACUUMs, quarantines, or rebuilds anything — the
/// write-side repair belongs to the released app's platform layer, not to this preview build.
/// Feedback reuses `State::last_action`, the shared status surface also used by the main window.
fn integrity_check_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "integrity-check",
        info_card_parts(
            "Check preview database integrity",
            "Read-only check of the preview database only — no repair, no VACUUM, no \\
             index rebuild. The released database is read-only under ADR-06; write-side \\
             repair belongs to the released app's platform layer and is not available \\
             here.",
            palette,
        )
        .key("integrity-check-body")
        .gap(6.0)
        .child(small_button(
            "integrity-check-button",
            "Check preview database integrity",
            palette,
            |state: &mut crate::State| {
                // Errors and ok/problem text are both reported through `last_action`.
                let _ = state.run_integrity_check();
            },
            false,
        ))
        .child(
            text(state.last_action.as_deref().unwrap_or(""))
                .key("integrity-check-status")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F59 export capability card (read-only). The data layer exists in `clipboard-core`
/// (`WriteStore::export_all` / `export_csv` in `history_write.rs`, `render_plain_text` in
/// `export_text.rs`), but the Rune GUI has no output-path picker, so there is no button here that
/// pretends to export a file. The only proven preview surfaces are headless: the
/// `CLIPBOARD_RUNE_EXPORT=<path>` env mode dumps the store's own JSON snapshot plus a sibling
/// `<stem>.stats.json` before any GUI side effect (`main.rs:1089-1127,1142-1152`; README.md:205),
/// and `--cli export <path>` reuses the same `run_export()` (`cli.rs:111-114`; README.md:113,122-123).
/// CSV and plain-text renderers are implemented and unit-tested but carry no UI or headless entry
/// point yet. Type/date/favorite filtering and an action-bar export UI likewise need new `State`
/// methods and an output path, which are outside this preview. Stating that here is more honest
/// than a fake "export" button.
fn export_info_card(_state: &State, palette: Palette) -> El {
    info_card(
        "export-info",
        "export-info-body",
        "Export (data layer ready, no UI entry)",
        "JSON / CSV / plain-text exporters are implemented in the core crate. The preview can \\
         only dump a JSON snapshot headlessly via CLIPBOARD_RUNE_EXPORT=<path> or \\
         --cli export <path> (no GUI window, no path picker). CSV and plain-text have data-layer \\
         renderers but no preview entry point. Filtering by type / date / favorite and an \\
         action-bar export UI are not wired into the preview: a UI file export needs an output \\
         path and new State methods, which are outside this build.",
        4.0,
        palette,
    )
}

fn setting_card_with(key: &str, content: El, palette: Palette) -> El {
    row()
        .key(key)
        .w_full()
        // Tauri `.setting-card`: `padding: 6px 13px`, `--settings-card-radius: 9px`.
        .px(13.0)
        .py(6.0)
        .radius(9.0)
        .fill(palette.card_bg)
        .border(1.0, palette.border_subtle)
        .child(content)
}

/// A small, explicit palette for colour settings. The released custom CSS text editor is gone
/// by ADR-01, so only enumerated token colours are offered here.
const PRESET_COLORS: [&str; 8] = [
    "#1a6ae8", "#2576f8", "#d32f2f", "#388e3c", "#f9a825", "#f5c842", "#666666", "#1a1a1a",
];

fn next_preset_color(current: &str) -> &'static str {
    match PRESET_COLORS.iter().position(|color| *color == current) {
        Some(index) => PRESET_COLORS[(index + 1) % PRESET_COLORS.len()],
        None => PRESET_COLORS[0],
    }
}

fn parse_color_or(value: &str, fallback: rune::Color) -> rune::Color {
    rune::color::hex(value).unwrap_or(fallback)
}

pub fn secondary_key(_: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Escape => {
            tx.close_window();
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_colors_cycle_without_a_missing_value() {
        let first = next_preset_color("");
        assert_eq!(first, PRESET_COLORS[0]);
        let second = next_preset_color(first);
        assert_eq!(second, PRESET_COLORS[1]);
        let last = next_preset_color(PRESET_COLORS[PRESET_COLORS.len() - 1]);
        assert_eq!(last, first, "the palette wraps around");
    }

    #[test]
    fn tag_count_label_pluralises_zero_one_and_many() {
        assert_eq!(tag_count_label(1), "1 tag in use");
        assert_eq!(tag_count_label(0), "0 tags in use");
        assert_eq!(tag_count_label(3), "3 tags in use");
    }

    #[test]
    fn an_invalid_colour_falls_back_to_the_accent() {
        let fallback = Palette::dark().accent;
        assert_eq!(parse_color_or("not-a-colour", fallback), fallback);
        assert_ne!(parse_color_or("#ff0000", fallback), fallback);
    }
}
