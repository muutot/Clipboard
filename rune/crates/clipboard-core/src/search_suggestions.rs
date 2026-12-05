//! UI-independent search suggestion model (matrix F14).
//!
//! The released Svelte route derives search options from three pools: recent
//! search history, source applications, and item tags (`src/routes/+page.svelte`
//! `matchingSearchHistory` / `matchingSearchSuggestions`, lines 2345-2385). It
//! normalizes whitespace, matches the query case-insensitively, discards
//! near-duplicates by lowercase key, and caps the result at
//! `SEARCH_SUGGESTION_LIMIT` (8, `src/lib/utils/search/search-history.ts:9`).
//!
//! This module reproduces that *model* as a pure function: no storage, no I/O,
//! no UI state. The later UI agent owns the display mode (off/panel/inline),
//! caret geometry, inline suffix slicing, and keyboard navigation.

use std::collections::BTreeSet;

/// Default cap matching the released app's `SEARCH_SUGGESTION_LIMIT`.
pub const DEFAULT_SUGGESTION_LIMIT: usize = 8;
/// Maximum term length matching the released app's `SEARCH_TERM_MAX_LENGTH`.
const TERM_MAX_LENGTH: usize = 120;
/// Minimum candidate length matching `suggestionCandidate`'s `length >= 2` guard.
const MIN_CANDIDATE_CHARS: usize = 2;

/// Which pool produced a suggestion, mirroring the frontend `SearchOption.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionKind {
    History,
    App,
    Tag,
}

/// One sanitized, ready-to-display suggestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// Whitespace-normalized value with the original casing preserved.
    pub value: String,
    pub kind: SuggestionKind,
}

