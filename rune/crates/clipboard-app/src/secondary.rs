//! M4 secondary windows: settings and float panel.
//!
//! Both are `SharedWindowSpec<State>`: Rune keeps their state in sync with the main window and
//! closing one does not close the app (see `SharedWindowSpec` docs in the pinned revision). This
//! is the Rune equivalent of the released app's three WebviewWindows, without a WebView.
//!
//! Settings layout mirrors `StorageSettingsDialog.svelte`: a 168 px left navigation with a search
//! field, ten Chinese primary groups and the active group's secondary tabs, a parent-owned right
//! detail header (breadcrumb, count, secondary tab row, description) over a scrolling card list,
//! and a status bar. Searching temporarily switches the sidebar back to the flat result list, as
//! the release renders search results separately. All M3 typed editors and handlers are preserved.
//!
//! The single-file <=800-line rule splits the view and card bodies into the `secondary/`
//! submodule; this root keeps the window shell, navigation, the extra-card table and the key
//! handler. Public entry points (`settings_view`, `float_view`, `secondary_key`) keep their
//! original `secondary::` paths so `main.rs` imports do not change.

mod cards;
mod fields;
mod float;
mod info;
mod source;
mod tags;
mod theme;

pub use float::float_view;

use clipboard_core::settings_registry::{
    STATISTICS_TAB_MEMORY, STATISTICS_TAB_PERFORMANCE, SectionEntry, nav_groups,
};
use rune::tok::type_;
use rune::{Cx, El, Key, KeyEvent, ScrollSpec, Tx, col, edit_access, el, row, text, text_input};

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
    ("custom_css", theme::theme_pack_card),
    ("general_general", info::autostart_info_card),
    ("general_general", cards::replay_onboarding_card),
    ("storage_limits", cards::retention_action_card),
    ("storage_limits", cards::direct_delete_card),
    ("storage_tools", cards::integrity_check_card),
    ("storage_tools", cards::export_info_card),
    ("storage_tools", cards::import_info_card),
    ("storage_tools", cards::backup_info_card),
    ("storage_tools", cards::data_directory_info_card),
    ("storage_tools", cards::api_settings_card),
    ("capture", info::ignored_apps_card),
    ("tags_rules", info::auto_tag_rules_info_card),
];

/// Registry index for a stable section id. Every `nav_groups()` tab resolves through `sections()`
/// (cross-checked in `settings_registry`'s tests); `unwrap_or(0)` is a fail-closed guard against a
/// future table drift, never an expected path.
pub(crate) fn section_index(section_id: &str) -> usize {
    clipboard_core::settings_registry::sections()
        .iter()
        .position(|entry| entry.id == section_id)
        .unwrap_or(0)
}

/// Primary group / secondary tab indices that own `section_id`, if any. `capture_source` is
/// search-only and has no two-level target, so its flat section route stays as the fallback.
pub(crate) fn nav_target(section_id: &str) -> Option<(usize, usize)> {
    nav_groups().iter().enumerate().find_map(|(gi, group)| {
        group
            .tabs
            .iter()
            .position(|tab| tab.section_id == section_id)
            .map(|ti| (gi, ti))
    })
}

