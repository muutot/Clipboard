//! M5 rich detail presentation for the main window.
//!
//! Classification comes from `clipboard_core::content` (fed by `State::content_signals`) and the
//! file list comes from `clipboard_core::file_entries`. Rune has no HTML/RTF renderer, so those
//! two types are shown as plain text with an explicit downgrade note. Absolute `originalPath`
//! values are deliberately never rendered.

use std::cell::Cell;

use clipboard_core::content::{
    ContactKind, ContentSignals, ContentType, ValueKind, detect_contact_kind,
    detect_date_or_currency,
};
use clipboard_core::history::HistoryDetail;
use rune::tok::type_;
use rune::{El, ScrollSpec, Span, Tx, col, edit_access, el, row, text, text_input};

use super::search::display_source;
use crate::State;
use crate::palette::Palette;
use crate::rich::{code_el, language_hint, markdown_el};

/// Which section of the detail body is shown. Mirrors Tauri `DetailPanel.svelte`'s four-tab
/// `activeTab` (`:136`, `:569-600`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DetailTab {
    Preview,
    Details,
    Tags,
    Ocr,
}

// View-local tab selection. `State` has no `detail_tab` field and this file owns no `State`
// fields, so the selection lives here as a thread-local `Cell` until a `main.rs` field can be
// added. DEBT: this is per-UI-thread, not per-detail-window; separate Rune windows on the same
// thread would share one selection. The main detail panel is open as a single overlay, so this
// is invisible today, but a second concurrent detail window would need a State-backed field.
thread_local! {
    static DETAIL_TAB: Cell<DetailTab> = const { Cell::new(DetailTab::Preview) };
    static DETAIL_TAB_FINGERPRINT: Cell<Option<(String, i64)>> = const { Cell::new(None) };
}

/// Resets the tab to preview when the selected entry changes (matching Tauri's per-open reset).
/// Uses the title + last-used timestamp as a cheap identity fingerprint because this file cannot
/// read `detail.id` (not carried in `HistoryDetail`) and cannot add a State field.
fn sync_detail_tab(detail: &HistoryDetail) -> DetailTab {
    let fingerprint = Some((detail.title.clone(), detail.last_used_at_ms));
    let previous = DETAIL_TAB_FINGERPRINT.replace(fingerprint.clone());
    if previous.as_ref() != fingerprint.as_ref() {
        set_detail_tab(DetailTab::Preview);
    }
    detail_tab()
}

fn detail_tab() -> DetailTab {
    DETAIL_TAB.get()
}

fn set_detail_tab(tab: DetailTab) {
    DETAIL_TAB.set(tab);
}

/// Builds the scrollable detail body for the selected row (or an honest empty state).
pub(super) fn detail_body(state: &State, palette: Palette, dark: bool) -> El {
    let Some(detail) = state.detail.as_ref() else {
        return col()
            .key("m1-detail-empty")
            .w_full()
            .grow(1.0)
            .center()
            .gap(8.0)
            .child(
                el().key("m1-detail-empty-icon")
                    .size(36.0, 36.0)
                    .radius(10.0)
                    .fill(palette.hover_bg)
                    .border(1.0, palette.border_subtle),
            )
            .child(
                text("Nothing selected")
                    .key("m1-detail-empty-title")
                    .font(type_::TITLE)
                    .color(palette.text_primary),
            )
            .child(
                text("Select a row to preview its full text.")
                    .key("m1-detail-empty-text")
                    .font(type_::BODY)
                    .color(palette.text_muted)
                    .wrap(),
            );
    };

    let signals = state.content_signals();
    let kind = classify(signals, detail);
    let tab = sync_detail_tab(detail);

    // Tauri DetailPanel: header (owned by view.rs's detail_pane) → tab bar →
    // detail-actions on its own row → body. Each section keeps stable keys so the
    // headless tree can assert the structure and every existing button callback is unchanged.
    col()
        .key("m1-detail-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(detail_tab_bar(tab, palette))
        .child(detail_actions(state, detail, palette))
        .child(match tab {
            DetailTab::Preview => col()
                .key("m5-detail-tab-content-preview")
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(title_row(state, detail, palette))
                .child(title_editor(state, palette))
                .child(presentation(state, detail, kind, palette, dark))
                .child(if detail.kind == "image" {
                    image_preview(state, palette)
                } else {
                    el().key("m5-image-empty")
                }),
            DetailTab::Details => detail_details_tab(state, detail, kind, palette),
            DetailTab::Tags => col()
                .key("m5-detail-tab-content-tags")
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(tag_chips(detail, palette)),
            DetailTab::Ocr => col()
                .key("m5-detail-tab-content-ocr")
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(if detail.kind == "image" {
                    ocr_unavailable_note(palette)
                } else {
                    text("OCR is only available for image items in the released app.")
                        .key("m5-ocr-not-image")
                        .font(type_::LABEL)
                        .color(palette.text_muted)
                        .wrap()
                }),
        })
}

/// Four-tab bar mirroring Tauri `DetailPanel.svelte:569-600`. Each tab is a real, focusable
/// control whose `on_press_tx_any` writes the view-local `Cell`; a normal (non-`live_only`)
/// press makes Rune rebuild the view, so the selected tab and the body content switch on the
/// next frame. No State field or `main.rs` change is needed.
fn detail_tab_bar(tab: DetailTab, palette: Palette) -> El {
    let tabs = [
        (DetailTab::Preview, "Preview", "m5-detail-tab-preview"),
        (DetailTab::Details, "Details", "m5-detail-tab-details"),
        (DetailTab::Tags, "Tags", "m5-detail-tab-tags"),
        (DetailTab::Ocr, "OCR", "m5-detail-tab-ocr"),
    ];
    let mut bar = row()
        .key("m5-detail-tabs")
        .role("tablist")
        .label("Detail sections")
        .w_full()
        .min_w(0.0)
        .gap(2.0)
        .center_y()
        .px(8.0)
        .py(6.0)
        .border(1.0, palette.border_subtle);
    for (candidate, label, key) in tabs {
        let active = candidate == tab;
        bar = bar.child(
            row()
                .key(key)
                .role("tab")
                .label(label)
                .checked(active)
                .h(26.0)
                .px(10.0)
                .center()
                .radius(6.0)
                .fill(if active {
                    palette.hover_bg
                } else {
                    palette.card_bg
                })
                .hover_fill(palette.hover_bg)
                .press_fill(palette.hover_bg)
                .focusable(true)
                .min_w(0.0)
                .shrink()
                .child(
                    text(label)
                        .font(type_::LABEL)
                        .color(if active {
                            palette.text_primary
                        } else {
                            palette.text_muted
                        })
                        .min_w(0.0)
                        .truncate(),
                )
                .on_press_tx_any(move |_tx: &mut Tx| set_detail_tab(candidate)),
        );
    }
    bar
}

/// Details tab: metadata row plus the State-owned edit/find drafts. Kept as its own keyed
/// section so "edit" and "find" no longer appear above the preview body.
fn detail_details_tab(
    state: &State,
    detail: &HistoryDetail,
    kind: ContentType,
    palette: Palette,
) -> El {
    col()
        .key("m5-detail-tab-content-details")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(title_row(state, detail, palette))
        .child(title_editor(state, palette))
        .child(detail_editor(state, palette))
        .child(detail_find_row(state, detail, palette))
        .child(
            el().key("m5-detail-meta-rule")
                .w_full()
                .h(1.0)
                .fill(palette.border_subtle),
        )
        .child(
            row()
                .key("m1-detail-meta-row")
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(
                    text(kind.as_str())
                        .key("m1-detail-kind")
                        .font(type_::LABEL)
                        .color(palette.accent),
                )
                .child(text("·").font(type_::LABEL).color(palette.text_faint))
                .child(
                    text(display_source(&detail.source_app, state))
                        .key("m1-detail-source-app")
                        .font(type_::LABEL)
                        .color(palette.text_muted)
                        .truncate(),
                )
                .child(text("·").font(type_::LABEL).color(palette.text_faint))
                .child(
                    text(format_size(detail.size_bytes.max(0) as u64))
                        .key("m1-detail-size")
                        .font(type_::LABEL)
                        .color(palette.text_muted),
                )
                .child(text("·").font(type_::LABEL).color(palette.text_faint))
                .child(
                    text(format_relative_time(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as i64)
                            .unwrap_or(0),
                        detail.last_used_at_ms.max(detail.created_at_ms),
                    ))
                    .key("m1-detail-relative-time")
                    .font(type_::LABEL)
                    .color(palette.text_muted),
                )
                .child(el().key("m1-detail-meta-spacer").grow(1.0))
                .child(
                    text("Enter copies")
                        .key("m1-detail-hint")
                        .font(type_::LABEL)
                        .color(palette.text_faint),
                ),
        )
}

