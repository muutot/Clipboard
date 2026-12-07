//! Pure web-source renaming rule engine for the Rune preview build (matrix F05).
//!
//! The released build resolves a browser capture's display name from an ordered
//! list of user rules: `src/lib/services/source-mapping.svelte.ts:21-24`
//! (`matchesDomain`) and `:39-58` (`resolveName`). Each rule matches either the
//! page domain (exact or `.` subdomain suffix) or a substring of its title, and
//! the first hit wins. Rules are persisted in order, blank/duplicate entries are
//! dropped, and domains are lowercased and length-capped
//! (`src-tauri/src/config/store.rs:365-394`, `src-tauri/src/config/types.rs:424-448`).
//! The release's own regressions pin suffix matching, lookalike rejection and
//! first-rule priority (`src/lib/services/source-mapping.test.ts:50-85`).
//!
//! This module reproduces only that rule model as pure functions: no capture
//! thread, no config I/O, no built-in domain table and no title truncation
//! (those stay in the caller). Keyword matching is case-sensitive, mirroring the
//! release's `web.title?.includes(rule.titleKeyword)` (`source-mapping.svelte.ts:47`);
//! domain matching stays case-insensitive, mirroring `matchesDomain`'s
//! `pattern.trim().toLocaleLowerCase()` (`source-mapping.svelte.ts:21-24`).

/// Which part of `raw` a rule matches against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceRuleKind {
    /// `raw` is a host: exact match or `.` subdomain suffix of `match_pattern`.
    Domain,
    /// `raw` is free text: `match_pattern` appears anywhere inside it.
    Keyword,
}

/// One ordered web-source renaming rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRule {
    pub match_pattern: String,
    pub replacement: String,
    pub kind: SourceRuleKind,
}

impl SourceRule {
    /// Convenience constructor for a domain rule.
    pub fn domain(pattern: impl Into<String>, replacement: impl Into<String>) -> Self {
        Self {
            match_pattern: pattern.into(),
            replacement: replacement.into(),
            kind: SourceRuleKind::Domain,
        }
    }

    /// Convenience constructor for a keyword rule.
    pub fn keyword(pattern: impl Into<String>, replacement: impl Into<String>) -> Self {
        Self {
            match_pattern: pattern.into(),
            replacement: replacement.into(),
            kind: SourceRuleKind::Keyword,
        }
    }
}

