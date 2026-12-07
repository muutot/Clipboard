//! Ordered web-source mapping rules and their editor drafts (F05).
//!
//! Persisted under `SOURCE_RULES_KEY` in the preview settings store.

use clipboard_core::auto_tag::{MatchKind, TagRule};
use clipboard_core::source_map::{SourceRule, SourceRuleKind};

use crate::{SOURCE_RULES_KEY, State};

/// F25: the release-shaped settings key for auto-tag rules. Deliberately also written, but NOT
/// relied on: `tags.autoTagRules` is an inventory `custom` (read-only) field
/// (`settings-inventory.json:1725-1735`), so `FieldDef::validate` rejects it
/// (`settings_inventory.rs:89`) and `SettingsInventory::validate_store` drops the stored value on
/// every `SettingsState::load` (`settings_inventory.rs:131-146`). Keeping the key preserves the
/// released JSON shape; it is not durable in this preview.
const AUTO_TAG_RULES_KEY: &str = "tags.autoTagRules";
/// F25: preview-owned mirror key. Unknown to the 163-field inventory, so `validate_store` keeps it
/// and it survives `load()` — the same precedent as `SOURCE_RULES_KEY` (`main.rs:78-82`) and
/// `ONBOARDING_COMPLETED_KEY` (`settings_state.rs:9-14`). This is the durable source of truth.
const AUTO_TAG_RULES_MIRROR_KEY: &str = "tags.autoTagRulesPreview";

/// F25: encode one core `TagRule` (no serde derives in core) to the release-shaped object
/// `{"pattern","tag","kind"}`, with `kind` as lowercase `"contains"` / `"prefix"`.
fn encode_auto_tag_rule(rule: &TagRule) -> serde_json::Value {
    let kind = match rule.kind {
        MatchKind::Contains => "contains",
        MatchKind::Prefix => "prefix",
    };
    serde_json::json!({
        "pattern": rule.pattern,
        "tag": rule.tag,
        "kind": kind,
    })
}

/// F25: decode one rule, skipping anything that is not a well-shaped object with non-blank
/// `pattern`/`tag` and a known `kind` (fail-closed, mirroring `load_source_rules`).
fn decode_auto_tag_rule(entry: &serde_json::Value) -> Option<TagRule> {
    let pattern = entry.get("pattern")?.as_str()?;
    let tag = entry.get("tag")?.as_str()?;
    let kind = match entry.get("kind")?.as_str()? {
        "contains" => MatchKind::Contains,
        "prefix" => MatchKind::Prefix,
        _ => return None,
    };
    if pattern.trim().is_empty() || tag.trim().is_empty() {
        return None;
    }
    Some(TagRule::new(pattern, tag, kind))
}

/// F25: whole-list codec. A non-array value decodes to an empty list; bad entries are skipped
/// while the surviving rules keep their original order.
fn encode_auto_tag_rules(rules: &[TagRule]) -> serde_json::Value {
    serde_json::Value::Array(rules.iter().map(encode_auto_tag_rule).collect())
}

fn decode_auto_tag_rules(value: &serde_json::Value) -> Vec<TagRule> {
    value
        .as_array()
        .map(|entries| entries.iter().filter_map(decode_auto_tag_rule).collect())
        .unwrap_or_default()
}

impl State {
    // ---- F05: ordered web-source mapping rules --------------------------------------------
    //
    // `clipboard_core::source_map::SourceRule` deliberately has no serde derives (core is not
    // owned by this task). The settings store persists `serde_json::Value`, so the codec below
    // encodes each rule as `{"matchPattern","replacement","kind"}` with the kind as the lowercase
    // string `"domain"`/`"keyword"`, and `load_source_rules` reverses it defensively. This keeps
    // the JSON shape identical to the released build's `SourceMappingRule` and needs no core edit.

    /// Read-only view of the ordered rules, used by `view::display_source`.
    pub(crate) fn source_rules(&self) -> &[SourceRule] {
        &self.source_rules
    }

    /// Appends a domain rule (first hit wins, so order is insertion order). Blank patterns and
    /// replacements are inert in `resolve_source`, but are rejected here so the persisted list
    /// never grows useless entries. Returns whether a rule was actually added.
    pub(crate) fn add_source_rule(&mut self, domain_pattern: &str, replacement: &str) -> bool {
        let pattern = domain_pattern.trim();
        let name = replacement.trim();
        if pattern.is_empty() || name.is_empty() {
            return false;
        }
        self.source_rules.push(SourceRule::domain(pattern, name));
        true
    }

