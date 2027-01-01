//! Themed text editor commands plus the sort/title helpers they and the
//! history views share.

use super::*;

/// Result of `update_clipboard_text`. `saved` keeps the historical boolean
/// contract for ordinary edits; `merged` is set instead when the edited record
/// was folded into an existing duplicate.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextEditResult {
    /// The edit persisted as a normal in-place update.
    pub saved: bool,
    /// Present only on a collision merge: where the content went.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged: Option<TextEditMergeInfo>,
}

/// Ids describing a collision merge, mirroring `TextItemMerge` for the wire.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextEditMergeInfo {
    /// Record that kept the (identical) edited content.
    pub survivor_id: String,
    /// Edited record that was soft-deleted by the merge.
    pub merged_id: String,
}

#[tauri::command]
pub fn update_clipboard_text(
    app: AppHandle,
    database: tauri::State<'_, Database>,
    id: String,
    new_title: String,
    new_text_content: String,
) -> Result<TextEditResult, String> {
    crate::storage::validate_clipboard_text(&new_title, Some(&new_text_content), None, None)
        .map_err(|error| error.to_string())?;
    if new_text_content.trim().is_empty() {
        return Err("text content cannot be empty".to_owned());
    }

    let items = database
        .get_items_by_ids(std::slice::from_ref(&id))
        .map_err(|e| e.to_string())?;
    let item = items
        .into_iter()
        .next()
        .ok_or_else(|| "item not found".to_string())?;
    if !matches!(item.kind, ClipboardKind::Text | ClipboardKind::Link) {
        return Err("only text and link items can be edited".to_owned());
    }

    let kind_name = match item.kind {
        ClipboardKind::Text => "text",
        ClipboardKind::Link => "link",
        ClipboardKind::Image | ClipboardKind::File => unreachable!(),
    };
    let custom_title =
        resolve_custom_title(&new_title, &new_text_content, item.metadata_json.as_deref());
    let content_hash = content::hash::compute_content_hash(kind_name, &new_text_content, None);
    let size_bytes = new_text_content.len() as u64;

    use crate::storage::TextItemMerge;

    // An edit that lands on another record's exact content cannot update this
    // row: UNIQUE(kind, content_hash) owns the (kind, hash) pair. Fold the
    // edited row into that existing record instead of failing — the same
    // merge semantics a re-capture of identical content already follows.
    if content_hash != item.content_hash
        && database
            .content_exists(item.kind, &content_hash)
            .map_err(|e| e.to_string())?
    {
        // The collision target is unique by constraint; read it for the id.
        let survivor_id = database
            .find_id_by_content(item.kind, &content_hash)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "collision target vanished".to_owned())?;
        // The unique key covers soft-deleted rows, so the survivor may sit in
        // the recycle bin; the merge restores it and the receivers must flip
        // their own deleted flag (content events never carry query membership).
        let survivor_restored = database
            .content_is_deleted(item.kind, &content_hash)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "collision target vanished".to_owned())?;
        let merge = TextItemMerge {
            survivor_id: survivor_id.clone(),
            merged_id: id.clone(),
        };
        database
            .merge_text_item(&merge)
            .map_err(|e| e.to_string())?;
        // One round of events carries every transition: the merged row is
        // dropped from every view, a recycled survivor comes back, and the
        // survivor re-renders with its fresh usage stamp.
        broadcast_membership_changed(
            &app,
            &[],
            if survivor_restored {
                std::slice::from_ref(&survivor_id)
            } else {
                &[]
            },
            std::slice::from_ref(&id),
        );
        broadcast_content_changed(&app, &database, std::slice::from_ref(&survivor_id));
        return Ok(TextEditResult {
            saved: false,
            merged: Some(TextEditMergeInfo {
                survivor_id,
                merged_id: id,
            }),
        });
    }

    let (rebuilt_html, rebuilt_rtf) = edited_rich_content(&item, &new_text_content);
    let updated = database
        .update_text_item(&TextItemUpdate {
            id: &id,
            kind: item.kind,
            title: &new_title,
            text_content: &new_text_content,
            content_hash: &content_hash,
            size_bytes,
            custom_title: Some(custom_title),
            html_content: rebuilt_html.as_deref(),
            rtf_content: rebuilt_rtf.as_deref(),
        })
        .map_err(|e| e.to_string())?;
    if updated {
        // The edited title and body are what the other windows render.
        broadcast_content_changed(&app, &database, std::slice::from_ref(&id));
    }
    Ok(TextEditResult {
        saved: updated,
        merged: None,
    })
}

