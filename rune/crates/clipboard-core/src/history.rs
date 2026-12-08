//! Read-only access to the released app's clipboard history.
//!
//! M1 of `rune_adaptor.md` needs the main path (history list, search, detail) without any write
//! capability. The released SQLite file stays owned by the Tauri build; this module only ever
//! opens it with `SQLITE_OPEN_READ_ONLY` and `query_only`, so a mistake here cannot mutate a
//! user's clipboard history or its WAL.
//!
//! The query deliberately selects only columns present in both the current released schema and
//! older portable databases: the migration survey found a real profile without `html_content`
//! and `rtf_content`. Rich content is M5's problem; M1 renders text summaries.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension};

/// Where the released build keeps its database (`src-tauri/src/config/types.rs` and
/// `storage::StoragePaths`).
const DATABASE_RELATIVE_PATH: &str = "storage/database/clipboard.sqlite3";

/// One row as rendered by the M1 list. Full bodies are fetched separately for the detail pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRow {
    pub id: String,
    pub kind: String,
    pub title: String,
    /// Bounded to 2048 characters, matching the Tauri summary query.
    pub preview: String,
    pub source_app: String,
    pub is_favorite: bool,
    pub created_at_ms: i64,
    pub last_used_at_ms: i64,
    pub size_bytes: i64,
    /// Tags read from `metadata_json.tags`. The released app keeps this list in sync with the
    /// `item_tags` table, so it can be surfaced on the card row without a second query. Empty for
    /// legacy rows, malformed JSON, or rows with no tags — never an error.
    pub tags: Vec<String>,
}

/// A read-only handle to the released database. Created per query so a long-running preview never
/// holds a connection against a file the released app may be writing.
#[derive(Debug)]
pub struct HistoryReader {
    connection: Connection,
}

impl HistoryReader {
    /// Opens the database under `data_root` read-only. A missing file is reported as `Missing`
    /// rather than created: creating an empty database here would silently hide a configuration
    /// problem and could be mistaken for real history.
    pub fn open(data_root: &Path) -> Result<Self, HistoryError> {
        let path = data_root.join(DATABASE_RELATIVE_PATH);
        Self::open_file(&path)
    }

    /// Opens one explicit file read-only, for tests and for non-default layouts.
    pub fn open_file(path: &Path) -> Result<Self, HistoryError> {
        if !path.is_file() {
            return Err(HistoryError::Missing(path.display().to_string()));
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connection = Connection::open_with_flags(path, flags)
            .map_err(|error| HistoryError::Open(path.display().to_string(), error.to_string()))?;
        // Belt and braces: even a `INSERT` issued by a future edit of this module fails.
        // `busy_timeout` keeps a read-only query from failing instantly with SQLITE_BUSY when the
        // released Tauri build is writing the same file; 5s matches the released source
        // (`src-tauri/src/storage/database.rs::configure_connection`).
        connection
            .execute_batch("PRAGMA busy_timeout = 5000; PRAGMA query_only = ON;")
            .map_err(|error| HistoryError::Open(path.display().to_string(), error.to_string()))?;
        Ok(Self { connection })
    }

    /// Number of non-deleted items, matching the released CLI's `stats` output
    /// (`src-tauri/src/cli/mod.rs:181-184`) and repository query
    /// (`src-tauri/src/storage/repository/impls.rs:719-732`).
    pub fn item_count(&self) -> Result<u32, HistoryError> {
        let count: i64 = self
            .connection
            .query_row(
                "SELECT COUNT(*) FROM clipboard_items WHERE deleted = 0",
                [],
                |row| row.get(0),
            )
            .map_err(|error| HistoryError::Query(error.to_string()))?;
        u32::try_from(count).map_err(|_| {
            HistoryError::Query(format!("clipboard item count overflows u32: {count}"))
        })
    }

    /// Non-deleted rows, newest use first, with an optional case-insensitive query over title and
    /// text preview. `limit` is clamped to 1–500, matching the released build's page size cap.
    pub fn list(
        &self,
        query: Option<&str>,
        favorite_only: bool,
        limit: u32,
    ) -> Result<Vec<HistoryRow>, HistoryError> {
        self.list_filtered(query, favorite_only, None, limit)
    }

    /// Like [`Self::list`] with an optional storage-kind filter (Tauri Toolbar parity).
    pub fn list_filtered(
        &self,
        query: Option<&str>,
        favorite_only: bool,
        kind: Option<&str>,
        limit: u32,
    ) -> Result<Vec<HistoryRow>, HistoryError> {
        // The one impure boundary: capture a single instant so every phrase in this query shares
        // the same "now". `parse_relative_date` itself stays pure and receives this value.
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as i64)
            .unwrap_or(0);
        self.list_filtered_at(query, favorite_only, kind, limit, now_ms)
    }

    /// Same query as [`Self::list_filtered`] with `now_ms` injected, so relative-date tests can use
    /// a fixed instant instead of the wall clock. Keeps the UTC frame (`offset_minutes = 0`); see
    /// [`Self::list_filtered_at_offset`] for local-timezone date phrases.
    fn list_filtered_at(
        &self,
        query: Option<&str>,
        favorite_only: bool,
        kind: Option<&str>,
        limit: u32,
        now_ms: i64,
    ) -> Result<Vec<HistoryRow>, HistoryError> {
        self.list_filtered_at_offset(query, favorite_only, kind, limit, now_ms, 0)
    }

    /// Like [`Self::list_filtered_at`] with an explicit local UTC offset in minutes (east of UTC,
    /// e.g. `+480` for Asia/Shanghai), so relative-date phrases use the caller's local calendar day
    /// boundaries. `offset_minutes` is injected by the caller (main.rs): `std` cannot read the
    /// Windows local offset and this crate stays timezone-agnostic. `created_at_ms` values in the
    /// DB remain raw UTC, so the window is converted back to UTC by the date parser.
    pub fn list_filtered_at_offset(
        &self,
        query: Option<&str>,
        favorite_only: bool,
        kind: Option<&str>,
        limit: u32,
        now_ms: i64,
        offset_minutes: i64,
    ) -> Result<Vec<HistoryRow>, HistoryError> {
        let limit = limit.clamp(1, 500);
        // Whitespace-separated terms are ANDed (F10); each term matches title, text or source app
        // (F12). A term longer than three characters is expanded into overlapping trigrams by
        // `like_patterns_for_term` (the shared N-gram primitive), mirroring the release query
        // layer's `required_ngrams`; all grams stay ANDed. A `tag:name` term instead filters by tag
        // (F22). A relative-date phrase (F11) becomes a created_at_ms window and is NOT also used
        // as a LIKE term. Only escaped user input goes into params, never concatenated into SQL.
        let tokens: Vec<&str> = query
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.split_whitespace().collect())
            .unwrap_or_default();
        // Find every date phrase up front so its tokens can be removed from the LIKE list; the
        // first phrase supplies the single window applied by the query.
        let mut date_spans: Vec<(usize, usize, (i64, i64))> = Vec::new();
        let mut cursor = 0;
        while let Some((offset, count, window)) =
            find_date_phrase_at(&tokens[cursor..], now_ms, offset_minutes)
        {
            let start = cursor + offset;
            date_spans.push((start, count, window));
            cursor = start + count;
        }
        let date_window = date_spans.first().map(|(_, _, window)| *window);
        let mut terms: Vec<String> = Vec::new();
        let mut tag_terms: Vec<String> = Vec::new();
        for (index, word) in tokens.iter().enumerate() {
            if date_spans
                .iter()
                .any(|(start, count, _)| index >= *start && index < *start + *count)
            {
                continue; // consumed by the date window, not a LIKE term
            }
            if let Some(tag) = word.strip_prefix("tag:").filter(|tag| !tag.is_empty()) {
                // Tags are compared with `=` (exact), not LIKE: escaping would rewrite the
                // literal name and make tags containing `%`, `_` or `\` unfindable.
                tag_terms.push(tag.to_owned());
            } else {
                // One term may expand into several ANDed n-gram patterns; all are collected in
                // `terms`, so the existing positional numbering and AND semantics are unchanged.
                terms.extend(like_patterns_for_term(word));
            }
        }
        // An older profile may have no item_tags table; in that case tag filters are ignored
        // instead of failing at prepare time (same guard as the optional columns in detail()).
        let has_tags_table = self
            .connection
            .prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'item_tags'")
            .and_then(|mut statement| statement.exists([]))
            .unwrap_or(false);
        if !has_tags_table {
            tag_terms.clear();
        }
        // Each term gets its own positional index (?4, ?5, ...); its three columns share that
        // index. Only fixed SQL text and the index are formatted here, never user input.
        let term_sql = terms
            .iter()
            .enumerate()
            .map(|(index, _)| {
                let p = 4 + index;
                format!(
                    "(title LIKE ?{p} ESCAPE '\\' OR text_content LIKE ?{p} ESCAPE '\\' OR source_app LIKE ?{p} ESCAPE '\\')"
                )
            })
            .collect::<Vec<_>>()
            .join(" AND ");
        let term_clause = if term_sql.is_empty() {
            String::new()
        } else {
            format!("AND ({term_sql})")
        };
        // Tag terms continue the positional numbering after text terms; each gets its own EXISTS.
        let tag_sql = tag_terms
            .iter()
            .enumerate()
            .map(|(index, _)| {
                let p = 4 + terms.len() + index;
                format!(
                    "EXISTS (SELECT 1 FROM item_tags WHERE item_id = clipboard_items.id AND tag = ?{p})"
                )
            })
            .collect::<Vec<_>>()
            .join(" AND ");
        let tag_clause = if tag_sql.is_empty() {
            String::new()
        } else {
            format!("AND ({tag_sql})")
        };
        // A relative-date phrase becomes a half-open [start, end) window on created_at_ms. Its
        // two placeholders continue AFTER text and tag terms, so params are pushed in the same
        // order below.
        let date_param_start = 4 + terms.len() + tag_terms.len();
        let date_clause = match date_window {
            Some((_start, _end)) => format!(
                "AND (created_at_ms >= ?{date_param_start} AND created_at_ms < ?{})",
                date_param_start + 1
            ),
            None => String::new(),
        };

