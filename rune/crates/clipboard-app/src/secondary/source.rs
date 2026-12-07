// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use rune::tok::type_;
use rune::{El, col, edit_access, row, text, text_input};

use super::cards::small_button;
use super::info::{info_card_parts, setting_card_with};
use crate::State;
use crate::palette::Palette;

/// Inline arbitrary rule form. `text_input.on_edit` borrows a specific State-owned `TextEdit`, so
/// the pattern and replacement fields bind to `state.source_pattern_draft` and
/// `state.source_replacement_draft` respectively (never reusing detail/title/settings drafts).
/// The form is only painted while a draft is open; "Add rule" opens a fresh one, and Save/Cancel
/// close it. Two rows keep the inputs full-width with the mode and actions on their own line, so
/// the card never overflows the 520 px / 720 px detail pane.
pub(super) fn source_rule_form(state: &State, palette: Palette) -> El {
    if state.source_pattern_draft.active_id().is_none() {
        return col()
            .key("m1-source-rule-form-closed")
            .w_full()
            .min_w(0.0)
            .child(small_button(
                "m1-source-rule-add",
                "Add rule",
                palette,
                |state: &mut crate::State| state.begin_source_rule_edit(false),
                false,
            ));
    }
    let mode = if state.source_rule_keyword {
        "Keyword"
    } else {
        "Domain"
    };
    col()
        .key("m1-source-rule-form")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(
            text_input(&state.source_pattern_draft.editor, type_::BODY)
                .key("m1-source-rule-pattern-input")
                .label("Domain / keyword pattern")
                .w_full()
                .h(28.0)
                .on_edit(edit_access(|state: &mut crate::State| {
                    state.source_pattern_draft.editor_mut()
                })),
        )
        .child(
            text_input(&state.source_replacement_draft.editor, type_::BODY)
                .key("m1-source-rule-replacement-input")
                .label("Replacement name")
                .w_full()
                .h(28.0)
                .on_edit(edit_access(|state: &mut crate::State| {
                    state.source_replacement_draft.editor_mut()
                })),
        )
        .child(
            row()
                .key("m1-source-rule-form-actions")
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .child(small_button(
                    "m1-source-rule-kind-toggle",
                    mode,
                    palette,
                    |state: &mut crate::State| state.toggle_source_rule_kind(),
                    false,
                ))
                .child(small_button(
                    "m1-source-rule-save",
                    state.t("actions.save"),
                    palette,
                    |state: &mut crate::State| {
                        if !state.save_source_rule_edit() {
                            state.last_action = Some("source rule needs a pattern and name".into());
                        }
                    },
                    true,
                ))
                .child(small_button(
                    "m1-source-rule-cancel",
                    state.t("confirm.cancel"),
                    palette,
                    |state: &mut crate::State| state.cancel_source_rule_edit(),
                    false,
                )),
        )
}

/// `capture.sourceMapping` card: a minimal rule manager over the rules already loaded in `State`.
///
/// The released build edits web-source rename rules (domain / title keyword / name) in Capture →
/// Web source settings. This preview owns the same ordered rule model (`State::source_rules`,
/// `add_source_rule`, `add_source_keyword_rule`, `remove_source_rule`, `persist_source_rules`), so
/// the card lists the real rules currently in effect instead of claiming none exist. An inline
/// Add-rule form edits arbitrary pattern/replacement text through two State-owned drafts, and two
/// fixed demo buttons still add well-known presets; each rule row has a remove button. The list is
/// read from `state.source_rules` on every frame, so a save/remove is visible without a refresh
/// call.
pub(super) fn source_mapping_info_card(
    state: &State,
    field: &clipboard_core::settings_inventory::FieldDef,
    palette: Palette,
) -> El {
    use clipboard_core::source_map::SourceRuleKind;

    let rules = state.source_rules();
    let description = format!(
        "{} rule{} in effect (first match wins). Add your own domain or keyword rule below, or \
         use the fixed demo presets.",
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
            .child(source_rule_form(state, palette))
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
