mod atomic;
mod database;
mod error;
mod maintenance;
mod migrations;
mod ocr_repository;
mod paths;
mod recovery;
mod repository;
mod resource_publication;
mod schema;
mod search_repository;
mod sync_namespace;
mod sync_repository;
mod sync_run;
mod sync_state;

pub use atomic::replace_file;
pub use database::Database;
pub use error::StorageError;
pub use maintenance::RepairResult;
pub use ocr_repository::OcrRepository;
pub use paths::{
    RESOURCE_ROOT_DATABASES, RESOURCE_ROOT_LOCK, RESOURCE_ROOT_MARKER, ResourceRootRole,
    StoragePaths,
};
pub use recovery::{
    DatabaseRecoveryReport, backup_path, discard_database_backups, discard_database_quarantine,
    quarantine_search_index, recover_database_if_needed, refresh_database_backup,
    reset_search_index,
};
pub(crate) use repository::validate_clipboard_text;
pub use repository::{
    AutoTagHistoryPreview, AutoTagPhase, AutoTagProgress, ClipboardRepository, HistoryCursor,
    HistoryFilter, KindDeleteResult, KindDeleteScope, KindStorageStats, RestoreBundleSummary,
    StorageFileReferences, TagInfo, TextItemMerge, TextItemUpdate, TransactionalSaveSummary,
};
pub use search_repository::{
    SearchDocument, SearchMatchSource, SearchOperation, SearchOutboxEvent, SearchRepository,
};
pub(crate) use sync_repository::cleanup_stale_sync_snapshots;
