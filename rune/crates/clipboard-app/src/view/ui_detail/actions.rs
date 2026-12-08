//! Detail-side copy/save-as-new actions row.

use clipboard_core::history::HistoryDetail;
use rune::{El, Tx, el, row};

use super::presentation::action_button;
use crate::State;
use crate::palette::Palette;

/// Stable key for the "Copy as plain text" action. Pinned as a const so the builder and the
/// headless UT share one literal; a rename becomes a test failure instead of a silent break of any
/// gate that looks up `m5-copy-plain`.
pub(super) const COPY_PLAIN_KEY: &str = "m5-copy-plain";

/// Cleaned plain text for a detail that actually carries a rich payload, else `None`.
///
/// F04: since agent-390, `HistoryDetail` carries the raw `html_body`/`rtf_body` read from
/// `html_content`/`rtf_content`, so `clipboard_core::html` now has a real input and this is a real
/// export — not the old "no-op fake button" (that value judgment lived in `presentation.rs`
/// and is replaced there by a real-payload UT). HTML wins when both payloads are present, matching
/// the `ContentType::Html` classification priority in `content.rs`; a payload that cleans to empty
/// falls through to RTF so the button never mounts over an empty result. Both cleaners are pure
/// and idempotent (`html.rs`), so one pass is enough.
pub(super) fn cleaned_plain_text(detail: &HistoryDetail) -> Option<String> {
    if let Some(html) = detail.html_body.as_deref()
        && !html.is_empty()
    {
        let cleaned = clipboard_core::html::html_to_plain_text(html);
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    if let Some(rtf) = detail.rtf_body.as_deref()
        && !rtf.is_empty()
    {
        let cleaned = clipboard_core::html::rtf_to_plain_text(rtf);
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    None
}

/// Detail-side copy actions. "Copy as text" is the preview's smallest honest export of the current
/// entry: Rune has no output-path picker, so copying the full `detail.text` to the clipboard via
/// `Tx::copy_then` is the real, usable minimal form of "export this item" (the same path Enter and
/// Ctrl/Cmd+Shift+C use in `main.rs:865,1513-1516`). No file is written and none is claimed.
///
/// "Copy as plain text" (F04) is added **only** when the row carries a real HTML/RTF body: it runs
/// `clipboard_core::html`'s pure cleaner and copies the result through the same `copy_then` path.
/// With no rich payload the button is not mounted at all, so there is no fake no-op entry — the
/// old "cleaners have no payload" judgment is obsolete now that `HistoryDetail` carries raw bodies.
///
/// "Copy path" is kept for image/file rows (Tauri `DetailPanel.svelte:609-613`, USER_GUIDE.md:70):
/// `HistoryDetail.resource_path` holds the stored path and `Tx::copy_then` copies it without a new
/// State field. Reveal / open-folder are deliberately not added — Rune's `Tx` has no reveal-in-
/// explorer command (Tauri uses `reveal_in_explorer`, DetailPanel.svelte:618,628), so those would be
/// fake buttons. The whole row is omitted when there is neither text, path nor rich payload,
/// keeping the pane honest. All buttons share the `.action_button` language and sit in one
/// right-to-left-safe row; `.min_w(0.0)` lets the row shrink inside the detail pane at 520 px.
///
/// "Save as new" (F28) is offered on the preview (writable) store only — the released DB stays
/// read-only per ADR-06 and `State::save_detail_as_new` refuses there. It reuses the same
/// `action_button` language and shrinks with the row at 520 px.
pub(super) fn detail_actions(state: &State, detail: &HistoryDetail, palette: Palette) -> El {
    let text = detail.text.clone();
    let has_path =
        (detail.kind == "image" || detail.kind == "file") && !detail.resource_path.is_empty();
    // `cleaned_plain_text` borrows `detail`; materialise it before moving into a closure.
    let cleaned = cleaned_plain_text(detail);
    if text.is_empty() && !has_path && cleaned.is_none() {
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

    if let Some(cleaned) = cleaned {
        actions = actions.child(action_button(
            COPY_PLAIN_KEY,
            "Copy as plain text",
            palette,
            move |_state: &mut State, tx: &mut Tx| {
                tx.copy_then(cleaned.clone(), |state: &mut State, result, _| {
                    if result.is_err() {
                        state.last_action = Some("error: clipboard copy failed".into());
                    } else {
                        state.last_action = Some("copied plain text".into());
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

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    use crate::DEFAULT_HEIGHT;

    fn detail_fixture(html_body: Option<&str>, rtf_body: Option<&str>) -> HistoryDetail {
        HistoryDetail {
            title: "rich".into(),
            text: "rich text".into(),
            source_app: "fixture".into(),
            created_at_ms: 0,
            last_used_at_ms: 0,
            kind: "text".into(),
            resource_path: String::new(),
            has_html: html_body.is_some(),
            has_rtf: rtf_body.is_some(),
            html_body: html_body.map(str::to_owned),
            rtf_body: rtf_body.map(str::to_owned),
            metadata_json: None,
            size_bytes: 9,
        }
    }

    #[test]
    fn cleaned_plain_text_uses_real_payload_and_is_idempotent() {
        let html = cleaned_plain_text(&detail_fixture(
            Some("<p>Hello <b>world</b> &amp; friends</p><br><p>Bye</p>"),
            None,
        ))
        .expect("HTML payload must produce cleaned text");
        assert_eq!(html, "Hello world & friends\nBye");
        assert_eq!(
            clipboard_core::html::html_to_plain_text(&html),
            html,
            "one pass is enough (idempotent)"
        );

        let rtf = cleaned_plain_text(&detail_fixture(None, Some(r"{\rtf1 Hello\par world}")))
            .expect("RTF payload must produce cleaned text");
        assert_eq!(rtf, "Hello\nworld");
        assert_eq!(
            clipboard_core::html::rtf_to_plain_text(&rtf),
            rtf,
            "one pass is enough (idempotent)"
        );
    }

    #[test]
    fn cleaned_plain_text_prefers_html_and_skips_empty_payloads() {
        // Both payloads: HTML wins (same priority as ContentType::Html in content.rs).
        let both = cleaned_plain_text(&detail_fixture(Some("<b>html</b>"), Some(r"{\rtf1 rtf}")));
        assert_eq!(both.as_deref(), Some("html"));

        // A markup-only HTML payload cleans to empty: fall through to RTF so the button never
        // mounts over an empty result.
        let fallback = cleaned_plain_text(&detail_fixture(
            Some("<script>hidden</script>"),
            Some(r"{\rtf1 fallback}"),
        ));
        assert_eq!(fallback.as_deref(), Some("fallback"));

        // No payload at all → None (the old fake-button case is gone).
        assert_eq!(cleaned_plain_text(&detail_fixture(None, None)), None);
        assert_eq!(
            cleaned_plain_text(&detail_fixture(Some(""), Some(""))),
            None
        );
        assert_eq!(
            cleaned_plain_text(&detail_fixture(Some("<!-- only a comment -->"), None)),
            None
        );
    }

    #[test]
    fn copy_plain_key_is_byte_stable_and_distinct() {
        assert_eq!(COPY_PLAIN_KEY, "m5-copy-plain");
        for other in [
            "m5-detail-actions",
            "m5-detail-actions-empty",
            "m5-detail-copy-text",
            "m5-detail-copy-path",
            "m5-detail-save-as-new",
            "m5-color-copy",
            "m5-link-copy",
            "m5-contact-copy",
            "m5-value-copy",
        ] {
            assert_ne!(COPY_PLAIN_KEY, other, "key collision with {other}");
        }
    }

    fn assert_copy_plain_mount_and_overflow(width: f32) {
        let make_runtime = |payload: Option<&str>| {
            let mut state = crate::State::placeholder_init();
            state.use_preview = true;
            state.detail_open = true;
            state.detail = Some(detail_fixture(payload, None));
            let mut runtime = Runtime::new(
                state,
                crate::view::view,
                (width, DEFAULT_HEIGHT),
                Env::new(true, 1.0),
            );
            for _ in 0..2 {
                runtime.frame(1.0 / 60.0);
            }
            runtime
        };

        let with_payload = make_runtime(Some("<b>rich</b>"));
        let elements = with_payload.elements();
        let buttons = elements
            .iter()
            .filter(|e| e.key.as_deref() == Some(COPY_PLAIN_KEY))
            .collect::<Vec<_>>();
        assert_eq!(
            buttons.len(),
            1,
            "m5-copy-plain must mount exactly once at {width}pt"
        );
        assert_eq!(buttons[0].role, "button");
        assert_eq!(buttons[0].label.as_deref(), Some("Copy as plain text"));

        // Zero regression: every pre-existing detail key survives with the payload present.
        for key in [
            "m5-detail-actions",
            "m5-detail-copy-text",
            "m5-detail-save-as-new",
        ] {
            assert_eq!(
                elements
                    .iter()
                    .filter(|e| e.key.as_deref() == Some(key))
                    .count(),
                1,
                "existing detail key {key} must stay unique at {width}pt"
            );
        }

        // The whole row and every button stay inside the window at this breakpoint.
        for key in [
            "m5-detail-actions",
            "m5-detail-copy-text",
            COPY_PLAIN_KEY,
            "m5-detail-save-as-new",
        ] {
            let element = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} missing at {width}pt"));
            assert!(
                element.rect[0] >= -0.5 && element.rect[0] + element.rect[2] <= width + 0.5,
                "{key} overflows the {width}pt window: {:?}",
                element.rect
            );
        }

        // No payload → the action is not mounted at all (no fake no-op button).
        let no_payload = make_runtime(None);
        let elements = no_payload.elements();
        assert_eq!(
            elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(COPY_PLAIN_KEY))
                .count(),
            0,
            "m5-copy-plain must not mount without a rich payload at {width}pt"
        );
        assert_eq!(
            elements
                .iter()
                .filter(|e| e.key.as_deref() == Some("m5-detail-copy-text"))
                .count(),
            1,
            "existing Copy as text must stay when no payload is present"
        );
    }

    #[test]
    fn copy_plain_mounts_only_with_payload_and_fits_520_and_720() {
        assert_copy_plain_mount_and_overflow(520.0);
        assert_copy_plain_mount_and_overflow(720.0);
    }
}
