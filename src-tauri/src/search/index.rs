use std::{
    ops::Bound,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use tantivy::{
    Index, IndexReader, IndexWriter, ReloadPolicy, Term,
    collector::{Count, TopDocs},
    directory::MmapDirectory,
    query::{BooleanQuery, ConstScoreQuery, Query, RangeQuery, TermQuery, TermSetQuery},
    schema::{IndexRecordOption, TantivyDocument, Value},
};

use crate::storage::SearchDocument;

use super::{
    SearchError, SearchFields, SearchQuery, build_schema, manifest::SearchIndexLayout,
    register_tokenizers,
};

const INDEX_WRITER_MEMORY_BYTES: usize = 60_000_000;

/// Cached `search_all_ids` snapshot: `(normalized query, max_results, date
/// range, ids, total matches)`. The total is stored alongside the truncated
/// id list so a cache hit still reports how many documents matched overall.
type CachedIdSnapshot = (String, usize, Option<(i64, i64)>, Vec<String>, usize);

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub item_id: String,
    pub kind: String,
    pub score: f32,
    pub created_at_ms: i64,
    pub is_favorite: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchIndexChange {
    Upsert(SearchDocument),
    Delete(String),
}

pub struct SearchIndex {
    /// Serializes outbox reads through acknowledgement, including full rebuilds.
    pub(super) synchronization: Mutex<()>,
    fields: SearchFields,
    writer: Mutex<IndexWriter<TantivyDocument>>,
    reader: IndexReader,
    layout: Option<SearchIndexLayout>,
    rebuild_required: AtomicBool,
    /// The date range is part of the key because relative phrases like "今天"
    /// resolve against `Local::now()`; without it a query cached before
    /// midnight would serve yesterday's range after midnight.
    cached_ids: Mutex<Option<CachedIdSnapshot>>,
    /// Bumped whenever the cached id snapshot is invalidated. A concurrent
    /// `search_all_ids` computes against the reader it captured and only
    /// repopulates the cache when this is unchanged, so a write cannot be
    /// followed by a stale id list.
    cache_generation: AtomicU64,
}

impl SearchIndex {
    /// Opens (or recreates) the on-disk Tantivy index under `path`, recovering from corrupt directories.
    pub fn open(path: &Path) -> Result<Self, SearchError> {
        let mut layout = SearchIndexLayout::prepare(path.to_path_buf())?;
        let (schema, fields) = build_schema();
        let directory =
            MmapDirectory::open(&layout.index_directory).map_err(tantivy::TantivyError::from)?;
        let index = match Index::open_or_create(directory, schema) {
            Ok(index) => index,
            Err(first_error) => {
                // Transient external interference (an antivirus scan holding
                // meta.json, a brief permission hiccup) can fail an open even
                // though the index is intact. A full rebuild of a large
                // history costs minutes of I/O, so give the open exactly one
                // short-delay retry before falling back to recreation.
                crate::log_warn!(
                    "[search] opening index at {} failed ({first_error}); retrying once",
                    layout.index_directory.display()
                );
                std::thread::sleep(std::time::Duration::from_millis(250));
                let retried = MmapDirectory::open(&layout.index_directory)
                    .map_err(tantivy::TantivyError::from)
                    .and_then(|directory| Index::open_or_create(directory, build_schema().0));

                match retried {
                    Ok(index) => index,
                    Err(retry_error) => {
                        // A schema/version mismatch surfaces as "schema does
                        // not match", but a corrupted or partially written
                        // directory can fail with other errors too. The index
                        // is fully derivable from the database (the manifest
                        // drives the re-index), so a persistent open failure
                        // gets exactly one delete-and-recreate attempt
                        // instead of hard-failing startup.
                        crate::log_warn!(
                            "[search] retry failed ({retry_error}); recreating index at {}",
                            layout.index_directory.display()
                        );
                        std::fs::remove_dir_all(&layout.index_directory)
                            .map_err(tantivy::TantivyError::from)?;
                        std::fs::create_dir_all(&layout.index_directory)
                            .map_err(tantivy::TantivyError::from)?;
                        // Persist the rebuild intent before returning: prepare()
                        // derives rebuild_required from the on-disk manifest, so
                        // a crash before begin_full_rebuild() marks Building would
                        // otherwise restart against a fresh Ready manifest and
                        // silently serve an empty index.
                        layout.mark_building()?;
                        layout.rebuild_required = true;
                        let directory = MmapDirectory::open(&layout.index_directory)
                            .map_err(tantivy::TantivyError::from)?;
                        let (schema2, _) = build_schema();
                        Index::open_or_create(directory, schema2)?
                    }
                }
            }
        };

        Self::from_index(index, fields, Some(layout))
    }

    /// Creates a throwaway RAM-backed index used by tests and previews.
    pub fn in_memory() -> Result<Self, SearchError> {
        let (schema, fields) = build_schema();
        Self::from_index(Index::create_in_ram(schema), fields, None)
    }

    /// True when the manifest flags the index as missing, outdated, or recreated.
    pub fn requires_full_rebuild(&self) -> bool {
        self.rebuild_required.load(Ordering::Acquire)
    }

    /// Marks the manifest `building` and clears cached id snapshots before a full re-index.
    pub fn begin_full_rebuild(&self) -> Result<(), SearchError> {
        if let Some(layout) = &self.layout {
            layout.mark_building()?;
        }

        self.clear_cached_ids();

        let mut writer = self
            .writer
            .lock()
            .map_err(|_| SearchError::WriterPoisoned)?;
        writer.delete_all_documents()?;
        writer.commit()?;
        drop(writer);
        self.reader.reload()?;
        // Re-invalidate after the reload so a snapshot stored during the
        // rebuild window cannot survive.
        self.clear_cached_ids();
        self.rebuild_required.store(true, Ordering::Release);
        Ok(())
    }

    /// Marks the manifest `ready` once a full rebuild has been committed.
    pub fn mark_rebuild_complete(&self) -> Result<(), SearchError> {
        if let Some(layout) = &self.layout {
            layout.mark_ready()?;
        }
        self.rebuild_required.store(false, Ordering::Release);
        Ok(())
    }

    /// Applies upsert/delete batches to the writer and commits them atomically.
    pub fn apply_changes(&self, changes: &[SearchIndexChange]) -> Result<(), SearchError> {
        if changes.is_empty() {
            return Ok(());
        }

        self.clear_cached_ids();

        let mut writer = self
            .writer
            .lock()
            .map_err(|_| SearchError::WriterPoisoned)?;
        let result = (|| {
            for change in changes {
                let item_id = match change {
                    SearchIndexChange::Upsert(document) => &document.item_id,
                    SearchIndexChange::Delete(item_id) => item_id,
                };
                writer.delete_term(Term::from_field_text(self.fields.item_id, item_id));

                if let SearchIndexChange::Upsert(document) = change {
                    writer.add_document(self.to_tantivy_document(document))?;
                }
            }

            writer.commit()?;
            Ok::<(), tantivy::TantivyError>(())
        })();

        if let Err(error) = result {
            let _ = writer.rollback();
            return Err(error.into());
        }

        drop(writer);
        self.reader.reload()?;
        // Re-invalidate after the reload so a snapshot stored during the
        // commit window cannot survive as a stale id list.
        self.clear_cached_ids();
        Ok(())
    }

    /// Refreshes the reader so subsequent searches observe committed changes.
    pub fn reload_reader(&self) -> Result<(), SearchError> {
        self.reader.reload().map_err(Into::into)
    }

    /// Runs a full-text query and returns ranked hits within the caller's limit.
    pub fn search(&self, input: &str, limit: usize) -> Result<Vec<SearchHit>, SearchError> {
        let query = SearchQuery::parse(input);
        let ngrams = query.required_ngrams();
        let date_range = query.date_range();
        if limit == 0 {
            return Ok(Vec::new());
        }
        // An empty content query is still valid when a date range narrows the
        // result set (e.g. searching for "今天" alone).
        if ngrams.is_empty() && date_range.is_none() {
            return Ok(Vec::new());
        }

        let query = self.build_query(&ngrams, date_range, None);
        let searcher = self.reader.searcher();
        let top_documents =
            searcher.search(&query, &TopDocs::with_limit(limit).order_by_score())?;

        top_documents
            .into_iter()
            .map(|(score, address)| {
                let document = searcher.doc::<TantivyDocument>(address)?;
                Ok(SearchHit {
                    item_id: stored_text(&document, self.fields.item_id, "item_id")?.to_owned(),
                    kind: stored_text(&document, self.fields.kind, "kind")?.to_owned(),
                    score,
                    created_at_ms: document
                        .get_first(self.fields.created_at_ms)
                        .and_then(|value| value.as_i64())
                        .ok_or(SearchError::MissingStoredField("created_at_ms"))?,
                    is_favorite: document
                        .get_first(self.fields.is_favorite)
                        .and_then(|value| value.as_u64())
                        .ok_or(SearchError::MissingStoredField("is_favorite"))?
                        != 0,
                })
            })
            .collect()
    }

    /// Returns every indexed item id (paged internally) used for reconciliation sweeps.
    pub fn search_all_ids(
        &self,
        input: &str,
        max_results: usize,
    ) -> Result<(Vec<String>, usize), SearchError> {
        self.search_filtered_ids(input, max_results, None)
    }

    /// Intersects SQL filter IDs before top-k/count, without changing relevance scores.
    pub fn search_filtered_ids(
        &self,
        input: &str,
        max_results: usize,
        allowed_ids: Option<&[String]>,
    ) -> Result<(Vec<String>, usize), SearchError> {
        if max_results == 0 || allowed_ids.is_some_and(|ids| ids.is_empty()) {
            return Ok((Vec::new(), 0));
        }
        let generation = self.cache_generation.load(Ordering::Acquire);
        let normalized = input.trim().to_owned();
        let query = SearchQuery::parse(input);
        let ngrams = query.required_ngrams();
        let date_range = query.date_range();
        if allowed_ids.is_none() {
            let cache = self
                .cached_ids
                .lock()
                .map_err(|_| SearchError::WriterPoisoned)?;
            if let Some((ref cached_query, cached_max, cached_range, ref ids, total)) = *cache
                && cached_query.as_str() == normalized.as_str()
                && cached_max >= max_results
                && cached_range == date_range
            {
                return Ok((ids[..max_results.min(ids.len())].to_vec(), total));
            }
        }

        if ngrams.is_empty() && date_range.is_none() && allowed_ids.is_none() {
            let mut cache = self
                .cached_ids
                .lock()
                .map_err(|_| SearchError::WriterPoisoned)?;
            if self.cache_generation.load(Ordering::Acquire) == generation {
                *cache = Some((normalized, max_results, date_range, Vec::new(), 0));
            }
            return Ok((Vec::new(), 0));
        }

        let query = self.build_query(&ngrams, date_range, allowed_ids);
        let searcher = self.reader.searcher();
        // Count every match, not just the capped TopDocs below: callers need
        // the true total to report truncation instead of silently dropping
        // matches beyond `max_results`.
        // Count and TopDocs share one scoring pass through a tuple collector.
        // Count accumulates one per collected doc (exact total, independent of
        // the top-k limit) while TopDocs receives the same scored docs in the
        // same order as a dedicated search, so total, ordering and truncation
        // remain identical to the two separate searches.
        let (total_matches, top_documents) = searcher.search(
            &query,
            &(Count, TopDocs::with_limit(max_results).order_by_score()),
        )?;

        let mut ids = Vec::with_capacity(top_documents.len());
        for (_score, address) in top_documents {
            let document = searcher.doc::<TantivyDocument>(address)?;
            if let Some(id) = document
                .get_first(self.fields.item_id)
                .and_then(|v| v.as_str())
            {
                ids.push(id.to_owned());
            }
        }

        if allowed_ids.is_none() {
            let mut cache = self
                .cached_ids
                .lock()
                .map_err(|_| SearchError::WriterPoisoned)?;
            if self.cache_generation.load(Ordering::Acquire) == generation {
                *cache = Some((
                    normalized,
                    max_results,
                    date_range,
                    ids.clone(),
                    total_matches,
                ));
            }
        }

        Ok((ids, total_matches))
    }

    /// Drops the cached id snapshot so the next sweep repopulates it, and
    /// invalidates any concurrent computation that started against the old
    /// reader.
    pub fn clear_cached_ids(&self) {
        self.cache_generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut cache) = self.cached_ids.lock() {
            *cache = None;
        }
    }

    fn from_index(
        index: Index,
        fields: SearchFields,
        layout: Option<SearchIndexLayout>,
    ) -> Result<Self, SearchError> {
        let rebuild_required = layout
            .as_ref()
            .is_some_and(|layout| layout.rebuild_required);
        register_tokenizers(&index)?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()?;
        let writer =
            index.writer_with_num_threads::<TantivyDocument>(4, INDEX_WRITER_MEMORY_BYTES)?;

        Ok(Self {
            synchronization: Mutex::new(()),
            fields,
            writer: Mutex::new(writer),
            reader,
            layout,
            rebuild_required: AtomicBool::new(rebuild_required),
            cached_ids: Mutex::new(None),
            cache_generation: AtomicU64::new(0),
        })
    }

    /// Cheap health probe: true when the index opens and answers an empty query.
    pub fn validate(&self) -> bool {
        // Issue a trivial query so the searcher acquisition path is exercised
        // and any reader-side corruption surfaces as a hard error rather than
        // only failing on the next real user search. `Index::open_or_create`
        // already validates the schema at open time, so this is a best-effort
        // health probe exposed via the `validate_search_index` Tauri command.
        self.search("a", 1).is_ok()
    }

    /// Builds the single source of truth for Tantivy match semantics.
    ///
    /// Both public search entry points share this translation so ngram, date,
    /// and optional ID filters cannot drift apart. `allowed_ids` only narrows
    /// the candidate set with a zero-score clause and never changes scores.
    fn build_query(
        &self,
        ngrams: &[String],
        date_range: Option<(i64, i64)>,
        allowed_ids: Option<&[String]>,
    ) -> BooleanQuery {
        let mut subqueries: Vec<Box<dyn Query>> = Vec::new();
        if !ngrams.is_empty() {
            let required_queries = ngrams
                .iter()
                .map(|ngram| {
                    Box::new(TermQuery::new(
                        Term::from_field_text(self.fields.content, ngram),
                        IndexRecordOption::WithFreqs,
                    )) as Box<dyn Query>
                })
                .collect();
            subqueries.push(Box::new(BooleanQuery::intersection(required_queries)));
        }
        if let Some((start, end)) = date_range {
            subqueries.push(Box::new(RangeQuery::new(
                Bound::Included(Term::from_field_i64(self.fields.created_at_ms, start)),
                Bound::Excluded(Term::from_field_i64(self.fields.created_at_ms, end)),
            )) as Box<dyn Query>);
        }
        if let Some(ids) = allowed_ids {
            let terms = ids
                .iter()
                .map(|id| Term::from_field_text(self.fields.item_id, id));
            subqueries.push(Box::new(ConstScoreQuery::new(
                Box::new(TermSetQuery::new(terms)),
                0.0,
            )));
        }
        BooleanQuery::intersection(subqueries)
    }

    fn to_tantivy_document(&self, source: &SearchDocument) -> TantivyDocument {
        let mut document = TantivyDocument::new();
        document.add_text(self.fields.item_id, &source.item_id);
        document.add_text(self.fields.kind, &source.kind);
        document.add_text(self.fields.content, &source.content);
        document.add_i64(self.fields.created_at_ms, source.created_at_ms);
        document.add_u64(self.fields.is_favorite, u64::from(source.is_favorite));
        document
    }
}