/// Resolves `raw` to the first matching rule's replacement, or returns it verbatim.
///
/// Rules are tried in slice order; the first hit wins, mirroring the release's
/// ordered `for (const rule of rules)` loop. The match pattern is trimmed for
/// comparison; domain input is additionally case-folded, while keyword input is
/// compared as-is, matching the release's `titleKeyword` `includes` check.
/// Domain rules match exactly or on a `.` boundary (`example.com` hits
/// `docs.example.com` but never `notexample.com`); keyword rules use
/// case-sensitive substring containment. Blank patterns and rules with an
/// empty replacement are inert, matching the release's `rule.name && ...`
/// guard and its normalized-rule persistence.
///
/// Pure: allocates only the folded domain comparison strings and the returned
/// `String`; performs no filesystem, config, network or global-state I/O.
pub fn resolve_source(raw: &str, rules: &[SourceRule]) -> String {
    for rule in rules {
        if rule.replacement.trim().is_empty() {
            continue;
        }
        let pattern = rule.match_pattern.trim();
        if pattern.is_empty() {
            continue;
        }
        let hit = match rule.kind {
            SourceRuleKind::Domain => {
                // Domains are case-insensitive in the release (`matchesDomain`
                // lowercases the pattern; persisted domains are already lowercase).
                let pattern = pattern.to_lowercase();
                let domain = raw.trim().to_lowercase();
                domain == pattern
                    || matches!(domain.strip_suffix(&pattern), Some(prefix) if prefix.ends_with('.'))
            }
            SourceRuleKind::Keyword => {
                // Case-sensitive substring containment, matching JS `includes`
                // (`web.title?.includes(rule.titleKeyword)` in the release).
                raw.contains(pattern)
            }
        };
        if hit {
            return rule.replacement.clone();
        }
    }
    raw.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_exact_and_subdomain_suffix_match() {
        let rules = [SourceRule::domain("example.com", "Example")];
        assert_eq!(resolve_source("example.com", &rules), "Example");
        assert_eq!(resolve_source("docs.example.com", &rules), "Example");
        assert_eq!(resolve_source("a.b.example.com", &rules), "Example");
    }

    #[test]
    fn lookalike_domain_does_not_match() {
        // Release regression (source-mapping.test.ts:82-84): `notexample.com`
        // must not hit `example.com`; neither must a host that merely starts with it.
        let rules = [SourceRule::domain("example.com", "Example")];
        assert_eq!(resolve_source("notexample.com", &rules), "notexample.com");
        assert_eq!(
            resolve_source("example.com.evil.org", &rules),
            "example.com.evil.org"
        );
    }

    #[test]
    fn keyword_contains_match() {
        let rules = [SourceRule::keyword("Pull Request", "GitHub PRs")];
        assert_eq!(
            resolve_source("Fix login Pull Request #42", &rules),
            "GitHub PRs"
        );
        assert_eq!(
            resolve_source("A completely different page", &rules),
            "A completely different page"
        );
    }

    #[test]
    fn keyword_match_is_case_sensitive() {
        // Release parity: `titleKeyword` is compared with JS `includes`, which is
        // case-sensitive. A lowercase pattern must not hit uppercase text.
        let rules = [SourceRule::keyword("pull request", "PRs")];
        assert_eq!(
            resolve_source("Fix login PULL REQUEST #42", &rules),
            "Fix login PULL REQUEST #42"
        );
        assert_eq!(
            resolve_source("Fix login Pull Request #42", &rules),
            "Fix login Pull Request #42"
        );
        // Exact-case counterpart still hits.
        let exact = [SourceRule::keyword("Pull Request", "PRs")];
        assert_eq!(resolve_source("Fix login Pull Request #42", &exact), "PRs");
    }

    #[test]
    fn no_match_returns_raw_verbatim() {
        let rules = [
            SourceRule::domain("example.com", "Example"),
            SourceRule::keyword("Rust", "Rust pages"),
        ];
        assert_eq!(resolve_source("mozilla.org", &rules), "mozilla.org");
        assert_eq!(
            resolve_source("  spaced title  ", &rules),
            "  spaced title  "
        );
        assert_eq!(resolve_source("", &rules), "");
        assert_eq!(resolve_source("anything", &[]), "anything");
    }

    #[test]
    fn first_matching_rule_wins() {
        // Both rules hit `github.com`: the earlier keyword rule must win.
        let rules = [
            SourceRule::keyword("hub", "Hub pages"),
            SourceRule::domain("github.com", "GH"),
        ];
        assert_eq!(resolve_source("github.com", &rules), "Hub pages");
        assert_eq!(resolve_source("github.com", &rules[1..]), "GH");
    }

    #[test]
    fn case_mismatch_keyword_falls_through_to_next_rule() {
        // A case-mismatched keyword is skipped (not a hit), so a later rule that
        // does match still wins — first-hit ordering must not regress.
        let rules = [
            SourceRule::keyword("HUB", "Upper hub"),
            SourceRule::keyword("hub", "Lower hub"),
        ];
        assert_eq!(resolve_source("github.com", &rules), "Lower hub");
    }

    #[test]
    fn domain_is_case_insensitive_but_keyword_is_not() {
        // Domain stays case-insensitive (release `matchesDomain` lowercases the
        // pattern); keyword is now case-sensitive (release `includes`).
        let rules = [
            SourceRule::domain("GitHub.COM", "GH"),
            SourceRule::keyword("PULL REQUEST", "PRs"),
        ];
        assert_eq!(resolve_source("DOCS.GITHUB.COM", &rules), "GH");
        // Uppercase pattern does not hit lowercase text under `includes` semantics.
        assert_eq!(
            resolve_source("Fix a pull request", &rules),
            "Fix a pull request"
        );
        // Exact-case keyword text still hits.
        assert_eq!(resolve_source("Fix a PULL REQUEST", &rules), "PRs");
    }

    #[test]
    fn blank_rules_are_inert() {
        let rules = [
            SourceRule::domain("example.com", "   "),
            SourceRule::domain("   ", "Blank pattern"),
        ];
        assert_eq!(
            resolve_source("docs.example.com", &rules),
            "docs.example.com"
        );
    }
}
