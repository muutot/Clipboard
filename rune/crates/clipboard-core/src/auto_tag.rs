//! Pure auto-tag rule engine for the Rune preview build (matrix F25).
//!
//! The released build resolves tags from an ordered list of user rules:
//! `src-tauri/src/tags/mod.rs:22-41` compiles each rule's `pattern` with
//! `regex_lite::Regex::new`, and `:44-62` tags an item when the pattern matches
//! the captured text (with conjunctive source-app / kind conditions; the core engine now models
//! those conditions explicitly through [`TagRule::with_conditions`] and [`apply_rules_for`]). Matching is case-sensitive in the release and
//! uses a regex, tags are emitted in rule order without duplicates, and
//! invalid patterns are skipped at compile time (`tags/mod.rs:32-38`).
//! Persisted rules are bounded, trimmed, blank/duplicate-dropped
//! (`src-tauri/src/config/store.rs:329-359`) in first-occurrence-wins order.
//!
//! This module reproduces only that rule model as pure functions: no capture,
//! no config I/O, no shared state. It exposes three match modes: `Regex`
//! reproduces the release exactly — `regex_lite::RegexBuilder` with
//! `case_insensitive(false)` and fail-closed handling of invalid patterns —
//! while `Contains` and `Prefix` stay the original case-insensitive literal
//! modes with zero semantic change for existing callers.

/// How a rule's `pattern` is matched against the input text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    /// The (case-folded) pattern appears anywhere in the text.
    Contains,
    /// The (case-folded) text starts with the pattern.
    Prefix,
    /// The pattern is a `regex_lite` regex, matched case-sensitively exactly
    /// like the released build (`src-tauri/src/tags/mod.rs:22-41`). An invalid
    /// pattern is skipped (fail-closed): it never matches.
    Regex,
}

/// One auto-tag rule: when `pattern` matches per `kind`, `tag` is emitted.
///
/// `source_app` and `content_kind` are optional conjunctive conditions owned by
/// [`apply_rules_for`]. `None` is a wildcard (the released build's empty `source_app`
/// and `kind: None`); the 3-argument [`TagRule::new`] always sets both to `None`, so every
/// existing construction site and its behaviour are unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagRule {
    pub pattern: String,
    pub tag: String,
    pub kind: MatchKind,
    /// Case-insensitive substring of the capture's source app. `None` = wildcard.
    pub source_app: Option<String>,
    /// Storage-kind string (`text`/`link`/`image`/`file`) compared to the row's kind.
    /// Named `content_kind` to avoid confusion with the `MatchKind` field. `None` = wildcard.
    pub content_kind: Option<String>,
}

impl TagRule {
    /// Backward-compatible constructor: a rule with no source/type conditions (both wildcard).
    /// All pre-existing callers and tests use this signature unchanged.
    pub fn new(pattern: impl Into<String>, tag: impl Into<String>, kind: MatchKind) -> Self {
        Self::with_conditions(pattern, tag, kind, None, None)
    }

    /// Constructs a rule with conjunctive source-app / content-kind conditions. `None` for either
    /// condition means wildcard, matching the released build's `AutoTagRule` defaults.
    pub fn with_conditions(
        pattern: impl Into<String>,
        tag: impl Into<String>,
        kind: MatchKind,
        source_app: Option<String>,
        content_kind: Option<String>,
    ) -> Self {
        Self {
            pattern: pattern.into(),
            tag: tag.into(),
            kind,
            source_app,
            content_kind,
        }
    }
}

