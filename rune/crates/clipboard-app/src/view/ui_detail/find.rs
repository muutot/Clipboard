//! Detail find bar and Unicode-case-insensitive literal match helpers.

use clipboard_core::history::HistoryDetail;
use rune::tok::type_;
use rune::{El, edit_access, row, text, text_input};

use super::presentation::action_button;
use crate::State;
use crate::palette::Palette;

/// A-class F13: the detail-pane "find in this entry" bar. A real, State-owned `TextEdit` bound via
/// `on_edit`, so paste, IME composition and cursor editing all work, and Ctrl+F (`on_key` in
/// main.rs) can focus the `m5-detail-find-input` field. The query lives for the lifetime of the
/// `State` draft; `close_detail()` clears it. Match count and Span highlighting read the same
/// `state.detail_find.text` on every render.
pub(super) fn detail_find_row(state: &State, detail: &HistoryDetail, palette: Palette) -> El {
    let query = &state.detail_find.text;
    let match_count = count_matches(&detail.text, query);
    let status = if query.is_empty() {
        "Find in this entry"
    } else if match_count == 0 {
        "no matches"
    } else {
        "Find in this entry"
    };
    row()
        .key("m5-detail-find-row")
        .role("searchbox")
        .label(status)
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .h(30.0)
        .px(8.0)
        .radius(6.0)
        .fill(palette.input_bg)
        .border(1.0, palette.border_subtle)
        .child(
            text_input(&state.detail_find, type_::LABEL)
                .key("m5-detail-find-input")
                .label("Find in this entry")
                .color(if query.is_empty() {
                    palette.text_faint
                } else {
                    palette.text_primary
                })
                .grow(1.0)
                .min_w(0.0)
                .on_edit(edit_access(|state: &mut State| &mut state.detail_find)),
        )
        .child(
            text(if query.is_empty() {
                String::new()
            } else {
                format!("{match_count} found")
            })
            .key("m5-detail-find-status")
            .font(type_::LABEL)
            .color(if match_count == 0 && !query.is_empty() {
                palette.warning
            } else {
                palette.text_muted
            }),
        )
        .child(action_button(
            "m5-detail-find-clear",
            "Clear",
            palette,
            |state: &mut State, _tx| state.detail_find.clear(),
        ))
}

/// Unicode-case-insensitive, non-overlapping literal match count (same semantics as the released
/// find bar's `new RegExp(..., "giu")` in `src/lib/utils/content/find-highlight.ts:33`). Matching
/// is char-length preserving and span offsets stay valid UTF-8 boundaries on the original text.
/// Empty needles never match (a find bar with no query must not light up every character).
pub(super) fn count_matches(haystack: &str, needle: &str) -> usize {
    find_match_ranges(haystack, needle).count()
}

/// Byte ranges of every non-overlapping match, for `rune::Span` highlighting on static text.
pub(super) fn match_ranges(haystack: &str, needle: &str) -> Vec<std::ops::Range<usize>> {
    find_match_ranges(haystack, needle).collect()
}

pub(super) fn find_match_ranges(
    haystack: &str,
    needle: &str,
) -> impl Iterator<Item = std::ops::Range<usize>> {
    // Rust `char::to_lowercase` is a full Unicode mapping (É -> é) and, like the released app's
    // `giu` RegExp, folds both sides. ASCII-only folding missed non-ASCII case pairs (the two
    // failing UTs). A mapping can expand one char into several (İ -> i◌̇), so folding is done
    // per char into a `String`, then re-tokenized: comparing Vec<char> keeps the needle and
    // haystack in the same unit, and original `char_indices` still give byte-accurate spans.
    let folded: String = haystack.chars().flat_map(char::to_lowercase).collect();
    let folded_needle: String = needle.chars().flat_map(char::to_lowercase).collect();
    // Original byte offsets are taken from the unmodified haystack; char positions of the folded
    // text are used only for comparison, so returned spans always point at original boundaries.
    let char_starts: Vec<usize> = haystack.char_indices().map(|(i, _)| i).collect();
    let needle_chars: Vec<char> = folded_needle.chars().collect();
    let folded_chars: Vec<char> = folded.chars().collect();
    // An empty needle would advance `from` by zero and hang the loop; count 0 like the web app's
    // `if (!query) return 0`, and keep no-query renders free of decorations.
    if needle_chars.is_empty() {
        return Vec::new().into_iter();
    }
    let mut from = 0;
    let mut ranges = Vec::new();
    while from + needle_chars.len() <= folded_chars.len() {
        if folded_chars[from..from + needle_chars.len()] == needle_chars[..] {
            let start = char_starts[from];
            let end = if from + needle_chars.len() < char_starts.len() {
                char_starts[from + needle_chars.len()]
            } else {
                haystack.len()
            };
            ranges.push(start..end);
            from += needle_chars.len();
        } else {
            from += 1;
        }
    }
    ranges.into_iter()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_find_counts_are_case_insensitive_and_non_overlapping() {
        assert_eq!(count_matches("Rune rune RUNE", "rune"), 3);
        assert_eq!(count_matches("aaa", "aa"), 1, "matches must not overlap");
        assert_eq!(
            count_matches("anything", ""),
            0,
            "empty query never matches"
        );
        assert_eq!(count_matches("café CAFÉ", "café"), 2);
    }

    #[test]
    fn detail_find_spans_are_original_utf8_byte_ranges() {
        // Accent folding preserves char positions; span offsets must index the original string.
        assert_eq!(match_ranges("Rune rune", "rune"), vec![0..4, 5..9]);
        assert_eq!(match_ranges("café CAFÉ", "café"), vec![0..5, 6..11]);
        assert_eq!(
            match_ranges("abc", "z"),
            Vec::<std::ops::Range<usize>>::new()
        );
        for range in match_ranges("café CAFÉ", "café") {
            assert!("café CAFÉ".is_char_boundary(range.start));
            assert!("café CAFÉ".is_char_boundary(range.end));
        }
    }

    #[test]
    fn detail_find_query_lives_on_state_and_clears_on_close() {
        // The query is now a State-owned `TextEdit` draft (no view-local thread_local): it starts
        // empty, survives edits for the lifetime of the State, and is cleared by `close_detail`.
        let mut state = crate::State::new(
            clipboard_core::PreviewConfig::default(),
            String::new(),
            std::path::PathBuf::new(),
            &clipboard_core::Paths::resolve(None, None),
        );
        assert!(
            state.detail_find.text.is_empty(),
            "fresh State has no query"
        );

        // A plain `TextEdit` edit is enough; no DraftEdit begin/save cycle is involved.
        state.detail_find = rune::TextEdit::new("needle");
        assert_eq!(
            count_matches("a needle in a haystack", &state.detail_find.text),
            1
        );

        // Closing the detail panel resets the query so a fresh open starts unfiltered.
        state.close_detail();
        assert!(
            state.detail_find.text.is_empty(),
            "close_detail clears query"
        );
    }
}