fn stored_text<'document>(
    document: &'document TantivyDocument,
    field: tantivy::schema::Field,
    field_name: &'static str,
) -> Result<&'document str, SearchError> {
    document
        .get_first(field)
        .and_then(|value| value.as_str())
        .ok_or(SearchError::MissingStoredField(field_name))
}

#[cfg(test)]
mod tests {
    use super::{SearchIndex, SearchIndexChange, SearchIndexLayout};
    use crate::storage::SearchDocument;

    /// A corrupt on-disk index is rebuilt by deleting the directory. That
    /// recovery must persist a Building manifest, or a crash before the first
    /// rebuild commits leaves a Ready manifest over an empty index and search
    /// silently stays empty forever.
    #[test]
    fn corrupt_index_recovery_persists_building_manifest() {
        let root = std::env::temp_dir().join(format!(
            "search-recovery-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let layout = SearchIndexLayout::prepare(root.clone()).unwrap();
        layout.mark_ready().unwrap();
        // A valid Ready manifest + meta.json makes prepare() skip rebuild; the
        // open itself then fails on the corrupt meta and triggers recreation.
        std::fs::write(layout.index_directory.join("meta.json"), b"{ corrupt").unwrap();

        let _ = SearchIndex::open(&root).unwrap();

        let manifest_path = root.join("manifest.json");
        let manifest = std::fs::read_to_string(&manifest_path).unwrap();
        assert!(
            manifest.contains("building"),
            "recovery must persist Building, got: {manifest}"
        );
        let second = SearchIndexLayout::prepare(root.clone()).unwrap();
        assert!(
            second.rebuild_required,
            "a restart after recovery must still rebuild"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn combined_filter_precedes_candidate_cap_and_does_not_pollute_cache() {
        let index = SearchIndex::in_memory().unwrap();
        let changes = (0..100)
            .map(|i| SearchIndexChange::Upsert(document(&format!("row-{i}"), "needle")))
            .collect::<Vec<_>>();
        index.apply_changes(&changes).unwrap();
        let first = index.search_all_ids("needle", 1).unwrap();
        let target = (0..100)
            .map(|i| format!("row-{i}"))
            .find(|id| !first.0.contains(id))
            .unwrap();
        let filtered = index
            .search_filtered_ids("needle", 1, Some(std::slice::from_ref(&target)))
            .unwrap();
        assert_eq!(filtered, (vec![target], 1));
        assert_eq!(index.search_all_ids("needle", 1).unwrap(), first);
        assert_eq!(
            index.search_filtered_ids("needle", 1, Some(&[])).unwrap(),
            (vec![], 0)
        );
    }

    fn document(item_id: &str, content: &str) -> SearchDocument {
        SearchDocument {
            item_id: item_id.to_owned(),
            kind: "text".to_owned(),
            content: content.to_owned(),
            created_at_ms: 100,
            is_favorite: false,
        }
    }

    fn document_with_time(item_id: &str, content: &str, created_at_ms: i64) -> SearchDocument {
        SearchDocument {
            item_id: item_id.to_owned(),
            kind: "text".to_owned(),
            content: content.to_owned(),
            created_at_ms,
            is_favorite: false,
        }
    }

    #[test]
    fn open_recreates_a_corrupt_index_directory() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "clipboard-search-corrupt-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("tantivy")).unwrap();
        // The manifest claims a current, ready index so the layout check does
        // not wipe the directory itself; the corrupt meta.json must instead be
        // recovered by SearchIndex::open's recreate path.
        std::fs::write(
            root.join("manifest.json"),
            br#"{"version":2,"state":"Ready"}"#,
        )
        .unwrap();
        std::fs::write(root.join("tantivy").join("meta.json"), b"{ corrupt").unwrap();

        let index = SearchIndex::open(&root).unwrap();
        assert!(index.requires_full_rebuild());

        // The recreated index must actually be usable.
        index
            .apply_changes(&[SearchIndexChange::Upsert(document("a", "hello"))])
            .unwrap();
        index.reload_reader().unwrap();
        assert!(!index.search("hello", 10).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn date_phrase_narrows_results_by_created_at() {
        use chrono::{Duration, Local};

        let index = in_memory_index();
        let now = Local::now().timestamp_millis();
        let old = (Local::now() - Duration::days(30)).timestamp_millis();
        index
            .apply_changes(&[
                SearchIndexChange::Upsert(document_with_time("today", "发票", now)),
                SearchIndexChange::Upsert(document_with_time("old", "发票", old)),
            ])
            .unwrap();
        index.reload_reader().unwrap();

        let hits = index.search("今天 发票", 20).unwrap();
        let ids: Vec<&str> = hits.iter().map(|hit| hit.item_id.as_str()).collect();

        assert!(ids.contains(&"today"));
        assert!(!ids.contains(&"old"));
    }

    #[test]
    fn english_last_week_phrase_narrows_results_by_created_at() {
        use chrono::{Duration, Local};

        let index = in_memory_index();
        let now = Local::now().timestamp_millis();
        let last_week = (Local::now() - Duration::days(8)).timestamp_millis();
        let old = (Local::now() - Duration::days(30)).timestamp_millis();
        index
            .apply_changes(&[
                SearchIndexChange::Upsert(document_with_time("today", "发票", now)),
                SearchIndexChange::Upsert(document_with_time("last-week", "发票", last_week)),
                SearchIndexChange::Upsert(document_with_time("old", "发票", old)),
            ])
            .unwrap();
        index.reload_reader().unwrap();

        let hits = index.search("LAST WEEK 发票", 20).unwrap();
        let ids: Vec<&str> = hits.iter().map(|hit| hit.item_id.as_str()).collect();

        assert_eq!(ids, vec!["last-week"]);
    }

    #[test]
    fn date_only_query_returns_items_in_range() {
        use chrono::{Duration, Local};

        let index = in_memory_index();
        let now = Local::now().timestamp_millis();
        let old = (Local::now() - Duration::days(30)).timestamp_millis();
        index
            .apply_changes(&[
                SearchIndexChange::Upsert(document_with_time("today", "任一内容", now)),
                SearchIndexChange::Upsert(document_with_time("old", "任一内容", old)),
            ])
            .unwrap();
        index.reload_reader().unwrap();

        // "今天" alone has no content terms, only a date range.
        let hits = index.search("今天", 20).unwrap();
        let ids: Vec<&str> = hits.iter().map(|hit| hit.item_id.as_str()).collect();

        assert!(ids.contains(&"today"));
        assert!(!ids.contains(&"old"));
    }

    fn in_memory_index() -> SearchIndex {
        SearchIndex::in_memory().unwrap()
    }

    #[test]
    fn matches_required_terms_regardless_of_query_order() {
        let index = in_memory_index();
        index
            .apply_changes(&[
                SearchIndexChange::Upsert(document("clean", "脸皮挺好")),
                SearchIndexChange::Upsert(document("dirty", "脸皮挺脏")),
            ])
            .unwrap();
        index.reload_reader().unwrap();

        let forward = index.search("脸 脏", 20).unwrap();
        let reversed = index.search("脏 脸", 20).unwrap();

        assert_eq!(forward.len(), 1);
        assert_eq!(forward[0].item_id, "dirty");
        assert_eq!(reversed, forward);
    }

    #[test]
    fn repeated_upserts_replace_the_previous_document() {
        let index = in_memory_index();
        index
            .apply_changes(&[SearchIndexChange::Upsert(document("item", "旧内容"))])
            .unwrap();
        index.reload_reader().unwrap();
        index
            .apply_changes(&[SearchIndexChange::Upsert(document("item", "新内容"))])
            .unwrap();
        index.reload_reader().unwrap();

        assert!(index.search("旧", 20).unwrap().is_empty());
        assert_eq!(index.search("新", 20).unwrap().len(), 1);
    }

    #[test]
    fn deletes_are_idempotent() {
        let index = in_memory_index();
        index
            .apply_changes(&[SearchIndexChange::Upsert(document("item", "待删除"))])
            .unwrap();
        index
            .apply_changes(&[
                SearchIndexChange::Delete("item".to_owned()),
                SearchIndexChange::Delete("item".to_owned()),
            ])
            .unwrap();
        index.reload_reader().unwrap();

        assert!(index.search("删除", 20).unwrap().is_empty());
    }

    #[test]
    fn full_rebuild_clears_existing_documents() {
        let index = in_memory_index();
        index
            .apply_changes(&[SearchIndexChange::Upsert(document("item", "旧索引"))])
            .unwrap();
        index.reload_reader().unwrap();

        index.begin_full_rebuild().unwrap();

        assert!(index.requires_full_rebuild());
        assert!(index.search("索引", 20).unwrap().is_empty());
        index.mark_rebuild_complete().unwrap();
        assert!(!index.requires_full_rebuild());
    }

    #[test]
    fn latin_search_is_case_insensitive() {
        let index = in_memory_index();
        index
            .apply_changes(&[SearchIndexChange::Upsert(document(
                "item",
                "Tauri Clipboard",
            ))])
            .unwrap();
        index.reload_reader().unwrap();

        assert_eq!(index.search("TAURI", 20).unwrap().len(), 1);
        assert_eq!(index.search("clipboard", 20).unwrap().len(), 1);
    }

    #[test]
    fn results_are_returned_in_descending_relevance_order() {
        let index = in_memory_index();
        index
            .apply_changes(&[
                SearchIndexChange::Upsert(document("dense", "脸脸脸脸脏脏脏脏")),
                SearchIndexChange::Upsert(document("sparse", "脸皮特别特别特别厚但是有点脏")),
            ])
            .unwrap();
        index.reload_reader().unwrap();

        let hits = index.search("脸 脏", 20).unwrap();

        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].item_id, "dense");
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn search_entries_share_the_same_match_and_ordering_semantics() {
        let index = in_memory_index();
        index
            .apply_changes(&[
                SearchIndexChange::Upsert(document("dense", "脸脸脸脸脏脏脏脏")),
                SearchIndexChange::Upsert(document("sparse", "脸皮特别特别特别厚但是有点脏")),
                SearchIndexChange::Upsert(document("partial", "只有脸")),
            ])
            .unwrap();
        index.reload_reader().unwrap();

        let hits = index.search("脸 脏", 20).unwrap();
        let expected: Vec<String> = hits.iter().map(|hit| hit.item_id.clone()).collect();
        let (ids, total) = index.search_filtered_ids("脸 脏", 20, None).unwrap();

        assert_eq!(ids, expected);
        assert_eq!(total, 2);
    }

    #[test]
    fn cjk_character_search() {
        let index = in_memory_index();
        index
            .apply_changes(&[
                SearchIndexChange::Upsert(document("a", "开心脏脏")),
                SearchIndexChange::Upsert(document("b", "脏兮兮的小心脏散开落一地")),
                SearchIndexChange::Upsert(document("c", "开开心心每一天")),
                SearchIndexChange::Upsert(document("d", "脸皮挺脏")),
                SearchIndexChange::Upsert(document("e", "Nothing here")),
            ])
            .unwrap();
        index.reload_reader().unwrap();

        // ── Single-char CJK terms match non-adjacent positions ──
        let hits = index.search("开 脏", 20).unwrap();
        let ids: Vec<_> = hits.iter().map(|h| h.item_id.as_str()).collect();
        assert!(
            ids.contains(&"a"),
            "开 脏 should match 开心脏脏 (chars separated by 心)"
        );
        assert!(
            ids.contains(&"b"),
            "开 脏 should match 脏兮兮的小心脏 (chars far apart, reversed order)"
        );

        // ── Order of search terms does not matter ──
        let forward = index.search("开 脏", 20).unwrap();
        let reversed = index.search("脏 开", 20).unwrap();
        assert_eq!(forward, reversed);

        // ── Missing a required char → no match ──
        assert!(
            index.search("开 脏 啦", 20).unwrap().is_empty(),
            "开 脏 啦 should not match any item (no item has 啦)"
        );
        assert!(
            index
                .search("开 脏", 20)
                .unwrap()
                .iter()
                .map(|h| h.item_id.as_str())
                .all(|id| id != "c"),
            "开 脏 should NOT match 开开心心每一天 (missing 脏)"
        );
        assert!(
            index
                .search("开 脏", 20)
                .unwrap()
                .iter()
                .map(|h| h.item_id.as_str())
                .all(|id| id != "e"),
            "开 脏 should NOT match English-only content"
        );

        // ── Adjacent bigram search ──
        let bigram_hits = index.search("开心", 20).unwrap();
        let bigram_ids: Vec<_> = bigram_hits.iter().map(|h| h.item_id.as_str()).collect();
        assert!(bigram_ids.contains(&"a"), "开心 should match 开心脏脏");
        assert!(
            bigram_ids.contains(&"c"),
            "开心 should match 开开心心每一天"
        );
        assert!(
            !bigram_ids.contains(&"b"),
            "开心 should NOT match 脏兮兮的小心脏 (心 and 开 are not adjacent)"
        );

        // ── Single CJK char search ──
        let dirty_hits = index.search("脏", 20).unwrap();
        let dirty_ids: Vec<_> = dirty_hits.iter().map(|h| h.item_id.as_str()).collect();
        assert!(dirty_ids.contains(&"a"));
        assert!(dirty_ids.contains(&"b"));
        assert!(dirty_ids.contains(&"d"));
        assert_eq!(dirty_hits.len(), 3);

        // ── Relevance ordering: more occurrences rank higher ──
        let by_relevance = index.search("心", 20).unwrap();
        assert!(by_relevance.len() >= 2, "at least 2 items contain 心");
        // 'c' has two 心 (开开心心), 'b' has one 心 (小心脏)
        let c_pos = by_relevance.iter().position(|h| h.item_id == "c");
        let b_pos = by_relevance.iter().position(|h| h.item_id == "b");
        assert!(
            c_pos < b_pos,
            "开开心心每一天 (2×心) should rank above 脏兮兮的小心脏 (1×心)"
        );

        // ── search_all_ids with cache ──
        let (ids, total) = index.search_all_ids("开 脏", 50).unwrap();
        assert_eq!(total, 2);
        // Cached second call returns same result with smaller limit
        let (cached_ids, cached_total) = index.search_all_ids("开 脏", 1).unwrap();
        assert_eq!(cached_ids.len(), 1);
        assert_eq!(cached_total, 2);
        assert_eq!(cached_ids[0], ids[0]);
    }

    #[test]
    fn search_all_ids_reports_the_true_total_beyond_the_cap() {
        let index = in_memory_index();
        index
            .apply_changes(&[
                SearchIndexChange::Upsert(document("one", "shared truncation term")),
                SearchIndexChange::Upsert(document("two", "shared truncation term")),
                SearchIndexChange::Upsert(document("three", "shared truncation term")),
                SearchIndexChange::Upsert(document("four", "shared truncation term")),
                SearchIndexChange::Upsert(document("five", "shared truncation term")),
            ])
            .unwrap();
        index.reload_reader().unwrap();

        // A first call already capped must still report all 5 matches.
        let (ids, total) = index.search_all_ids("shared truncation", 2).unwrap();
        assert_eq!(ids.len(), 2);
        assert_eq!(total, 5);

        // A later larger call reuses the run and reports the same total.
        let (all_ids, all_total) = index.search_all_ids("shared truncation", 10).unwrap();
        assert_eq!(all_ids.len(), 5);
        assert_eq!(all_total, 5);
    }

    #[test]
    fn cached_search_respects_a_smaller_requested_limit() {
        let index = in_memory_index();
        index
            .apply_changes(&[
                SearchIndexChange::Upsert(document("first", "shared cache term")),
                SearchIndexChange::Upsert(document("second", "shared cache term")),
                SearchIndexChange::Upsert(document("third", "shared cache term")),
            ])
            .unwrap();
        index.reload_reader().unwrap();

        let (all, _) = index.search_all_ids("shared cache", 3).unwrap();
        let (limited, cached_total) = index.search_all_ids("shared cache", 1).unwrap();

        assert_eq!(all.len(), 3);
        assert_eq!(limited.len(), 1);
        assert_eq!(cached_total, 3);
        assert_eq!(limited[0], all[0]);
    }

    #[test]
    fn combined_count_and_topdocs_match_separate_searches() {
        use tantivy::{
            Term,
            collector::{Count, TopDocs},
            query::{BooleanQuery, Query, TermQuery},
            schema::IndexRecordOption,
        };

        let index = in_memory_index();
        let changes = (0..12)
            .map(|i| {
                let content = if i % 3 == 0 { "alpha beta" } else { "alpha" };
                SearchIndexChange::Upsert(document(&format!("row-{i}"), content))
            })
            .collect::<Vec<_>>();
        index.apply_changes(&changes).unwrap();
        index.reload_reader().unwrap();

        let searcher = index.reader.searcher();
        let term = Term::from_field_text(index.fields.content, "alpha");
        let query = BooleanQuery::intersection(vec![Box::new(TermQuery::new(
            term,
            IndexRecordOption::WithFreqs,
        )) as Box<dyn Query>]);

        for limit in [1usize, 5, 50] {
            // Old path: two independent searches.
            let old_count: usize = searcher.search(&query, &Count).unwrap();
            let old_top = searcher
                .search(&query, &TopDocs::with_limit(limit).order_by_score())
                .unwrap();

            // New path: one combined search.
            let (new_count, new_top): (usize, Vec<_>) = searcher
                .search(
                    &query,
                    &(Count, TopDocs::with_limit(limit).order_by_score()),
                )
                .unwrap();

            assert_eq!(
                new_count, old_count,
                "combined collector must keep the exact total"
            );
            assert_eq!(new_top.len(), old_top.len());
            for ((old_score, old_addr), (new_score, new_addr)) in old_top.iter().zip(new_top.iter())
            {
                assert_eq!(
                    old_score.to_bits(),
                    new_score.to_bits(),
                    "score must be bit-identical"
                );
                assert_eq!(old_addr, new_addr, "top-k order must be identical");
            }
        }
    }
}