/// Title row with a Rename action, mirroring Tauri `DetailPanel.svelte:515-565`'s double-click
/// title rename. The button is only offered on the preview (writable) store; the released DB stays
/// read-only per ADR-06. While a rename is in progress the heading is replaced by `title_editor`.
fn title_row(state: &State, detail: &HistoryDetail, palette: Palette) -> El {
    let heading = text(&detail.title)
        .key("m1-detail-heading")
        .font(type_::TITLE)
        .color(palette.text_primary)
        .wrap();
    if state.title_draft.active_id().is_some() || !state.use_preview {
        return heading;
    }
    row()
        .key("m5-title-row")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(heading.grow(1.0).min_w(0.0))
        // "Rename" has no exact released locale string; kept as an English literal.
        .child(action_button(
            "m5-title-rename",
            "Rename",
            palette,
            |state: &mut State, _tx| {
                if let Err(error) = state.begin_title_edit() {
                    state.last_action = Some(format!("rename failed: {error}"));
                }
            },
        ))
}

/// Inline title editor bound to the State-owned `title_draft`. It never reuses `detail_draft`
/// (agent-115: Rune's `text_input.on_edit` borrows a specific `TextEdit` from `State`).
fn title_editor(state: &State, palette: Palette) -> El {
    if state.title_draft.active_id().is_none() {
        return el().key("m5-title-editor-hidden");
    }
    col()
        .key("m5-title-editor")
        .w_full()
        .gap(6.0)
        .child(
            text_input(&state.title_draft.editor, type_::BODY)
                .key("m5-title-editor-input")
                .label("Rename clipboard title")
                .w_full()
                .on_edit(edit_access(|state: &mut State| {
                    state.title_draft.editor_mut()
                })),
        )
        .child(
            row()
                .key("m5-title-editor-actions")
                .w_full()
                .gap(6.0)
                .child(action_button(
                    "m5-title-editor-save",
                    state.t("edit.save"),
                    palette,
                    |state: &mut State, _tx| {
                        if let Err(error) = state.save_title_edit() {
                            state.last_action = Some(format!("rename failed: {error}"));
                        }
                    },
                ))
                .child(action_button(
                    "m5-title-editor-cancel",
                    state.t("confirm.cancel"),
                    palette,
                    |state: &mut State, _tx| state.cancel_title_edit(),
                )),
        )
}

/// F28: inline detail editor. The `TextEdit` lives on `State` because Rune's `text_input` binds
/// through `on_edit(|state| state.detail_draft.editor_mut())`. Only the preview (writable) store
/// offers Edit; the released DB stays read-only per ADR-06.
fn detail_editor(state: &State, palette: Palette) -> El {
    if state.detail_draft.active_id().is_some() {
        col()
            .key("m5-detail-editor")
            .w_full()
            .gap(6.0)
            .child(
                text_input(&state.detail_draft.editor, type_::BODY)
                    .key("m5-detail-editor-input")
                    .label("Edit clipboard text")
                    .w_full()
                    .h(96.0)
                    .on_edit(edit_access(|state: &mut State| {
                        state.detail_draft.editor_mut()
                    })),
            )
            .child(
                row()
                    .key("m5-detail-editor-actions")
                    .w_full()
                    .gap(6.0)
                    .child(action_button(
                        "m5-detail-editor-save",
                        state.t("edit.save"),
                        palette,
                        |state: &mut State, _tx| {
                            if let Err(error) = state.save_detail_edit() {
                                state.last_action = Some(format!("edit failed: {error}"));
                            }
                        },
                    ))
                    .child(action_button(
                        "m5-detail-editor-cancel",
                        state.t("confirm.cancel"),
                        palette,
                        |state: &mut State, _tx| state.cancel_detail_edit(),
                    )),
            )
    } else if state.use_preview && state.detail.is_some() {
        row()
            .key("m5-detail-edit-bar")
            .w_full()
            .justify_end()
            .child(action_button(
                "m5-detail-edit",
                state.t("card.edit"),
                palette,
                |state: &mut State, _tx| {
                    if let Err(error) = state.begin_detail_edit() {
                        state.last_action = Some(format!("edit failed: {error}"));
                    }
                },
            ))
    } else {
        el().key("m5-detail-edit-hidden")
    }
}