        let list_columns = list_columns(&self.column_names());
        let sql = format!(
            "SELECT {list_columns}
             FROM clipboard_items
             WHERE deleted = 0
               AND (?1 = 0 OR is_favorite = 1)
               AND (?3 IS NULL OR kind = ?3)
               {term_clause}
               {tag_clause}
               {date_clause}
             ORDER BY last_used_at_ms DESC, id DESC
             LIMIT ?2"
        );
        let mut statement = self
            .connection
            .prepare(&sql)
            .map_err(|error| HistoryError::Query(error.to_string()))?;
        let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = vec![
            Box::new(i32::from(favorite_only)), // ?1
            Box::new(i64::from(limit)),         // ?2
            Box::new(kind),                     // ?3
        ];
        for term in &terms {
            params.push(Box::new(term.clone())); // ?4, ?5, ... in term order
        }
        for tag in &tag_terms {
            params.push(Box::new(tag.clone())); // continue after text terms
        }
        if let Some((start, end)) = date_window {
            params.push(Box::new(start)); // date range start, after text + tag params
            params.push(Box::new(end)); // date range end
        }
        let rows = statement
            .query_map(
                rusqlite::params_from_iter(params.iter().map(|p| p.as_ref())),
                map_history_row,
            )
            .map_err(|error| HistoryError::Query(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| HistoryError::Query(error.to_string()))
    }

    /// Soft-deleted rows, newest deletion first — the preview's "recycle bin" view (F27).
    pub fn list_deleted(
        &self,
        query: Option<&str>,
        limit: u32,
    ) -> Result<Vec<HistoryRow>, HistoryError> {
        let limit = limit.clamp(1, 500);
        let like = query
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| format!("%{}%", escape_like(value)));
        // The released write layer orders the recycle bin by deletion time; fall back to the
        // last-use/creation time when an older or fixture schema has no `deleted_at_ms` column.
        let deleted_order = if self.column_names().contains("deleted_at_ms") {
            "COALESCE(deleted_at_ms, last_used_at_ms, created_at_ms)"
        } else {
            "COALESCE(last_used_at_ms, created_at_ms)"
        };
        let list_columns = list_columns(&self.column_names());
        let sql = format!(
            "SELECT {list_columns}
             FROM clipboard_items
             WHERE deleted = 1
               AND (?1 IS NULL OR title LIKE ?1 ESCAPE '\\' OR text_content LIKE ?1 ESCAPE '\\' OR source_app LIKE ?1 ESCAPE '\\')
             ORDER BY {deleted_order} DESC, id DESC
             LIMIT ?2"
        );
        let mut statement = self
            .connection
            .prepare(&sql)
            .map_err(|error| HistoryError::Query(error.to_string()))?;
        let rows = statement
            .query_map(rusqlite::params![like, i64::from(limit)], map_history_row)
            .map_err(|error| HistoryError::Query(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| HistoryError::Query(error.to_string()))
    }

    /// Full text of one item, for the M1 detail pane and M5 content classification.
    ///
    /// The released DB predates `html_content`/`rtf_content`; those columns are detected via
    /// `PRAGMA table_info` and read only when present, so an older profile never fails to open an
    /// item (the same lesson as the NULL-timestamp fix).
    pub fn detail(&self, id: &str) -> Result<Option<HistoryDetail>, HistoryError> {
        // One PRAGMA scan for all three optional columns instead of three separate prepares.
        let columns = self.column_names();
        let has_html_column = columns.contains("html_content");
        let has_rtf_column = columns.contains("rtf_content");
        let has_metadata_column = columns.contains("metadata_json");
        let html_expr = if has_html_column {
            "CASE WHEN html_content IS NULL THEN 0 ELSE 1 END"
        } else {
            "0"
        };
        let rtf_expr = if has_rtf_column {
            "CASE WHEN rtf_content IS NULL THEN 0 ELSE 1 END"
        } else {
            "0"
        };
        // Raw bodies travel beside the booleans so callers can clean rich text to plain text.
        // Legacy profiles without the columns yield SQL NULL -> `None`, with zero fallback: the
        // existing `has_html`/`has_rtf` classification above is unchanged.
        let html_body_expr = if has_html_column {
            "html_content"
        } else {
            "NULL"
        };
        let rtf_body_expr = if has_rtf_column {
            "rtf_content"
        } else {
            "NULL"
        };
        let metadata_expr = if has_metadata_column {
            "metadata_json"
        } else {
            "NULL"
        };
        // `size_bytes` is in the released base schema, but guard like the other optional columns
        // so a hand-edited/legacy copy without it still opens instead of failing at prepare time.
        let size_expr = if columns.contains("size_bytes") {
            "COALESCE(size_bytes, 0)"
        } else {
            "0"
        };
        let sql = format!(
            "SELECT COALESCE(title, ''), text_content, COALESCE(source_app, ''),
                    COALESCE(created_at_ms, 0), COALESCE(last_used_at_ms, 0),
                    COALESCE(kind, 'text'), COALESCE(resource_path, ''),
                    {html_expr}, {rtf_expr}, {metadata_expr}, {size_expr},
                    {html_body_expr}, {rtf_body_expr}
             FROM clipboard_items WHERE id = ?1 AND deleted = 0"
        );
        self.connection
            .query_row(&sql, [id], |row| {
                Ok(HistoryDetail {
                    title: row.get(0)?,
                    text: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    source_app: row.get(2)?,
                    created_at_ms: row.get(3)?,
                    last_used_at_ms: row.get(4)?,
                    kind: row.get(5)?,
                    resource_path: row.get(6)?,
                    has_html: row.get::<_, i32>(7)? != 0,
                    has_rtf: row.get::<_, i32>(8)? != 0,
                    metadata_json: row.get::<_, Option<String>>(9)?,
                    size_bytes: row.get::<_, i64>(10)?,
                    html_body: row.get::<_, Option<String>>(11)?,
                    rtf_body: row.get::<_, Option<String>>(12)?,
                })
            })
            .optional()
            .map_err(|error| HistoryError::Query(error.to_string()))
    }

    /// Column names of the released table, read in one PRAGMA pass. Used to keep old profiles
    /// readable without assuming `html_content`/`rtf_content`/`metadata_json` exist.
    fn column_names(&self) -> std::collections::BTreeSet<String> {
        let mut names = std::collections::BTreeSet::new();
        let Ok(mut statement) = self
            .connection
            .prepare("PRAGMA table_info(clipboard_items)")
        else {
            return names;
        };
        let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(1)) else {
            return names;
        };
        for name in rows.flatten() {
            names.insert(name);
        }
        names
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryDetail {
    pub title: String,
    pub text: String,
    pub source_app: String,
    pub created_at_ms: i64,
    pub last_used_at_ms: i64,
    /// Storage kind (`text`/`link`/`image`/`file`), used by M5 to pick a rich presentation.
    pub kind: String,
    /// Path to the stored resource for image/file items; empty for text/link.
    pub resource_path: String,
    /// Rich formats available on this row. False on legacy profiles without those columns.
    pub has_html: bool,
    pub has_rtf: bool,
    /// Raw rich payloads for plain-text cleaning (`crate::html`). `None` when the profile has no
    /// such column or the row stores no payload; `has_html`/`has_rtf` remain the presence flags.
    pub html_body: Option<String>,
    pub rtf_body: Option<String>,
    /// Raw metadata blob; parsed into file entries by `crate::file_entries`.
    pub metadata_json: Option<String>,
    /// Byte size of the stored payload (0 on legacy rows without the column).
    pub size_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryError {
    Missing(String),
    Open(String, String),
    Query(String),
}

impl std::fmt::Display for HistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(path) => write!(f, "no released database at {path}"),
            Self::Open(path, reason) => write!(f, "cannot open {path}: {reason}"),
            Self::Query(reason) => write!(f, "history query failed: {reason}"),
        }
    }
}