    /// Appends a keyword rule (case-insensitive substring match). See `add_source_rule` for the
    /// blank guard and ordering semantics.
    pub(crate) fn add_source_keyword_rule(&mut self, keyword: &str, replacement: &str) -> bool {
        let pattern = keyword.trim();
        let name = replacement.trim();
        if pattern.is_empty() || name.is_empty() {
            return false;
        }
        self.source_rules.push(SourceRule::keyword(pattern, name));
        true
    }

    /// Removes the rule at `index`. Returns `false` (no mutation) when the index is out of range.
    pub(crate) fn remove_source_rule(&mut self, index: usize) -> bool {
        if index >= self.source_rules.len() {
            return false;
        }
        self.source_rules.remove(index);
        true
    }

    /// Serializes the current rules into the settings store under `SOURCE_RULES_KEY` and writes
    /// that store to disk via `SettingsState::save`. The store uses an atomic temp-file rename so
    /// a crash mid-write cannot truncate other settings.
    pub(crate) fn persist_source_rules(&mut self) -> Result<(), String> {
        let rules = self
            .source_rules
            .iter()
            .map(|rule| {
                serde_json::json!({
                    "matchPattern": rule.match_pattern,
                    "replacement": rule.replacement,
                    "kind": match rule.kind {
                        SourceRuleKind::Domain => "domain",
                        SourceRuleKind::Keyword => "keyword",
                    },
                })
            })
            .collect::<Vec<_>>();
        self.settings
            .values
            .set(SOURCE_RULES_KEY, serde_json::Value::Array(rules));
        self.settings.save()
    }

    /// Rebuilds `source_rules` from the persisted JSON array. Called once after
    /// `SettingsState::load`; malformed entries are skipped rather than aborting startup, so a
    /// hand-edited settings file cannot break the app. A missing/invalid key leaves the list empty.
    pub(crate) fn load_source_rules(&mut self) {
        let Some(value) = self.settings.values.values.get(SOURCE_RULES_KEY) else {
            return;
        };
        let Some(entries) = value.as_array() else {
            return;
        };
        self.source_rules = entries
            .iter()
            .filter_map(|entry| {
                let pattern = entry.get("matchPattern")?.as_str()?;
                let replacement = entry.get("replacement")?.as_str()?;
                let kind = match entry.get("kind")?.as_str()? {
                    "domain" => SourceRuleKind::Domain,
                    "keyword" => SourceRuleKind::Keyword,
                    _ => return None,
                };
                if pattern.trim().is_empty() || replacement.trim().is_empty() {
                    return None;
                }
                Some(SourceRule {
                    match_pattern: pattern.to_owned(),
                    replacement: replacement.to_owned(),
                    kind,
                })
            })
            .collect();
    }

    /// F05: open the arbitrary rule editor. `begin` with `preserve_if_same_id = false` so the
    /// drafts always start empty for a new rule; the two fields are independent State-owned
    /// editors. `keyword` selects which CRUD method `save_source_rule_edit` calls.
    pub(crate) fn begin_source_rule_edit(&mut self, keyword: bool) {
        self.source_pattern_draft
            .begin("source-rule-pattern", "", false);
        self.source_replacement_draft
            .begin("source-rule-replacement", "", false);
        self.source_rule_keyword = keyword;
    }

    /// F05: flip the Domain/Keyword flag while editing. The typed drafts are untouched.
    pub(crate) fn toggle_source_rule_kind(&mut self) {
        self.source_rule_keyword = !self.source_rule_keyword;
    }

    /// F05: close and clear both rule-editor drafts without touching the persisted rules.
    pub(crate) fn cancel_source_rule_edit(&mut self) {
        self.source_pattern_draft.cancel();
        self.source_replacement_draft.cancel();
    }

