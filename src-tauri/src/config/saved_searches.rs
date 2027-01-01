//! Typed saved-search preferences persisted inside `general.extra.savedSearches`.
//!
//! The frontend owns the search dialog; this Rust mirror lets portable backups
//! validate and merge saved searches without trusting raw JSON.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_SAVED_SEARCHES: usize = 50;
const GROUPS: &[&str] = &[
    "all", "text", "link", "image", "file", "favorite", "deleted",
];
const DATES: &[&str] = &["all", "today", "yesterday", "week", "month"];
const SORT_FIELDS: &[&str] = &[
    "createdAt",
    "lastUsedAt",
    "title",
    "size",
    "kind",
    "favorite",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSearchSortRule {
    pub field: String,
    pub direction: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedSearch {
    pub id: String,
    pub name: String,
    pub query: String,
    pub active_filter: String,
    pub tag_filter: Option<String>,
    pub source_app_filter: String,
    pub date_filter: String,
    pub sort_rules: Vec<SavedSearchSortRule>,
}

fn bounded(value: &str, length: usize) -> String {
    value.chars().take(length).collect()
}

/// Validate persisted/backup entries with the same bounds and defaults as the
/// frontend `normalizeSavedSearches` helper.
pub fn normalize_saved_searches(entries: &[SavedSearch]) -> Vec<SavedSearch> {
    let mut result: Vec<SavedSearch> = Vec::new();
    for entry in entries {
        if result.len() >= MAX_SAVED_SEARCHES {
            break;
        }
        let id = bounded(&entry.id, 80).trim().to_owned();
        let name = bounded(&entry.name, 80).trim().to_owned();
        if id.is_empty()
            || name.is_empty()
            || result
                .iter()
                .any(|search| search.id == id || search.name == name)
        {
            continue;
        }
        let mut sort_rules: Vec<SavedSearchSortRule> = Vec::new();
        for rule in &entry.sort_rules {
            if SORT_FIELDS.contains(&rule.field.as_str())
                && (rule.direction == "asc" || rule.direction == "desc")
                && !sort_rules.iter().any(|old| old.field == rule.field)
            {
                sort_rules.push(rule.clone());
            }
        }
        if sort_rules.is_empty() {
            sort_rules.push(SavedSearchSortRule {
                field: "lastUsedAt".to_owned(),
                direction: "desc".to_owned(),
            });
        }
        let tag_filter = bounded(entry.tag_filter.as_deref().unwrap_or_default(), 256)
            .trim()
            .to_owned();
        result.push(SavedSearch {
            id,
            name,
            query: bounded(&entry.query, 4096),
            active_filter: if GROUPS.contains(&entry.active_filter.as_str()) {
                entry.active_filter.clone()
            } else {
                "all".to_owned()
            },
            tag_filter: (!tag_filter.is_empty()).then_some(tag_filter),
            source_app_filter: bounded(&entry.source_app_filter, 512),
            date_filter: if DATES.contains(&entry.date_filter.as_str()) {
                entry.date_filter.clone()
            } else {
                "all".to_owned()
            },
            sort_rules,
        });
    }
    result
}

/// Parse a stored/backup JSON value leniently, then normalize like the UI.
pub fn normalize_saved_searches_value(value: Option<&Value>) -> Vec<SavedSearch> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    let entries = items
        .iter()
        .filter_map(|item| serde_json::from_value::<SavedSearch>(item.clone()).ok())
        .collect::<Vec<_>>();
    normalize_saved_searches(&entries)
}

/// Strict backup-boundary validation: normalization must preserve every entry,
/// so empty ids/names, duplicates and over-limit lists are rejected.
pub fn validate_saved_searches(entries: &[SavedSearch]) -> Result<Vec<SavedSearch>, String> {
    if entries.len() > MAX_SAVED_SEARCHES {
        return Err("too many saved searches in backup".into());
    }
    let normalized = normalize_saved_searches(entries);
    if normalized.len() != entries.len() {
        return Err("invalid or duplicate saved search in backup".into());
    }
    Ok(normalized)
}

/// Merge local preferences first and append non-conflicting backup entries.
pub fn merge_saved_searches(local: &[SavedSearch], backup: &[SavedSearch]) -> Vec<SavedSearch> {
    let mut combined = local.to_vec();
    combined.extend(backup.iter().cloned());
    normalize_saved_searches(&combined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn search(id: &str, name: &str) -> SavedSearch {
        SavedSearch {
            id: id.into(),
            name: name.into(),
            query: "needle".into(),
            active_filter: "text".into(),
            tag_filter: Some("work".into()),
            source_app_filter: "Editor".into(),
            date_filter: "week".into(),
            sort_rules: vec![SavedSearchSortRule {
                field: "createdAt".into(),
                direction: "asc".into(),
            }],
        }
    }

    #[test]
    fn normalization_matches_frontend_defaults_and_bounds() {
        let entries: Vec<SavedSearch> = serde_json::from_value(json!([
            {
                "id": " one ",
                "name": " Work ",
                "query": "q",
                "activeFilter": "bogus",
                "tagFilter": "  tag  ",
                "sourceAppFilter": "Editor",
                "dateFilter": "bogus",
                "sortRules": [
                    {"field": "size", "direction": "desc"},
                    {"field": "size", "direction": "asc"},
                    {"field": "bogus", "direction": "asc"}
                ]
            },
            {"id": "one", "name": "duplicate id"},
            {"id": "two", "name": "Work"},
            {"id": "", "name": "empty"}
        ]))
        .unwrap();
        let normalized = normalize_saved_searches(&entries);
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].id, "one");
        assert_eq!(normalized[0].name, "Work");
        assert_eq!(normalized[0].active_filter, "all");
        assert_eq!(normalized[0].date_filter, "all");
        assert_eq!(normalized[0].tag_filter.as_deref(), Some("tag"));
        assert_eq!(normalized[0].sort_rules.len(), 1);
        assert_eq!(normalized[0].sort_rules[0].field, "size");
    }

    #[test]
    fn validation_rejects_duplicates_and_merge_keeps_local_first() {
        let local = vec![search("local", "Local")];
        let backup = vec![search("local", "Renamed"), search("backup", "Backup")];
        let merged = merge_saved_searches(&local, &backup);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].name, "Local");
        assert_eq!(merged[1].id, "backup");

        let duplicate = vec![search("a", "Same"), search("b", "Same")];
        assert!(validate_saved_searches(&duplicate).is_err());
        assert!(validate_saved_searches(&vec![search("a", "A"); 51]).is_err());
    }
}
