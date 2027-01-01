use serde::Serialize;

use crate::storage::SearchMatchSource;

use super::query::SearchQuery;

const MAX_EXCERPT_CHARS: usize = 120;
const CONTEXT_BEFORE_MATCH_CHARS: usize = 28;

/// Which searchable field supplied the hit excerpt. `Text`, `Ocr` and `Tag`
/// point at body content rather than the card title, so a hit that only exists
/// in OCR text or a tag is visible without opening the detail panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchMatchField {
    Title,
    Text,
    Ocr,
    Source,
    Tag,
}

/// Short excerpt around a query hit. `terms` holds the parsed content terms
/// (date phrases removed, lowercased) so the card can highlight the exact
/// keywords the index matched instead of re-parsing the raw query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchMatch {
    pub field: SearchMatchField,
    pub excerpt: String,
    pub terms: Vec<String>,
}

/// Picks the field containing the most distinct query terms (ties prefer title,
/// text, OCR, source, tag order), then the line inside that field with the most
/// terms and occurrences. Falls back to the index's required n-grams when a
/// long term only matched through non-contiguous trigrams. Date-only queries
/// have no content terms and return `None`.
pub fn build_search_match(query: &SearchQuery, source: &SearchMatchSource) -> Option<SearchMatch> {
    let terms = query.terms();
    if terms.is_empty() {
        return None;
    }

    let tags_text = source.tags.join("\n");
    let fields = [
        (SearchMatchField::Title, source.title.as_str()),
        (
            SearchMatchField::Text,
            source.text_content.as_deref().unwrap_or(""),
        ),
        (
            SearchMatchField::Ocr,
            source.ocr_text.as_deref().unwrap_or(""),
        ),
        (
            SearchMatchField::Source,
            source.source_app.as_deref().unwrap_or(""),
        ),
        (SearchMatchField::Tag, tags_text.as_str()),
    ];

    if let Some((field, excerpt)) = select_excerpt(&fields, terms) {
        return Some(SearchMatch {
            field,
            excerpt,
            terms: terms.to_vec(),
        });
    }

    let fallback = query.required_ngrams();
    if fallback.is_empty() {
        return None;
    }
    let (field, excerpt) = select_excerpt(&fields, &fallback)?;
    Some(SearchMatch {
        field,
        excerpt,
        terms: fallback,
    })
}

fn select_excerpt(
    fields: &[(SearchMatchField, &str)],
    terms: &[String],
) -> Option<(SearchMatchField, String)> {
    let mut best_field: Option<(usize, usize, SearchMatchField, &str)> = None;

    for (priority, (field, text)) in fields.iter().enumerate() {
        if text.trim().is_empty() {
            continue;
        }
        let distinct = count_distinct_terms(&text.to_lowercase(), terms);
        if distinct == 0 {
            continue;
        }
        let better = match best_field {
            None => true,
            Some((best_distinct, best_priority, ..)) => {
                distinct > best_distinct || (distinct == best_distinct && priority < best_priority)
            }
        };
        if better {
            best_field = Some((distinct, priority, *field, text));
        }
    }

    let (_, _, field, text) = best_field?;
    let line = select_line(text, terms)?;
    Some((field, build_excerpt(line, terms)))
}

fn count_distinct_terms(lower_text: &str, terms: &[String]) -> usize {
    terms
        .iter()
        .filter(|term| !term.is_empty() && lower_text.contains(term.as_str()))
        .count()
}

fn select_line<'a>(text: &'a str, terms: &[String]) -> Option<&'a str> {
    let mut best: Option<(usize, usize, &'a str)> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        let mut distinct = 0usize;
        let mut occurrences = 0usize;
        for term in terms {
            if term.is_empty() {
                continue;
            }
            let count = lower.matches(term.as_str()).count();
            if count > 0 {
                distinct += 1;
                occurrences += count;
            }
        }
        if distinct == 0 {
            continue;
        }
        let better = match best {
            None => true,
            Some((best_distinct, best_occurrences, _)) => {
                distinct > best_distinct
                    || (distinct == best_distinct && occurrences > best_occurrences)
            }
        };
        if better {
            best = Some((distinct, occurrences, trimmed));
        }
    }
    best.map(|(_, _, line)| line)
}

