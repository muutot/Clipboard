//! Portable-backup metadata records carried in `metadata.jsonl` (ZIP v2) or as
//! trailing JSONL records in CLIPENC2's semantic record stream.
//!
//! Scope is deliberately narrow: completed OCR text, tag colors, auto-tag
//! rules and saved searches. Credentials, privacy/sensitive rules, custom CSS,
//! recycle-bin records and derived previews are never serialized here.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::config::{AutoTagRule, SavedSearch};
use crate::domain::{ClipboardKind, OcrResult, OcrStatus, OcrTextBlock};
use crate::storage::{ClipboardRepository, Database, OcrRepository};

pub(super) const METADATA_PREFIX: &[u8] = b"{\"clipboardBackupRecord\":\"";
pub(super) const MAX_TAG_COLORS: usize = 10_000;
const MAX_OCR_TEXT_BYTES: usize = 10_000_000;
const MAX_OCR_FIELD_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct BackupSettings {
    #[serde(default)]
    pub tag_colors: Vec<BackupTagColor>,
    #[serde(default)]
    pub auto_tag_rules: Vec<AutoTagRule>,
    #[serde(default)]
    pub saved_searches: Vec<SavedSearch>,
}

impl BackupSettings {
    fn is_empty(&self) -> bool {
        self.tag_colors.is_empty()
            && self.auto_tag_rules.is_empty()
            && self.saved_searches.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct BackupTagColor {
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct BackupOcrRecord {
    pub item_id: String,
    pub engine: String,
    pub model_version: String,
    pub language: Option<String>,
    pub full_text: String,
    pub blocks: Vec<OcrTextBlock>,
    pub image_hash: String,
    pub created_at_ms: i64,
    pub completed_at_ms: i64,
}

#[derive(Serialize)]
#[serde(
    tag = "clipboardBackupRecord",
    content = "data",
    rename_all = "camelCase"
)]
enum MetadataRecordRef<'a> {
    Settings(&'a BackupSettings),
    Ocr(&'a BackupOcrRecord),
}

#[derive(Deserialize)]
#[serde(
    tag = "clipboardBackupRecord",
    content = "data",
    rename_all = "camelCase"
)]
enum MetadataRecord {
    Settings(BackupSettings),
    Ocr(BackupOcrRecord),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ItemIdentity {
    pub kind: ClipboardKind,
    pub content_hash: String,
}

pub(super) type ItemIdentities = HashMap<String, ItemIdentity>;

#[derive(Debug, Default)]
pub(super) struct RestoreMetadata {
    pub tag_colors: Vec<(String, String)>,
    pub auto_tag_rules: Vec<AutoTagRule>,
    pub saved_searches: Vec<SavedSearch>,
    pub ocr_results: Vec<OcrResult>,
}

#[derive(Debug, Default)]
pub(super) struct BackupMetadata {
    settings: BackupSettings,
    ocr: Vec<BackupOcrRecord>,
}

impl BackupMetadata {
    pub(super) fn is_empty(&self) -> bool {
        self.settings.is_empty() && self.ocr.is_empty()
    }

