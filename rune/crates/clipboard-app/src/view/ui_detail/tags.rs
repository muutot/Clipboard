//! Detail-side tag chips read from released `metadata_json.tags`.

use clipboard_core::history::HistoryDetail;
use rune::tok::type_;
use rune::{El, el, row, text};

use super::meta::truncate;
use crate::palette::Palette;

/// F24: detail-side tag chips, mirroring `ClipboardCard.svelte`'s `tag-chips` snippet. Tags live in
/// `metadata_json.tags` (kept in sync with `item_tags` by both the released app and the Rune write
/// store), so they are readable from the already-loaded `HistoryDetail` without a new State field
/// or a core change. Accent-tinted surface + 6pt radius follows the main-window chip language.
pub(super) fn tag_chips(detail: &HistoryDetail, palette: Palette) -> El {
    let tags = detail_tags(detail);
    if tags.is_empty() {
        return el().key("m5-detail-tags-empty");
    }
    let mut chips = Vec::with_capacity(tags.len());
    for (index, tag) in tags.iter().enumerate() {
        chips.push(
            row()
                .key(format!("m5-detail-tag-{index}"))
                .role("listitem")
                .label(tag.clone())
                .h(20.0)
                .px(7.0)
                .center()
                .radius(6.0)
                .fill(palette.accent.alpha(0.12))
                .border(1.0, palette.accent.alpha(0.40))
                .child(
                    text(truncate(tag, 18))
                        .font(type_::LABEL)
                        .color(palette.accent),
                ),
        );
    }
    row()
        .key("m5-detail-tags")
        .role("list")
        .label("Tags")
        .w_full()
        .gap(5.0)
        .center_y()
        .children(chips)
}

/// Reads the tags the released app stores under `metadata_json.tags`. Returns an empty slice for
/// legacy rows and malformed JSON — never panics on user data.
pub(super) fn detail_tags(detail: &HistoryDetail) -> Vec<String> {
    let Some(raw) = detail.metadata_json.as_deref() else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(tags) = value.get("tags").and_then(|tags| tags.as_array()) else {
        return Vec::new();
    };
    tags.iter()
        .filter_map(|tag| tag.as_str())
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detail_with_metadata(metadata: Option<&str>) -> HistoryDetail {
        HistoryDetail {
            title: "test".into(),
            text: "test".into(),
            source_app: "test".into(),
            created_at_ms: 0,
            last_used_at_ms: 0,
            kind: "text".into(),
            resource_path: String::new(),
            has_html: false,
            has_rtf: false,
            html_body: None,
            rtf_body: None,
            metadata_json: metadata.map(str::to_owned),
            size_bytes: 4,
        }
    }

    #[test]
    fn detail_tags_reads_released_metadata_shape() {
        let detail = detail_with_metadata(Some(r#"{"tags":["work","urgent"]}"#));
        assert_eq!(detail_tags(&detail), vec!["work", "urgent"]);
    }

    #[test]
    fn detail_tags_is_empty_on_missing_or_malformed_metadata() {
        assert!(detail_tags(&detail_with_metadata(None)).is_empty());
        assert!(detail_tags(&detail_with_metadata(Some("not json"))).is_empty());
        assert!(detail_tags(&detail_with_metadata(Some(r#"{"tags":"work"}"#))).is_empty());
    }

    #[test]
    fn detail_tags_skips_empty_names() {
        let detail = detail_with_metadata(Some(r#"{"tags":["","work"]}"#));
        assert_eq!(detail_tags(&detail), vec!["work"]);
    }
}