/// Return the tags whose rules match `text`, in rule order and without
/// duplicates.
///
/// `Contains` and `Prefix` are case-insensitive literal modes: both the text
/// and the pattern are folded to lowercase, so `Contains` matches when the
/// folded pattern is contained in the folded text and `Prefix` matches when
/// the folded text starts with the folded pattern. An empty pattern therefore
/// matches every text under both modes.
///
/// `Regex` compiles the pattern with `regex_lite::RegexBuilder::new(pattern)`
/// and `case_insensitive(false)` (the release's case-sensitive regex semantics)
/// and tests it against the original, unfolded text. An invalid regex is
/// skipped (fail-closed): it never matches and never emits a tag.
///
/// Duplicate tags keep the first matching rule's position, mirroring the
/// release's `!tags.iter().any(...)` guard
/// (`src-tauri/src/tags/mod.rs:56`); when two rules share the same `tag`, the
/// tag is emitted at most once even if both match. Zero I/O: no logging, no
/// capture, no state.
pub fn apply_rules(text: &str, rules: &[TagRule]) -> Vec<String> {
    // No context is supplied, so both optional conditions are wildcards: a rule carrying a
    // source/type condition still matches on `text` alone. This is the legacy contract — zero
    // fallback and zero regression for every pre-existing caller.
    apply_rules_with(text, rules, |_| true)
}

/// Shared matcher. `condition_ok` decides whether a rule's optional conditions are satisfied;
/// the text match, rule order, de-duplication and invalid-regex handling are identical for both
/// public entry points.
fn apply_rules_with(
    text: &str,
    rules: &[TagRule],
    condition_ok: impl Fn(&TagRule) -> bool,
) -> Vec<String> {
    let lowered = text.to_lowercase();
    let mut tags: Vec<String> = Vec::new();
    for rule in rules {
        let matched = match rule.kind {
            MatchKind::Contains => lowered.contains(&rule.pattern.to_lowercase()),
            MatchKind::Prefix => lowered.starts_with(&rule.pattern.to_lowercase()),
            MatchKind::Regex => match regex_lite::RegexBuilder::new(&rule.pattern)
                .case_insensitive(false)
                .build()
            {
                Ok(regex) => regex.is_match(text),
                Err(_) => false, // fail-closed: an invalid regex never matches
            },
        };
        if matched && condition_ok(rule) && !tags.iter().any(|tag| tag == &rule.tag) {
            tags.push(rule.tag.clone());
        }
    }
    tags
}

