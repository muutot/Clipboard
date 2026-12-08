//! Rich-content presentation: classification, markdown/code/HTML downgrades,
//! colour/link/contact/date/currency quick actions, and the shared `action_button`.

use std::cell::Cell;

use clipboard_core::content::{
    ContactKind, ContentSignals, ContentType, ValueKind, detect_contact_kind,
    detect_date_or_currency,
};
use clipboard_core::history::HistoryDetail;
use rune::tok::type_;
use rune::{El, Span, Tx, col, edit_access, el, row, text};
use rune_kit::{CodeEditor, Kit};

use super::files::file_list;
use super::find::match_ranges;
use crate::State;
use crate::palette::Palette;
use crate::rich::{
    CODE_LANGUAGES, CodeTheme, code_el_themed, code_language_id, code_language_label,
    language_hint, markdown_el,
};

// F17 code-preview view controls. `State` has no fields for these and this file owns no `State`
// fields, so the three choices live here as view-local `Cell`s, reset when the selected entry
// changes (the same pattern as `tabs.rs::DETAIL_TAB`).
// DEBT: per-UI-thread, not per-detail-window; two concurrent detail windows on one thread would
// share these choices. A second concurrent detail window would need real `State` fields.
thread_local! {
    static CODE_THEME: Cell<CodeTheme> = const { Cell::new(CodeTheme::Neutral) };
    static CODE_LANGUAGE_INDEX: Cell<usize> = const { Cell::new(0) }; // 0 = Auto
    static CODE_WRAP: Cell<bool> = const { Cell::new(true) }; // rich() wraps by default
    static CODE_FINGERPRINT: Cell<Option<(String, i64)>> = const { Cell::new(None) };
}

fn code_theme() -> CodeTheme {
    CODE_THEME.get()
}

fn code_language_index() -> usize {
    CODE_LANGUAGE_INDEX.get()
}

fn code_wrap() -> bool {
    CODE_WRAP.get()
}

/// Resets the three code-preview controls to their defaults when a different entry is selected.
/// Uses the title + last-used timestamp as a cheap identity fingerprint because this file cannot
/// read `detail.id` (not carried in `HistoryDetail`) and cannot add a State field.
fn sync_code_controls(detail: &HistoryDetail) {
    let fingerprint = Some((detail.title.clone(), detail.last_used_at_ms));
    let previous = CODE_FINGERPRINT.replace(fingerprint.clone());
    if previous.as_ref() != fingerprint.as_ref() {
        CODE_THEME.set(CodeTheme::Neutral);
        CODE_LANGUAGE_INDEX.set(0);
        CODE_WRAP.set(true);
    }
}

/// The three view-local transitions, factored out of the button closures so they are directly
/// unit-testable without a Rune runtime or a press injection.
fn next_code_theme() -> CodeTheme {
    let next = code_theme().next();
    CODE_THEME.set(next);
    next
}

fn next_code_language() -> usize {
    let next = (code_language_index() + 1) % CODE_LANGUAGES.len();
    CODE_LANGUAGE_INDEX.set(next);
    next
}

fn toggle_code_wrap() -> bool {
    let next = !code_wrap();
    CODE_WRAP.set(next);
    next
}

/// Classification uses the metadata signals gathered by `State::content_signals` (which include a
/// parsed file count); the full file list is read from the selection cache.
pub(super) fn classify(signals: ContentSignals, detail: &HistoryDetail) -> ContentType {
    ContentType::from_signals(signals, &detail.text)
}