/// A-class F13: the detail-pane "find in this entry" bar. A real, State-owned `TextEdit` bound via
/// `on_edit`, so paste, IME composition and cursor editing all work, and Ctrl+F (`on_key` in
/// main.rs) can focus the `m5-detail-find-input` field. The query lives for the lifetime of the
/// `State` draft; `close_detail()` clears it. Match count and Span highlighting read the same
/// `state.detail_find.text` on every render.
fn detail_find_row(state: &State, detail: &HistoryDetail, palette: Palette) -> El {
    let query = &state.detail_find.text;
    let match_count = count_matches(&detail.text, query);
    let status = if query.is_empty() {
        "Find in this entry"
    } else if match_count == 0 {
        "no matches"
    } else {
        "Find in this entry"
    };
    row()
        .key("m5-detail-find-row")
        .role("searchbox")
        .label(status)
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .h(30.0)
        .px(8.0)
        .radius(6.0)
        .fill(palette.input_bg)
        .border(1.0, palette.border_subtle)
        .child(
            text_input(&state.detail_find, type_::LABEL)
                .key("m5-detail-find-input")
                .label("Find in this entry")
                .color(if query.is_empty() {
                    palette.text_faint
                } else {
                    palette.text_primary
                })
                .grow(1.0)
                .min_w(0.0)
                .on_edit(edit_access(|state: &mut State| &mut state.detail_find)),
        )
        .child(
            text(if query.is_empty() {
                String::new()
            } else {
                format!("{match_count} found")
            })
            .key("m5-detail-find-status")
            .font(type_::LABEL)
            .color(if match_count == 0 && !query.is_empty() {
                palette.warning
            } else {
                palette.text_muted
            }),
        )
        .child(action_button(
            "m5-detail-find-clear",
            "Clear",
            palette,
            |state: &mut State, _tx| state.detail_find.clear(),
        ))
}

/// Unicode-case-insensitive, non-overlapping literal match count (same semantics as the released
/// find bar's `new RegExp(..., "giu")` in `src/lib/utils/content/find-highlight.ts:33`). Matching
/// is char-length preserving and span offsets stay valid UTF-8 boundaries on the original text.
/// Empty needles never match (a find bar with no query must not light up every character).
fn count_matches(haystack: &str, needle: &str) -> usize {
    find_match_ranges(haystack, needle).count()
}

/// Byte ranges of every non-overlapping match, for `rune::Span` highlighting on static text.
fn match_ranges(haystack: &str, needle: &str) -> Vec<std::ops::Range<usize>> {
    find_match_ranges(haystack, needle).collect()
}

fn find_match_ranges(haystack: &str, needle: &str) -> impl Iterator<Item = std::ops::Range<usize>> {
    // Rust `char::to_lowercase` is a full Unicode mapping (É -> é) and, like the released app's
    // `giu` RegExp, folds both sides. ASCII-only folding missed non-ASCII case pairs (the two
    // failing UTs). A mapping can expand one char into several (İ -> i◌̇), so folding is done
    // per char into a `String`, then re-tokenized: comparing Vec<char> keeps the needle and
    // haystack in the same unit, and original `char_indices` still give byte-accurate spans.
    let folded: String = haystack.chars().flat_map(char::to_lowercase).collect();
    let folded_needle: String = needle.chars().flat_map(char::to_lowercase).collect();
    // Original byte offsets are taken from the unmodified haystack; char positions of the folded
    // text are used only for comparison, so returned spans always point at original boundaries.
    let char_starts: Vec<usize> = haystack.char_indices().map(|(i, _)| i).collect();
    let needle_chars: Vec<char> = folded_needle.chars().collect();
    let folded_chars: Vec<char> = folded.chars().collect();
    // An empty needle would advance `from` by zero and hang the loop; count 0 like the web app's
    // `if (!query) return 0`, and keep no-query renders free of decorations.
    if needle_chars.is_empty() {
        return Vec::new().into_iter();
    }
    let mut from = 0;
    let mut ranges = Vec::new();
    while from + needle_chars.len() <= folded_chars.len() {
        if folded_chars[from..from + needle_chars.len()] == needle_chars[..] {
            let start = char_starts[from];
            let end = if from + needle_chars.len() < char_starts.len() {
                char_starts[from + needle_chars.len()]
            } else {
                haystack.len()
            };
            ranges.push(start..end);
            from += needle_chars.len();
        } else {
            from += 1;
        }
    }
    ranges.into_iter()
}

/// Detail-side copy actions. "Copy as text" is the preview's smallest honest export of the current
/// entry: Rune has no output-path picker, so copying the full `detail.text` to the clipboard via
/// `Tx::copy_then` is the real, usable minimal form of "export this item" (the same path Enter and
/// Ctrl/Cmd+Shift+C use in `main.rs:865,1513-1516`). No file is written and none is claimed.
///
/// "Copy path" is kept for image/file rows (Tauri `DetailPanel.svelte:609-613`, USER_GUIDE.md:70):
/// `HistoryDetail.resource_path` holds the stored path and `Tx::copy_then` copies it without a new
/// State field. Reveal / open-folder are deliberately not added — Rune's `Tx` has no reveal-in-
/// explorer command (Tauri uses `reveal_in_explorer`, DetailPanel.svelte:618,628), so those would be
/// fake buttons. The whole row is omitted when there is neither text nor a path, keeping the pane
/// honest. Both buttons share the `.action_button` language and sit in one right-to-left-safe row;
/// `.min_w(0.0)` lets the row shrink inside the 268 pt detail pane at 520 px windows.
///
/// "Save as new" (F28) is offered on the preview (writable) store only — the released DB stays
/// read-only per ADR-06 and `State::save_detail_as_new` refuses there. It reuses the same
/// `action_button` language and shrinks with the row at 520 px.
fn detail_actions(state: &State, detail: &HistoryDetail, palette: Palette) -> El {
    let text = detail.text.clone();
    let has_path =
        (detail.kind == "image" || detail.kind == "file") && !detail.resource_path.is_empty();
    if text.is_empty() && !has_path {
        return el().key("m5-detail-actions-empty");
    }

    let mut actions = row()
        .key("m5-detail-actions")
        .role("group")
        .label("Detail actions")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .h(30.0)
        .px(8.0)
        .radius(6.0)
        .fill(palette.input_bg)
        .border(1.0, palette.border_subtle);

    if !text.is_empty() {
        // "Copy as text" has no exact released locale string; kept as an English literal.
        actions = actions.child(action_button(
            "m5-detail-copy-text",
            "Copy as text",
            palette,
            move |_state: &mut State, tx: &mut Tx| {
                tx.copy_then(text.clone(), |state: &mut State, result, _| {
                    if result.is_err() {
                        state.last_action = Some("error: clipboard copy failed".into());
                    } else {
                        state.last_action = Some("copied text".into());
                    }
                });
            },
        ));
    }

    if has_path {
        let path = detail.resource_path.clone();
        actions = actions.child(action_button(
            "m5-detail-copy-path",
            state.t("card.copyPath"),
            palette,
            move |_state: &mut State, tx: &mut Tx| {
                tx.copy_then(path.clone(), |state: &mut State, result, _| {
                    if result.is_err() {
                        state.last_action = Some("error: clipboard copy failed".into());
                    } else {
                        state.last_action = Some("copied path".into());
                    }
                });
            },
        ));
    }

    if state.use_preview {
        actions = actions.child(action_button(
            "m5-detail-save-as-new",
            state.t("edit.saveAsNew"),
            palette,
            |state: &mut State, _tx| {
                if let Err(error) = state.save_detail_as_new() {
                    state.last_action = Some(format!("error: {error}"));
                }
            },
        ));
    }

    actions
}