impl std::error::Error for HistoryError {}

/// SELECT column list shared by the live and deleted history queries. Kept next to
/// [`map_history_row`] because the positional `row.get(n)` indices there are bound to this exact
/// order — editing one place now cannot silently misalign the other. The last expression is
/// `metadata_json` when present, else `NULL`: `metadata_json` is optional on older profiles (the
/// same guard `detail()` applies), and both queries call this helper so the column list stays
/// identical and readable on any readable DB.
fn list_columns(columns: &std::collections::BTreeSet<String>) -> String {
    let metadata_expr = if columns.contains("metadata_json") {
        "metadata_json"
    } else {
        "NULL"
    };
    format!(
        "id, COALESCE(kind, ''), COALESCE(title, ''), COALESCE(substr(text_content, 1, 2048), ''), COALESCE(source_app, ''), COALESCE(is_favorite, 0), COALESCE(created_at_ms, 0), COALESCE(last_used_at_ms, 0), COALESCE(size_bytes, 0), {metadata_expr}"
    )
}

/// Shared SELECT row mapping for live and deleted history queries. Uses the same column order as
/// both `list_filtered` and `list_deleted` (via [`list_columns`]).
fn map_history_row(row: &rusqlite::Row<'_>) -> Result<HistoryRow, rusqlite::Error> {
    Ok(HistoryRow {
        id: row.get(0)?,
        kind: row.get(1)?,
        title: row.get(2)?,
        preview: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        source_app: row.get(4)?,
        is_favorite: row.get::<_, i32>(5)? != 0,
        created_at_ms: row.get(6)?,
        last_used_at_ms: row.get(7)?,
        size_bytes: row.get(8)?,
        tags: parse_tags(row.get::<_, Option<String>>(9)?.as_deref()),
    })
}

/// Parses `metadata_json.tags` into the row's tag list. Mirrors the released app's metadata shape
/// (`search_repository.rs:230`) and the detail pane's `detail_tags`: NULL, malformed JSON, a
/// non-array `tags` value, or non-string entries yield an empty list rather than a panic. Kept
/// local to `history.rs` so no other module is touched by this change.
fn parse_tags(metadata_json: Option<&str>) -> Vec<String> {
    let Some(raw) = metadata_json else {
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

/// Escape LIKE metacharacters so a user query containing `%` or `_` is matched literally.
fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Build the ANDed LIKE operands for one whitespace-free query term.
///
/// Mirrors the release query layer's `SearchQuery::required_ngrams`
/// (`src-tauri/src/search/query.rs:41-60`): a term of at most three characters stays whole so
/// adjacency is preserved, while a longer term becomes the overlapping three-character windows
/// emitted by the shared [`crate::tokenize::tokenize_ngram`] primitive. That primitive also
/// lowercases each segment, matching the release's `SearchQuery::parse`. Every returned pattern is
/// ANDed by the caller, so the existing AND-of-terms contract is untouched: terms of at most three
/// characters keep exactly the old match set, and longer terms take the release's trigram matching
/// (ASCII and CJK alike).
///
/// The caller supplies a non-empty, whitespace-free term (from `split_whitespace`); an empty input
/// yields no operands, which is equivalent to the old unconditional `%%` pattern (no filtering).
fn like_patterns_for_term(word: &str) -> Vec<String> {
    let n = word.chars().flat_map(char::to_lowercase).count().min(3);
    crate::tokenize::tokenize_ngram(word, n)
        .into_iter()
        .map(|gram| format!("%{}%", escape_like(&gram)))
        .collect()
}

// ---------------------------------------------------------------------------
// Opt-in approximate relevance ordering (F10 follow-up).
//
// HONEST BOUNDARY: the released build ranks with BM25 over a whitespace-joined N-gram index,
// while this ranker scores the three raw list columns of an ALREADY FETCHED page (≤ 500 rows).
// Neither the numeric scores nor the resulting order are guaranteed to match the release. This
// provides "a relevance ordering", NOT equivalence of F10's ranking with the released app; the
// multi-word AND semantics were already equivalent and are unchanged. Pure functions, no new
// dependency, and OFF by default at every caller.
// ---------------------------------------------------------------------------

/// Field weights for the three list columns. Title outranks the body, which outranks the source
/// app. These are heuristic constants, NOT the released BM25 term-frequency / inverse-document-
/// frequency weights: this ranker never sees the whole corpus, only the current page.
const RELEVANCE_TITLE_WEIGHT: f32 = 4.0;
const RELEVANCE_TEXT_WEIGHT: f32 = 2.0;
const RELEVANCE_SOURCE_WEIGHT: f32 = 1.0;
/// A first hit at character index 0 scores `1.0`; at index 32 it scores `0.5`, and so on. Bounded
/// and monotone, so an earlier hit always outranks a later one with the same frequency.
const RELEVANCE_POSITION_SCALE: f32 = 32.0;
/// Cap one field's term frequency so a single repeated word cannot swamp every other signal.
const RELEVANCE_TF_CAP: usize = 16;

/// Words used for approximate relevance scoring. Whitespace-split, lowercased; empty words and
/// `tag:` filters are dropped because SQL treats them as a tag predicate, not a text term. Date
/// phrases are intentionally left in: they only ever reorder rows SQL already returned, so any
/// word that matched remains harmless signal. See the boundary note above — this is NOT the
/// released BM25 tokenizer.
pub fn relevance_terms(query: Option<&str>) -> Vec<String> {
    query
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .split_whitespace()
                .filter(|word| !word.is_empty() && !word.to_ascii_lowercase().starts_with("tag:"))
                .map(str::to_lowercase)
                .collect()
        })
        .unwrap_or_default()
}

/// Score one (term, field) pair: `weight * (min(TF, 16) + 1/(1 + first_pos/32))`.
/// Both strings are lowercased first, so matching is case-insensitive. Occurrences are counted
/// non-overlapping; `first_pos` is a character index (not a byte index), so CJK text decays at the
/// same rate as Latin text. A missing term contributes exactly 0.
fn field_hit_score(haystack: &str, term: &str, weight: f32) -> f32 {
    if term.is_empty() {
        return 0.0;
    }
    let haystack = haystack.to_lowercase();
    let term = term.to_lowercase();
    let mut count = 0usize;
    let mut from = 0usize;
    while let Some(offset) = haystack[from..].find(&term) {
        count += 1;
        from += offset + term.len();
    }
    if count == 0 {
        return 0.0;
    }
    let first_byte = haystack.find(&term).unwrap_or(0);
    let first_char = haystack[..first_byte].chars().count();
    let position = 1.0 / (1.0 + first_char as f32 / RELEVANCE_POSITION_SCALE);
    weight * (count.min(RELEVANCE_TF_CAP) as f32 + position)
}

/// Approximate relevance score of one row for `terms` (normally produced by [`relevance_terms`]).
///
/// ```text
/// score = Σ_term Σ_field W_field · ( min(TF_field, 16) + 1 / (1 + first_pos_chars / 32) )
///           W_title = 4, W_text = 2, W_source = 1;  absent term in a field = 0
/// ```
///
/// Higher is more relevant. Pure: no clock, no database, no I/O. The score is local to the page
/// and is NOT comparable with the released build's BM25 score (different index, different corpus
/// statistics); see the boundary note above.
pub fn relevance_score(row: &HistoryRow, terms: &[String]) -> f32 {
    terms
        .iter()
        .map(|term| {
            field_hit_score(&row.title, term, RELEVANCE_TITLE_WEIGHT)
                + field_hit_score(&row.preview, term, RELEVANCE_TEXT_WEIGHT)
                + field_hit_score(&row.source_app, term, RELEVANCE_SOURCE_WEIGHT)
        })
        .sum()
}

/// Sort an already fetched page by descending approximate relevance. The rows arrive in the SQL
/// order (`ORDER BY last_used_at_ms DESC, id DESC` in `list_filtered_at_offset`); with
/// `base_order_preserved_for_ties = true` the stable `sort_by` keeps that recency order for equal
/// scores, so opting in never reshuffles ties. With `false` a deterministic `id` tie-break is
/// added, which makes the result independent of the incoming order for callers that need a
/// reproducible ranking. Both branches use Rust's stable sort; an empty `terms` list is a no-op.
///
/// This is an opt-in, in-page approximation — see [`relevance_score`] for the boundary.
pub fn sort_by_relevance(
    rows: &mut [HistoryRow],
    terms: &[String],
    base_order_preserved_for_ties: bool,
) {
    if terms.is_empty() {
        return;
    }
    rows.sort_by(|a, b| {
        let order = relevance_score(b, terms).total_cmp(&relevance_score(a, terms));
        if order == std::cmp::Ordering::Equal && !base_order_preserved_for_ties {
            a.id.cmp(&b.id)
        } else {
            order
        }
    });
}