/// Context-aware variant of [`apply_rules`] implementing the released build's conjunctive
/// source-app / content-kind conditions (`src-tauri/src/tags/mod.rs:44-62`).
///
/// For each rule, every condition present on the rule must hold:
///
/// - `source_app`: compared to `source_app` exactly and case-insensitively (`None` context never
///   satisfies a rule that requires a source).
/// - `content_kind`: compared to `content_kind` as a string (storage kinds are lowercase
///   `text`/`link`/`image`/`file`; an unknown kind never satisfies a rule).
/// - A `None` condition on the rule is a wildcard: it matches any context, including `None`.
///
/// The text match, rule order, first-occurrence de-duplication and fail-closed invalid-regex
/// handling are unchanged from [`apply_rules`]. Zero I/O: no logging, no state.
pub fn apply_rules_for(
    text: &str,
    source_app: Option<&str>,
    content_kind: Option<&str>,
    rules: &[TagRule],
) -> Vec<String> {
    apply_rules_with(text, rules, |rule| {
        rule.source_app.as_ref().is_none_or(|expected| {
            source_app.is_some_and(|actual| actual.eq_ignore_ascii_case(expected))
        }) && rule
            .content_kind
            .as_ref()
            .is_none_or(|expected| content_kind.is_some_and(|actual| actual == expected))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(values: &[(&str, &str, MatchKind)]) -> Vec<TagRule> {
        values
            .iter()
            .map(|(pattern, tag, kind)| TagRule::new(*pattern, *tag, *kind))
            .collect()
    }

    #[test]
    fn matching_returns_rule_order_without_duplicates() {
        let rules = rules(&[
            ("TODO|FIXME", "todo", MatchKind::Contains),
            ("FIXME", "urgent", MatchKind::Contains),
            ("TODO", "todo", MatchKind::Contains),
        ]);
        // "TODO|FIXME" is a literal here (no regex dependency): only FIXME
        // is contained, so the second rule emits "urgent" first; the third
        // rule's "todo" is deduplicated to that later position.
        assert_eq!(
            apply_rules("FIXME: finish this TODO", &rules),
            vec!["urgent".to_owned(), "todo".to_owned()]
        );
        assert!(apply_rules("nothing relevant", &rules).is_empty());
    }

    #[test]
    fn matching_is_case_insensitive() {
        let rules = rules(&[
            ("todo", "todo", MatchKind::Contains),
            ("HELLO", "greeting", MatchKind::Prefix),
        ]);
        assert_eq!(
            apply_rules("Remember the TODO list", &rules),
            vec!["todo".to_owned()]
        );
        assert_eq!(
            apply_rules("hello, world", &rules),
            vec!["greeting".to_owned()]
        );
        assert_eq!(
            apply_rules("HELLO there and TODO", &rules),
            vec!["todo".to_owned(), "greeting".to_owned()]
        );
    }

    #[test]
    fn contains_and_prefix_have_distinct_semantics() {
        let contains = rules(&[("note", "c", MatchKind::Contains)]);
        let prefix = rules(&[("note", "p", MatchKind::Prefix)]);
        assert_eq!(apply_rules("a NOTE to self", &contains), vec!["c"]);
        assert!(apply_rules("a NOTE to self", &prefix).is_empty());
        assert_eq!(apply_rules("NOTE to self", &prefix), vec!["p"]);
    }

    #[test]
    fn empty_rule_set_tags_nothing() {
        assert!(apply_rules("anything", &[]).is_empty());
    }

    #[test]
    fn duplicate_tags_keep_first_rule_position() {
        let rules = rules(&[
            ("alpha", "both", MatchKind::Contains),
            ("beta", "other", MatchKind::Contains),
            ("alpha", "both", MatchKind::Contains),
        ]);
        assert_eq!(
            apply_rules("alpha beta", &rules),
            vec!["both".to_owned(), "other".to_owned()]
        );
    }

    /// A rule whose own tag is repeated emits that tag only once. Callers such as the preview
    /// capture wiring rely on this instead of de-duplicating the returned slice themselves.
    #[test]
    fn repeated_rule_tag_is_emitted_once() {
        let rules = rules(&[
            ("TODO", "task", MatchKind::Contains),
            ("fixme", "task", MatchKind::Contains),
            ("TODO", "link", MatchKind::Contains),
        ]);
        // TODO fires rules 1 and 3 (task + link), fixme fires rule 2 (task, already present).
        assert_eq!(
            apply_rules("TODO: fixme", &rules),
            vec!["task".to_owned(), "link".to_owned()]
        );
    }

    /// Distinct matching rules emit each tag once, in rule order.
    #[test]
    fn multiple_matching_rules_emit_distinct_tags_in_order() {
        let rules = rules(&[
            ("TODO", "task", MatchKind::Contains),
            ("https://", "link", MatchKind::Contains),
        ]);
        assert_eq!(
            apply_rules("TODO: read https://example.com", &rules),
            vec!["task".to_owned(), "link".to_owned()]
        );
        assert!(apply_rules("nothing special", &rules).is_empty());
    }

    #[test]
    fn empty_pattern_matches_every_text_under_contains_and_prefix() {
        let contains = rules(&[("", "any", MatchKind::Contains)]);
        let prefix = rules(&[("", "start", MatchKind::Prefix)]);
        assert_eq!(apply_rules("text", &contains), vec!["any"]);
        assert_eq!(apply_rules("", &prefix), vec!["start"]);
        assert_eq!(apply_rules("text", &prefix), vec!["start"]);
    }

    #[test]
    fn regex_rules_use_full_regex_semantics() {
        let regex_rules = rules(&[
            (r"TODO|FIXME", "alt", MatchKind::Regex),
            (r"\d{3}-\d{2}-\d{4}", "ssn", MatchKind::Regex),
        ]);
        assert_eq!(apply_rules("FIXME: finish this", &regex_rules), vec!["alt"]);
        assert_eq!(apply_rules("TODO: finish this", &regex_rules), vec!["alt"]);
        assert_eq!(apply_rules("SSN 123-45-6789", &regex_rules), vec!["ssn"]);
        assert!(apply_rules("nothing relevant", &regex_rules).is_empty());
        // A literal Contains rule keeps treating the same text as a plain string:
        // proof the regex mode really is a regex and not a substring match.
        let literal = rules(&[(r"TODO|FIXME", "literal", MatchKind::Contains)]);
        assert!(apply_rules("FIXME", &literal).is_empty());
    }

    #[test]
    fn invalid_regex_is_skipped_fail_closed() {
        let regex_rules = rules(&[
            (r"([", "broken", MatchKind::Regex),
            (r"valid", "ok", MatchKind::Regex),
        ]);
        // The broken pattern never panics and never emits a tag; the valid one
        // after it still fires, so rule order and other rules are unaffected.
        assert_eq!(apply_rules("this is valid text", &regex_rules), vec!["ok"]);
        assert!(apply_rules("[", &regex_rules).is_empty());
        // An all-invalid rule set tags nothing.
        let all_bad = rules(&[
            (r"[", "one", MatchKind::Regex),
            (r"(", "two", MatchKind::Regex),
        ]);
        assert!(apply_rules("anything", &all_bad).is_empty());
    }

    #[test]
    fn regex_matching_is_case_sensitive() {
        let regex = rules(&[("TODO", "regex", MatchKind::Regex)]);
        let literal = rules(&[("TODO", "literal", MatchKind::Contains)]);
        assert_eq!(apply_rules("TODO", &regex), vec!["regex"]);
        assert!(apply_rules("todo", &regex).is_empty());
        // The literal modes stay case-insensitive: zero regression.
        assert_eq!(apply_rules("todo", &literal), vec!["literal"]);
        // An inline (?i) flag opts back into case-insensitivity, exactly as in
        // the released build.
        let inline = rules(&[("(?i)TODO", "inline", MatchKind::Regex)]);
        assert_eq!(apply_rules("todo", &inline), vec!["inline"]);
    }

    #[test]
    fn regex_and_literal_rules_coexist_in_rule_order() {
        let rules = rules(&[
            ("TODO", "regex-task", MatchKind::Regex),
            ("https://", "link", MatchKind::Contains),
            ("note", "prefix", MatchKind::Prefix),
            ("todo", "duplicate", MatchKind::Regex),
        ]);
        // "TODO" hits the case-sensitive regex rule; "https://" and "NOTE" hit
        // the literal Contains/Prefix rules. The lowercase "todo" regex never
        // fires on these uppercase inputs, so no "duplicate" tag appears.
        assert_eq!(
            apply_rules("TODO: read https://example.com", &rules),
            vec!["regex-task", "link"]
        );
        assert_eq!(
            apply_rules("NOTE: TODO", &rules),
            vec!["regex-task", "prefix"]
        );
        assert!(apply_rules("nothing relevant", &rules).is_empty());
    }

    fn conditional_rules() -> Vec<TagRule> {
        vec![
            TagRule::with_conditions(
                "TODO",
                "notepad-task",
                MatchKind::Contains,
                Some("notepad".into()),
                None,
            ),
            TagRule::with_conditions(
                "TODO",
                "text-task",
                MatchKind::Contains,
                None,
                Some("text".into()),
            ),
            TagRule::with_conditions(
                "TODO",
                "notepad-text-task",
                MatchKind::Contains,
                Some("notepad".into()),
                Some("text".into()),
            ),
        ]
    }

    #[test]
    fn source_condition_hits_and_misses_case_insensitively() {
        let rules = conditional_rules();
        // Case-insensitive exact match on source_app fires the source rule only.
        assert_eq!(
            apply_rules_for("TODO item", Some("NOTEPAD"), None, &rules),
            vec!["notepad-task".to_owned()]
        );
        // A different source misses the source rule; no kind context so the kind rules miss too.
        assert!(apply_rules_for("TODO item", Some("browser"), None, &rules).is_empty());
        // No source context never satisfies a rule that requires one.
        assert!(apply_rules_for("TODO item", None, None, &rules).is_empty());
    }

    #[test]
    fn content_kind_condition_hits_and_misses() {
        let rules = conditional_rules();
        assert_eq!(
            apply_rules_for("TODO item", None, Some("text"), &rules),
            vec!["text-task".to_owned()]
        );
        assert!(apply_rules_for("TODO item", None, Some("image"), &rules).is_empty());
        assert!(apply_rules_for("TODO item", None, None, &rules).is_empty());
    }

    #[test]
    fn two_conditions_combine_with_and() {
        let rules = conditional_rules();
        // Both conditions hold: the AND rule fires alongside the two single-condition rules.
        assert_eq!(
            apply_rules_for("TODO item", Some("notepad"), Some("text"), &rules),
            vec![
                "notepad-task".to_owned(),
                "text-task".to_owned(),
                "notepad-text-task".to_owned(),
            ]
        );
        // Only one of the two holds: the AND rule is suppressed.
        assert_eq!(
            apply_rules_for("TODO item", Some("notepad"), Some("image"), &rules),
            vec!["notepad-task".to_owned()]
        );
        assert_eq!(
            apply_rules_for("TODO item", Some("browser"), Some("text"), &rules),
            vec!["text-task".to_owned()]
        );
    }

    #[test]
    fn none_conditions_are_wildcards_in_both_entry_points() {
        let rules = vec![TagRule::new("TODO", "wildcard", MatchKind::Contains)];
        // No conditions: matches regardless of context, including both contexts absent.
        assert_eq!(
            apply_rules_for("TODO item", Some("notepad"), Some("text"), &rules),
            vec!["wildcard"]
        );
        assert_eq!(
            apply_rules_for("TODO item", None, None, &rules),
            vec!["wildcard"]
        );
    }

    #[test]
    fn legacy_apply_rules_ignores_conditions_with_zero_fallback() {
        let rules = conditional_rules();
        // Without context, `apply_rules` keeps its original behaviour: text match alone decides,
        // so all three rules fire even though they carry conditions. This proves no regression
        // for pre-existing callers that pass no context.
        assert_eq!(
            apply_rules("TODO item", &rules),
            vec![
                "notepad-task".to_owned(),
                "text-task".to_owned(),
                "notepad-text-task".to_owned(),
            ]
        );
        assert_eq!(
            apply_rules("nothing relevant", &rules),
            Vec::<String>::new()
        );
    }

    #[test]
    fn unknown_content_kind_never_satisfies_a_kind_condition() {
        let rules = vec![TagRule::with_conditions(
            "TODO",
            "text-only",
            MatchKind::Contains,
            None,
            Some("text".into()),
        )];
        // An arbitrary/unknown kind string must not match a known rule's kind condition.
        assert!(apply_rules_for("TODO item", None, Some("video"), &rules).is_empty());
        assert!(apply_rules_for("TODO item", None, Some(""), &rules).is_empty());
        // The exact lowercase storage kind still matches.
        assert_eq!(
            apply_rules_for("TODO item", None, Some("text"), &rules),
            vec!["text-only"]
        );
    }

    #[test]
    fn conditioned_rules_keep_order_dedup_and_fail_closed_regex() {
        let rules = vec![
            TagRule::with_conditions(
                r"TODO|FIXME",
                "urgent",
                MatchKind::Regex,
                Some("notepad".into()),
                None,
            ),
            TagRule::with_conditions(
                r"([",
                "broken",
                MatchKind::Regex,
                Some("notepad".into()),
                None,
            ),
            TagRule::with_conditions(
                "TODO",
                "urgent",
                MatchKind::Contains,
                Some("notepad".into()),
                None,
            ),
        ];
        assert_eq!(
            apply_rules_for("TODO item", Some("notepad"), None, &rules),
            vec!["urgent".to_owned()],
            "first match wins; invalid regex and duplicate tag are skipped"
        );
        assert!(apply_rules_for("TODO item", Some("browser"), None, &rules).is_empty());
    }
}