/// F24: detail-side tag chips, mirroring `ClipboardCard.svelte`'s `tag-chips` snippet. Tags live in
/// `metadata_json.tags` (kept in sync with `item_tags` by both the released app and the Rune write
/// store), so they are readable from the already-loaded `HistoryDetail` without a new State field
/// or a core change. Accent-tinted surface + 6pt radius follows the main-window chip language.
fn tag_chips(detail: &HistoryDetail, palette: Palette) -> El {
    let tags = detail_tags(detail);
    if tags.is_empty() {
        return el().key("m5-detail-tags-empty");
    }
    let mut chips = Vec::with_capacity(tags.len());
    for (index, tag) in tags.iter().enumerate() {
        chips.push(
            row()
                .key(format!("m5-detail-tag-{index}"))
                .role("listitem")
                .label(tag.clone())
                .h(20.0)
                .px(7.0)
                .center()
                .radius(6.0)
                .fill(palette.accent.alpha(0.12))
                .border(1.0, palette.accent.alpha(0.40))
                .child(
                    text(truncate(tag, 18))
                        .font(type_::LABEL)
                        .color(palette.accent),
                ),
        );
    }
    row()
        .key("m5-detail-tags")
        .role("list")
        .label("Tags")
        .w_full()
        .gap(5.0)
        .center_y()
        .children(chips)
}

