// Split from `info.rs`. Function bodies, keys, callbacks and comments are preserved
// byte-for-byte; only the module boundary, visibility and cross-module paths changed.

use super::super::cards::small_button;
use super::update_stats::info_card_parts;
use super::update_stats::setting_card_with;
use crate::State;
use crate::palette::Palette;
use clipboard_core::auto_tag::{MatchKind, TagRule};
use rune::tok::type_;
use rune::{El, col, edit_access, row, text, text_input};

/// F25 UI: the ordered content-kind cycle values for the condition form. `""` is the first entry
/// and means "any" (wildcard), matching `TagRule::content_kind = None`; the four storage kinds are
/// exactly the lowercase strings `apply_rules_for` compares against a row's `kind`.
pub(in crate::secondary) const AUTO_TAG_KIND_CYCLE: [&str; 5] =
    ["", "text", "link", "image", "file"];

/// F25 UI: next value in the content-kind cycle (wraps). Kept pure so the button's visible label
/// and the condition it persists are unit-testable without a Rune runtime.
pub(in crate::secondary) fn cycle_auto_tag_kind(current: &str) -> &'static str {
    let trimmed = current.trim();
    let index = AUTO_TAG_KIND_CYCLE
        .iter()
        .position(|value| *value == trimmed)
        .unwrap_or(0);
    AUTO_TAG_KIND_CYCLE[(index + 1) % AUTO_TAG_KIND_CYCLE.len()]
}

/// F25 UI: one rule's visible line. The optional conditions are appended only when present, so a
/// wildcard rule keeps the original `N. pattern → tag (kind)` text byte-for-byte (zero preset
/// regression). Kept pure for a focused UT.
pub(in crate::secondary) fn auto_tag_rule_line(index: usize, rule: &TagRule) -> String {
    let kind = match rule.kind {
        MatchKind::Contains => "contains",
        MatchKind::Prefix => "prefix",
        MatchKind::Regex => "regex",
    };
    let mut line = format!("{}. {} → {} ({kind})", index + 1, rule.pattern, rule.tag);
    if let Some(source) = &rule.source_app {
        line.push_str(&format!(" [source: {source}]"));
    }
    if let Some(kind) = &rule.content_kind {
        line.push_str(&format!(" [kind: {kind}]"));
    }
    line
}

/// F25 preset action: with blank condition drafts it delegates to the original
/// `State::add_auto_tag_rule` so the four fixed buttons remain byte-for-byte identical to the
/// pre-F25-UI behaviour. With a condition typed above, it calls the conditioned helper instead.
/// Kept as a module function so both paths are unit-testable without a Rune runtime.
pub(in crate::secondary) fn add_preset_rule(
    state: &mut crate::State,
    pattern: &str,
    tag: &str,
    kind: MatchKind,
) {
    let source = state.auto_tag_source_draft.editor.text.trim().to_owned();
    let content_kind = state.auto_tag_kind_draft.editor.text.trim().to_owned();
    let (source_app, content_kind) =
        crate::State::normalize_auto_tag_condition(&source, &content_kind);
    if source_app.is_none() && content_kind.is_none() {
        state.add_auto_tag_rule(pattern, tag, kind);
    } else {
        state.add_auto_tag_rule_with_conditions(pattern, tag, kind, source_app, content_kind);
    }
}