fn build_excerpt(line: &str, terms: &[String]) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= MAX_EXCERPT_CHARS {
        return line.to_owned();
    }

    let first_match = find_first_match_char(&chars, terms).unwrap_or(0);
    let mut start = first_match.saturating_sub(CONTEXT_BEFORE_MATCH_CHARS);
    let end = (start + MAX_EXCERPT_CHARS).min(chars.len());
    if end == chars.len() {
        start = end.saturating_sub(MAX_EXCERPT_CHARS);
    }

    let mut excerpt = String::new();
    if start > 0 {
        excerpt.push('…');
    }
    excerpt.extend(&chars[start..end]);
    if end < chars.len() {
        excerpt.push('…');
    }
    excerpt
}

fn find_first_match_char(chars: &[char], terms: &[String]) -> Option<usize> {
    let mut earliest: Option<usize> = None;
    for term in terms {
        let term_chars: Vec<char> = term.chars().collect();
        if term_chars.is_empty() || term_chars.len() > chars.len() {
            continue;
        }
        for start in 0..=chars.len() - term_chars.len() {
            let matches = chars[start..start + term_chars.len()]
                .iter()
                .zip(&term_chars)
                .all(|(haystack, needle)| {
                    haystack == needle || haystack.to_lowercase().eq(needle.to_lowercase())
                });
            if matches {
                earliest = Some(earliest.map_or(start, |current| current.min(start)));
                break;
            }
        }
    }
    earliest
}

#[cfg(test)]
mod tests {
    use super::{SearchMatch, SearchMatchField, build_search_match};
    use crate::search::SearchQuery;
    use crate::storage::SearchMatchSource;

    fn source() -> SearchMatchSource {
        SearchMatchSource {
            item_id: "item".to_owned(),
            title: "收据截图".to_owned(),
            text_content: None,
            ocr_text: Some("商店名称\n发票号码 20260101\n合计金额 128.00 元\n谢谢惠顾".to_owned()),
            source_app: Some("Snipping Tool".to_owned()),
            tags: vec!["财务".to_owned(), "报销".to_owned()],
        }
    }

    #[test]
    fn ocr_hit_returns_the_matching_ocr_line() {
        let matched = build_search_match(&SearchQuery::parse("发票号码"), &source()).unwrap();
        assert_eq!(
            matched,
            SearchMatch {
                field: SearchMatchField::Ocr,
                excerpt: "发票号码 20260101".to_owned(),
                terms: vec!["发票号码".to_owned()],
            }
        );
    }

    #[test]
    fn selects_title_source_and_tag_fields_when_body_does_not_match() {
        let title = build_search_match(&SearchQuery::parse("截图"), &source()).unwrap();
        assert_eq!(title.field, SearchMatchField::Title);
        assert_eq!(title.excerpt, "收据截图");

        let source_match = build_search_match(&SearchQuery::parse("snipping"), &source()).unwrap();
        assert_eq!(source_match.field, SearchMatchField::Source);
        assert_eq!(source_match.excerpt, "Snipping Tool");

        let tag = build_search_match(&SearchQuery::parse("报销"), &source()).unwrap();
        assert_eq!(tag.field, SearchMatchField::Tag);
        assert_eq!(tag.excerpt, "报销");
    }

    #[test]
    fn date_only_queries_do_not_invent_a_match() {
        assert!(build_search_match(&SearchQuery::parse("今天"), &source()).is_none());
    }

    #[test]
    fn long_ocr_lines_are_trimmed_around_the_hit() {
        let mut item = source();
        item.ocr_text = Some(format!("{}发票号码{}", "甲".repeat(80), "乙".repeat(200)));
        let matched = build_search_match(&SearchQuery::parse("发票号码"), &item).unwrap();
        assert_eq!(matched.field, SearchMatchField::Ocr);
        assert!(matched.excerpt.starts_with('…'));
        assert!(matched.excerpt.ends_with('…'));
        assert!(matched.excerpt.contains("发票号码"));
        assert!(matched.excerpt.chars().count() <= super::MAX_EXCERPT_CHARS + 2);
    }

    #[test]
    fn field_with_more_distinct_terms_wins() {
        let mut item = source();
        item.text_content = Some("普通备注里的 发票号码 也在".to_owned());
        item.ocr_text = Some("发票号码 报销 都在这一行".to_owned());
        let matched = build_search_match(&SearchQuery::parse("发票号码 报销"), &item).unwrap();
        assert_eq!(matched.field, SearchMatchField::Ocr);
        assert_eq!(matched.excerpt, "发票号码 报销 都在这一行");
    }
}