pub(super) fn presentation(
    state: &State,
    detail: &HistoryDetail,
    kind: ContentType,
    palette: Palette,
    dark: bool,
) -> El {
    let query = &state.detail_find.text;
    match kind {
        ContentType::Markdown => markdown_el(&detail.text, dark).key("m5-markdown"),
        ContentType::Code => code_view(state, detail, dark, palette),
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

/// Stable keys for the three F17 code-preview controls, pinned by a unit test so the headless
/// tree and external automation cannot drift silently.
pub(super) const CODE_THEME_KEY: &str = "m5-code-theme";
pub(super) const CODE_LANGUAGE_KEY: &str = "m5-code-language";
pub(super) const CODE_WRAP_KEY: &str = "m5-code-wrap";
/// F17 code-edit entry in the code preview control row, pinned by a unit test.
pub(super) const CODE_EDIT_KEY: &str = "m5-code-edit";
/// F17 in-place code editor (pinned `rune-kit::CodeEditor` bound to `detail_draft`).
pub(super) const CODE_EDITOR_KEY: &str = "m5-code-editor";

/// Effective highlight language: a manual override wins; `Auto` keeps the conservative
/// `language_hint` guess. Pure apart from reading the view-local index, so the UI label and the
/// highlighter can never disagree.
fn code_effective_language(text: &str, index: usize) -> Option<&'static str> {
    match code_language_id(index) {
        Some("") | None => language_hint(text),
        other => other,
    }
}

/// One compact code-preview control. Unlike `action_button` this takes a dynamic label (it shows
/// the current theme/language/wrap value) and writes only the view-local `Cell` through
/// `on_press_tx_any`, so no `State` field or `main.rs` change is needed.
fn code_control(
    key: &'static str,
    label: String,
    palette: Palette,
    action: impl Fn(&mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.clone())
        .h(26.0)
        .px(10.0)
        .center()
        .radius(6.0)
        .fill(palette.accent.alpha(0.12))
        .border(1.0, palette.accent.alpha(0.40))
        .hover_fill(palette.accent.alpha(0.22))
        .press_fill(palette.accent.alpha(0.28))
        .focusable(true)
        .shrink()
        .child(text(label).font(type_::LABEL).color(palette.accent))
        .on_press_tx_any(action)
}

/// Pure gate for the `m5-code-edit` entry: mounted only while not editing, on the writable
/// preview store, with a loaded detail. Kept pure (no Rune runtime) so all four conditions are
/// directly unit-testable; the ADR-06 read-only database never offers an edit it cannot save.
fn code_edit_visible(state: &State) -> bool {
    state.detail_draft.active_id().is_none() && state.use_preview && state.detail.is_some()
}

/// F17 code preview + in-place editing.
///
/// Read-only controls (theme / language / wrap) sit above the highlighted body; the code body is
/// plain `rich(code, spans)` so no editor is mounted while previewing. While `detail_draft` is
/// active the body is replaced by a pinned `rune-kit::CodeEditor` bound to that same draft.
/// `m5-code-edit` mounts only on the writable preview store with a loaded detail; it and the
/// Save/Cancel actions call the F28 methods (`begin_detail_edit`/`save_detail_edit`/
/// `cancel_detail_edit`), so Ctrl+S (`input.rs:669-691`) saves the code draft automatically.
///
/// - `m5-code-theme` cycles five real rune-kit `SyntaxTheme` palettes (`CodeTheme`).
/// - `m5-code-language` cycles `CODE_LANGUAGES`, overriding the `language_hint` guess.
/// - `m5-code-wrap` toggles soft wrap; off puts `nowrap` rich text in a `scroll_x` viewport so
///   long lines scroll sideways instead of being clipped. The edit-mode `CodeEditor` follows the
///   same wrap flag.
///
/// Every press is a normal (non-`live_only`) commit, so Rune rebuilds the view with the new state
/// on the next frame — the same mechanism `tabs.rs::detail_tab_bar` uses.
fn code_view(state: &State, detail: &HistoryDetail, dark: bool, palette: Palette) -> El {
    sync_code_controls(detail);
    let theme = code_theme();
    let language_index = code_language_index();
    let wrap = code_wrap();

    let editing = state.detail_draft.active_id().is_some();
    let mut controls = row()
        .key("m5-code-controls")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(code_control(
            CODE_THEME_KEY,
            format!("Theme: {}", theme.label()),
            palette,
            |_tx: &mut Tx| {
                next_code_theme();
            },
        ))
        .child(code_control(
            CODE_LANGUAGE_KEY,
            format!("Lang: {}", code_language_label(language_index)),
            palette,
            |_tx: &mut Tx| {
                next_code_language();
            },
        ))
        .child(code_control(
            CODE_WRAP_KEY,
            format!("Wrap: {}", if wrap { "on" } else { "off" }),
            palette,
            |_tx: &mut Tx| {
                toggle_code_wrap();
            },
        ));

    // F17 code-edit entry: same gate and callback as `editors.rs::detail_editor` (F28). Mounted
    // only while not editing, on the writable preview store, with a loaded detail — the released
    // (read-only) database never offers an edit it cannot save (ADR-06).
    if code_edit_visible(state) {
        controls = controls.child(action_button(
            CODE_EDIT_KEY,
            state.t("card.edit"),
            palette,
            |state: &mut State, _tx| {
                if let Err(error) = state.begin_detail_edit() {
                    state.last_action = Some(format!("edit failed: {error}"));
                }
            },
        ));
    }

    let language = code_effective_language(&detail.text, language_index);
    // While editing, the code body becomes the CodeEditor bound to `detail_draft`. Outside editing
    // it is the byte-for-byte unchanged plain `rich` code preview.
    let body = if editing {
        code_editor_el(state, palette, language, dark, theme, wrap)
    } else {
        let rich = code_el_themed(&detail.text, language, dark, theme).key("m5-code");
        if wrap {
            col()
                .key("m5-code-body")
                .w_full()
                .min_w(0.0)
                .child(rich.wrap())
        } else {
            col()
                .key("m5-code-body")
                .w_full()
                .min_w(0.0)
                .scroll_x()
                .child(rich.nowrap())
        }
    };

    col()
        .key("m5-code-preview")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(controls)
        .child(body)
}

/// The edit-mode body: a pinned `rune-kit::CodeEditor` bound to the State-owned `detail_draft`
/// (`on_edit` + `edit_access`), plus the F28 Save/Cancel actions. Reuses the same language,
/// `SyntaxTheme` and wrap flag as the preview so the editor never disagrees with the control row.
/// Zero new State fields: `detail_draft` already carries the full body text and target id.
fn code_editor_el(
    state: &State,
    palette: Palette,
    language: Option<&str>,
    dark: bool,
    theme: CodeTheme,
    wrap: bool,
) -> El {
    let kit = Kit::neutral(dark);
    let mut editor = CodeEditor::new(&state.detail_draft.editor)
        .label("Edit code")
        .height(160.0)
        .wrap(wrap)
        .on_edit(edit_access(|state: &mut State| {
            state.detail_draft.editor_mut()
        }));
    if let Some(language) = language {
        editor = editor.language(language);
    }
    col()
        .key(CODE_EDITOR_KEY)
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(editor.syntax_theme(theme.syntax_theme(dark)).build(&kit))
        .child(
            row()
                .key("m5-code-editor-actions")
                .w_full()
                .gap(6.0)
                .child(action_button(
                    "m5-code-editor-save",
                    state.t("edit.save"),
                    palette,
                    |state: &mut State, _tx| {
                        if let Err(error) = state.save_detail_edit() {
                            state.last_action = Some(format!("edit failed: {error}"));
                        }
                    },
                ))
                .child(action_button(
                    "m5-code-editor-cancel",
                    state.t("confirm.cancel"),
                    palette,
                    |state: &mut State, _tx| state.cancel_detail_edit(),
                )),
        )
}

/// Plain detail text. With a non-empty find query, `rune::Span` decorations paint every
/// non-overlapping match in the accent colour over a faint accent background — a pure-view
/// highlight that never mutates `detail.text` or the data model. When there is no query, the
/// existing rendering is byte-for-byte unchanged (zero regressions for all detail branches).
pub(super) fn plain_text(body: &str, query: &str, palette: Palette, key: &'static str) -> El {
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

pub(super) fn degradation_note(which: &str, palette: Palette) -> El {
    text(format!(
        "{which} shown as plain text — Rune has no {which} renderer"
    ))
    .key("m5-plain-fallback")
    .font(type_::LABEL)
    .color(palette.warning)
    .wrap()
}

/// Honest OCR status downgrade for platforms without Windows system OCR, and for the image
/// preview body (the OCR tab owns the live result UI). The released app shows a live OCR status
/// (completed / pending / failed / empty) in `DetailOcrTab.svelte:97-175`. On Windows the Rune
/// preview now recognises images through `clipboard_core::ocr::recognise_image_path_windows` from
/// the OCR tab; non-Windows builds keep this plain warning line. The key `m5-ocr-unavailable`
/// stays stable as the non-Windows contract. This mirrors the existing `degradation_note` pattern
/// but explicitly marks the absence as a platform limitation, not a released-build capability.
pub(super) fn ocr_unavailable_note(palette: Palette) -> El {
    text("OCR is available on Windows; on this platform the released app's recognition is unavailable.")
        .key("m5-ocr-unavailable")
        .font(type_::LABEL)
        .color(palette.warning)
        .wrap()
}

pub(super) fn color_value(state: &State, body: &str, query: &str, palette: Palette) -> El {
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
                    state.last_action = Some(format!("error: {}", state.t("toast.copyFailed")));
                } else {
                    state.last_action = Some("copied color".into());
                }
            });
        },
    ))
}