    pub(super) fn visit_lines(
        &self,
        mut visit: impl FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        if !self.settings.is_empty() {
            let line = serde_json::to_vec(&MetadataRecordRef::Settings(&self.settings))
                .map_err(|error| error.to_string())?;
            visit(&line)?;
        }
        for record in &self.ocr {
            let line = serde_json::to_vec(&MetadataRecordRef::Ocr(record))
                .map_err(|error| error.to_string())?;
            visit(&line)?;
        }
        Ok(())
    }
}

pub(super) fn is_metadata_line(raw: &[u8]) -> bool {
    raw.starts_with(METADATA_PREFIX)
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn is_valid_color(color: &str) -> bool {
    let bytes = color.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

fn validate_ocr_record_shape(record: &BackupOcrRecord) -> Result<(), String> {
    if record.item_id.trim().is_empty() || record.image_hash.trim().is_empty() {
        return Err("invalid OCR record".into());
    }
    if record.engine.len() > MAX_OCR_FIELD_BYTES
        || record.model_version.len() > MAX_OCR_FIELD_BYTES
        || record
            .language
            .as_deref()
            .is_some_and(|language| language.len() > MAX_OCR_FIELD_BYTES)
    {
        return Err("OCR record field exceeds size limit".into());
    }
    if record.full_text.len() > MAX_OCR_TEXT_BYTES {
        return Err("OCR text exceeds size limit".into());
    }
    let blocks_json =
        serde_json::to_string(&record.blocks).map_err(|_| "invalid OCR blocks".to_string())?;
    if blocks_json.len() > MAX_OCR_TEXT_BYTES {
        return Err("OCR blocks exceed size limit".into());
    }
    if record.created_at_ms < 0 || record.completed_at_ms < 0 {
        return Err("OCR timestamps must not be negative".into());
    }
    Ok(())
}

/// Collect the portable subset of derived data and user preferences for a new
/// backup. Invalid or unreadable entries are skipped with a warning rather
/// than aborting the whole backup.
pub(super) fn collect(
    database: &Database,
    auto_tag_rules: &[AutoTagRule],
    saved_searches: &[SavedSearch],
) -> Result<BackupMetadata, String> {
    let tag_colors = database
        .list_active_tag_colors()
        .map_err(err)?
        .into_iter()
        .filter_map(|(name, color)| {
            let name = name.trim().to_owned();
            let color = color.trim().to_owned();
            if name.is_empty() || !is_valid_color(&color) {
                crate::log_warn!("[backup] skipping invalid tag color for {name:?}");
                return None;
            }
            Some(BackupTagColor { name, color })
        })
        .collect();

    let mut ocr = Vec::new();
    for result in database
        .list_completed_ocr_for_active_images()
        .map_err(err)?
    {
        if result.status != OcrStatus::Completed || result.error_message.is_some() {
            continue;
        }
        let Some(completed_at_ms) = result.completed_at_ms else {
            continue;
        };
        let record = BackupOcrRecord {
            item_id: result.item_id,
            engine: result.engine,
            model_version: result.model_version,
            language: result.language,
            full_text: result.full_text,
            blocks: result.blocks,
            image_hash: result.image_hash,
            created_at_ms: result.created_at_ms,
            completed_at_ms,
        };
        match validate_ocr_record_shape(&record) {
            Ok(()) => ocr.push(record),
            Err(error) => crate::log_warn!(
                "[backup] skipping OCR result for {}: {error}",
                record.item_id
            ),
        }
    }

    let mut rules: Vec<AutoTagRule> = Vec::new();
    for rule in auto_tag_rules {
        let normalized = rule.normalized();
        if crate::tags::validate_auto_tag_rules(std::slice::from_ref(&normalized)).is_ok()
            && !rules.contains(&normalized)
        {
            rules.push(normalized);
        } else {
            crate::log_warn!("[backup] skipping invalid auto-tag rule {:?}", rule.pattern);
        }
    }
    let settings = BackupSettings {
        tag_colors,
        auto_tag_rules: rules,
        saved_searches: crate::config::normalize_saved_searches(saved_searches),
    };
    Ok(BackupMetadata { settings, ocr })
}

pub(super) struct MetadataValidator {
    retain_ocr: bool,
    settings_seen: bool,
    metadata: RestoreMetadata,
    ocr_ids: HashSet<String>,
}

impl MetadataValidator {
    pub(super) fn new(retain_ocr: bool) -> Self {
        Self {
            retain_ocr,
            settings_seen: false,
            metadata: RestoreMetadata::default(),
            ocr_ids: HashSet::new(),
        }
    }

    pub(super) fn accept_line(&mut self, raw: &[u8], items: &ItemIdentities) -> Result<(), String> {
        if !raw.starts_with(METADATA_PREFIX) {
            return Err("invalid backup metadata record".into());
        }
        let record: MetadataRecord = serde_json::from_slice(raw)
            .map_err(|_| "invalid backup metadata record".to_string())?;
        match record {
            MetadataRecord::Settings(settings) => self.accept_settings(settings),
            MetadataRecord::Ocr(record) => self.accept_ocr(record, items),
        }
    }

    fn accept_settings(&mut self, settings: BackupSettings) -> Result<(), String> {
        if self.settings_seen {
            return Err("duplicate backup settings record".into());
        }
        self.settings_seen = true;
        if settings.tag_colors.len() > MAX_TAG_COLORS {
            return Err("too many backup tag colors".into());
        }
        let mut names = HashSet::new();
        let mut tag_colors = Vec::with_capacity(settings.tag_colors.len());
        for entry in settings.tag_colors {
            let name = entry.name.trim();
            let color = entry.color.trim();
            if name.is_empty() || !is_valid_color(color) {
                return Err("invalid backup tag color".into());
            }
            if !names.insert(name.to_owned()) {
                return Err("duplicate backup tag color".into());
            }
            tag_colors.push((name.to_owned(), color.to_owned()));
        }
        crate::tags::validate_auto_tag_rules(&settings.auto_tag_rules)?;
        let auto_tag_rules = settings
            .auto_tag_rules
            .iter()
            .map(AutoTagRule::normalized)
            .collect();
        let saved_searches = crate::config::validate_saved_searches(&settings.saved_searches)?;
        self.metadata.tag_colors = tag_colors;
        self.metadata.auto_tag_rules = auto_tag_rules;
        self.metadata.saved_searches = saved_searches;
        Ok(())
    }

    fn accept_ocr(
        &mut self,
        record: BackupOcrRecord,
        items: &ItemIdentities,
    ) -> Result<(), String> {
        let identity = items
            .get(&record.item_id)
            .ok_or("OCR record references a missing item")?;
        if identity.kind != ClipboardKind::Image {
            return Err("OCR record references a non-image item".into());
        }
        if record.image_hash != identity.content_hash {
            return Err("OCR record does not match its item content".into());
        }
        validate_ocr_record_shape(&record)?;
        if !self.ocr_ids.insert(record.item_id.clone()) {
            return Err("duplicate OCR record in backup".into());
        }
        if self.retain_ocr {
            self.metadata.ocr_results.push(OcrResult {
                item_id: record.item_id,
                status: OcrStatus::Completed,
                engine: record.engine,
                model_version: record.model_version,
                language: record.language,
                full_text: record.full_text,
                blocks: record.blocks,
                image_hash: record.image_hash,
                created_at_ms: record.created_at_ms,
                completed_at_ms: Some(record.completed_at_ms),
                error_message: None,
            });
        }
        Ok(())
    }

    pub(super) fn finish(self) -> RestoreMetadata {
        self.metadata
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_lines_use_the_recognizable_prefix_and_roundtrip() {
        let settings = BackupSettings {
            tag_colors: vec![BackupTagColor {
                name: "work".into(),
                color: "#ff0000".into(),
            }],
            auto_tag_rules: vec![AutoTagRule {
                pattern: "TODO".into(),
                tag: "todo".into(),
                ..AutoTagRule::default()
            }],
            saved_searches: vec![SavedSearch {
                id: "search".into(),
                name: "Work".into(),
                query: "needle".into(),
                active_filter: "text".into(),
                tag_filter: Some("work".into()),
                source_app_filter: "Editor".into(),
                date_filter: "week".into(),
                sort_rules: vec![crate::config::SavedSearchSortRule {
                    field: "createdAt".into(),
                    direction: "asc".into(),
                }],
            }],
        };
        let metadata = BackupMetadata {
            settings,
            ocr: vec![BackupOcrRecord {
                item_id: "image".into(),
                engine: "test".into(),
                model_version: "v1".into(),
                language: Some("eng".into()),
                full_text: "recognized".into(),
                blocks: vec![OcrTextBlock {
                    text: "recognized".into(),
                    confidence: 0.9,
                    left: 1,
                    top: 2,
                    width: 3,
                    height: 4,
                }],
                image_hash: "hash".into(),
                created_at_ms: 10,
                completed_at_ms: 20,
            }],
        };
        let mut items = ItemIdentities::new();
        items.insert(
            "image".into(),
            ItemIdentity {
                kind: ClipboardKind::Image,
                content_hash: "hash".into(),
            },
        );
        let mut validator = MetadataValidator::new(true);
        let mut lines = 0;
        metadata
            .visit_lines(|line| {
                assert!(line.starts_with(METADATA_PREFIX));
                validator.accept_line(line, &items)?;
                lines += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(lines, 2);
        let restored = validator.finish();
        assert_eq!(restored.tag_colors, vec![("work".into(), "#ff0000".into())]);
        assert_eq!(restored.auto_tag_rules.len(), 1);
        assert_eq!(restored.saved_searches.len(), 1);
        assert_eq!(restored.ocr_results.len(), 1);
        assert_eq!(restored.ocr_results[0].status, OcrStatus::Completed);
        assert_eq!(restored.ocr_results[0].full_text, "recognized");
    }

    #[test]
    fn validator_rejects_bad_ocr_and_settings_records() {
        let mut items = ItemIdentities::new();
        items.insert(
            "text".into(),
            ItemIdentity {
                kind: ClipboardKind::Text,
                content_hash: "hash".into(),
            },
        );
        let mut validator = MetadataValidator::new(true);
        let ocr = BackupOcrRecord {
            item_id: "text".into(),
            engine: "test".into(),
            model_version: "v1".into(),
            language: None,
            full_text: "text".into(),
            blocks: Vec::new(),
            image_hash: "hash".into(),
            created_at_ms: 1,
            completed_at_ms: 1,
        };
        let line = serde_json::to_vec(&MetadataRecordRef::Ocr(&ocr)).unwrap();
        assert!(
            validator
                .accept_line(&line, &items)
                .unwrap_err()
                .contains("non-image")
        );
        let invalid = serde_json::to_vec(&serde_json::json!({
            "clipboardBackupRecord": "settings",
            "data": {"tagColors": [{"name": "work", "color": "red"}]}
        }))
        .unwrap();
        assert!(
            validator
                .accept_line(&invalid, &items)
                .unwrap_err()
                .contains("tag color")
        );
        assert!(
            validator
                .accept_line(b"{\"id\":\"not-metadata\"}", &items)
                .unwrap_err()
                .contains("metadata record")
        );
    }
}