/// Rebuilds plain-text rich snapshots only when the record already carried
/// rich content and the plain text actually changed. Returning `None` for a
/// field lets the repository preserve its existing value, so title-only or
/// unchanged saves keep the original rich formatting.
fn edited_rich_content(item: &ClipboardItem, new_text: &str) -> (Option<String>, Option<String>) {
    if item.text_content.as_deref() == Some(new_text) {
        return (None, None);
    }
    (
        item.html_content
            .as_ref()
            .map(|_| plain_text_html(new_text)),
        item.rtf_content.as_ref().map(|_| plain_text_rtf(new_text)),
    )
}

fn plain_text_html(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut output = String::with_capacity(normalized.len() + 16);
    for character in normalized.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '\n' => output.push_str("<br>"),
            other => output.push(other),
        }
    }
    output
}

fn plain_text_rtf(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut output = String::from("{\\rtf1\\ansi\\uc1 ");
    for character in normalized.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            '{' => output.push_str("\\{"),
            '}' => output.push_str("\\}"),
            '\n' => output.push_str("\\par "),
            '\t' => output.push_str("\\tab "),
            printable if (' '..='~').contains(&printable) => output.push(printable),
            other => {
                let mut units = [0u16; 2];
                for unit in other.encode_utf16(&mut units).iter() {
                    let signed = *unit as i16;
                    output.push_str(&format!("\\u{signed}?"));
                }
            }
        }
    }
    output.push('}');
    output
}

pub fn cmp_by_field(
    a: &ClipboardItem,
    b: &ClipboardItem,
    field: SearchSortField,
) -> std::cmp::Ordering {
    // Every field uses a descending base comparison so `apply_sort_rules`
    // can treat Asc uniformly as "reverse of the natural desc order". The
    // previous mixed convention (Title/Kind ascending bases) made a user's
    // "title A→Z" (Asc) selection sort Z→A.
    match field {
        SearchSortField::CreatedAt => b.created_at_ms.cmp(&a.created_at_ms),
        // Persistence initializes missing usage times; sorting uses only the
        // stored value, even when an imported usage time predates creation.
        SearchSortField::LastUsedAt => b.last_used_at_ms.cmp(&a.last_used_at_ms),
        SearchSortField::Title => b.title.cmp(&a.title),
        SearchSortField::Size => b.size_bytes.cmp(&a.size_bytes),
        SearchSortField::Kind => b.kind.cmp(&a.kind),
        SearchSortField::Favorite => b.is_favorite.cmp(&a.is_favorite),
    }
}

pub fn apply_sort_rules(items: &mut [ClipboardItem], rules: &[SearchSortRule]) {
    if rules.is_empty() {
        return;
    }
    // Stable on purpose: when every rule key ties, the incoming order —
    // the Tantivy relevance order the search pipeline feeds in — must
    // survive as the fallback. `sort_unstable_by` permutes tied elements
    // for larger inputs, which scrambles pages and breaks that contract.
    items.sort_by(|a, b| {
        let mut ord = std::cmp::Ordering::Equal;
        for rule in rules {
            ord = cmp_by_field(a, b, rule.field);
            if rule.direction == SearchSortDirection::Asc {
                ord = ord.reverse();
            }
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        ord
    });
}

pub fn generated_clipboard_title(text: &str) -> String {
    if text.is_ascii() {
        let end = text.len().min(200);
        text[..end].to_owned()
    } else {
        text.chars().take(200).collect()
    }
}

pub fn metadata_custom_title(metadata_json: Option<&str>) -> Option<bool> {
    let value =
        metadata_json.and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())?;
    value
        .get("customTitle")
        .and_then(serde_json::Value::as_bool)
}

pub fn resolve_custom_title(title: &str, text_content: &str, metadata_json: Option<&str>) -> bool {
    metadata_custom_title(metadata_json)
        .unwrap_or_else(|| title != generated_clipboard_title(text_content))
}