/// Recognize one whitespace-delimited date phrase, returning a half-open `[start_ms, end_ms)`
/// window in raw UTC milliseconds. `now_ms` and `offset_minutes` are injected, so this is a pure
/// calculation: no system clock and no timezone database are consulted here. `offset_minutes` is
/// the caller's local UTC offset east of UTC (e.g. `+480` for Asia/Shanghai); it must be injected
/// by main.rs because `std` cannot read the Windows local offset. A fixed offset is used (no DST
/// table), matching the released build's `startOfDay`/`startOfMonth` local-calendar semantics.
///
/// Covers day, week and month phrases. `end_ms` is the start of the first excluded calendar unit,
/// which keeps every window half-open and avoids the millisecond rounding of the released
/// `endOfDay`. Month boundaries use integer civil-calendar arithmetic (epoch day 0 = 1970-01-01,
/// a Thursday); no chrono dependency is involved. The window is computed on a "pseudo-local"
/// timeline (`now_ms + offset`) and then shifted back to UTC so it can be compared directly with
/// the raw `created_at_ms` values in the database.
pub fn parse_relative_date_at(query: &str, now_ms: i64, offset_minutes: i64) -> Option<(i64, i64)> {
    const DAY_MS: i64 = 86_400_000;
    let token = query.trim().to_ascii_lowercase();
    let offset_ms = offset_minutes.saturating_mul(60_000);
    // Shift into the caller's local frame so the integer calendar below sees local midnight and
    // local month boundaries, exactly as the released JS `date-query.ts` does with `startOfDay`.
    let local_now_ms = now_ms.saturating_add(offset_ms);

    // Howard Hinnant's proleptic-Gregorian conversion, integer-only. Kept local to this function
    // so no other function in the module changes; both directions are exact over the day range
    // used here.
    fn civil_from_days(days: i64) -> (i64, i64, i64) {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097; // [0, 146096]
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
        let mut year = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
        let mp = (5 * doy + 2) / 153; // [0, 11], March-based
        let day = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
        let month = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
        if month <= 2 {
            year += 1;
        }
        (year, month, day)
    }

    fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
        let y = if month <= 2 { year - 1 } else { year };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400; // [0, 399]
        let mp = if month > 2 { month - 3 } else { month + 9 }; // [0, 11], March-based
        let doy = (153 * mp + 2) / 5 + day - 1; // [0, 365]
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
        era * 146_097 + doe - 719_468
    }

    // First instant of a month in the local frame. Working on (year, month) pairs makes the
    // December/January rollover and short months (e.g. March 31 -> February 1) need no special
    // casing, unlike subtracting a fixed number of days.
    let first_of_month = |year: i64, month: i64| days_from_civil(year, month, 1) * DAY_MS;
    let today_start = local_now_ms.div_euclid(DAY_MS) * DAY_MS;
    let (year, month, _) = civil_from_days(local_now_ms.div_euclid(DAY_MS));
    let this_month_start = first_of_month(year, month);
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let next_month_start = first_of_month(next_year, next_month);
    let (prev_year, prev_month) = if month == 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    };
    let last_month_start = first_of_month(prev_year, prev_month);

    // Compute the window in the local frame, then convert both bounds back to raw UTC.
    let (start_local, end_local) = match token.as_str() {
        "今天" | "today" => (today_start, today_start + DAY_MS),
        "昨天" | "yesterday" => (today_start - DAY_MS, today_start),
        "本周" | "这周" | "this week" => {
            // 1970-01-01 was a Thursday. Shifting the epoch day by 3 makes weekday 0 = Monday, so
            // `rem_euclid(7)` is the number of whole days since this week's Monday.
            let days_since_monday = (local_now_ms.div_euclid(DAY_MS) + 3).rem_euclid(7);
            let week_start = today_start - days_since_monday * DAY_MS;
            (week_start, today_start + DAY_MS)
        }
        "上周" | "last week" => {
            let days_since_monday = (local_now_ms.div_euclid(DAY_MS) + 3).rem_euclid(7);
            let last_week_start = today_start - (days_since_monday + 7) * DAY_MS;
            (last_week_start, last_week_start + 7 * DAY_MS)
        }
        "本月" | "这个月" | "this month" => (this_month_start, next_month_start),
        "上月" | "上个月" | "last month" => (last_month_start, this_month_start),
        _ => return None,
    };
    Some((
        start_local.saturating_sub(offset_ms),
        end_local.saturating_sub(offset_ms),
    ))
}

/// UTC-frame wrapper for [`parse_relative_date_at`] (offset = 0). Kept for existing callers and
/// tests; use the `_at` variant when the caller knows the local UTC offset.
pub fn parse_relative_date(query: &str, now_ms: i64) -> Option<(i64, i64)> {
    parse_relative_date_at(query, now_ms, 0)
}

/// Locate the first date phrase in `tokens`, if any, using the caller's local UTC offset. Two-word
/// English phrases ("this week" / "last week" / "this month" / "last month") are joined here before
/// lookup so their tokens are consumed together. The join is deliberately narrow: only a known
/// `this`/`last` + `week`/`month` pair is recognized, so ordinary words are still left for LIKE.
fn find_date_phrase_at(
    tokens: &[&str],
    now_ms: i64,
    offset_minutes: i64,
) -> Option<(usize, usize, (i64, i64))> {
    for (index, first) in tokens.iter().enumerate() {
        let first_lower = first.to_ascii_lowercase();
        if matches!(first_lower.as_str(), "this" | "last")
            && let Some(second) = tokens.get(index + 1)
        {
            let second_lower = second.to_ascii_lowercase();
            if matches!(second_lower.as_str(), "week" | "month") {
                let phrase = format!("{first_lower} {second_lower}");
                if let Some(window) = parse_relative_date_at(&phrase, now_ms, offset_minutes) {
                    return Some((index, 2, window));
                }
            }
        }
        if let Some(window) = parse_relative_date_at(first, now_ms, offset_minutes) {
            return Some((index, 1, window));
        }
    }
    None
}