/// Reads the tags the released app stores under `metadata_json.tags`. Returns an empty slice for
/// legacy rows and malformed JSON — never panics on user data.
fn detail_tags(detail: &HistoryDetail) -> Vec<String> {
    let Some(raw) = detail.metadata_json.as_deref() else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(tags) = value.get("tags").and_then(|tags| tags.as_array()) else {
        return Vec::new();
    };
    tags.iter()
        .filter_map(|tag| tag.as_str())
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Classification uses the metadata signals gathered by `State::content_signals` (which include a
/// parsed file count); the full file list is read from the selection cache.
fn classify(signals: ContentSignals, detail: &HistoryDetail) -> ContentType {
    ContentType::from_signals(signals, &detail.text)
}

fn presentation(
    state: &State,
    detail: &HistoryDetail,
    kind: ContentType,
    palette: Palette,
    dark: bool,
) -> El {
    let query = &state.detail_find.text;
    match kind {
        ContentType::Markdown => markdown_el(&detail.text, dark).key("m5-markdown"),
        ContentType::Code => {
            code_el(&detail.text, language_hint(&detail.text), dark).key("m5-code")
        }
        ContentType::Html => col()
            .key("m5-html-plain")
            .w_full()
            .gap(6.0)
            .child(plain_text(&detail.text, query, palette, "m1-detail-text"))
            .child(degradation_note("HTML", palette)),
        ContentType::Rtf => col()
            .key("m5-rtf-plain")
            .w_full()
            .gap(6.0)
            .child(plain_text(&detail.text, query, palette, "m1-detail-text"))
            .child(degradation_note("RTF", palette)),
        ContentType::Image => col()
            .key("m5-image-body")
            .w_full()
            .gap(6.0)
            .child(
                text("Image preview")
                    .key("m5-image-caption")
                    .font(type_::LABEL)
                    .color(palette.text_muted),
            )
            .child(
                text(state.media.image_status.as_deref().unwrap_or(""))
                    .key("m5-image-status")
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .wrap(),
            )
            .child(ocr_unavailable_note(palette)),
        ContentType::MultiFile | ContentType::Folder => file_list(&state.media.files, palette),
        ContentType::Color => color_value(state, &detail.text, query, palette),
        ContentType::Link => link_value(state, &detail.text, query, palette),
        ContentType::PlainText => {
            if detail.kind == "file" {
                // A single captured file classifies as plain text (content.rs), but the row still
                // carries file metadata: render the name/size instead of a meaningless body.
                file_list(&state.media.files, palette)
            } else {
                // A bare contact value stays PlainText in the ten-type classifier (content.rs).
                // Layer a quick-action underneath it without touching ContentType itself, the same
                // way the released app layers detectQuickActions over its plain text detail.
                match detect_contact_kind(&detail.text) {
                    Some(kind) => contact_value(kind, &detail.text, query, palette),
                    // Contact quick-actions keep priority; only when there is no contact match do
                    // we layer a date/currency copy action, mirroring the contact pattern.
                    None => match detect_date_or_currency(&detail.text) {
                        Some(kind) => dated_value(kind, &detail.text, query, palette),
                        None => plain_text(&detail.text, query, palette, "m1-detail-text"),
                    },
                }
            }
        }
    }
}

/// Plain detail text. With a non-empty find query, `rune::Span` decorations paint every
/// non-overlapping match in the accent colour over a faint accent background — a pure-view
/// highlight that never mutates `detail.text` or the data model. When there is no query, the
/// existing rendering is byte-for-byte unchanged (zero regressions for all detail branches).
fn plain_text(body: &str, query: &str, palette: Palette, key: &'static str) -> El {
    let spans: Vec<Span> = match_ranges(body, query)
        .into_iter()
        .map(|range| {
            Span::new(range.start, range.end)
                .color(palette.accent)
                .bg(palette.accent.alpha(0.22), 1.0)
        })
        .collect();
    text(body)
        .key(key)
        .font(type_::BODY)
        .color(palette.text_primary)
        .wrap()
        .selectable(true)
        .spans(spans)
}

fn degradation_note(which: &str, palette: Palette) -> El {
    text(format!(
        "{which} shown as plain text — Rune has no {which} renderer"
    ))
    .key("m5-plain-fallback")
    .font(type_::LABEL)
    .color(palette.warning)
    .wrap()
}

/// Honest OCR status downgrade for the preview build. The released app shows a live OCR status
/// (completed / pending / failed / empty) in `DetailOcrTab.svelte:97-175`, driven by `State`-side
/// polling of `get_clipboard_item_ocr`. Rune's `State` has no OCR field and no OCR engine, so there
/// is no status to render: show a plain warning line instead of a fake dot/result. This mirrors the
/// existing `degradation_note` pattern but explicitly marks the absence as a preview limitation,
/// not a released-build capability. Full status UI needs `main.rs` to add ocr_status/ocr_text
/// fields plus poll wiring (contract §3.4 / design §3).
fn ocr_unavailable_note(palette: Palette) -> El {
    text("OCR status unavailable in preview — this build has no OCR engine; the released app supports recognition.")
        .key("m5-ocr-unavailable")
        .font(type_::LABEL)
        .color(palette.warning)
        .wrap()
}

fn color_value(state: &State, body: &str, query: &str, palette: Palette) -> El {
    let value = rune::color::hex(body.trim());
    let copy_value = body.trim().to_owned();
    let mut line = row()
        .key("m5-color")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(plain_text(body, query, palette, "m1-detail-text"));
    if let Some(color) = value {
        line = line.child(
            el().key("m5-color-swatch")
                .size(20.0, 20.0)
                .radius(5.0)
                .fill(color)
                .border(1.0, palette.border_color),
        );
    }
    // Tauri DetailDetailsTab pairs the colour marker with a copy action; reuse copy_then.
    line.child(action_button(
        "m5-color-copy",
        state.t("card.copy"),
        palette,
        move |_state: &mut State, tx: &mut Tx| {
            tx.copy_then(copy_value.clone(), |state: &mut State, result, _| {
                if result.is_err() {
                    state.last_action = Some("error: clipboard copy failed".into());
                } else {
                    state.last_action = Some("copied color".into());
                }
            });
        },
    ))
}

/// F21: link detail with a real "Open" action through `Tx::open_url_then` plus the existing
/// copy-then path, mirroring `DetailDetailsTab.svelte`'s URL row (anchor + copy button).
fn link_value(state: &State, url: &str, query: &str, palette: Palette) -> El {
    let open_url = url.trim().to_owned();
    let copy_url = open_url.clone();
    col()
        .key("m5-link")
        .w_full()
        .gap(6.0)
        .child(plain_text(url, query, palette, "m1-detail-text"))
        .child(
            row()
                .key("m5-link-actions")
                .w_full()
                .gap(6.0)
                .center_y()
                .child(action_button(
                    "m5-link-open",
                    state.t("storage.open"),
                    palette,
                    move |state: &mut State, tx: &mut Tx| {
                        let url = open_url.clone();
                        if let Err(error) =
                            tx.open_url_then(&url, |state: &mut State, result, _| {
                                if let Err(error) = result {
                                    state.last_action = Some(format!("error: {error}"));
                                } else {
                                    state.last_action = Some("opened link".into());
                                }
                            })
                        {
                            state.last_action = Some(format!("error: {error}"));
                        }
                    },
                ))
                .child(action_button(
                    "m5-link-copy",
                    state.t("card.copy"),
                    palette,
                    move |_state: &mut State, tx: &mut Tx| {
                        tx.copy_then(copy_url.clone(), |state: &mut State, result, _| {
                            if result.is_err() {
                                state.last_action = Some("error: clipboard copy failed".into());
                            } else {
                                state.last_action = Some("copied link".into());
                            }
                        });
                    },
                )),
        )
}

/// Quick-action row for a bare contact value detected inside a plain-text detail. Email gets both
/// "Copy email" and "Open mail" (mailto: is one of Rune's allowed schemes); phone/IPv4/IPv6 get a
/// single copy action. `tel:` is deliberately not offered: Rune rejects it with
/// `OpenUrlError::UnsupportedScheme` (pinned `open_url.rs:174-189`).
fn contact_value(kind: ContactKind, body: &str, query: &str, palette: Palette) -> El {
    let value = body.trim().to_owned();
    let copy_value = value.clone();
    let label = copy_label(kind);
    let feedback = copy_feedback(kind);
    let mut actions = row()
        .key("m5-contact-actions")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(action_button(
            "m5-contact-copy",
            label,
            palette,
            move |_state: &mut State, tx: &mut Tx| {
                tx.copy_then(copy_value.clone(), move |state: &mut State, result, _| {
                    if result.is_err() {
                        state.last_action = Some("error: clipboard copy failed".into());
                    } else {
                        state.last_action = Some(feedback.into());
                    }
                });
            },
        ));

    // mailto: is allowed by Rune (open_url.rs:3,174-189); tel: is rejected, so phone is copy-only.
    if kind == ContactKind::Email {
        let mail_url = format!("mailto:{value}");
        // "Open mail" has no exact released locale string; kept as an English literal.
        actions = actions.child(action_button(
            "m5-contact-open-mail",
            "Open mail",
            palette,
            move |state: &mut State, tx: &mut Tx| {
                if let Err(error) = tx.open_url_then(&mail_url, |state: &mut State, result, _| {
                    if let Err(error) = result {
                        state.last_action = Some(format!("error: {error}"));
                    } else {
                        state.last_action = Some("opened mail".into());
                    }
                }) {
                    state.last_action = Some(format!("error: {error}"));
                }
            },
        ));
    }

    col()
        .key("m5-contact")
        .w_full()
        .gap(6.0)
        .child(plain_text(body, query, palette, "m1-detail-text"))
        .child(actions)
}

/// Quick-action row for a standalone date or currency value detected inside a plain-text detail.
/// A date gets "Copy date", currency gets "Copy amount"; both copy the trimmed text and reuse the
/// `action_button` + `copy_then` + `last_action` path so the visuals and feedback match contacts.
fn dated_value(kind: ValueKind, body: &str, query: &str, palette: Palette) -> El {
    let value = body.trim().to_owned();
    let copy_value = value.clone();
    let label = value_copy_label(kind);
    let feedback = value_copy_feedback(kind);
    let actions = row()
        .key("m5-value-actions")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(action_button(
            "m5-value-copy",
            label,
            palette,
            move |_state: &mut State, tx: &mut Tx| {
                tx.copy_then(copy_value.clone(), move |state: &mut State, result, _| {
                    if result.is_err() {
                        state.last_action = Some("error: clipboard copy failed".into());
                    } else {
                        state.last_action = Some(feedback.into());
                    }
                });
            },
        ));

    col()
        .key("m5-value")
        .w_full()
        .gap(6.0)
        .child(plain_text(body, query, palette, "m1-detail-text"))
        .child(actions)
}

/// Copy-action label for a detected date/currency value.
/// No exact released locale strings exist for these quick-action captions; kept as English literals.
fn value_copy_label(kind: ValueKind) -> &'static str {
    match kind {
        ValueKind::Date => "Copy date",
        ValueKind::Currency => "Copy amount",
    }
}

/// last_action feedback after a successful date/currency copy.
fn value_copy_feedback(kind: ValueKind) -> &'static str {
    match kind {
        ValueKind::Date => "copied date",
        ValueKind::Currency => "copied amount",
    }
}