/// F21: link detail with a real "Open" action through `Tx::open_url_then` plus the existing
/// copy-then path, mirroring `DetailDetailsTab.svelte`'s URL row (anchor + copy button).
pub(super) fn link_value(state: &State, url: &str, query: &str, palette: Palette) -> El {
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
                                state.last_action =
                                    Some(format!("error: {}", state.t("toast.copyFailed")));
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
pub(super) fn contact_value(kind: ContactKind, body: &str, query: &str, palette: Palette) -> El {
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
                        state.last_action = Some(format!("error: {}", state.t("toast.copyFailed")));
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
pub(super) fn dated_value(kind: ValueKind, body: &str, query: &str, palette: Palette) -> El {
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
                        state.last_action = Some(format!("error: {}", state.t("toast.copyFailed")));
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
pub(super) fn value_copy_label(kind: ValueKind) -> &'static str {
    match kind {
        ValueKind::Date => "Copy date",
        ValueKind::Currency => "Copy amount",
    }
}

/// last_action feedback after a successful date/currency copy.
pub(super) fn value_copy_feedback(kind: ValueKind) -> &'static str {
    match kind {
        ValueKind::Date => "copied date",
        ValueKind::Currency => "copied amount",
    }
}

/// Copy-action label for a detected contact kind, mirroring the released quick-action labels.
/// No exact released locale strings exist for these quick-action captions; kept as English literals.
pub(super) fn copy_label(kind: ContactKind) -> &'static str {
    match kind {
        ContactKind::Email => "Copy email",
        ContactKind::Phone => "Copy phone",
        ContactKind::Ipv4 | ContactKind::Ipv6 => "Copy IP",
    }
}