/// UTC-frame wrapper for [`find_date_phrase_at`] (offset = 0). Kept for existing tests.
#[cfg(test)]
fn find_date_phrase(tokens: &[&str], now_ms: i64) -> Option<(usize, usize, (i64, i64))> {
    find_date_phrase_at(tokens, now_ms, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(
        tag: &str,
        rows: &[(&str, &str, &str, i64, bool)],
    ) -> (std::path::PathBuf, Connection) {
        let directory = crate::test_support::scratch(tag);
        let directory = directory.join("storage").join("database");
        std::fs::create_dir_all(&directory).expect("create storage dir");
        let path = directory.join("clipboard.sqlite3");
        let connection = Connection::open(&path).expect("open fixture");
        connection
            .execute_batch(
                "CREATE TABLE clipboard_items (
                    id TEXT PRIMARY KEY, kind TEXT NOT NULL, title TEXT,
                    text_content TEXT, resource_path TEXT, source_app TEXT, size_bytes INTEGER,
                    created_at_ms INTEGER, last_used_at_ms INTEGER,
                    is_favorite INTEGER DEFAULT 0, deleted INTEGER DEFAULT 0
);
                  CREATE TABLE item_tags (
                      item_id TEXT NOT NULL, tag TEXT NOT NULL,
                      PRIMARY KEY (item_id, tag)
                  );",
            )
            .expect("create fixture table");
        for (id, title, text, used, favorite) in rows {
            connection
                .execute(
                    "INSERT INTO clipboard_items
                     (id, kind, title, text_content, source_app, size_bytes, created_at_ms, last_used_at_ms, is_favorite, deleted)
                     VALUES (?1, 'text', ?2, ?3, 'fixture', 12, ?4, ?4, ?5, 0)",
                    rusqlite::params![id, title, text, used, i32::from(*favorite)],
                )
                .expect("insert fixture row");
        }
        (
            directory
                .parent()
                .and_then(|p| p.parent())
                .expect("data root")
                .to_path_buf(),
            connection,
        )
    }

    #[test]
    fn detail_returns_rich_bodies_and_falls_back_to_none_on_legacy_schema() {
        let (root, connection) =
            fixture("detail-rich", &[("rich", "Rich", "plain body", 300, false)]);

        // Legacy profile: no html/rtf columns at all. Detail must still open with zero fallback.
        let reader = HistoryReader::open(&root).expect("open legacy read-only");
        let legacy = reader
            .detail("rich")
            .expect("legacy detail")
            .expect("row exists");
        assert!(!legacy.has_html && !legacy.has_rtf);
        assert!(legacy.html_body.is_none() && legacy.rtf_body.is_none());
        drop(reader);

        // Current profile: add the two columns and store raw payloads on the same row.
        connection
            .execute_batch(
                "ALTER TABLE clipboard_items ADD COLUMN html_content TEXT;
                 ALTER TABLE clipboard_items ADD COLUMN rtf_content TEXT;",
            )
            .expect("add rich columns");
        connection
            .execute(
                "UPDATE clipboard_items SET html_content = ?1, rtf_content = ?2 WHERE id = 'rich'",
                rusqlite::params!["<p>Hello <b>rich</b></p>", r"{\rtf1 Hello rich}"],
            )
            .expect("store rich payloads");
        let reader = HistoryReader::open(&root).expect("reopen read-only");
        let detail = reader.detail("rich").expect("detail").expect("row exists");
        assert!(detail.has_html && detail.has_rtf);
        assert_eq!(
            detail.html_body.as_deref(),
            Some("<p>Hello <b>rich</b></p>")
        );
        assert_eq!(detail.rtf_body.as_deref(), Some(r"{\rtf1 Hello rich}"));
        assert_eq!(detail.text, "plain body", "text is the stored plain body");
        drop(reader);

        // NULL payload: presence flags stay false and bodies stay None (malformed/empty input).
        connection
            .execute(
                "UPDATE clipboard_items SET html_content = NULL, rtf_content = NULL WHERE id = 'rich'",
                [],
            )
            .expect("clear rich payloads");
        let reader = HistoryReader::open(&root).expect("reopen after clear");
        let cleared = reader.detail("rich").expect("detail").expect("row exists");
        assert!(!cleared.has_html && !cleared.has_rtf);
        assert!(cleared.html_body.is_none() && cleared.rtf_body.is_none());
        drop(connection);
    }

    #[test]
    fn parse_tags_reads_released_metadata_shape_and_tolerates_bad_json() {
        assert_eq!(
            parse_tags(Some(r#"{"tags":["work","urgent"]}"#)),
            vec!["work", "urgent"]
        );
        // Empty names and non-string entries are dropped, order is preserved.
        assert_eq!(
            parse_tags(Some(r#"{"tags":["", "work", 7, null, "home"]}"#)),
            vec!["work", "home"]
        );
        // No panic on NULL, malformed JSON, a non-object blob or a non-array `tags` value.
        assert!(parse_tags(None).is_empty());
        assert!(parse_tags(Some("not json")).is_empty());
        assert!(parse_tags(Some("[]")).is_empty());
        assert!(parse_tags(Some(r#"{"tags":"work"}"#)).is_empty());
        assert!(parse_tags(Some(r#"{"files":[]}"#)).is_empty());
    }

    #[test]
    fn list_rows_carry_tags_and_legacy_db_without_metadata_column_stays_readable() {
        let (root, connection) = fixture(
            "row-tags",
            &[
                ("tagged", "Alpha", "body", 300, false),
                ("plain", "Beta", "body", 200, false),
            ],
        );
        // The fixture intentionally has no `metadata_json` column (an older profile). One shared
        // list_columns() with a guarded NULL expression must still map both list queries.
        let reader = HistoryReader::open(&root).expect("open legacy read-only");
        let rows = reader.list(None, false, 100).expect("legacy list");
        assert!(rows.iter().all(|row| row.tags.is_empty()));
        assert_eq!(
            reader
                .list_deleted(None, 100)
                .expect("legacy deleted list")
                .len(),
            0
        );

        // Add the released column and metadata: only the tagged row gets a `tags` array.
        connection
            .execute(
                "ALTER TABLE clipboard_items ADD COLUMN metadata_json TEXT",
                [],
            )
            .expect("add metadata column");
        connection
            .execute(
                "UPDATE clipboard_items SET metadata_json = ?1 WHERE id = 'tagged'",
                rusqlite::params![r#"{"tags":["work","urgent"]}"#],
            )
            .expect("set tagged metadata");
        connection
            .execute(
                "UPDATE clipboard_items SET metadata_json = ?1 WHERE id = 'plain'",
                rusqlite::params!["not json"],
            )
            .expect("set malformed metadata");
        // Reopen so the reader's connection sees the schema change on this scratch DB.
        drop(reader);
        let reader = HistoryReader::open(&root).expect("reopen read-only");
        let rows = reader.list(None, false, 100).expect("list with tags");
        let by_id = |id: &str| rows.iter().find(|row| row.id == id).expect("row exists");
        assert_eq!(by_id("tagged").tags, vec!["work", "urgent"]);
        assert!(
            by_id("plain").tags.is_empty(),
            "malformed JSON is not a panic"
        );
        drop(connection);
    }

    #[test]
    fn parse_relative_date_yesterday_window_boundaries() {
        const DAY_MS: i64 = 86_400_000;
        // 2026-08-25T00:00:00Z is a Tuesday. Fixing an exact UTC midnight keeps the expected
        // window free of DST/offset ambiguity (the injected frame is the caller's choice).
        let now_ms = 1_787_616_000_000;
        assert_eq!(
            parse_relative_date("昨天", now_ms),
            Some((now_ms - DAY_MS, now_ms))
        );
        assert_eq!(
            parse_relative_date("yesterday", now_ms),
            Some((now_ms - DAY_MS, now_ms))
        );
        let (start, end) = parse_relative_date("yesterday", now_ms).expect("yesterday window");
        assert_eq!(end - start, DAY_MS);
        // The upper bound is exclusive.
        assert_eq!(end, now_ms);
    }

    #[test]
    fn parse_relative_date_at_plus_480_shifts_local_calendar_window() {
        const DAY_MS: i64 = 86_400_000;
        const OFFSET_MINUTES: i64 = 480; // Asia/Shanghai, UTC+8
        let offset_ms = OFFSET_MINUTES * 60_000;
        // 2026-08-25T04:00:00Z == 2026-08-25 12:00 local at UTC+8. The previous UTC-midnight test
        // instant was 1_787_616_000_000; four hours later sits in the *same* local calendar day.
        let now_ms = 1_787_616_000_000 + 4 * 3_600_000;

        // Old UTC-frame wrapper: calendar day starts at 2026-08-25T00:00Z.
        let (utc_start, utc_end) = parse_relative_date("today", now_ms).expect("UTC today");
        assert_eq!(utc_start, 1_787_616_000_000);
        assert_eq!(utc_end, utc_start + DAY_MS);

        // UTC+8 frame: local midnight is 2026-08-25T00:00+08 == 2026-08-24T16:00Z, exactly 8h
        // earlier than the UTC-frame start. This is the semantic fix for F11.
        let (local_start, local_end) =
            parse_relative_date_at("today", now_ms, OFFSET_MINUTES).expect("local today");
        assert_eq!(local_start, utc_start - offset_ms);
        assert_eq!(local_end, utc_end - offset_ms);
        assert_eq!(local_end - local_start, DAY_MS);
        assert_ne!(
            local_start, utc_start,
            "+480 window must differ from UTC window"
        );

        // "昨天"/"yesterday" shifts by the same 8 hours and stays half-open.
        let (local_yday_start, local_yday_end) =
            parse_relative_date_at("昨天", now_ms, OFFSET_MINUTES).expect("local yesterday");
        assert_eq!(local_yday_start, local_start - DAY_MS);
        assert_eq!(local_yday_end, local_start);
        let (utc_yday_start, utc_yday_end) =
            parse_relative_date("yesterday", now_ms).expect("UTC yesterday");
        assert_eq!(local_yday_start, utc_yday_start - offset_ms);
        assert_eq!(local_yday_end, utc_yday_end - offset_ms);

        // offset = 0 must reproduce the old wrapper exactly (backward compatibility).
        assert_eq!(
            parse_relative_date_at("今天", now_ms, 0),
            parse_relative_date("今天", now_ms)
        );
    }

    #[test]
    fn list_filtered_at_offset_applies_local_window_to_created_at() {
        const DAY_MS: i64 = 86_400_000;
        const OFFSET_MINUTES: i64 = 480;
        let offset_ms = OFFSET_MINUTES * 60_000;
        let now_ms = 1_787_616_000_000 + 4 * 3_600_000; // 2026-08-25 12:00 local (UTC+8)
        // Local "today" window in UTC: [Aug24 16:00Z, Aug25 16:00Z).
        // UTC "today" window:            [Aug25 00:00Z, Aug26 00:00Z).
        let local_only = now_ms - 6 * 3_600_000; // Aug24 22:00Z -> local today, not UTC today
        let utc_only = now_ms + 13 * 3_600_000; // Aug25 17:00Z -> UTC today, not local today
        let in_both = now_ms; // Aug25 04:00Z -> in both windows
        assert!(local_only >= 1_787_616_000_000 - offset_ms && local_only < now_ms);
        assert!(utc_only >= 1_787_616_000_000 && utc_only < now_ms + DAY_MS);

        let (root, connection) = fixture(
            "tz-filter",
            &[
                ("local-only", "alpha note", "body", local_only, false),
                ("utc-only", "alpha note", "body", utc_only, false),
                ("in-both", "alpha note", "body", in_both, false),
            ],
        );
        let reader = HistoryReader::open(&root).expect("open read-only");

        // With the caller-injected +480 offset, only rows in the local calendar day survive.
        let ids: Vec<String> = reader
            .list_filtered_at_offset(Some("今天"), false, None, 100, now_ms, OFFSET_MINUTES)
            .expect("local today query")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["in-both", "local-only"]);

        // With offset 0 the old UTC-frame semantics are preserved.
        let ids: Vec<String> = reader
            .list_filtered_at_offset(Some("今天"), false, None, 100, now_ms, 0)
            .expect("UTC today query")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["utc-only", "in-both"]);
        drop(connection);
    }

    #[test]
    fn parse_relative_date_today_and_last_week() {
        const DAY_MS: i64 = 86_400_000;
        // Midday keeps the window independent of whether `today_start` rounds down from midnight.
        let now_ms = 1_787_616_000_000 + 12 * 3_600_000; // 2026-08-25 12:00Z, Tuesday
        let today_start = now_ms - 12 * 3_600_000;
        assert_eq!(
            parse_relative_date("今天", now_ms),
            Some((today_start, today_start + DAY_MS))
        );
        assert_eq!(
            parse_relative_date("TODAY", now_ms),
            Some((today_start, today_start + DAY_MS))
        );
        // Tuesday: "this week" is Mon 2026-08-24 .. Tue 2026-08-26 (exclusive); last week is the
        // seven days before it, Mon 2026-08-17 .. Mon 2026-08-24 (exclusive).
        let (this_start, this_end) = parse_relative_date("本周", now_ms).expect("this week");
        assert_eq!(this_start, today_start - DAY_MS);
        assert_eq!(this_end, today_start + DAY_MS);
        let (last_start, last_end) = parse_relative_date("上周", now_ms).expect("last week");
        assert_eq!(last_start, today_start - 8 * DAY_MS);
        assert_eq!(last_end, this_start);
        assert_eq!(
            parse_relative_date("last week", now_ms),
            Some((last_start, last_end))
        );
        assert_eq!(parse_relative_date("unknown", now_ms), None);
    }

    #[test]
    fn parse_relative_date_month_windows_are_half_open() {
        // Freeze 2026-08-25 12:00Z. Month windows are UTC-calendar-aligned in the injected frame:
        // August = [2026-08-01, 2026-09-01), July = [2026-07-01, 2026-08-01).
        let now_ms = 1_787_659_200_000;
        let august = (1_785_542_400_000, 1_788_220_800_000);
        let july = (1_782_864_000_000, 1_785_542_400_000);
        for phrase in ["本月", "这个月", "this month", "THIS MONTH"] {
            assert_eq!(
                parse_relative_date(phrase, now_ms),
                Some(august),
                "phrase {phrase:?} must resolve to this month"
            );
        }
        for phrase in ["上月", "上个月", "last month", "LAST MONTH"] {
            assert_eq!(
                parse_relative_date(phrase, now_ms),
                Some(july),
                "phrase {phrase:?} must resolve to last month"
            );
        }
        // Half-open boundaries: a window's start equals the previous window's excluded end,
        // and no phrase has a millisecond-rounded end-of-month tail. "this month" ends at
        // Sep 1, "last month" ends at Aug 1, so their ends are NOT equal — the shared
        // boundary is august.0 (Aug 1) == july.1 (Aug 1).
        assert_eq!(august.0, july.1);
        assert_eq!(august.1 - august.0, 31 * 86_400_000);
        assert_eq!(july.1 - july.0, 31 * 86_400_000);
        // Keep day/week phrases stable alongside the new month ones.
        let (week_start, week_end) = parse_relative_date("本周", now_ms).expect("this week");
        assert!(week_start >= august.0 && week_end <= august.1);
    }

    #[test]
    fn parse_relative_date_month_rollover_and_short_months() {
        // March 31 in a 31-day month must not slide last month into March (the released TS code
        // normalizes with setDate(1) for the same reason).
        let now_ms = 1_774_958_400_000; // 2026-03-31 12:00Z
        assert_eq!(
            parse_relative_date("上月", now_ms),
            Some((1_769_904_000_000, 1_772_323_200_000))
        ); // February 1 .. March 1 (28 days)
        assert_eq!(
            parse_relative_date("本月", now_ms),
            Some((1_772_323_200_000, 1_775_001_600_000))
        ); // March 1 .. April 1

        // December -> January and January -> previous December year rollover.
        let december = 1_797_292_800_000; // 2026-12-15 00:00Z
        assert_eq!(
            parse_relative_date("this month", december),
            Some((1_796_083_200_000, 1_798_761_600_000))
        ); // 2026-12-01 .. 2027-01-01
        let january = 1_768_435_200_000; // 2026-01-15 00:00Z
        assert_eq!(
            parse_relative_date("last month", january),
            Some((1_764_547_200_000, 1_767_225_600_000))
        ); // 2025-12-01 .. 2026-01-01

        // Leap February: 29 days, and last month is January.
        let leap = 1_709_208_000_000; // 2024-02-29 12:00Z
        assert_eq!(
            parse_relative_date("本月", leap),
            Some((1_706_745_600_000, 1_709_251_200_000))
        );
        assert_eq!(
            parse_relative_date("上月", leap),
            Some((1_704_067_200_000, 1_706_745_600_000))
        );
    }

    #[test]
    fn find_date_phrase_consumes_two_word_month_phrases() {
        let now_ms = 1_787_659_200_000; // 2026-08-25 12:00Z
        let august = (1_785_542_400_000, 1_788_220_800_000);
        let july = (1_782_864_000_000, 1_785_542_400_000);
        // "this month" / "last month" are two tokens: both are consumed as one window so neither
        // word leaks into the LIKE terms, and existing week behaviour is unchanged.
        assert_eq!(
            find_date_phrase(&["this", "month", "notes"], now_ms),
            Some((0, 2, august))
        );
        assert_eq!(
            find_date_phrase(&["LAST", "MONTH", "notes"], now_ms),
            Some((0, 2, july))
        );
        assert_eq!(
            find_date_phrase(&["notes", "this", "week"], now_ms),
            Some((
                1,
                2,
                parse_relative_date("this week", now_ms).expect("week")
            ))
        );
        // One-token Chinese phrases still resolve at span 1.
        assert_eq!(
            find_date_phrase(&["本月", "notes"], now_ms),
            Some((0, 1, august))
        );
        // An ordinary two-word pair is not mistaken for a date phrase.
        assert_eq!(find_date_phrase(&["this", "note"], now_ms), None);
    }

    #[test]
    fn month_phrases_filter_created_at_in_sql() {
        let now_ms = 1_787_659_200_000; // 2026-08-25 12:00Z, inside August
        let (root, connection) = fixture(
            "month-filter",
            &[
                ("this", "alpha note", "body", now_ms, false),
                // 2026-08-01 00:00Z inclusive lower bound.
                ("edge-start", "alpha note", "body", 1_785_542_400_000, false),
                // 2026-07-31 23:59Z: last month, excluded from "this month".
                ("last", "alpha note", "body", 1_785_542_399_000, false),
                // 2026-09-01 00:00Z: exclusive upper bound.
                ("next", "alpha note", "body", 1_788_220_800_000, false),
            ],
        );
        let reader = HistoryReader::open(&root).expect("open read-only");

        let ids: Vec<String> = reader
            .list_filtered_at(Some("this month alpha"), false, None, 100, now_ms)
            .expect("this month query")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(
            ids,
            vec!["this", "edge-start"],
            "August window [start, end)"
        );

        let ids: Vec<String> = reader
            .list_filtered_at(Some("上月 alpha"), false, None, 100, now_ms)
            .expect("last month query")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["last"], "July window excludes August start");
        drop(connection);
    }

    #[test]
    fn date_phrase_filters_created_at_and_keeps_text_terms() {
        const DAY_MS: i64 = 86_400_000;
        let now_ms = 1_787_616_000_000; // 2026-08-25 00:00Z
        let (root, connection) = fixture(
            "date-filter",
            &[
                ("today", "alpha note", "body", now_ms, false),
                ("yesterday", "alpha note", "body", now_ms - DAY_MS, false),
                ("older", "alpha note", "body", now_ms - 2 * DAY_MS, false),
            ],
        );
        let reader = HistoryReader::open(&root).expect("open read-only");

        // A plain query does not trigger any date window.
        let ids: Vec<String> = reader
            .list_filtered_at(Some("alpha"), false, None, 100, now_ms)
            .expect("plain query")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["today", "yesterday", "older"]);

        // "yesterday" alone: only the row in [start, end) survives. The phrase is not treated as a
        // LIKE term, so it need not appear in any row text.
        let ids: Vec<String> = reader
            .list_filtered_at(Some("yesterday"), false, None, 100, now_ms)
            .expect("date query")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["yesterday"], "date phrase filters created_at_ms");

        // Date phrase plus an ordinary word: both conditions are ANDed.
        let ids: Vec<String> = reader
            .list_filtered_at(Some("yesterday alpha"), false, None, 100, now_ms)
            .expect("combined query")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["yesterday"], "date + text terms are ANDed");
        drop(connection);
    }

    #[test]
    fn item_count_counts_only_live_rows() {
        let (root, connection) = fixture(
            "item-count",
            &[
                ("a", "Alpha", "one", 100, false),
                ("b", "Beta", "two", 200, true),
            ],
        );
        connection
            .execute(
                "INSERT INTO clipboard_items
                 (id, kind, title, text_content, source_app, size_bytes, created_at_ms, last_used_at_ms, deleted)
                 VALUES ('gone', 'text', 'deleted', 'body', 'fixture', 1, 300, 300, 1)",
                [],
            )
            .expect("insert deleted fixture row");
        let reader = HistoryReader::open(&root).expect("open read-only");
        assert_eq!(reader.item_count().expect("count"), 2);
        drop(connection);
    }

    #[test]
    fn item_count_is_zero_for_an_empty_database() {
        let (root, _connection) = fixture("item-count-empty", &[]);
        let reader = HistoryReader::open(&root).expect("open read-only");
        assert_eq!(reader.item_count().expect("count"), 0);
    }

    #[test]
    fn reads_live_rows_newest_first() {
        let (root, _connection) = fixture(
            "order",
            &[
                ("a", "Alpha", "first", 100, false),
                ("b", "Beta", "second", 300, false),
                ("c", "Gamma", "third", 200, true),
            ],
        );
        let reader = HistoryReader::open(&root).expect("open read-only");
        let rows = reader.list(None, false, 100).expect("list");
        let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "c", "a"]);
        assert_eq!(rows[0].preview, "second");
        assert!(rows[1].is_favorite);
    }

    #[test]
    fn search_matches_title_and_text_but_escapes_like_metacharacters() {
        let (root, _connection) = fixture(
            "search",
            &[
                ("a", "Alpha report", "plain text", 100, false),
                ("b", "Other", "100% done", 200, false),
            ],
        );
        let reader = HistoryReader::open(&root).expect("open read-only");
        let by_title = reader
            .list(Some("alpha"), false, 100)
            .expect("search title");
        assert_eq!(by_title.len(), 1);
        assert_eq!(by_title[0].id, "a");

        let by_text = reader.list(Some("100%"), false, 100).expect("search text");
        assert_eq!(
            by_text.len(),
            1,
            "a literal percent must not act as a wildcard"
        );
        assert_eq!(by_text[0].id, "b");
    }

    #[test]
    fn like_patterns_for_term_feeds_ngram_output_into_the_query() {
        // A term of at most three characters stays whole: the primitive returns one window,
        // which becomes the single LIKE operand (lowercased as in the release query layer;
        // SQLite already folds ASCII case, so the match set is unchanged).
        assert_eq!(like_patterns_for_term("abc"), vec!["%abc%".to_owned()]);
        assert_eq!(like_patterns_for_term("中文"), vec!["%中文%".to_owned()]);

        // Longer terms take the primitive's overlapping trigrams; each gram becomes a separate
        // ANDed operand, matching `SearchQuery::required_ngrams` in the release build.
        assert_eq!(
            like_patterns_for_term("Alpha"),
            vec!["%alp%".to_owned(), "%lph%".to_owned(), "%pha%".to_owned()]
        );
        assert_eq!(
            like_patterns_for_term("中国人民"),
            vec!["%中国人%".to_owned(), "%国人民%".to_owned()]
        );
        // LIKE metacharacters are escaped inside each gram, never concatenated into SQL text.
        assert_eq!(
            like_patterns_for_term("100%"),
            vec!["%100%".to_owned(), "%00\\%%".to_owned()]
        );
    }

    #[test]
    fn long_cjk_query_uses_ngram_expansion_on_the_live_search_path() {
        let (root, _connection) = fixture(
            "ngram-live",
            &[
                ("whole", "中国人民", "body", 300, false),
                ("split", "中国人 国人民", "body", 200, false),
                ("other", "其他内容", "body", 100, false),
            ],
        );
        let reader = HistoryReader::open(&root).expect("open read-only");
        // "split" holds both trigrams but not the four-character substring, so it is returned
        // only because `like_patterns_for_term` fed tokenize_ngram's grams into the real query.
        let ids: Vec<String> = reader
            .list(Some("中国人民"), false, 100)
            .expect("ngram search")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["whole", "split"]);
    }

    #[test]
    fn short_term_search_results_are_unchanged_after_ngram_wiring() {
        // Same fixture and queries as `search_matches_title_and_text_but_escapes_like_metacharacters`:
        // both terms below now flow through the tokenizer, yet must keep the old result set.
        let (root, _connection) = fixture(
            "ngram-no-regression",
            &[
                ("a", "Alpha report", "plain text", 100, false),
                ("b", "Other", "100% done", 200, false),
            ],
        );
        let reader = HistoryReader::open(&root).expect("open read-only");
        let ids = |query: &str| {
            reader
                .list(Some(query), false, 100)
                .expect("search")
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("alpha"), vec!["a"]);
        assert_eq!(ids("100%"), vec!["b"], "LIKE metacharacters stay escaped");
        assert!(ids("missing").is_empty());
    }

    #[test]
    fn favorite_filter_and_deleted_rows_are_honoured() {
        let (root, connection) = fixture(
            "filters",
            &[
                ("a", "Alpha", "one", 100, false),
                ("b", "Beta", "two", 200, true),
            ],
        );
        connection
            .execute("UPDATE clipboard_items SET deleted = 1 WHERE id = 'a'", [])
            .expect("mark deleted");
        let reader = HistoryReader::open(&root).expect("open read-only");

        assert_eq!(reader.list(None, false, 100).expect("list").len(), 1);
        assert_eq!(reader.list(None, true, 100).expect("favorites").len(), 1);
        assert_eq!(
            reader
                .list(Some("Alpha"), false, 100)
                .expect("deleted search")
                .len(),
            0
        );
    }

    #[test]
    fn tag_prefix_filters_by_tag_without_a_tag_ui() {
        let (root, connection) = fixture(
            "tag-search",
            &[
                ("a", "alpha notes", "body", 300, false),
                ("b", "alpha report", "body", 200, false),
            ],
        );
        connection
            .execute_batch(
                "INSERT INTO item_tags (item_id, tag) VALUES ('a', 'work'), ('b', 'home');",
            )
            .expect("insert tags");
        let reader = HistoryReader::open(&root).expect("open read-only");
        let ids: Vec<String> = reader
            .list_filtered(Some("tag:work"), false, None, 100)
            .expect("tag search")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["a"], "tag: prefix filters by tag");

        // A text term and a tag term can be combined (AND).
        let ids: Vec<String> = reader
            .list_filtered(Some("alpha tag:home"), false, None, 100)
            .expect("combined")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["b"]);
        drop(connection);
    }

    #[test]
    fn tag_search_matches_literal_special_characters() {
        let (root, connection) = fixture("tag-special", &[("a", "alpha", "body", 100, false)]);
        connection
            .execute(
                "INSERT INTO item_tags (item_id, tag) VALUES ('a', 'a_b'), ('a', '100%'), ('a', 'back\\slash');",
                [],
            )
            .expect("insert special tags");
        let reader = HistoryReader::open(&root).expect("open read-only");
        for tag in ["a_b", "100%", "back\\slash"] {
            let query = format!("tag:{tag}");
            assert_eq!(
                reader
                    .list_filtered(Some(&query), false, None, 100)
                    .expect("tag search")
                    .len(),
                1,
                "literal tag {tag:?} must match without LIKE escaping"
            );
        }
        drop(connection);
    }

    #[test]
    fn deleted_rows_form_a_recycle_bin_view() {
        let (root, connection) =
            fixture("recycle-bin", &[("live", "live row", "body", 300, false)]);
        connection
            .execute(
                "INSERT INTO clipboard_items
                 (id, kind, title, text_content, source_app, size_bytes, created_at_ms, last_used_at_ms, deleted)
                 VALUES ('gone', 'text', 'deleted row', 'old body', 'fixture', 8, 200, 200, 1)",
                [],
            )
            .expect("insert deleted fixture row");
        let reader = HistoryReader::open(&root).expect("open read-only");
        let live: Vec<String> = reader
            .list(None, false, 100)
            .expect("live")
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(live, vec!["live"], "live list excludes deleted rows");
        let deleted = reader.list_deleted(None, 100).expect("deleted");
        assert_eq!(deleted.len(), 1);
        assert_eq!(deleted[0].id, "gone");
        assert_eq!(deleted[0].title, "deleted row");
        assert_eq!(
            reader
                .list_deleted(Some("live"), 100)
                .expect("filtered")
                .len(),
            0
        );
        drop(connection);
    }

    #[test]
    fn multi_term_search_ands_across_title_text_and_source() {
        let (root, connection) = fixture(
            "search-terms",
            &[
                ("a", "alpha meeting notes", "chrome", 300, false),
                ("b", "beta meeting notes", "firefox", 200, false),
                ("c", "alpha report", "edge", 100, false),
            ],
        );
        let reader = HistoryReader::open(&root).expect("open read-only");
        // Two terms must both match, even when they live in different columns.
        let ids: Vec<String> = reader
            .list_filtered(Some("alpha chrome"), false, None, 100)
            .expect("search")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["a"], "AND across title + source_app");

        let ids: Vec<String> = reader
            .list_filtered(Some("meeting firefox"), false, None, 100)
            .expect("search")
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, vec!["b"], "AND across text + source_app");

        // A single term still matches any of the three columns.
        assert_eq!(
            reader
                .list_filtered(Some("report"), false, None, 100)
                .expect("search")
                .len(),
            1
        );
        assert_eq!(
            reader
                .list_filtered(Some("chrome"), false, None, 100)
                .expect("search")
                .len(),
            1
        );
        drop(connection);
    }

    #[test]
    fn storage_kind_filter_matches_the_toolbar_groups() {
        let (root, connection) = fixture("kinds", &[("a", "Alpha", "text", 100, false)]);
        connection
            .execute(
                "INSERT INTO clipboard_items (id, kind, title, text_content, source_app, size_bytes, created_at_ms, last_used_at_ms)
                 VALUES ('b', 'link', 'Beta', 'url', 'fixture', 1, 200, 200)",
                [],
            )
            .expect("insert link row");
        let reader = HistoryReader::open(&root).expect("open read-only");

        assert_eq!(
            reader
                .list_filtered(None, false, Some("text"), 100)
                .expect("text")
                .len(),
            1
        );
        assert_eq!(
            reader
                .list_filtered(None, false, Some("link"), 100)
                .expect("link")
                .len(),
            1
        );
        assert_eq!(
            reader
                .list_filtered(None, false, Some("image"), 100)
                .expect("image")
                .len(),
            0
        );
        assert_eq!(
            reader
                .list_filtered(None, false, None, 100)
                .expect("all")
                .len(),
            2
        );
    }

    #[test]
    fn detail_is_bounded_to_one_live_item() {
        let (root, connection) = fixture("detail", &[("a", "Alpha", "full body", 100, false)]);
        let reader = HistoryReader::open(&root).expect("open read-only");
        let found = reader.detail("a").expect("detail").expect("item exists");
        assert_eq!(found.text, "full body");
        assert_eq!(found.source_app, "fixture");

        connection
            .execute("UPDATE clipboard_items SET deleted = 1 WHERE id = 'a'", [])
            .expect("mark deleted");
        let reader = HistoryReader::open(&root).expect("reopen read-only");
        assert!(
            reader.detail("a").expect("detail").is_none(),
            "deleted rows are not readable"
        );
    }

    #[test]
    fn null_timestamps_in_an_older_database_are_tolerated() {
        let (root, connection) = fixture("null-times", &[("a", "Old row", "legacy", 100, false)]);
        connection
            .execute(
                "UPDATE clipboard_items SET created_at_ms = NULL, last_used_at_ms = NULL, title = NULL",
                [],
            )
            .expect("simulate legacy row");
        let reader = HistoryReader::open(&root).expect("open read-only");

        let rows = reader
            .list(None, false, 100)
            .expect("list tolerates NULL timestamps");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "");
        assert_eq!(rows[0].last_used_at_ms, 0);
        assert_eq!(rows[0].created_at_ms, 0);
        let detail = reader.detail("a").expect("detail").expect("row exists");
        assert_eq!(detail.title, "");
        assert_eq!(detail.last_used_at_ms, 0);
    }

    #[test]
    fn a_missing_database_is_not_created() {
        let directory = crate::test_support::scratch("missing-db");
        let error = HistoryReader::open(&directory).expect_err("no db");
        assert!(matches!(error, HistoryError::Missing(_)));
        assert!(
            !directory.join(DATABASE_RELATIVE_PATH).exists(),
            "read-only open must not create a file"
        );
    }

    #[test]
    fn query_only_actually_rejects_writes() {
        let (root, _connection) = fixture("readonly", &[("a", "Alpha", "one", 100, false)]);
        let reader = HistoryReader::open(&root).expect("open read-only");
        // The connection is private, so prove the flag by attempting a write through it.
        let result = reader
            .connection
            .execute("UPDATE clipboard_items SET title = 'changed'", []);
        assert!(result.is_err(), "query_only must reject a write");
    }

    fn score_row(title: &str, preview: &str, source: &str) -> HistoryRow {
        HistoryRow {
            id: "score".into(),
            kind: "text".into(),
            title: title.into(),
            preview: preview.into(),
            source_app: source.into(),
            is_favorite: false,
            created_at_ms: 0,
            last_used_at_ms: 0,
            size_bytes: 0,
            tags: Vec::new(),
        }
    }

    fn scored_ids(rows: &[HistoryRow]) -> Vec<&str> {
        rows.iter().map(|row| row.id.as_str()).collect()
    }

    #[test]
    fn relevance_score_weights_title_above_text_above_source() {
        let terms = relevance_terms(Some("alpha"));
        let title = relevance_score(&score_row("alpha", "body", "fixture"), &terms);
        let text = relevance_score(&score_row("title", "alpha", "fixture"), &terms);
        let source = relevance_score(&score_row("title", "body", "alpha"), &terms);
        assert!(
            title > text && text > source,
            "title {title} > text {text} > source {source}"
        );
        // All three fields hit at the same position: the total is exactly the weighted sum.
        let all = relevance_score(&score_row("alpha", "alpha", "alpha"), &terms);
        assert!((all - (title + text + source)).abs() < 1e-6);
    }

    #[test]
    fn relevance_score_uses_term_frequency_and_first_hit_position() {
        let terms = relevance_terms(Some("alpha"));
        let once = relevance_score(&score_row("t", "alpha", "s"), &terms);
        let twice = relevance_score(&score_row("t", "alpha alpha", "s"), &terms);
        assert!(twice > once, "two hits {twice} must outrank one {once}");

        let front = relevance_score(&score_row("t", "alpha note", "s"), &terms);
        let back = relevance_score(&score_row("t", "note alpha", "s"), &terms);
        assert!(
            front > back,
            "front hit {front} must outrank later hit {back}"
        );
    }

    #[test]
    fn relevance_terms_are_case_insensitive_and_drop_tag_filters() {
        assert_eq!(relevance_terms(None), Vec::<String>::new());
        assert_eq!(relevance_terms(Some("   ")), Vec::<String>::new());
        assert_eq!(relevance_terms(Some("alpha")), vec!["alpha"]);
        assert_eq!(relevance_terms(Some("ALPHA")), vec!["alpha"]);
        assert_eq!(
            relevance_terms(Some("  alpha   tag:work BETA ")),
            vec!["alpha", "beta"]
        );
        assert_eq!(
            relevance_score(&score_row("Alpha", "", ""), &relevance_terms(Some("alpha"))),
            relevance_score(&score_row("alpha", "", ""), &relevance_terms(Some("alpha"))),
            "matching is case-insensitive"
        );
        assert_eq!(
            relevance_score(
                &score_row("alpha", "", ""),
                &relevance_terms(Some("tag:alpha"))
            ),
            0.0,
            "a tag predicate is not a text term"
        );
    }

    #[test]
    fn sort_by_relevance_preserves_recency_for_ties_and_is_deterministic_without_it() {
        let terms = relevance_terms(Some("alpha"));
        // Input is already SQL recency order: two equal low scores, then one high score.
        let mut rows = vec![
            HistoryRow {
                id: "low-a".into(),
                ..score_row("note", "note", "note")
            },
            HistoryRow {
                id: "low-b".into(),
                ..score_row("note", "note", "note")
            },
            HistoryRow {
                id: "high".into(),
                ..score_row("alpha", "note", "note")
            },
        ];
        sort_by_relevance(&mut rows, &terms, true);
        assert_eq!(
            scored_ids(&rows),
            vec!["high", "low-a", "low-b"],
            "stable sort keeps recency order for ties"
        );

        // Same rows in a different incoming order: without base preservation, ties follow id.
        let mut reversed = vec![
            HistoryRow {
                id: "low-b".into(),
                ..score_row("note", "note", "note")
            },
            HistoryRow {
                id: "low-a".into(),
                ..score_row("note", "note", "note")
            },
            HistoryRow {
                id: "high".into(),
                ..score_row("alpha", "note", "note")
            },
        ];
        sort_by_relevance(&mut reversed, &terms, false);
        assert_eq!(
            scored_ids(&reversed),
            vec!["high", "low-a", "low-b"],
            "id tie-break is independent of the incoming order"
        );
    }

    #[test]
    fn sort_by_relevance_without_terms_leaves_recency_order_untouched() {
        let mut rows = vec![
            HistoryRow {
                id: "old".into(),
                ..score_row("alpha", "note", "note")
            },
            HistoryRow {
                id: "new".into(),
                ..score_row("note", "note", "note")
            },
        ];
        sort_by_relevance(&mut rows, &[], true);
        assert_eq!(scored_ids(&rows), vec!["old", "new"]);
    }
}
