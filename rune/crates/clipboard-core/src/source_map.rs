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

use std::borrow::Cow;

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
/// Pure: allocates only the folded domain comparison strings and, on a rule hit, the
/// returned replacement. With no rules or no match it borrows `raw` verbatim, so the
/// per-frame list/detail path pays zero allocation on the common untouched-profile case.
/// No filesystem, config, network or global-state I/O.
pub fn resolve_source<'a>(raw: &'a str, rules: &[SourceRule]) -> Cow<'a, str> {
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
            return Cow::Owned(rule.replacement.clone());
        }
    }
    Cow::Borrowed(raw)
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

    // ---- Cow fast-path contract (Top2 perf) -------------------------------------------------

    #[test]
    fn no_rule_borrows_raw_without_allocating() {
        // Structural proof of the allocation elimination: with no rules (or with rules that do
        // not match) the result is `Cow::Borrowed` pointing at the exact same bytes as `raw` —
        // no `String` is constructed, so the per-frame list/detail path pays zero allocation.
        let raw = "docs.example.com/a/long/source/name/that/would/cost/to/clone/every/frame";
        let empty: &[SourceRule] = &[];
        let resolved = resolve_source(raw, empty);
        assert!(matches!(resolved, Cow::Borrowed(_)));
        assert!(std::ptr::eq(resolved.as_ptr(), raw.as_ptr()));
        assert_eq!(resolved, raw);

        let rules = [SourceRule::domain("example.com", "Example")];
        let missed_raw = "mozilla.org/a/long/source/name";
        let missed = resolve_source(missed_raw, &rules);
        assert!(matches!(missed, Cow::Borrowed(_)));
        assert!(std::ptr::eq(missed.as_ptr(), missed_raw.as_ptr()));
        assert_eq!(missed, missed_raw);

        // Inert rules (blank replacement/pattern) are also a borrow, not an allocation.
        let inert = [
            SourceRule::domain("example.com", "   "),
            SourceRule::keyword("   ", "blank"),
        ];
        let untouched = resolve_source(raw, &inert);
        assert!(matches!(untouched, Cow::Borrowed(_)));
        assert!(std::ptr::eq(untouched.as_ptr(), raw.as_ptr()));
    }

    #[test]
    fn rule_hit_returns_owned_replacement() {
        // A hit must own its replacement: the Cow cannot borrow from the rules slice's `String`
        // with a lifetime tied to `raw`, so `Cow::Owned` is the only sound return.
        let rules = [
            SourceRule::domain("example.com", "Example"),
            SourceRule::keyword("Pull Request", "GitHub PRs"),
        ];
        let by_domain = resolve_source("docs.example.com", &rules);
        assert!(matches!(by_domain, Cow::Owned(_)));
        assert_eq!(by_domain, "Example");
        let by_keyword = resolve_source("Fix login Pull Request #42", &rules);
        assert!(matches!(by_keyword, Cow::Owned(_)));
        assert_eq!(by_keyword, "GitHub PRs");
    }

    #[test]
    fn displayed_text_is_byte_identical_to_the_old_string_return() {
        // Zero-regression guard: every Cow variant renders exactly the text the old `String`
        // return produced. `as_ref()` is the same `&str` a `format!`/`text()` consumer sees.
        let raw = "  spaced title  ";
        let rules = [
            SourceRule::domain("example.com", "Example"),
            SourceRule::keyword("Rust", "Rust pages"),
        ];
        let old_no_rules = raw.to_owned();
        assert_eq!(resolve_source(raw, &[]).as_ref(), old_no_rules.as_str());
        let old_miss = "mozilla.org".to_owned();
        assert_eq!(
            resolve_source("mozilla.org", &rules).as_ref(),
            old_miss.as_str()
        );
        let old_hit = "Example".to_owned();
        assert_eq!(
            resolve_source("docs.example.com", &rules).as_ref(),
            old_hit.as_str()
        );
        assert_eq!(resolve_source("", &rules).as_ref(), "");
    }

    /// Direct timing evidence for the Top2 allocation elimination. The 10k frame-budget test
    /// in `app::history` samples frames where Rune skips `view()` (agent-337, `frame.rs:127`),
    /// so it cannot see view-layer savings; this pure-function benchmark times the resolver
    /// itself. Old = unconditional `raw.to_owned()` per call; new = `Cow::Borrowed(raw)`.
    /// Best of 5 rounds to filter scheduler noise. Informational `eprintln!` plus a generous
    /// absolute gate: 10k borrow-only calls must stay far below 50 ms on any machine.
    #[test]
    fn ten_thousand_no_rule_resolutions_do_not_pay_allocation_cost() {
        use std::time::Instant;

        const N: usize = 10_000;
        let raw =
            std::hint::black_box("docs.example.com/a/long/source/name/that/would/cost/to/clone");
        let empty: &[SourceRule] = &[];

        let old = (0..5)
            .map(|_| {
                let started = Instant::now();
                let mut sink = 0usize;
                for _ in 0..N {
                    let owned: String = raw.to_owned();
                    sink += owned.len();
                }
                std::hint::black_box(sink);
                started.elapsed()
            })
            .min()
            .expect("at least one sample");
        let new = (0..5)
            .map(|_| {
                let started = Instant::now();
                let mut sink = 0usize;
                for _ in 0..N {
                    sink += resolve_source(raw, empty).len();
                }
                std::hint::black_box(sink);
                started.elapsed()
            })
            .min()
            .expect("at least one sample");
        eprintln!("resolve_source 10k no-rule calls: old String={old:?}, new Cow={new:?}");
        assert!(
            new.as_millis() < 50,
            "10k borrow-only resolutions must stay well under 50 ms, got {new:?}"
        );
    }
}
