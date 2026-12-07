//! Rich-content presentation: classification, markdown/code/HTML downgrades,
//! colour/link/contact/date/currency quick actions, and the shared `action_button`.

use clipboard_core::content::{
    ContactKind, ContentSignals, ContentType, ValueKind, detect_contact_kind,
    detect_date_or_currency,
};
use clipboard_core::history::HistoryDetail;
use rune::tok::type_;
use rune::{El, Span, Tx, col, el, row, text};

use super::files::file_list;
use super::find::match_ranges;
use crate::State;
use crate::palette::Palette;
use crate::rich::{code_el, language_hint, markdown_el};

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

/// Honest OCR status downgrade for the preview build. The released app shows a live OCR status
/// (completed / pending / failed / empty) in `DetailOcrTab.svelte:97-175`, driven by `State`-side
/// polling of `get_clipboard_item_ocr`. Rune's `State` has no OCR field and no OCR engine, so there
/// is no status to render: show a plain warning line instead of a fake dot/result. This mirrors the
/// existing `degradation_note` pattern but explicitly marks the absence as a preview limitation,
/// not a released-build capability. Full status UI needs `main.rs` to add ocr_status/ocr_text
/// fields plus poll wiring (contract §3.4 / design §3).
pub(super) fn ocr_unavailable_note(palette: Palette) -> El {
    text("OCR status unavailable in preview — this build has no OCR engine; the released app supports recognition.")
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
    fn html_cleaners_are_noop_on_detail_text_and_idempotent() {
        // F04 value check (R3 audit): the app side has zero callers of the pure cleaners in
        // `clipboard_core::html`. Deliberately keep it that way — wiring a "Copy as plain text"
        // button onto `detail.text` would be a fake button:
        //   - `HistoryReader::detail()` reads only `text_content` into `detail.text` and turns the
        //     `html_content`/`rtf_content` columns into boolean presence flags (history.rs:334-343,
        //     363-377); `HistoryDetail` carries no raw rich body (history.rs:403-421).
        //   - `ContentType::Html`/`Rtf` are selected by those boolean flags, never by sniffing tags
        //     in `text_content` (content.rs:53-75), and their presentation branches still render
        //     `detail.text` as plain text (presentation.rs:37-48).
        //   - Preview capture generates deterministic plain demo text (write.rs:67-74,200-226)
        //     and stores it only in `text_content`; no HTML/RTF paste path exists.
        // So on every real row a cleaner would be a byte-for-byte no-op over the existing
        // "Copy as text" action (actions.rs:48-64). Prove that no-op + idempotence here instead of
        // shipping a button that changes nothing and crowds the 520 px detail-actions row.
        use clipboard_core::html::{html_to_plain_text, rtf_to_plain_text};

        // Plain detail text is untouched by both cleaners — the honest, universal case.
        for plain in [
            "Meeting notes for tomorrow",
            "Line one\nLine two",
            "https://example.com/a?b=1&c=2",
        ] {
            assert_eq!(
                html_to_plain_text(plain),
                plain,
                "HTML cleaner must be a no-op on plain text"
            );
            assert_eq!(
                rtf_to_plain_text(plain),
                plain,
                "RTF cleaner must be a no-op on plain text"
            );
        }

        // If a genuine rich payload ever reaches the detail pane, one pass is stable: a second
        // cleaning pass is byte-identical (idempotent), so the helpers cannot be chained for extra
        // effect and a single "plain text" export would already be fully clean.
        let html_once = html_to_plain_text("<p>Hello <b>world</b> &amp; friends</p><br><p>Bye</p>");
        assert_eq!(html_once, "Hello world & friends\nBye");
        assert_eq!(html_to_plain_text(&html_once), html_once);

        let rtf_once = rtf_to_plain_text(r"{\rtf1 Hello\par world}");
        assert_eq!(rtf_once, "Hello\nworld");
        assert_eq!(rtf_to_plain_text(&rtf_once), rtf_once);
    }
}