/// Collapse whitespace runs, trim the ends, and cap the term length. This is the
/// pure-core equivalent of `suggestionCandidate`'s normalization
/// (`search-history.ts:71-78`).
fn normalize(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut pending_space = false;
    for ch in value.chars() {
        if ch.is_whitespace() {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(ch);
        }
    }
    if out.len() > TERM_MAX_LENGTH {
        let mut end = TERM_MAX_LENGTH;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    out.trim().to_owned()
}

/// Lowercase comparison key. Rust's `to_lowercase` is the pure-core counterpart
/// of the TypeScript side's `toLocaleLowerCase`.
fn fold(value: &str) -> String {
    value.to_lowercase()
}

/// Case-insensitive prefix test, used for ranking (the released inline hint
/// requires `startsWith`, `+page.svelte:2403-2407`).
fn is_prefix(key: &str, query_lower: &str) -> bool {
    query_lower.is_empty() || key.starts_with(query_lower)
}

/// Build case-insensitive, deduplicated, sorted suggestions for `query`.
///
/// - `history` — recent search terms; emitted first, as the released app lists
///   the "recent" section above content suggestions.
/// - `apps` — source application names.
/// - `tags` — item tags.
///
/// Matching is case-insensitive `contains` (a prefix match is therefore a
/// matching candidate too). Candidates are ranked: history before apps before
/// tags, then prefix matches before mid-string matches. Within the same pool
/// and prefix class the original insertion order is preserved (the sort is
/// stable), mirroring the released app which lists candidates in source order.
/// Prefix ranking only applies when the query is non-empty; an empty query
/// yields history in insertion order. Dedup uses the same lowercase key, so
/// `Rust` and `rust` collapse to the first occurrence, and a candidate equal to
/// the query is dropped.
///
/// An empty query yields only history, mirroring the released
/// `matchingSearchSuggestions` early return (`+page.svelte:2357`). `limit`
/// caps the total; `0` returns none. There is no I/O and no ambient state.
pub fn suggest(
    query: &str,
    history: &[String],
    apps: &[String],
    tags: &[String],
    limit: usize,
) -> Vec<Suggestion> {
    if limit == 0 {
        return Vec::new();
    }

    let query_lower = fold(&normalize(query));
    let mut seen = BTreeSet::new();
    // (suggestion, lowercase key, pool rank, prefix flag)
    let mut candidates: Vec<(Suggestion, String, u8, bool)> = Vec::new();

    let push = |raw: &str,
                kind: SuggestionKind,
                rank: u8,
                seen: &mut BTreeSet<String>,
                candidates: &mut Vec<(Suggestion, String, u8, bool)>| {
        let value = normalize(raw);
        if value.chars().count() < MIN_CANDIDATE_CHARS {
            return;
        }
        let key = fold(&value);
        if key.is_empty() || key == query_lower || !seen.insert(key.clone()) {
            return;
        }
        if !query_lower.is_empty() && !key.contains(&query_lower) {
            return;
        }
        candidates.push((
            Suggestion { value, kind },
            key.clone(),
            rank,
            is_prefix(&key, &query_lower),
        ));
    };

    for term in history {
        push(term, SuggestionKind::History, 0, &mut seen, &mut candidates);
    }
    // An empty query yields history only, mirroring the released app's
    // `matchingSearchSuggestions` early return (`+page.svelte:2357`); otherwise
    // every app/tag would pass the skipped `contains` filter and flood the panel.
    if !query_lower.is_empty() {
        for app in apps {
            push(app, SuggestionKind::App, 1, &mut seen, &mut candidates);
        }
        for tag in tags {
            push(tag, SuggestionKind::Tag, 2, &mut seen, &mut candidates);
        }
    }

    // `sort_by` is stable, so candidates with the same (pool rank, prefix flag)
    // keep their insertion order. The released app lists matching history in
    // source order and does not re-order same-pool candidates by length.
    candidates.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| b.3.cmp(&a.3)));

    candidates
        .into_iter()
        .take(limit)
        .map(|(suggestion, _, _, _)| suggestion)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn empty_query_returns_history_only() {
        let history = strings(&["hello world", "Rust"]);
        let apps = strings(&["VS Code"]);
        let tags = strings(&["work"]);
        let result = suggest("", &history, &apps, &tags, DEFAULT_SUGGESTION_LIMIT);
        assert_eq!(
            result,
            vec![
                Suggestion {
                    value: "hello world".into(),
                    kind: SuggestionKind::History
                },
                Suggestion {
                    value: "Rust".into(),
                    kind: SuggestionKind::History
                },
            ],
            "content pools are skipped when the query is empty"
        );
    }

    #[test]
    fn prefix_matching_is_case_insensitive_and_ranked_first() {
        let result = suggest(
            "RU",
            &strings(&["about rust"]),
            &strings(&["Rust Analyzer", "my ruby", "run book"]),
            &strings(&["Ruby Tools"]),
            DEFAULT_SUGGESTION_LIMIT,
        );
        // History stays first even though it is a mid-string match. Within the
        // app pool, prefix matches ("Rust Analyzer", "run book") outrank the
        // mid-string "my ruby"; "Ruby Tools" is a prefix hit too but is longer.
        assert_eq!(
            result,
            vec![
                Suggestion {
                    value: "about rust".into(),
                    kind: SuggestionKind::History
                },
                Suggestion {
                    value: "Rust Analyzer".into(),
                    kind: SuggestionKind::App
                },
                Suggestion {
                    value: "run book".into(),
                    kind: SuggestionKind::App
                },
                Suggestion {
                    value: "my ruby".into(),
                    kind: SuggestionKind::App
                },
                Suggestion {
                    value: "Ruby Tools".into(),
                    kind: SuggestionKind::Tag
                },
            ]
        );
    }

    #[test]
    fn duplicates_and_query_equal_candidates_are_dropped() {
        let result = suggest(
            "world",
            &strings(&["hello   world"]),
            &strings(&["HELLO WORLD", "say world"]),
            &strings(&["World"]),
            DEFAULT_SUGGESTION_LIMIT,
        );
        // "hello   world" normalizes to "hello world"; "HELLO WORLD" dedups to
        // the same lowercase key. "World" equals the query key and is skipped.
        assert_eq!(
            result,
            vec![
                Suggestion {
                    value: "hello world".into(),
                    kind: SuggestionKind::History
                },
                Suggestion {
                    value: "say world".into(),
                    kind: SuggestionKind::App
                },
            ]
        );
    }

    #[test]
    fn limit_caps_results() {
        let history = strings(&["alpha 1", "alpha 2", "alpha 3", "alpha 4"]);
        let limited = suggest("alpha", &history, &[], &[], 2);
        assert_eq!(limited.len(), 2);
        assert!(suggest("alpha", &history, &[], &[], 0).is_empty());
    }
}