/// F25: rule-management card for the preview's auto-tag rules. `State` owns four dedicated
/// `DraftEdit` fields (main.rs) for the free-text pattern/tag/source/kind form, so a user can
/// create a fully conditioned rule without hand-editing settings JSON. The card still reads the
/// persisted list back from the settings store on every render through `State::load_auto_tag_rules`,
/// and Add/Remove run the same CRUD methods the persistence tests exercise. The four fixed presets
/// are preserved: with blank conditions they call the original `add_auto_tag_rule` unchanged.
pub(in crate::secondary) fn auto_tag_rules_info_card(state: &State, palette: Palette) -> El {
    let rules = state.load_auto_tag_rules();
    let mut body = info_card_parts(
        state.t("tags.autoTagTitle"),
        "Release: ordered regex rules edited in Tags → Auto-tag rules. Preview: rules live in the settings store; Contains/Prefix keep literal case-insensitive semantics while Regex matches case-sensitively like the release.",
        palette,
    )
    .key("auto-tag-rules-info-body")
    .gap(4.0);

    if rules.is_empty() {
        body = body.child(
            text("No rules saved yet. Add a preset below.")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        );
    } else {
        for (index, rule) in rules.iter().enumerate() {
            body = body.child(
                row()
                    .key(format!("auto-tag-rule-{index}"))
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .child(
                        text(auto_tag_rule_line(index, rule))
                            .font(type_::LABEL)
                            .color(palette.text_primary)
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(small_button(
                        format!("auto-tag-remove-{index}"),
                        state.t("general.sortRemoveRule"),
                        palette,
                        move |state: &mut crate::State| {
                            state.remove_auto_tag_rule(index);
                        },
                        false,
                    )),
            );
        }
    }

    // F25 UI: free-text rule form. Four dedicated drafts keep pattern/tag/source/kind from
    // sharing editing state. All fields are full-width and shrinkable, and the action row wraps,
    // so the form stays inside the 352pt settings scroll at 520px and the 720px detail pane.
    body = body
        .child(
            text("Add a rule — type a pattern and tag (prefix pattern with `regex:` for case-sensitive regex mode); source/kind conditions are optional.")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            col()
                .key("auto-tag-rule-form")
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .child(
                    text_input(&state.auto_tag_pattern_draft.editor, type_::BODY)
                        .key("auto-tag-pattern-input")
                        .label("Pattern (prefix `regex:` for regex mode)")
                        .w_full()
                        .shrink()
                        .h(28.0)
                        .on_edit(edit_access(|state: &mut crate::State| {
                            state.auto_tag_pattern_draft.editor_mut()
                        })),
                )
                .child(
                    text_input(&state.auto_tag_tag_draft.editor, type_::BODY)
                        .key("auto-tag-tag-input")
                        .label("Tag")
                        .w_full()
                        .shrink()
                        .h(28.0)
                        .on_edit(edit_access(|state: &mut crate::State| {
                            state.auto_tag_tag_draft.editor_mut()
                        })),
                )
                .child(
                    row()
                        .key("auto-tag-rule-form-actions")
                        .w_full()
                        .min_w(0.0)
                        .gap(8.0)
                        .flex_wrap()
                        .child(small_button(
                            "auto-tag-add-rule",
                            "Add rule",
                            palette,
                            |state: &mut crate::State| {
                                state.add_auto_tag_rule_from_drafts();
                            },
                            true,
                        )),
                ),
        );

    // F25 UI: optional conditions. Both inputs bind their own State-owned draft so the source
    // text and the content-kind cycle never share editing state. Full-width + shrink/limit keep
    // the form inside the 352pt settings scroll at 520px and the 720px detail pane.
    let kind_draft = state.auto_tag_kind_draft.editor.text.clone();
    let kind_value = kind_draft.trim();
    body = body
        .child(
            text("Optional conditions (applied to the rule above and to any preset you add; blank = any):")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            col()
                .key("auto-tag-condition-form")
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .child(
                    text_input(&state.auto_tag_source_draft.editor, type_::BODY)
                        .key("auto-tag-condition-source-input")
                        .label("Source app contains (blank = any)")
                        .w_full()
                        .shrink()
                        .h(28.0)
                        .on_edit(edit_access(|state: &mut crate::State| {
                            state.auto_tag_source_draft.editor_mut()
                        })),
                )
                .child(
                    row()
                        .key("auto-tag-condition-kind-row")
                        .w_full()
                        .min_w(0.0)
                        .gap(8.0)
                        .flex_wrap()
                        .child(
                            text(format!(
                                "Content kind: {}",
                                if kind_value.is_empty() {
                                    "any"
                                } else {
                                    kind_value
                                }
                            ))
                            .key("auto-tag-condition-kind-label")
                            .font(type_::LABEL)
                            .color(palette.text_primary)
                            .min_w(0.0)
                            .wrap(),
                        )
                        .child(small_button(
                            "auto-tag-condition-kind-cycle",
                            "Cycle kind",
                            palette,
                            |state: &mut crate::State| {
                                let current = state.auto_tag_kind_draft.editor.text.clone();
                                let next = cycle_auto_tag_kind(&current).to_owned();
                                state.set_auto_tag_condition_draft(
                                    &state.auto_tag_source_draft.editor.text.clone(),
                                    &next,
                                );
                            },
                            false,
                        )),
                )
                .child(
                    text(state.last_action.as_deref().unwrap_or(""))
                        .key("auto-tag-condition-status")
                        .font(type_::LABEL)
                        .color(palette.text_faint)
                        .min_w(0.0)
                        .wrap(),
                ),
        );

    body = body
        .child(
            text("Add preset rule — with blank conditions above these are byte-for-byte the original presets; any typed source/kind condition is attached to the preset you add.")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            row()
                .key("auto-tag-add-presets")
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                // Four preset buttons (three literal + one regex) exceed the 352pt
                // settings-scroll at the declared 520x400 minimum (setup.rs:315); `flex_wrap`
                // puts the overflow on a second line instead of pushing a button past the edge.
                .flex_wrap()
                .child(small_button(
                    "auto-tag-add-todo-task",
                    "TODO → task",
                    palette,
                    move |state: &mut crate::State| add_preset_rule(
                        state, "TODO", "task", MatchKind::Contains,
                    ),
                    false,
                ))
                .child(small_button(
                    "auto-tag-add-https-link",
                    "https:// → link",
                    palette,
                    move |state: &mut crate::State| add_preset_rule(
                        state, "https://", "link", MatchKind::Contains,
                    ),
                    false,
                ))
                .child(small_button(
                    "auto-tag-add-note-prefix",
                    "NOTE → note (prefix)",
                    palette,
                    move |state: &mut crate::State| add_preset_rule(
                        state, "NOTE", "note", MatchKind::Prefix,
                    ),
                    false,
                ))
                .child(small_button(
                    "auto-tag-add-todo-fixme-regex",
                    "TODO|FIXME → task (regex)",
                    palette,
                    move |state: &mut crate::State| add_preset_rule(
                        state, "TODO|FIXME", "task", MatchKind::Regex,
                    ),
                    false,
                )),
        )
        .child(
            text("Boundary: Contains/Prefix stay case-insensitive literal checks; a `regex:` pattern uses regex_lite case-sensitively like the release (invalid patterns are skipped). Source app is a case-insensitive substring; content kind is one of text/link/image/file, compared exactly. Blank conditions are wildcards.")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            text("User rules are applied to new captures; use the Retag action to apply them to existing preview rows.")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            row()
                .key("auto-tag-retag-row")
                .w_full()
                .min_w(0.0)
                .child(small_button(
                    "auto-tag-retag",
                    "Retag preview rows",
                    palette,
                    |state: &mut crate::State| {
                        let _ = state.retag_existing_history();
                    },
                    false,
                )),
        );
    setting_card_with("auto-tag-rules-info", body, palette)
}