/// last_action feedback after a successful copy, matching the existing copy-action wording.
pub(super) fn copy_feedback(kind: ContactKind) -> &'static str {
    match kind {
        ContactKind::Email => "copied email",
        ContactKind::Phone => "copied phone",
        ContactKind::Ipv4 | ContactKind::Ipv6 => "copied IP",
    }
}

/// Compact accent-tinted action button, sharing the chip visual language (6pt radius, faint
/// accent fill) but with a plain label and the standard press/hover affordances.
pub(super) fn action_button(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_swatch_uses_the_palette_agnostic_hex_parser() {
        // `rune::color::hex` is the parser the swatch uses; invalid values simply omit the swatch.
        assert!(rune::color::hex("#2576f8").is_some());
        assert!(rune::color::hex("rgb(1, 2, 3)").is_none());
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
    fn html_cleaners_produce_real_plain_text_from_rich_payloads() {
        // F04 value check, updated after agent-390. The OLD version of this UT argued the cleaners
        // were a no-op because `HistoryDetail` carried only `text_content` and turned the rich
        // columns into boolean flags (history.rs:334-343,403-421 of that revision), so a "Copy as
        // plain text" button would have been a fake button. That premise is now false:
        // `HistoryDetail` carries raw `html_body`/`rtf_body` and `actions.rs` wires them through
        // the pure cleaners into `tx.copy_then` (`m5-copy-plain`). The action is mounted only when
        // a payload exists, so it is a real export, not a no-op. See `actions.rs` tests for the
        // mount/no-payload assertions; here we pin the cleaner output contract itself.
        use clipboard_core::html::{html_to_plain_text, rtf_to_plain_text};

        // A real HTML body is stripped down to readable text, not left byte-identical.
        let html = "<p>Hello <b>world</b> &amp; friends</p><br><p>Bye</p>";
        let html_once = html_to_plain_text(html);
        assert_eq!(html_once, "Hello world & friends\nBye");
        assert_ne!(
            html_once, html,
            "rich payload must actually change under cleaning"
        );
        // One pass is already fully clean: a second pass is byte-identical (idempotent).
        assert_eq!(html_to_plain_text(&html_once), html_once);

        // Same for a real RTF body: control words and `\par` become plain text/newlines.
        let rtf = r"{\rtf1\ansi\b Bold\b0  and \i italic\i0\par second line}";
        let rtf_once = rtf_to_plain_text(rtf);
        assert_eq!(rtf_once, "Bold and italic\nsecond line");
        assert_ne!(
            rtf_once, rtf,
            "rich payload must actually change under cleaning"
        );
        assert_eq!(rtf_to_plain_text(&rtf_once), rtf_once);

        // The cleaned output differs from the stored plain-text channel too, proving the button
        // is not a duplicate of "Copy as text" (`detail.text`) when a rich body is present.
        let stored_plain = "rich text placeholder";
        assert_ne!(html_once, stored_plain);
        assert_ne!(rtf_once, stored_plain);
    }

    // ---- F17 code-preview controls -------------------------------------------------------

    fn code_detail(text: &str, title: &str, last_used: i64) -> HistoryDetail {
        HistoryDetail {
            title: title.into(),
            text: text.into(),
            source_app: "test".into(),
            created_at_ms: 0,
            last_used_at_ms: last_used,
            kind: "text".into(),
            resource_path: String::new(),
            has_html: false,
            has_rtf: false,
            html_body: None,
            rtf_body: None,
            metadata_json: None,
            size_bytes: text.len() as i64,
        }
    }

    #[test]
    fn code_control_keys_are_stable_and_distinct() {
        assert_eq!(CODE_THEME_KEY, "m5-code-theme");
        assert_eq!(CODE_LANGUAGE_KEY, "m5-code-language");
        assert_eq!(CODE_WRAP_KEY, "m5-code-wrap");
        assert_eq!(CODE_EDIT_KEY, "m5-code-edit");
        assert_eq!(CODE_EDITOR_KEY, "m5-code-editor");
        for other in [
            "m5-code",
            "m5-code-controls",
            "m5-code-body",
            "m5-code-preview",
            "m5-code-editor-actions",
            "m5-code-editor-save",
            "m5-code-editor-cancel",
            "m5-markdown",
        ] {
            assert_ne!(CODE_THEME_KEY, other);
            assert_ne!(CODE_LANGUAGE_KEY, other);
            assert_ne!(CODE_WRAP_KEY, other);
            assert_ne!(CODE_EDIT_KEY, other);
            assert_ne!(CODE_EDITOR_KEY, other);
        }
    }

    #[test]
    fn code_control_transitions_are_pure_and_wrap_around() {
        // Each transition writes only a view-local Cell; no State field or clipboard touched.
        CODE_THEME.set(CodeTheme::Neutral);
        assert_eq!(next_code_theme(), CodeTheme::Midnight);
        assert_eq!(next_code_theme(), CodeTheme::Daylight);
        assert_eq!(next_code_theme(), CodeTheme::Forest);
        assert_eq!(next_code_theme(), CodeTheme::Rose);
        assert_eq!(next_code_theme(), CodeTheme::Neutral); // wraps Neutral <- last preset
        assert_eq!(code_theme(), CodeTheme::Neutral);

        CODE_LANGUAGE_INDEX.set(0);
        for index in 1..CODE_LANGUAGES.len() {
            assert_eq!(next_code_language(), index);
        }
        assert_eq!(next_code_language(), 0); // wraps Auto <- last option
        assert_eq!(code_language_index(), 0);

        CODE_WRAP.set(true);
        assert!(!toggle_code_wrap());
        assert!(toggle_code_wrap());
    }

    #[test]
    fn code_language_override_beats_the_hint_and_auto_keeps_it() {
        let source = "fn main() { let x = 1; }";
        assert_eq!(language_hint(source), Some("rust"));
        // Auto (index 0) follows the conservative guess.
        assert_eq!(code_effective_language(source, 0), Some("rust"));
        // A manual choice overrides it, even for source that would guess differently.
        let python_index = CODE_LANGUAGES
            .iter()
            .position(|&(_, id)| id == "python")
            .expect("python in the manual list");
        assert_eq!(
            code_effective_language(source, python_index),
            Some("python")
        );
        // An out-of-range index degrades to Auto instead of panicking.
        assert_eq!(code_effective_language(source, usize::MAX), Some("rust"));
    }

    #[test]
    fn code_controls_reset_when_the_selected_entry_changes() {
        let first = code_detail("fn main() { let x = 1; }", "first", 100);
        // First selection establishes the fingerprint without resetting after explicit choices.
        sync_code_controls(&first);
        CODE_THEME.set(CodeTheme::Daylight);
        CODE_LANGUAGE_INDEX.set(2);
        CODE_WRAP.set(false);
        sync_code_controls(&first);
        assert_eq!(
            code_theme(),
            CodeTheme::Daylight,
            "same entry keeps choices"
        );
        assert_eq!(code_language_index(), 2);
        assert!(!code_wrap());

        let second = code_detail("fn main() { let y = 2; }", "second", 200);
        sync_code_controls(&second);
        assert_eq!(code_theme(), CodeTheme::Neutral, "new entry resets theme");
        assert_eq!(code_language_index(), 0);
        assert!(code_wrap());
    }

    /// Frame the real `code_view` headlessly at 520 pt and 720 pt. Prove all controls mount once
    /// as buttons, stay on-window, and the wrap flag on `m5-code` matches the view-local Cell.
    /// The theme button is cycled through all five presets so every theme label is proven to fit.
    fn assert_code_view_at_width(width: f32) {
        use rune::{Cx, Env, Runtime};

        // A non-capturing fn item: Runtime::new takes a fn pointer, and the detail comes from the
        // State-owned fixture (the same way the real detail pane builds its preview).
        fn root(state: &State, cx: &mut Cx<State>) -> El {
            let palette = state.palette(cx.system_dark());
            let detail = state.detail.as_ref().expect("fixture detail");
            code_view(state, detail, cx.system_dark(), palette)
        }

        let source = "fn main() { let x = 1; }";
        let detail = code_detail(source, "fixture", 0);
        // Pin the fingerprint so code_view's sync_code_controls does not reset an explicitly set
        // theme on the first frame; all five presets must be observable at both widths.
        CODE_FINGERPRINT.set(Some(("fixture".to_owned(), 0)));
        for wrap in [true, false] {
            for theme in CodeTheme::ALL {
                CODE_WRAP.set(wrap);
                CODE_THEME.set(theme);
                let mut state = crate::State::placeholder_init();
                state.detail = Some(detail.clone());
                let mut runtime = Runtime::new(state, root, (width, 700.0), Env::new(true, 1.0));
                for _ in 0..2 {
                    runtime.frame(1.0 / 60.0);
                }
                let elements = runtime.elements();
                for (key, label_prefix) in [
                    (CODE_THEME_KEY, "Theme:"),
                    (CODE_LANGUAGE_KEY, "Lang:"),
                    (CODE_WRAP_KEY, "Wrap:"),
                ] {
                    let found = elements
                        .iter()
                        .filter(|e| e.key.as_deref() == Some(key))
                        .collect::<Vec<_>>();
                    assert_eq!(found.len(), 1, "{key} mounts once at {width}pt");
                    assert_eq!(found[0].role, "button");
                    assert!(
                        found[0]
                            .label
                            .as_deref()
                            .is_some_and(|label| label.starts_with(label_prefix)),
                        "{key} label must expose its current value"
                    );
                    if key == CODE_THEME_KEY {
                        assert_eq!(
                            found[0].label.as_deref(),
                            Some(format!("Theme: {}", theme.label()).as_str()),
                            "theme button must show the current preset name at {width}pt"
                        );
                    }
                    assert!(
                        found[0].rect[0] >= 0.0
                            && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                        "{key} overflows the {width}pt window: {:?}",
                        found[0].rect
                    );
                }
                let code = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some("m5-code"))
                    .expect("m5-code body mounts");
                assert_eq!(code.wrap, wrap, "m5-code wrap flag follows the toggle");
            }
        }
        CODE_WRAP.set(true);
        CODE_THEME.set(CodeTheme::Neutral);
    }

    #[test]
    fn code_preview_controls_mount_and_fit_520_and_720() {
        assert_code_view_at_width(520.0);
        assert_code_view_at_width(720.0);
    }

    // ---- F17 code editing ------------------------------------------------------------------

    #[test]
    fn code_edit_entry_gate_covers_all_four_conditions() {
        let mut state = crate::State::placeholder_init();
        // No detail, or the read-only released database: no entry.
        assert!(!code_edit_visible(&state), "no detail → hidden");
        state.detail = Some(code_detail("fn main() {}", "edit", 0));
        assert!(
            !code_edit_visible(&state),
            "released DB is read-only → hidden"
        );
        state.use_preview = true;
        assert!(code_edit_visible(&state), "writable + detail → shown");
        // While a draft is active the entry is replaced by the editor + Save/Cancel.
        state.detail_draft.begin("id", "fn main() {}", false);
        assert!(!code_edit_visible(&state), "editing → entry hidden");
    }

    /// Frame `code_view` headlessly in edit mode (an active `detail_draft`) at 520 pt and 720 pt.
    /// Prove the real `CodeEditor` tree mounts once under `m5-code-editor`, the Save/Cancel actions
    /// mount as buttons, no `m5-code-edit` entry leaks into edit mode, and every control stays
    /// within the window. Both wrap values are exercised because the editor follows the same flag.
    fn assert_code_edit_view_at_width(width: f32) {
        use rune::{Cx, Env, Runtime};

        fn root(state: &State, cx: &mut Cx<State>) -> El {
            let palette = state.palette(cx.system_dark());
            let detail = state.detail.as_ref().expect("fixture detail");
            code_view(state, detail, cx.system_dark(), palette)
        }

        let source = "fn main() {\n    let x = 1;\n}";
        let detail = code_detail(source, "edit-fixture", 0);
        for wrap in [true, false] {
            CODE_WRAP.set(wrap);
            let mut state = crate::State::placeholder_init();
            state.detail = Some(detail.clone());
            state.use_preview = true;
            // Begin through the real F28 path so the draft carries the full body text.
            state.detail_draft.begin("edit-id", source, false);
            let mut runtime = Runtime::new(state, root, (width, 700.0), Env::new(true, 1.0));
            for _ in 0..2 {
                runtime.frame(1.0 / 60.0);
            }
            let elements = runtime.elements();

            let editor = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(CODE_EDITOR_KEY))
                .collect::<Vec<_>>();
            assert_eq!(editor.len(), 1, "m5-code-editor mounts once at {width}pt");
            // Pinned rune-kit CodeEditor exposes real inner nodes (gutter + code pane).
            assert!(
                elements
                    .iter()
                    .any(|e| e.key.as_deref() == Some("code-pane")),
                "rune-kit CodeEditor tree (code-pane) must mount in edit mode"
            );
            for key in ["m5-code-editor-save", "m5-code-editor-cancel"] {
                let found = elements
                    .iter()
                    .filter(|e| e.key.as_deref() == Some(key))
                    .collect::<Vec<_>>();
                assert_eq!(found.len(), 1, "{key} mounts once at {width}pt");
                assert_eq!(found[0].role, "button");
                assert!(
                    found[0].rect[0] >= 0.0 && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                    "{key} overflows the {width}pt window: {:?}",
                    found[0].rect
                );
            }
            assert!(
                !elements
                    .iter()
                    .any(|e| e.key.as_deref() == Some(CODE_EDIT_KEY)),
                "m5-code-edit entry must not leak into edit mode at {width}pt"
            );
            assert!(
                editor[0].rect[0] >= 0.0 && editor[0].rect[0] + editor[0].rect[2] <= width + 0.5,
                "m5-code-editor overflows the {width}pt window: {:?}",
                editor[0].rect
            );
        }
        CODE_WRAP.set(true);
    }

    #[test]
    fn code_editor_mounts_and_fits_520_and_720() {
        assert_code_edit_view_at_width(520.0);
        assert_code_edit_view_at_width(720.0);
    }
}