    /// F05: append the typed rule through the existing CRUD funnel and persist it. Returns
    /// `false` without mutating when a draft is not open or either field is blank (the CRUD
    /// methods own the trim/blank guard). On success both drafts are cleared so the next "Add
    /// rule" starts fresh; on failure the drafts stay for retry. The rule list reads straight
    /// from `state.source_rules` on the next frame, so no separate refresh is needed.
    pub(crate) fn save_source_rule_edit(&mut self) -> bool {
        if self.source_pattern_draft.active_id().is_none()
            || self.source_replacement_draft.active_id().is_none()
        {
            return false;
        }
        let pattern = self.source_pattern_draft.editor.text.clone();
        let replacement = self.source_replacement_draft.editor.text.clone();
        let added = if self.source_rule_keyword {
            self.add_source_keyword_rule(&pattern, &replacement)
        } else {
            self.add_source_rule(&pattern, &replacement)
        };
        if !added {
            return false;
        }
        if let Err(error) = self.persist_source_rules() {
            self.report(Err(error));
        }
        self.cancel_source_rule_edit();
        true
    }
}

impl State {
    // ---- F25: user auto-tag rules (settings-store backed; no State field in this task) --------
    //
    // `TagRule` has no serde derives in core, so the module-level codec above is the contract.
    // There is deliberately no `Vec<TagRule>` on `State` (main.rs is not owned by this change):
    // every method reads the store, applies exactly one mutation and writes it back through
    // `SettingsState::save`'s atomic temp-file rename. A malformed stored value is skipped, never
    // guessed, so a hand-edited settings file cannot inject a broken rule.
    //
    // Honest boundary: this is rule CRUD + persistence only. Capture-time tagging still uses the
    // hard-coded demo rules in `app/write.rs`, and applying edited rules to existing history is
    // not wired here — both need files outside this change.

    /// Returns the ordered rules from the settings store. The preview mirror wins because it is
    /// the key that survives `SettingsState::load`; the release-shaped key is the fallback so a
    /// hand-written settings file in the release shape is still honoured. Missing or malformed
    /// values yield an empty list (fail-closed).
    pub(crate) fn load_auto_tag_rules(&self) -> Vec<TagRule> {
        let values = &self.settings.values.values;
        values
            .get(AUTO_TAG_RULES_MIRROR_KEY)
            .or_else(|| values.get(AUTO_TAG_RULES_KEY))
            .map(decode_auto_tag_rules)
            .unwrap_or_default()
    }

    /// Writes `rules` under both keys and flushes the settings store to disk. The release-shaped
    /// key keeps the JSON contract visible; the mirror key is what actually survives reload.
    pub(crate) fn persist_auto_tag_rules(&mut self, rules: &[TagRule]) -> Result<(), String> {
        let value = encode_auto_tag_rules(rules);
        self.settings.values.set(AUTO_TAG_RULES_KEY, value.clone());
        self.settings.values.set(AUTO_TAG_RULES_MIRROR_KEY, value);
        self.settings.save()
    }

    /// Appends one rule, trimming both fields and refusing blank input. Insertion order is the
    /// rule order the core engine consumes. Returns `false` without writing when the input is
    /// blank or the store write fails (the error is reported through `State::report`).
    pub(crate) fn add_auto_tag_rule(&mut self, pattern: &str, tag: &str, kind: MatchKind) -> bool {
        let (pattern, tag) = (pattern.trim(), tag.trim());
        if pattern.is_empty() || tag.is_empty() {
            return false;
        }
        let mut rules = self.load_auto_tag_rules();
        rules.push(TagRule::new(pattern, tag, kind));
        match self.persist_auto_tag_rules(&rules) {
            Ok(()) => true,
            Err(error) => {
                self.report(Err(error));
                false
            }
        }
    }

