//! M5 file-list payload parsing (`metadata_json.files[]`).
//!
//! The released app stores file captures as camelCase JSON in `clipboard_items.metadata_json`
//! (`src-tauri/src/commands/capture/files.rs:74-127`). Older rows use `path` instead of
//! `storagePath` (`src-tauri/src/item_operations.rs:398-404`), so both keys are accepted.
//! Malformed or missing metadata is treated as an empty list, never as an error: a detail pane
//! must still open when an external tool wrote a bad JSON blob.

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileEntryWire {
    name: Option<String>,
    extension: Option<String>,
    mime_type: Option<String>,
    size_bytes: Option<u64>,
    storage_path: Option<String>,
    #[serde(alias = "path")]
    original_path: Option<String>,
    content_hash: Option<String>,
    copied: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileMetadataWire {
    files: Option<Vec<FileEntryWire>>,
}

/// One parsed file, with the display-name fallbacks the released frontend uses
/// (`src/lib/services/clipboard/mapping.ts:177-224`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub extension: String,
    pub mime_type: String,
    pub size_bytes: u64,
    /// Path Rune can preview; never logged or shown without user intent.
    pub storage_path: String,
    pub original_path: String,
    pub content_hash: String,
    pub copied: bool,
}

/// How a file capture should be presented. The released UI distinguishes a single file from a
/// multi-file selection and from a folder; deriving it here keeps the ten-type classifier and the
/// detail pane in agreement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSetKind {
    Empty,
    SingleFile,
    MultiFile,
    Folder,
}

impl FileSetKind {
    pub fn classify(entries: &[FileEntry], title: &str) -> Self {
        match entries.len() {
            0 => Self::Empty,
            1 if entries[0].extension.is_empty()
                && (title.ends_with('/') || title.ends_with('\\')) =>
            {
                Self::Folder
            }
            1 => Self::SingleFile,
            _ => Self::MultiFile,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::SingleFile => "single-file",
            Self::MultiFile => "multi-file",
            Self::Folder => "folder",
        }
    }
}

/// Parses `metadata_json`; returns an empty list for NULL, malformed JSON or no `files` key.
pub fn parse_file_entries(metadata_json: Option<&str>) -> Vec<FileEntry> {
    let Some(raw) = metadata_json else {
        return Vec::new();
    };
    let metadata: FileMetadataWire = match serde_json::from_str(raw) {
        Ok(metadata) => metadata,
        Err(_) => return Vec::new(),
    };
    metadata
        .files
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            let storage_path = entry.storage_path.unwrap_or_default();
            let original_path = entry.original_path.unwrap_or_default();
            let name = entry
                .name
                .filter(|value| !value.trim().is_empty())
                .or_else(|| file_name_from_path(&original_path))
                .or_else(|| file_name_from_path(&storage_path))
                .unwrap_or_else(|| "Unnamed file".to_owned());
            let extension = entry
                .extension
                .filter(|value| !value.trim().is_empty())
                .or_else(|| extension_from_path(&name))
                .unwrap_or_default();
            FileEntry {
                name,
                extension,
                mime_type: entry.mime_type.unwrap_or_default(),
                size_bytes: entry.size_bytes.unwrap_or(0),
                storage_path,
                original_path,
                content_hash: entry.content_hash.unwrap_or_default(),
                copied: entry.copied.unwrap_or(false),
            }
        })
        .collect()
}

fn file_name_from_path(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let name = trimmed.rsplit(['/', '\\']).next().unwrap_or("");
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}

fn extension_from_path(name: &str) -> Option<String> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (_, extension) = name.rsplit_once('.')?;
    if extension.is_empty() {
        None
    } else {
        Some(extension.to_ascii_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_current_camel_case_payload() {
        let json = r#"{"files":[
            {"name":"a.txt","extension":"txt","mimeType":"text/plain","sizeBytes":12,
             "storagePath":"C:/store/a.txt","originalPath":"C:/Users/me/a.txt",
             "contentHash":"abc","copied":true}
        ]}"#;
        let entries = parse_file_entries(Some(json));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "a.txt");
        assert_eq!(entries[0].extension, "txt");
        assert_eq!(entries[0].size_bytes, 12);
        assert_eq!(entries[0].storage_path, "C:/store/a.txt");
        assert!(entries[0].copied);
    }

    #[test]
    fn legacy_path_key_and_missing_name_are_supported() {
        let json = r#"{"files":[{"path":"D:/clip/legacy.PNG","sizeBytes":42}]}"#;
        let entries = parse_file_entries(Some(json));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].original_path, "D:/clip/legacy.PNG");
        assert_eq!(entries[0].name, "legacy.PNG");
        assert_eq!(entries[0].extension, "png");
    }

    #[test]
    fn malformed_and_missing_metadata_are_empty_not_errors() {
        assert!(parse_file_entries(None).is_empty());
        assert!(parse_file_entries(Some("not json")).is_empty());
        assert!(parse_file_entries(Some("{}")).is_empty());
        assert!(parse_file_entries(Some(r#"{"files":null}"#)).is_empty());
    }

    #[test]
    fn file_set_kind_matches_the_released_presentation_groups() {
        assert_eq!(FileSetKind::classify(&[], "anything"), FileSetKind::Empty);
        let json = r#"{"files":[{"name":"a.txt","extension":"txt"}]}"#;
        let entries = parse_file_entries(Some(json));
        assert_eq!(
            FileSetKind::classify(&entries, "a.txt"),
            FileSetKind::SingleFile
        );

        let json = r#"{"files":[{"originalPath":"C:/Users/me/My Folder/"}]}"#;
        let entries = parse_file_entries(Some(json));
        assert_eq!(
            FileSetKind::classify(&entries, "My Folder/"),
            FileSetKind::Folder
        );

        let json = r#"{"files":[
            {"name":"a.txt","extension":"txt"},{"name":"b.pdf","extension":"pdf"}
        ]}"#;
        let entries = parse_file_entries(Some(json));
        assert_eq!(
            FileSetKind::classify(&entries, "two files"),
            FileSetKind::MultiFile
        );
        assert_eq!(FileSetKind::MultiFile.as_str(), "multi-file");
    }

    #[test]
    fn folder_paths_get_a_name_without_an_extension() {
        let json = r#"{"files":[{"originalPath":"C:/Users/me/My Folder/"}]}"#;
        let entries = parse_file_entries(Some(json));
        assert_eq!(entries[0].name, "My Folder");
        assert_eq!(entries[0].extension, "");
    }
}