pub fn set_custom_title_metadata(
    metadata_json: Option<&str>,
    custom_title: bool,
) -> Result<String, String> {
    let mut value = metadata_json
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .unwrap_or_else(|| serde_json::json!({}));

    if !value.is_object() {
        value = serde_json::json!({});
    }
    value
        .as_object_mut()
        .expect("custom-title metadata must be an object")
        .insert(
            "customTitle".to_owned(),
            serde_json::Value::Bool(custom_title),
        );
    serde_json::to_string(&value)
        .map_err(|error| format!("serialize custom title metadata: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{edited_rich_content, plain_text_html, plain_text_rtf};
    use crate::domain::{ClipboardItem, ClipboardKind};
    use crate::storage::{ClipboardRepository, Database, TextItemUpdate};

    fn rich_item(html: Option<&str>, rtf: Option<&str>) -> ClipboardItem {
        ClipboardItem {
            id: "rich".to_owned(),
            kind: ClipboardKind::Text,
            title: "rich".to_owned(),
            text_content: Some("old text".to_owned()),
            html_content: html.map(str::to_owned),
            rtf_content: rtf.map(str::to_owned),
            resource_path: None,
            preview_path: None,
            content_hash: "hash".to_owned(),
            source_app: None,
            icon_path: None,
            size_bytes: 8,
            created_at_ms: 1,
            last_used_at_ms: None,
            is_favorite: false,
            metadata_json: None,
        }
    }

    #[test]
    fn edited_rich_content_rebuilds_only_present_formats_when_text_changes() {
        let both = rich_item(Some("<b>old</b>"), Some("{\\rtf old}"));
        let (html, rtf) = edited_rich_content(&both, "new <text>");
        assert_eq!(html.as_deref(), Some("new &lt;text&gt;"));
        assert_eq!(rtf.as_deref(), Some("{\\rtf1\\ansi\\uc1 new <text>}"));

        let html_only = rich_item(Some("<b>old</b>"), None);
        let (html, rtf) = edited_rich_content(&html_only, "new text");
        assert_eq!(html.as_deref(), Some("new text"));
        assert_eq!(rtf, None);

        let plain = rich_item(None, None);
        assert_eq!(edited_rich_content(&plain, "new text"), (None, None));
    }

    #[test]
    fn edited_rich_content_keeps_original_snapshot_when_text_is_unchanged() {
        let item = rich_item(Some("<b>old</b>"), Some("{\\rtf old}"));
        assert_eq!(edited_rich_content(&item, "old text"), (None, None));
    }

    #[test]
    fn plain_text_html_escapes_markup_and_keeps_line_breaks() {
        assert_eq!(
            plain_text_html("a < b & c > d\r\nsecond line"),
            "a &lt; b &amp; c &gt; d<br>second line"
        );
    }

    #[test]
    fn edited_rich_item_keeps_format_paste_snapshot_in_storage() {
        let database = Database::open_in_memory().unwrap();
        let item = rich_item(Some("<b>old</b>"), Some("{\\rtf old}"));
        database.save_item(&item).unwrap();

        let (html, rtf) = edited_rich_content(&item, "new <text>");
        assert!(
            database
                .update_text_item(&TextItemUpdate {
                    id: "rich",
                    kind: ClipboardKind::Text,
                    title: "rich",
                    text_content: "new <text>",
                    content_hash: "hash-new",
                    size_bytes: 9,
                    custom_title: None,
                    html_content: html.as_deref(),
                    rtf_content: rtf.as_deref(),
                })
                .unwrap()
        );

        let saved = database.get_item("rich").unwrap().unwrap();
        assert_eq!(saved.text_content.as_deref(), Some("new <text>"));
        assert_eq!(saved.html_content.as_deref(), Some("new &lt;text&gt;"));
        assert_eq!(
            saved.rtf_content.as_deref(),
            Some("{\\rtf1\\ansi\\uc1 new <text>}")
        );
    }

    #[test]
    fn plain_text_rtf_escapes_controls_and_encodes_unicode() {
        let rtf = plain_text_rtf("a\\{b}\n\t你好😀");
        assert!(rtf.starts_with("{\\rtf1\\ansi\\uc1 "));
        assert!(rtf.ends_with('}'));
        assert!(rtf.contains("a\\\\\\{b\\}\\par \\tab "));
        assert!(rtf.contains("\\u20320?\\u22909?"));
        assert!(rtf.contains("\\u-10179?\\u-8704?"));
    }
}
