//! Pure auto-tag rule engine for the Rune preview build (matrix F25).
//!
//! The released build resolves tags from an ordered list of user rules:
//! `src-tauri/src/tags/mod.rs:22-41` compiles each rule's `pattern` with
//! `regex_lite::Regex::new`, and `:44-62` tags an item when the pattern matches
//! the captured text (with conjunctive source-app / kind conditions that are
//! owned by the caller here). Matching is case-sensitive in the release and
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagRule {
    pub pattern: String,
    pub tag: String,
    pub kind: MatchKind,
}

impl TagRule {
    pub fn new(pattern: impl Into<String>, tag: impl Into<String>, kind: MatchKind) -> Self {
        Self {
            pattern: pattern.into(),
            tag: tag.into(),
            kind,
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
        if matched && !tags.iter().any(|tag| tag == &rule.tag) {
            tags.push(rule.tag.clone());
        }
    }
    tags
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
}