    /// Removes the rule at `index` in the persisted order. Returns `false` without writing for an
    /// out-of-range index or a failed store write (reported through `State::report`).
    pub(crate) fn remove_auto_tag_rule(&mut self, index: usize) -> bool {
        let mut rules = self.load_auto_tag_rules();
        if index >= rules.len() {
            return false;
        }
        rules.remove(index);
        match self.persist_auto_tag_rules(&rules) {
            Ok(()) => true,
            Err(error) => {
                self.report(Err(error));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AUTO_TAG_RULES_KEY, AUTO_TAG_RULES_MIRROR_KEY, decode_auto_tag_rules, encode_auto_tag_rules,
    };
    use crate::{SOURCE_RULES_KEY, State, test_support};
    use clipboard_core::auto_tag::{MatchKind, TagRule};
    use clipboard_core::source_map::SourceRuleKind;
    use clipboard_core::{Paths, PreviewConfig};
    use rune::TextEdit;

    /// F05: the arbitrary rule form routes through the existing CRUD + persist funnel. The domain
    /// path appends a domain rule, the keyword path a keyword rule; both clear the drafts on a
    /// successful save so the next "Add rule" starts empty, and a blank save is a no-op.
    #[test]
    fn source_rule_edit_save_routes_through_crud_and_persists() {
        let scratch = test_support::scratch("source-rule-edit-save");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(state.source_rules().is_empty());

        // Domain path (default flag).
        state.begin_source_rule_edit(false);
        assert!(!state.source_rule_keyword);
        state.source_pattern_draft.editor = TextEdit::new(" docs.example.com ");
        state.source_replacement_draft.editor = TextEdit::new(" Docs ");
        assert!(state.save_source_rule_edit(), "domain save succeeds");
        assert_eq!(state.source_rules().len(), 1);
        assert_eq!(state.source_rules()[0].match_pattern, "docs.example.com");
        assert_eq!(state.source_rules()[0].replacement, "Docs");
        assert_eq!(state.source_rules()[0].kind, SourceRuleKind::Domain);
        assert!(state.source_pattern_draft.active_id().is_none());
        assert!(state.source_replacement_draft.active_id().is_none());

        // Persistence really reached disk: a fresh state over the same root reloads the rule.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_source_rules();
        assert_eq!(reloaded.source_rules().len(), 1);
        assert_eq!(reloaded.source_rules()[0].replacement, "Docs");
        assert!(
            reloaded
                .settings
                .values
                .values
                .contains_key(SOURCE_RULES_KEY)
        );

        // Keyword path via the toggle.
        state.begin_source_rule_edit(false);
        state.toggle_source_rule_kind();
        assert!(state.source_rule_keyword);
        state.source_pattern_draft.editor = TextEdit::new("pull request");
        state.source_replacement_draft.editor = TextEdit::new("GH PRs");
        assert!(state.save_source_rule_edit(), "keyword save succeeds");
        assert_eq!(state.source_rules().len(), 2);
        assert_eq!(state.source_rules()[1].kind, SourceRuleKind::Keyword);
        assert_eq!(state.source_rules()[1].replacement, "GH PRs");

        // Blank input is refused and leaves the drafts open for retry.
        state.begin_source_rule_edit(false);
        assert!(!state.save_source_rule_edit(), "blank drafts are refused");
        assert_eq!(state.source_rules().len(), 2, "no rule appended");
        assert!(
            state.source_pattern_draft.active_id().is_some(),
            "draft stays open after a refused save"
        );
    }

    /// F05: cancel clears both drafts without touching the rules; the two drafts are independent
    /// State-owned editors and never share text with detail/title/settings drafts.
    #[test]
    fn source_rule_edit_cancel_and_drafts_are_independent() {
        let mut state = State::placeholder_init();
        state.begin_source_rule_edit(false);
        state.source_pattern_draft.editor = TextEdit::new("pattern typed");
        state.source_replacement_draft.editor = TextEdit::new("replacement typed");
        state.detail_draft.begin("row", "body", false);
        state.title_draft.begin("row", "title", false);

        state.cancel_source_rule_edit();
        assert!(state.source_pattern_draft.active_id().is_none());
        assert_eq!(state.source_pattern_draft.editor.text, "");
        assert!(state.source_replacement_draft.active_id().is_none());
        assert_eq!(state.source_replacement_draft.editor.text, "");
        assert!(state.source_rules().is_empty(), "cancel never adds a rule");
        // Other drafts keep their own text and ids.
        assert_eq!(state.detail_draft.editor.text, "body");
        assert_eq!(state.title_draft.editor.text, "title");

        // Typing one field does not bleed into the other.
        state.begin_source_rule_edit(true);
        state.source_pattern_draft.editor = TextEdit::new("only pattern");
        assert!(state.source_rule_keyword);
        assert_eq!(state.source_pattern_draft.editor.text, "only pattern");
        assert_eq!(state.source_replacement_draft.editor.text, "");
        state.source_replacement_draft.editor = TextEdit::new("only replacement");
        assert_eq!(state.source_pattern_draft.editor.text, "only pattern");
        assert_eq!(
            state.source_replacement_draft.editor.text,
            "only replacement"
        );

        // A save with drafts closed is a no-op (defensive: the UI hides the form when closed).
        state.cancel_source_rule_edit();
        assert!(!state.save_source_rule_edit());
        assert!(state.source_rules().is_empty());
    }

    /// F05: CRUD keeps insertion order, rejects blank input and out-of-range removal, and the
    /// resolver sees the very same ordered slice the view renders.
    #[test]
    fn source_rule_crud_respects_order_and_rejects_blank_input() {
        let mut state = State::placeholder_init();
        assert!(state.source_rules().is_empty());

        assert!(state.add_source_rule(" example.com ", " Example "));
        assert!(state.add_source_keyword_rule("pull request", "GH PRs"));
        assert!(!state.add_source_rule("  ", "blank pattern"));
        assert!(!state.add_source_rule("valid.com", "  "));
        assert_eq!(state.source_rules().len(), 2, "blank rules never persisted");
        assert_eq!(state.source_rules()[0].match_pattern, "example.com");
        assert_eq!(state.source_rules()[0].replacement, "Example");
        assert_eq!(state.source_rules()[0].kind, SourceRuleKind::Domain);
        assert_eq!(state.source_rules()[1].kind, SourceRuleKind::Keyword);

        // First hit wins over the later rule, matching the released resolver.
        assert_eq!(
            clipboard_core::source_map::resolve_source("docs.example.com", state.source_rules()),
            "Example"
        );

        assert!(
            !state.remove_source_rule(9),
            "out-of-range index is a no-op"
        );
        assert_eq!(state.source_rules().len(), 2);
        assert!(state.remove_source_rule(0));
        assert_eq!(state.source_rules().len(), 1);
        assert_eq!(state.source_rules()[0].replacement, "GH PRs");
        assert!(state.remove_source_rule(0));
        assert!(state.source_rules().is_empty());
    }

    /// F05: rules survive a persist/reload round-trip through the settings store, including the
    /// `kind` discriminator and insertion order. Uses a scratch data root so no real profile is
    /// touched; the key is deliberately separate from the read-only `capture.sourceMapping` field.
    #[test]
    fn source_rules_persist_and_reload_in_order() {
        let scratch = test_support::scratch("source-rules");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        assert!(state.add_source_rule("example.com", "Example"));
        assert!(state.add_source_keyword_rule("pull request", "GH PRs"));
        state.persist_source_rules().expect("persist rules");

        // A fresh state over the same data root loads the same rules from disk.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        reloaded.load_source_rules();
        assert_eq!(reloaded.source_rules().len(), 2);
        assert_eq!(reloaded.source_rules()[0].match_pattern, "example.com");
        assert_eq!(reloaded.source_rules()[0].kind, SourceRuleKind::Domain);
        assert_eq!(reloaded.source_rules()[1].match_pattern, "pull request");
        assert_eq!(reloaded.source_rules()[1].kind, SourceRuleKind::Keyword);
        // Keyword rules are case-sensitive (released app uses JS `includes`).
        assert_eq!(
            clipboard_core::source_map::resolve_source(
                "Fix a PULL REQUEST",
                reloaded.source_rules()
            ),
            "Fix a PULL REQUEST"
        );
        assert_eq!(
            clipboard_core::source_map::resolve_source(
                "Fix a pull request",
                reloaded.source_rules()
            ),
            "GH PRs"
        );
    }

    /// F05: a malformed or hand-edited persisted value never breaks startup; bad entries are
    /// skipped and valid ones are kept in order.
    #[test]
    fn malformed_persisted_source_rules_are_skipped() {
        let mut state = State::placeholder_init();
        state.settings.values.set(
            SOURCE_RULES_KEY,
            serde_json::json!([
                { "matchPattern": "example.com", "replacement": "Example", "kind": "domain" },
                { "matchPattern": "broken", "replacement": "Missing kind" },
                { "matchPattern": "x", "replacement": "y", "kind": "unknown-kind" },
                { "matchPattern": "  ", "replacement": "Blank", "kind": "domain" },
                "not-an-object"
            ]),
        );
        state.load_source_rules();
        assert_eq!(state.source_rules().len(), 1);
        assert_eq!(state.source_rules()[0].replacement, "Example");
    }

    /// F25: the hand-written codec round-trips both match kinds in insertion order and emits the
    /// release-shaped object keys (`pattern`, `tag`, lowercase `kind`).
    #[test]
    fn auto_tag_rule_codec_round_trips_both_kinds() {
        let rules = vec![
            TagRule::new("TODO", "task", MatchKind::Contains),
            TagRule::new("https://", "link", MatchKind::Contains),
            TagRule::new("NOTE", "note", MatchKind::Prefix),
        ];
        let value = encode_auto_tag_rules(&rules);
        let entries = value.as_array().expect("array");
        assert_eq!(entries.len(), 3);
        assert_eq!(
            entries[0],
            serde_json::json!({"pattern": "TODO", "tag": "task", "kind": "contains"})
        );
        assert_eq!(entries[2]["kind"], serde_json::json!("prefix"));
        assert_eq!(decode_auto_tag_rules(&value), rules);
    }

    /// F25: a malformed persisted value never becomes a rule. Non-arrays, non-objects, missing or
    /// blank fields, wrong types and unknown kinds are skipped; valid entries keep their order.
    #[test]
    fn malformed_auto_tag_rules_are_skipped() {
        assert!(decode_auto_tag_rules(&serde_json::json!({"pattern": "x"})).is_empty());
        assert!(decode_auto_tag_rules(&serde_json::Value::Null).is_empty());
        let mixed = serde_json::json!([
            {"pattern": "TODO", "tag": "task", "kind": "contains"},
            {"pattern": "no tag", "kind": "contains"},
            {"pattern": "x", "tag": "y", "kind": "regex"},
            {"pattern": "  ", "tag": "blank", "kind": "prefix"},
            {"pattern": "num", "tag": 7, "kind": "contains"},
            "not-an-object"
        ]);
        assert_eq!(
            decode_auto_tag_rules(&mixed),
            vec![TagRule::new("TODO", "task", MatchKind::Contains)]
        );
    }

    /// F25: CRUD keeps insertion order, refuses blank input and out-of-range removal, and a
    /// persist/reload round trip survives the real `SettingsState::load`. The inventory-shaped
    /// `tags.autoTagRules` key is validated away on load (it is a read-only `custom` field) while
    /// the preview mirror keeps the rules — direct evidence for writing both keys.
    #[test]
    fn auto_tag_rule_crud_order_and_persistence_survive_reload() {
        let scratch = test_support::scratch("auto-tag-rules");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        assert!(state.add_auto_tag_rule(" TODO ", " task ", MatchKind::Contains));
        assert!(state.add_auto_tag_rule("https://", "link", MatchKind::Contains));
        assert!(state.add_auto_tag_rule("NOTE", "note", MatchKind::Prefix));
        assert!(!state.add_auto_tag_rule("  ", "blank", MatchKind::Contains));
        assert!(!state.add_auto_tag_rule("pattern", "  ", MatchKind::Prefix));

        let rules = state.load_auto_tag_rules();
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0], TagRule::new("TODO", "task", MatchKind::Contains));
        assert_eq!(
            rules[1],
            TagRule::new("https://", "link", MatchKind::Contains)
        );
        assert_eq!(rules[2], TagRule::new("NOTE", "note", MatchKind::Prefix));

        assert!(!state.remove_auto_tag_rule(9), "out-of-range is a no-op");
        assert_eq!(state.load_auto_tag_rules().len(), 3);
        assert!(state.remove_auto_tag_rule(1));
        let rules = state.load_auto_tag_rules();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[1], TagRule::new("NOTE", "note", MatchKind::Prefix));

        // Reload through the real settings path: `validate_store` drops the `custom` inventory
        // field but keeps the unknown mirror key, so the rules survive.
        let mut reloaded = State::new(
            PreviewConfig::default(),
            String::new(),
            paths.data_root().to_path_buf(),
            &paths,
        );
        reloaded.settings.load();
        assert_eq!(reloaded.load_auto_tag_rules(), rules);
        assert!(
            reloaded
                .settings
                .values
                .values
                .contains_key(AUTO_TAG_RULES_MIRROR_KEY),
            "preview mirror survives validate_store"
        );
        assert!(
            !reloaded
                .settings
                .values
                .values
                .contains_key(AUTO_TAG_RULES_KEY),
            "read-only inventory key is dropped on load (evidence for the mirror)"
        );
    }
}
