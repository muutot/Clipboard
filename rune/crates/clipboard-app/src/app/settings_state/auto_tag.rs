//! Auto-tag rule drafts and conditioned rule creation: the `State` methods that back the
//! auto-tag settings card.
//!
//! Mechanically extracted from `super::settings_state` (zero behaviour change). All five
//! methods are inherent `State` methods, so no parent re-export is needed: existing call
//! sites (`secondary/info`, `secondary/info/auto_tag`, `app/source`, tests) stay untouched.

use clipboard_core::auto_tag::MatchKind;

impl crate::State {
    /// F25 UI: normalized condition values from the two auto-tag drafts. Blank input means a
    /// wildcard (`None`), so an empty source/kind never creates a condition that can only match
    /// missing context. Source app is trimmed (matching the add path's `trim`); the content kind
    /// is lowercased because storage kinds are lowercase (`text`/`link`/`image`/`file`) and the
    /// codec compares them exactly (`auto_tag.rs::apply_rules_for`). Kept pure for a focused UT.
    pub(crate) fn normalize_auto_tag_condition(
        source: &str,
        kind: &str,
    ) -> (Option<String>, Option<String>) {
        let source = source.trim();
        let source = if source.is_empty() {
            None
        } else {
            Some(source.to_owned())
        };
        let kind = kind.trim();
        let kind = if kind.is_empty() {
            None
        } else {
            Some(kind.to_lowercase())
        };
        (source, kind)
    }

    /// F25 UI: seeds the condition drafts from the currently typed values, preserving in-progress
    /// typing on re-entry (`preserve_if_same_id = true`). Kept separate from `begin_text_edit` so
    /// this form never reuses the settings card's shared `text_draft`.
    pub(crate) fn set_auto_tag_condition_draft(&mut self, source: &str, kind: &str) {
        self.auto_tag_source_draft
            .begin("auto-tag-source", source, true);
        self.auto_tag_kind_draft.begin("auto-tag-kind", kind, true);
    }

    /// F25 UI: clears all four form drafts after a successful Add, so the next rule starts blank.
    /// The pattern/tag editors revert to empty; the source/kind drafts are cancelled so their
    /// active ids drop and the cycle button relabels to "any".
    pub(crate) fn clear_auto_tag_rule_drafts(&mut self) {
        for draft in [
            &mut self.auto_tag_pattern_draft,
            &mut self.auto_tag_tag_draft,
            &mut self.auto_tag_source_draft,
            &mut self.auto_tag_kind_draft,
        ] {
            draft.cancel();
        }
    }

    /// F25 UI: adds one rule built entirely from the four form drafts. Pattern/tag come from
    /// their dedicated drafts; the conditions are normalized through
    /// [`Self::normalize_auto_tag_condition`] so blank means wildcard. The match kind is `Regex`
    /// only when the user prefixes the pattern with `regex:`; otherwise `Contains` — the card
    /// states this explicitly, so there is no hidden mode switch. Returns whether a rule was
    /// written; on success the drafts are cleared.
    pub(crate) fn add_auto_tag_rule_from_drafts(&mut self) -> bool {
        let mut pattern = self.auto_tag_pattern_draft.editor.text.trim().to_owned();
        let tag = self.auto_tag_tag_draft.editor.text.trim().to_owned();
        let source = self.auto_tag_source_draft.editor.text.trim().to_owned();
        let kind = self.auto_tag_kind_draft.editor.text.trim().to_owned();
        let (source_app, content_kind) = Self::normalize_auto_tag_condition(&source, &kind);
        let match_kind = if let Some(rest) = pattern.strip_prefix("regex:") {
            pattern = rest.trim().to_owned();
            MatchKind::Regex
        } else {
            MatchKind::Contains
        };
        if self.add_auto_tag_rule_with_conditions(
            &pattern,
            &tag,
            match_kind,
            source_app,
            content_kind,
        ) {
            self.clear_auto_tag_rule_drafts();
            true
        } else {
            false
        }
    }

    /// F25 UI: appends one conditioned rule through the same store/persist/report path as
    /// `add_auto_tag_rule` (`source.rs:288-302`), but builds it with `TagRule::with_conditions`.
    /// Blank pattern/tag is refused without writing; both conditions are normalized through
    /// [`Self::normalize_auto_tag_condition`] so a blank draft stays a wildcard. Unlike the
    /// preset helper, this reports the outcome through `last_action` as well, so the card has a
    /// visible success/failure line (the preset buttons keep their existing zero-feedback path).
    pub(crate) fn add_auto_tag_rule_with_conditions(
        &mut self,
        pattern: &str,
        tag: &str,
        kind: MatchKind,
        source_app: Option<String>,
        content_kind: Option<String>,
    ) -> bool {
        let (pattern, tag) = (pattern.trim(), tag.trim());
        if pattern.is_empty() || tag.is_empty() {
            self.last_action = Some("auto-tag rule needs a pattern and tag".to_owned());
            return false;
        }
        let mut rules = self.load_auto_tag_rules();
        rules.push(clipboard_core::auto_tag::TagRule::with_conditions(
            pattern,
            tag,
            kind,
            source_app,
            content_kind,
        ));
        match self.persist_auto_tag_rules(&rules) {
            Ok(()) => {
                self.last_action = Some("auto-tag rule added".to_owned());
                true
            }
            Err(error) => {
                self.report(Err(error.clone()));
                self.last_action = Some(format!("auto-tag rule save failed: {error}"));
                false
            }
        }
    }
}