/// Copy-action label for a detected contact kind, mirroring the released quick-action labels.
/// No exact released locale strings exist for these quick-action captions; kept as English literals.
fn copy_label(kind: ContactKind) -> &'static str {
    match kind {
        ContactKind::Email => "Copy email",
        ContactKind::Phone => "Copy phone",
        ContactKind::Ipv4 | ContactKind::Ipv6 => "Copy IP",
    }
}

/// last_action feedback after a successful copy, matching the existing copy-action wording.
fn copy_feedback(kind: ContactKind) -> &'static str {
    match kind {
        ContactKind::Email => "copied email",
        ContactKind::Phone => "copied phone",
        ContactKind::Ipv4 | ContactKind::Ipv6 => "copied IP",
    }
}

/// Compact accent-tinted action button, sharing the chip visual language (6pt radius, faint
/// accent fill) but with a plain label and the standard press/hover affordances.
fn action_button(
    key: &'static str,
    label: &'static str,
    palette: Palette,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(26.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .fill(palette.accent.alpha(0.12))
        .border(1.0, palette.accent.alpha(0.40))
        .hover_fill(palette.accent.alpha(0.22))
        .press_fill(palette.accent.alpha(0.28))
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.accent))
        .on_press_tx(action)
}

/// F20: text-only preview whitelist. Mirrors the released app's
/// `src/lib/components/detail/DetailFilePreview.svelte:19-51` extension set (a leading dot and
/// ASCII case are accepted too). Only these extensions are ever read from `originalPath`;
/// everything else stays metadata-only, so a binary capture can never be decoded into the pane.
const PREVIEW_TEXT_EXTENSIONS: &[&str] = &[
    "c", "cc", "conf", "cpp", "css", "csv", "h", "hpp", "html", "htm", "ini", "java", "js", "json",
    "jsx", "log", "md", "mjs", "py", "rs", "sh", "sql", "svg", "toml", "ts", "tsx", "txt", "vue",
    "xml", "yaml", "yml",
];

/// F20: hard caps for the preview. `PREVIEW_MAX_BYTES` bounds what is read into memory (one extra
/// byte is read to detect truncation); `PREVIEW_MAX_LINES` bounds what is rendered. A file whose
/// metadata already exceeds the byte cap is skipped without being opened at all.
const PREVIEW_MAX_BYTES: usize = 64 * 1024;
const PREVIEW_MAX_LINES: usize = 20;

/// Extension gate for F20. Case-insensitive and tolerant of a leading `.` because released rows
/// store either shape in `metadata_json.files[].extension`.
fn is_previewable_extension(extension: &str) -> bool {
    let extension = extension
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    PREVIEW_TEXT_EXTENSIONS.contains(&extension.as_str())
}

/// F20: reads at most `max_lines` lines of a text file, capped at `max_bytes` bytes.
///
/// `None` means "no preview" — missing/unreadable path, empty file, or invalid UTF-8 (binary).
/// Callers degrade to metadata only and never surface an error to the user. The function is pure
/// in its inputs: the same path and caps always yield the same text, which makes the truncation
/// and whitelist behaviour unit-testable without a UI harness. I/O is fully qualified so the
/// import block stays owned by the detail-find work.
fn preview_text_file(path: &str, max_bytes: usize, max_lines: usize) -> Option<String> {
    if path.trim().is_empty() || max_bytes == 0 || max_lines == 0 {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut limited = std::io::Read::take(file, max_bytes as u64 + 1);
    let mut bytes = Vec::with_capacity(max_bytes.min(4096));
    std::io::Read::read_to_end(&mut limited, &mut bytes).ok()?;
    if bytes.len() > max_bytes {
        bytes.truncate(max_bytes);
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            let utf8 = error.utf8_error();
            // Forgive only an incomplete multibyte sequence at the truncation boundary; real
            // binary data stays a silent "no preview" instead of becoming replacement glyphs.
            if utf8.error_len().is_some() || utf8.valid_up_to() == 0 {
                return None;
            }
            let valid = utf8.valid_up_to();
            String::from_utf8(error.into_bytes()[..valid].to_vec()).ok()?
        }
    };
    if text.is_empty() {
        return None;
    }
    let mut preview = String::new();
    let mut shown = 0;
    let mut more = false;
    for line in text.lines() {
        if shown == max_lines {
            more = true;
            break;
        }
        if shown > 0 {
            preview.push('\n');
        }
        preview.push_str(line);
        shown += 1;
    }
    if shown == 0 {
        return None;
    }
    if more {
        preview.push_str("\n…");
    }
    Some(preview)
}

fn file_list(entries: &[clipboard_core::file_entries::FileEntry], palette: Palette) -> El {
    if entries.is_empty() {
        return text("No file metadata available")
            .key("m5-files-empty")
            .font(type_::LABEL)
            .color(palette.text_faint)
            .wrap();
    }

    const MAX_FILES: usize = 24;
    let mut children = Vec::with_capacity(entries.len().min(MAX_FILES) + 1);
    for (index, entry) in entries.iter().take(MAX_FILES).enumerate() {
        let size = format_size(entry.size_bytes);
        let trailing = if entry.extension.is_empty() {
            size
        } else {
            format!("{} · {}", entry.extension, size)
        };
        // Keep the existing metadata row byte-for-byte: same key, labels, height and layout.
        children.push(
            row()
                .key(format!("m5-file-{index}"))
                .role("listitem")
                .label(format!("{}, {}", entry.name, trailing))
                .w_full()
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(palette.surface_bg)
                .border(1.0, palette.border_subtle)
                .hover_fill(palette.hover_bg)
                .hover_border(palette.border_color)
                .child(
                    text(truncate(&entry.name, 32))
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(text(trailing).font(type_::LABEL).color(palette.text_muted)),
        );

        // F20: text-file content preview. Gated on the extension whitelist, the declared size and
        // the path from `metadata_json` only; every failure path is a silent metadata-only row.
        children.push(file_content_preview(entry, index, palette));
    }
    if entries.len() > MAX_FILES {
        children.push(
            text(format!("+{} more", entries.len() - MAX_FILES))
                .key("m5-files-more")
                .font(type_::LABEL)
                .color(palette.text_faint),
        );
    }
    col()
        .key("m5-file-list")
        .role("list")
        .label("Captured files")
        .w_full()
        .min_w(0.0)
        .gap(5.0)
        .children(children)
}

/// F20: renders the bounded text preview under one file row, or an empty `El` when the capture is
/// not previewable. Kept separate so `file_list`'s metadata loop stays readable and its existing
/// keys/layout remain unchanged.
fn file_content_preview(
    entry: &clipboard_core::file_entries::FileEntry,
    index: usize,
    palette: Palette,
) -> El {
    let key = format!("m5-file-{index}-preview");
    if !is_previewable_extension(&entry.extension) {
        return el().key(format!("{key}-hidden"));
    }
    if entry.size_bytes as usize > PREVIEW_MAX_BYTES {
        return text(format!(
            "Content preview unavailable — file is larger than {} KiB",
            PREVIEW_MAX_BYTES / 1024
        ))
        .key(format!("{key}-too-large"))
        .font(type_::LABEL)
        .color(palette.text_faint)
        .wrap();
    }
    let Some(body) = preview_text_file(&entry.original_path, PREVIEW_MAX_BYTES, PREVIEW_MAX_LINES)
    else {
        return text("Content preview unavailable")
            .key(format!("{key}-unavailable"))
            .font(type_::LABEL)
            .color(palette.text_faint)
            .wrap();
    };
    col()
        .key(key.clone())
        .role("code")
        .label(format!("{} preview", entry.name))
        .w_full()
        .min_w(0.0)
        .max_h(180.0)
        .gap(3.0)
        .px(8.0)
        .py(6.0)
        .radius(6.0)
        .fill(palette.input_bg)
        .border(1.0, palette.border_subtle)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            text(body)
                .key(format!("{key}-body"))
                .font(type_::MONO_CAPTION.mono())
                .color(palette.text_secondary)
                .wrap_anywhere()
                .selectable(true),
        )
}

