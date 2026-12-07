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
//! no config I/O, no shared state. One deliberate, task-mandated difference:
//! matching here is **case-insensitive** (the release compares regex hits
//! case-sensitively). The released regex match is approximated by two literal
//! modes, `Contains` and `Prefix`, because this crate has no regex dependency;
//! full regex semantics stay with the caller / release build.

/// How a rule's `pattern` is matched against the input text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    /// The (case-folded) pattern appears anywhere in the text.
    Contains,
    /// The (case-folded) text starts with the pattern.
    Prefix,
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
/// Matching folds both the text and the pattern to lowercase, so it is
/// case-insensitive. `Contains` matches when the (case-folded) pattern is
/// contained in the text; `Prefix` matches when the text starts with the
/// pattern. An empty pattern therefore matches every text under both modes
/// (every string contains, and starts with, the empty string). Duplicate tags
/// keep the first matching rule's position, mirroring the release's
/// `!tags.iter().any(...)` guard
/// (`src-tauri/src/tags/mod.rs:56`); when two rules share the same `tag`, the
/// tag is emitted at most once even if both match. Zero I/O: no logging, no
/// capture, no state; a skipped/invalid rule belongs to the caller in this pure
/// model.
pub fn apply_rules(text: &str, rules: &[TagRule]) -> Vec<String> {
    let lowered = text.to_lowercase();
    let mut tags: Vec<String> = Vec::new();
    for rule in rules {
        let pattern = rule.pattern.to_lowercase();
        let matched = match rule.kind {
            MatchKind::Contains => lowered.contains(&pattern),
            MatchKind::Prefix => lowered.starts_with(&pattern),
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
}