/// Move group, tab, legacy section route and the statistics sub-tab together, so both nav levels,
/// the detail header and any external `section` consumer read one consistent target. Invalid
/// indices fail closed to "no change" through the clamped setters' own guards.
pub(crate) fn activate_nav_target(state: &mut State, gi: usize, ti: usize) {
    let Some(group) = nav_groups().get(gi) else {
        return;
    };
    let Some(tab) = group.tabs.get(ti) else {
        return;
    };
    state.settings.set_settings_group(gi);
    state.settings.set_settings_tab(ti);
    state.settings.section = section_index(tab.section_id);
    if let Some(statistics_tab) = tab.statistics_tab {
        state.settings.set_statistics_tab(statistics_tab);
    }
}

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
                .placeholder(
                    state.t("storage.settingsSearchPlaceholder"),
                    palette.text_faint,
                )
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
                .label(state.t("storage.clearSettingsSearch"))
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
    // Two mutually exclusive nav shapes, matching the release: the two-level group/tab tree at
    // rest, and the flat hit list while searching (Tauri `StorageSettingsDialog.svelte:501-523`
    // renders results separately and never reorders the primary nav).
    let searching = !state.settings.query.text.trim().is_empty();
    let mut children: Vec<El> = Vec::new();
    if searching {
        let mut last_section: Option<clipboard_core::settings::Section> = None;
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
                                .color(palette.text_muted),
                        ),
                );
                last_section = Some(entry.section);
            }
            let active = index == selected;
            let section_id = entry.id;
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
                    .on_press(move |state: &mut State| {
                        // Keep the flat hit list's byte-stable key and legacy section route, but
                        // mirror the hit into the two-level state so the detail header agrees.
                        // `capture_source` has no nav target and keeps its flat-only route.
                        if let Some((gi, ti)) = nav_target(section_id) {
                            activate_nav_target(state, gi, ti);
                        } else {
                            state.settings.section = index;
                        }
                    })
                    .child(text(entry.label).font(type_::LABEL).color(if active {
                        // Tauri active rows use `--text-primary`, not the product accent.
                        palette.text_primary
                    } else {
                        palette.text_secondary
                    })),
            );
        }
    } else {
        // Release parity: ten Chinese primary groups; only the active group expands its secondary
        // tabs in the sidebar. `settings_tab()` is already clamped to that group, so every key we
        // paint has a matching in-range target and no click can leave a stale tab index behind.
        let current_group = state.settings.settings_group();
        let current_tab = state.settings.settings_tab();
        for (gi, group) in nav_groups().iter().enumerate() {
            let group_active = gi == current_group;
            let group_id = group.id;
            let group_label = group.label;
            children.push(
                row()
                    .key(format!("settings-group-{group_id}"))
                    .role("button")
                    .label(group_label)
                    .checked(group_active)
                    .w_full()
                    .h(NAV_GROUP_HEIGHT)
                    .px(5.0)
                    .center_y()
                    .radius(6.0)
                    .fill(if group_active {
                        palette.hover_bg
                    } else {
                        palette.surface_bg
                    })
                    .on_press(move |state: &mut State| activate_nav_target(state, gi, 0))
                    .child(text(group_label).font(type_::LABEL).color(if group_active {
                        palette.text_primary
                    } else {
                        palette.text_secondary
                    })),
            );
            if group_active {
                for (ti, tab) in group.tabs.iter().enumerate() {
                    let tab_active = tab.statistics_tab.map_or(ti == current_tab, |index| {
                        index == state.settings.statistics_tab()
                    });
                    let tab_label = tab.label;
                    children.push(
                        row()
                            .key(format!("settings-navtab-{group_id}-{ti}"))
                            .role("button")
                            .label(tab_label)
                            .checked(tab_active)
                            .w_full()
                            .h(NAV_ROW_HEIGHT)
                            .px(10.0)
                            .center_y()
                            .radius(6.0)
                            .fill(if tab_active {
                                palette.hover_bg
                            } else {
                                palette.surface_bg
                            })
                            .on_press(move |state: &mut State| activate_nav_target(state, gi, ti))
                            .child(text(tab_label).font(type_::LABEL).color(if tab_active {
                                palette.text_primary
                            } else {
                                palette.text_secondary
                            })),
                    );
                }
            }
        }
    }
    if children.is_empty() {
        children.push(
            // No exact released locale string; kept as an English literal.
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
    let mut fields = state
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
    // All three statistics tabs share one inventory section. `statistics_tab()` dispatches to
    // that sub-view's fields (release `StatisticsSettingsPanel` parity) instead of stacking all
    // 25 storage/performance/memory rows under every tab.
    if entry.id == "statistics" {
        let prefix = match state.settings.statistics_tab() {
            STATISTICS_TAB_PERFORMANCE => "statistics.performance.",
            STATISTICS_TAB_MEMORY => "statistics.memory.",
            _ => "statistics.storage.",
        };
        fields.retain(|field| field.id.starts_with(prefix));
    }
    let field_count = fields.len();

    // Breadcrumb and secondary row follow the clamped two-level state, not the flat registry
    // section: both nav levels, this header and `section` move together through
    // `activate_nav_target`. This matters for statistics, where all three tabs share one section
    // id — resolving the label from `entry` alone would pin the breadcrumb to the storage tab.
    // Search-only `capture_source` has no two-level target, so it keeps its literal breadcrumb and
    // no secondary row, mirroring the release's separate search-result view.
    let (gi, ti) = (
        state.settings.settings_group(),
        state.settings.settings_tab(),
    );
    let group = &nav_groups()[gi];
    let tab = &group.tabs[ti];
    let routed = nav_target(entry.id).is_some();
    let (group_label, tab_label): (&str, &str) = if routed {
        (group.label, tab.label)
    } else {
        (entry.section.as_str(), entry.label)
    };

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
                            text(format!("{group_label} / {tab_label}"))
                                .key("settings-breadcrumb")
                                .font(type_::SECTION)
                                .color(palette.text_primary),
                        )
                        .child(el().key("settings-breadcrumb-spacer").grow(1.0))
                        .child(
                            text(if search_empty {
                                // No exact released locale string; kept as an English literal.
                                "No settings matched".to_owned()
                            } else {
                                format!("{field_count} settings")
                            })
                            .key("settings-count")
                            .font(type_::LABEL)
                            .color(palette.text_faint),
                        ),
                )
                // Tauri `StorageSettingsDialog.svelte:462-495`: a `.settings-subnav` tab row only
                // for multi-tab groups; OCR / About (one tab) render just the section title.
                .child(if routed && group.tabs.len() > 1 {
                    row()
                        .key("settings-subnav")
                        .w_full()
                        .gap(4.0)
                        .children(
                            group
                                .tabs
                                .iter()
                                .enumerate()
                                .map(|(tab_i, nav_tab)| {
                                    let active = nav_tab.statistics_tab.map_or(
                                        tab_i == state.settings.settings_tab(),
                                        |index| index == state.settings.statistics_tab(),
                                    );
                                    let label = nav_tab.label;
                                    row()
                                        .key(format!("settings-subnav-{gi}-{tab_i}"))
                                        .role("button")
                                        .label(label)
                                        .checked(active)
                                        .h(28.0)
                                        .px(12.0)
                                        .center_y()
                                        .radius(6.0)
                                        .fill(if active {
                                            palette.hover_bg
                                        } else {
                                            palette.surface_bg
                                        })
                                        .on_press(move |state: &mut State| {
                                            activate_nav_target(state, gi, tab_i)
                                        })
                                        .child(text(label).font(type_::LABEL).color(if active {
                                            palette.text_primary
                                        } else {
                                            palette.text_secondary
                                        }))
                                })
                                .collect::<Vec<El>>(),
                        )
                } else if routed {
                    row()
                        .key("settings-subnav-single")
                        .w_full()
                        .h(28.0)
                        .center_y()
                        .child(
                            text(group_label)
                                .key("settings-subnav-title")
                                .font(type_::LABEL)
                                .color(palette.text_primary),
                        )
                } else {
                    el().key("settings-subnav-hidden")
                })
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
                            .map(|field| fields::field_row(state, field, palette))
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

    /// Wiring proof for F77: the autostart card factory must stay mounted in the General /
    /// General settings section. `info::autostart_info_card` calls the platform backend directly,
    /// so a table entry here is what keeps `app::autostart` out of dead-code territory.
    #[test]
    fn extra_cards_mount_the_live_autostart_card() {
        let mounted = EXTRA_CARDS.iter().any(|(id, factory)| {
            *id == "general_general"
                && std::ptr::fn_addr_eq(*factory, info::autostart_info_card as CardFactory)
        });
        assert!(
            mounted,
            "general_general must mount info::autostart_info_card so the F77 backend is reachable"
        );
    }
}
