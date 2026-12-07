//! Unicode character-level N-gram tokenizer for the Rune preview build.
//!
//! Mirrors the release build's Tantivy analyzer (`src-tauri/src/search/schema.rs`):
//! `NgramTokenizer::all_ngrams(1, 3)` with a `LowerCaser` filter. The release
//! build indexes a single whitespace-joined `content` field, and its query layer
//! lowercases and splits on whitespace (`SearchQuery::parse`, query.rs:18-23).
//! This primitive normalizes the same way: split on whitespace, lowercase, then
//! emit every sliding window of exactly `n` Unicode scalar values from each
//! segment. Callers that need the release's 1-3 range call this once per n.
//!
//! It is on the live search path: `crate::history::like_patterns_for_term` uses it to
//! build the ANDed LIKE operands for each query term, mirroring the release query
//! layer's `required_ngrams` (query.rs:41-60). This is a pure string primitive, not
//! a Tantivy/BM25 engine: no index is built or queried here.

/// Split `text` into lowercase, whitespace-free segments and emit every
/// overlapping window of `n` Unicode characters.
///
/// Mirrors the release analyzer: `NgramTokenizer::all_ngrams(min, max)` is a
/// series of sliding windows over Unicode chars, lowercased, with whitespace as
/// a hard token boundary (the release index stores a single whitespace-joined
/// field, so whitespace never appears inside a token). Punctuation is kept as a
/// character, matching the release tokenizer, which has no punctuation filter.
///
/// - `n == 0` returns an empty vector (no valid window).
/// - A segment shorter than `n` produces no tokens (no valid window).
/// - Empty or whitespace-only input yields no tokens.
pub fn tokenize_ngram(text: &str, n: usize) -> Vec<String> {
    if n == 0 {
        return Vec::new();
    }

    let mut out = Vec::new();
    for segment in text.split_whitespace() {
        let chars: Vec<char> = segment.chars().flat_map(char::to_lowercase).collect();
        if chars.len() < n {
            continue;
        }
        for window in chars.windows(n) {
            out.push(window.iter().collect());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::tokenize_ngram;

    #[test]
    fn chinese_sentence_ngrams() {
        // Release test `emits_one_to_three_character_chinese_ngrams` (schema.rs:72-85)
        // uses the exact same characters and expectations for n=3.
        let tokens = tokenize_ngram("脸皮挺脏", 3);
        assert_eq!(tokens, vec!["脸皮挺", "皮挺脏"]);
        assert!(!tokens.contains(&"脸皮挺脏".to_owned()));
    }

    #[test]
    fn english_is_lowercased() {
        let tokens = tokenize_ngram("AbC", 3);
        assert_eq!(tokens, vec!["abc"]);
    }

    #[test]
    fn mixed_cjk_and_ascii() {
        // Whitespace is a hard boundary; each segment is tokenized independently,
        // matching `SearchQuery::parse("hello 中文 test")`.
        let tokens = tokenize_ngram("hello 中文 test", 3);
        assert!(tokens.contains(&"hel".to_owned()));
        assert!(!tokens.contains(&"中".to_owned())); // "中文" is shorter than 3
        assert!(tokens.contains(&"tes".to_owned()));
        assert!(!tokens.iter().any(|t| t.contains(' ')));
    }

    #[test]
    fn n_equals_one() {
        let tokens = tokenize_ngram("中文", 1);
        assert_eq!(tokens, vec!["中", "文"]);
    }

    #[test]
    fn n_equals_two() {
        let tokens = tokenize_ngram("中国人民", 2);
        assert_eq!(tokens, vec!["中国", "国人", "人民"]);
    }

    #[test]
    fn n_equals_three_overlapping() {
        // Matches `cjk_four_characters_form_two_overlapping_trigrams` (query.rs:148-153).
        let tokens = tokenize_ngram("中国人民", 3);
        assert_eq!(tokens, vec!["中国人", "国人民"]);
    }

    #[test]
    fn segment_shorter_than_n_emits_nothing() {
        assert!(tokenize_ngram("脸", 3).is_empty());
        assert_eq!(tokenize_ngram("脸 皮挺脏", 3), vec!["皮挺脏"]);
    }

    #[test]
    fn empty_and_whitespace_only() {
        assert!(tokenize_ngram("", 2).is_empty());
        assert!(tokenize_ngram("   \t  \n  ", 2).is_empty());
    }

    #[test]
    fn zero_n_yields_nothing() {
        assert!(tokenize_ngram("中文", 0).is_empty());
    }
}