fn image_preview(state: &State, palette: Palette) -> El {
    let image = match &state.media.preview_image {
        Some(image) => image,
        None => return el().key("m5-image-empty"),
    };
    el().key("m5-image-preview")
        .w_full()
        .h(180.0)
        .radius(6.0)
        .role("img")
        .label("Image preview")
        .fill(palette.card_bg)
        .border(1.0, palette.border_subtle)
        .pixels_fit(image.pixels(), rune::SurfaceFit::Fit)
}

fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Keeps a long file name inside the 268 pt detail pane without relying on mid-word clipping.
fn truncate(name: &str, limit: usize) -> String {
    if name.chars().count() <= limit {
        return name.to_owned();
    }
    let head: String = name.chars().take(limit.saturating_sub(1)).collect();
    format!("{head}…")
}

/// Compact relative time for the detail meta row (matches the released card's "2h ago" style).
fn format_relative_time(now_ms: i64, then_ms: i64) -> String {
    // Legacy rows can carry 0 for a missing timestamp (COALESCE of NULL); showing "19751d ago"
    // would be misleading, so present it as unknown instead.
    if then_ms <= 0 {
        return "unknown".into();
    }
    let elapsed = (now_ms - then_ms).max(0);
    let minutes = elapsed / 60_000;
    if minutes < 1 {
        "just now".into()
    } else if minutes < 60 {
        format!("{minutes}m ago")
    } else if minutes < 1440 {
        format!("{}h ago", minutes / 60)
    } else {
        format!("{}d ago", minutes / 1440)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_tab_selection_is_view_local_and_defaults_to_preview() {
        set_detail_tab(DetailTab::Preview);
        assert_eq!(detail_tab(), DetailTab::Preview);
        for tab in [
            DetailTab::Details,
            DetailTab::Tags,
            DetailTab::Ocr,
            DetailTab::Preview,
        ] {
            set_detail_tab(tab);
            assert_eq!(detail_tab(), tab);
        }
    }

    #[test]
    fn detail_tab_resets_to_preview_when_selected_entry_changes() {
        set_detail_tab(DetailTab::Tags);
        let mut first = detail_with_metadata(None);
        first.title = "first".into();
        first.last_used_at_ms = 100;
        assert_eq!(
            sync_detail_tab(&first),
            DetailTab::Preview,
            "first selection"
        );

        set_detail_tab(DetailTab::Ocr);
        assert_eq!(
            sync_detail_tab(&first),
            DetailTab::Ocr,
            "same entry keeps tab"
        );

        let mut second = detail_with_metadata(None);
        second.title = "second".into();
        second.last_used_at_ms = 200;
        assert_eq!(
            sync_detail_tab(&second),
            DetailTab::Preview,
            "new entry resets"
        );
    }

    #[test]
    fn relative_time_is_compact_and_clamped() {
        let now = 1_700_000_000_000i64;
        assert_eq!(format_relative_time(now, now), "just now");
        assert_eq!(format_relative_time(now, now - 30_000), "just now");
        assert_eq!(format_relative_time(now, now - 5 * 60_000), "5m ago");
        assert_eq!(format_relative_time(now, now - 3 * 3_600_000), "3h ago");
        assert_eq!(format_relative_time(now, now - 2 * 86_400_000), "2d ago");
        assert_eq!(
            format_relative_time(now, now + 10_000),
            "just now",
            "future is clamped"
        );
        assert_eq!(
            format_relative_time(now, 0),
            "unknown",
            "legacy NULL timestamp"
        );
    }

    #[test]
    fn file_sizes_are_human_readable() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(2048), "2.0 KiB");
    }

    #[test]
    fn long_names_are_truncated_to_the_detail_pane() {
        assert_eq!(truncate("short.txt", 32), "short.txt");
        let long = "a".repeat(40);
        let clipped = truncate(&long, 32);
        assert_eq!(clipped.chars().count(), 32);
        assert!(clipped.ends_with('…'));
    }

    #[test]
    fn color_swatch_uses_the_palette_agnostic_hex_parser() {
        // `rune::color::hex` is the parser the swatch uses; invalid values simply omit the swatch.
        assert!(rune::color::hex("#2576f8").is_some());
        assert!(rune::color::hex("rgb(1, 2, 3)").is_none());
    }

    #[test]
    fn detail_find_counts_are_case_insensitive_and_non_overlapping() {
        assert_eq!(count_matches("Rune rune RUNE", "rune"), 3);
        assert_eq!(count_matches("aaa", "aa"), 1, "matches must not overlap");
        assert_eq!(
            count_matches("anything", ""),
            0,
            "empty query never matches"
        );
        assert_eq!(count_matches("café CAFÉ", "café"), 2);
    }

    #[test]
    fn detail_find_spans_are_original_utf8_byte_ranges() {
        // Accent folding preserves char positions; span offsets must index the original string.
        assert_eq!(match_ranges("Rune rune", "rune"), vec![0..4, 5..9]);
        assert_eq!(match_ranges("café CAFÉ", "café"), vec![0..5, 6..11]);
        assert_eq!(
            match_ranges("abc", "z"),
            Vec::<std::ops::Range<usize>>::new()
        );
        for range in match_ranges("café CAFÉ", "café") {
            assert!("café CAFÉ".is_char_boundary(range.start));
            assert!("café CAFÉ".is_char_boundary(range.end));
        }
    }

    #[test]
    fn detail_find_query_lives_on_state_and_clears_on_close() {
        // The query is now a State-owned `TextEdit` draft (no view-local thread_local): it starts
        // empty, survives edits for the lifetime of the State, and is cleared by `close_detail`.
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            std::path::PathBuf::new(),
            &clipboard_core::Paths::resolve(None, None),
        );
        assert!(
            state.detail_find.text.is_empty(),
            "fresh State has no query"
        );

        // A plain `TextEdit` edit is enough; no DraftEdit begin/save cycle is involved.
        state.detail_find = rune::TextEdit::new("needle");
        assert_eq!(
            count_matches("a needle in a haystack", &state.detail_find.text),
            1
        );

        // Closing the detail panel resets the query so a fresh open starts unfiltered.
        state.close_detail();
        assert!(
            state.detail_find.text.is_empty(),
            "close_detail clears query"
        );
    }

    fn detail_with_metadata(metadata: Option<&str>) -> HistoryDetail {
        HistoryDetail {
            title: "test".into(),
            text: "test".into(),
            source_app: "test".into(),
            created_at_ms: 0,
            last_used_at_ms: 0,
            kind: "text".into(),
            resource_path: String::new(),
            has_html: false,
            has_rtf: false,
            metadata_json: metadata.map(str::to_owned),
            size_bytes: 4,
        }
    }

    #[test]
    fn detail_tags_reads_released_metadata_shape() {
        let detail = detail_with_metadata(Some(r#"{"tags":["work","urgent"]}"#));
        assert_eq!(detail_tags(&detail), vec!["work", "urgent"]);
    }

    #[test]
    fn detail_tags_is_empty_on_missing_or_malformed_metadata() {
        assert!(detail_tags(&detail_with_metadata(None)).is_empty());
        assert!(detail_tags(&detail_with_metadata(Some("not json"))).is_empty());
        assert!(detail_tags(&detail_with_metadata(Some(r#"{"tags":"work"}"#))).is_empty());
    }

    #[test]
    fn detail_tags_skips_empty_names() {
        let detail = detail_with_metadata(Some(r#"{"tags":["","work"]}"#));
        assert_eq!(detail_tags(&detail), vec!["work"]);
    }

    #[test]
    fn contact_quick_actions_cover_each_detected_kind() {
        // The detail pane layers a quick-action over plain text; assert the detector drives the
        // right label for every kind (content.rs UTs cover the detector's pattern boundaries).
        assert_eq!(copy_label(ContactKind::Email), "Copy email");
        assert_eq!(copy_label(ContactKind::Phone), "Copy phone");
        assert_eq!(copy_label(ContactKind::Ipv4), "Copy IP");
        assert_eq!(copy_label(ContactKind::Ipv6), "Copy IP");

        assert_eq!(
            detect_contact_kind("user@example.com"),
            Some(ContactKind::Email)
        );
        assert_eq!(detect_contact_kind("13812345678"), Some(ContactKind::Phone));
        assert_eq!(detect_contact_kind("192.168.1.1"), Some(ContactKind::Ipv4));
        assert_eq!(
            detect_contact_kind("2001:0db8:0000:0000:0000:0000:0000:0001"),
            Some(ContactKind::Ipv6)
        );
    }

    #[test]
    fn ordinary_text_has_no_contact_quick_action() {
        assert_eq!(detect_contact_kind("Meeting notes for tomorrow"), None);
        assert_eq!(detect_contact_kind("Email me at user@example.com"), None);
    }

    #[test]
    fn date_currency_quick_actions_map_labels_and_feedback() {
        assert_eq!(value_copy_label(ValueKind::Date), "Copy date");
        assert_eq!(value_copy_label(ValueKind::Currency), "Copy amount");
        assert_eq!(value_copy_feedback(ValueKind::Date), "copied date");
        assert_eq!(value_copy_feedback(ValueKind::Currency), "copied amount");
    }

    #[test]
    fn date_currency_detector_drives_the_right_value_kind() {
        // content.rs UTs cover the detector's pattern boundaries; here we pin the wiring contract.
        assert_eq!(detect_date_or_currency("2024-01-15"), Some(ValueKind::Date));
        assert_eq!(detect_date_or_currency("$99.99"), Some(ValueKind::Currency));
        // Contact values must still win over a date/currency reading.
        assert_eq!(
            detect_contact_kind("user@example.com"),
            Some(ContactKind::Email)
        );
        assert_eq!(detect_date_or_currency("user@example.com"), None);
    }

    #[test]
    fn preview_extension_whitelist_matches_the_released_app() {
        for extension in ["txt", "md", "json", "rs", "py", "toml", "yaml", "yml"] {
            assert!(is_previewable_extension(extension), "{extension}");
        }
        // Case and a leading dot are tolerated; binary/executable types stay out.
        assert!(is_previewable_extension(".TXT"));
        assert!(!is_previewable_extension("png"));
        assert!(!is_previewable_extension("exe"));
        assert!(!is_previewable_extension(""));
    }

    #[test]
    fn preview_text_file_reads_and_truncates_lines() {
        let dir = crate::test_support::scratch("f20-preview");
        let path = dir.join("sample.txt");
        std::fs::write(&path, "line 1\nline 2\nline 3\nline 4\n").expect("write fixture");
        let path = path.to_string_lossy().into_owned();

        assert_eq!(
            preview_text_file(&path, 1024, 2),
            Some("line 1\nline 2\n…".into())
        );
        assert_eq!(
            preview_text_file(&path, 1024, 10),
            Some("line 1\nline 2\nline 3\nline 4".into())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_text_file_caps_bytes_at_a_utf8_boundary() {
        let dir = crate::test_support::scratch("f20-preview-bytes");
        let path = dir.join("bytes.txt");
        std::fs::write(&path, "abcdefghij").expect("write fixture");
        let path = path.to_string_lossy().into_owned();

        assert_eq!(preview_text_file(&path, 4, 20), Some("abcd".into()));
        assert_eq!(preview_text_file(&path, 0, 20), None);
        assert_eq!(preview_text_file(&path, 4, 0), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_text_file_degrades_silently_on_bad_inputs() {
        let dir = crate::test_support::scratch("f20-preview-bad");
        let binary = dir.join("binary.txt");
        // Invalid UTF-8 outside a boundary means "binary" — no preview, never replacement glyphs.
        std::fs::write(&binary, [0xff, 0xfe, 0x00, b'a']).expect("write fixture");
        let empty = dir.join("empty.txt");
        std::fs::write(&empty, "").expect("write fixture");
        let missing = dir.join("missing.txt");

        assert_eq!(preview_text_file("", 1024, 20), None);
        assert_eq!(
            preview_text_file(&missing.to_string_lossy(), 1024, 20),
            None
        );
        assert_eq!(preview_text_file(&binary.to_string_lossy(), 1024, 20), None);
        assert_eq!(preview_text_file(&empty.to_string_lossy(), 1024, 20), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
