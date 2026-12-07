//! JSON/CSV export of the active history snapshot.

use std::collections::HashSet;

use rusqlite::params;
use serde_json::{Map, Value, json};

use super::{EXPORT_FORMAT, WriteError, csv_field};
use crate::history_write::WriteStore;

/// Format version of the `export_all` JSON document. Bump when the top-level shape changes.
pub const EXPORT_SCHEMA_VERSION: u32 = 1;

impl WriteStore {
    /// Exports all non-deleted rows together with their tags as a JSON value.
    ///
    /// The result is a read-only snapshot shaped as:
    /// `{ version, schema_version, format, items: [...], tags: { <id>: [...] } }`.
    /// `version` is the document format version and `schema_version` records the database
    /// schema generation, so a future importer can reject or migrate older payloads.
    /// Soft-deleted rows are intentionally excluded; only active history is exported.
    pub fn export_all(&self) -> Result<Value, WriteError> {
        self.export_all_with_filter(None, false)
    }

    /// Filtered variant of [`Self::export_all`].
    ///
    /// `kind` restricts rows to that exact `kind` value (e.g. `text`, `link`, `image`, `file`);
    /// `favorite_only` keeps only live rows with `is_favorite = 1`. Both filters combine with
    /// AND. Passing `None`/`false` reproduces the unfiltered export byte-for-byte.
    pub fn export_all_with_filter(
        &self,
        kind: Option<&str>,
        favorite_only: bool,
    ) -> Result<Value, WriteError> {
        self.export_all_impl(kind, favorite_only, None, None)
    }

    /// Date-filtered variant of [`Self::export_all_with_filter`].
    ///
    /// On top of `kind`/`favorite_only`, this keeps only items whose `created_at_ms` lies in the
    /// half-open interval `[from_ms, to_ms)` measured in UTC milliseconds. A `None` bound is
    /// unbounded; both `None` reproduces [`Self::export_all_with_filter`] byte-for-byte. An empty
    /// or inverted range (`from_ms >= to_ms`) yields an empty export with no tags. Tags are
    /// filtered to the exported ids so they never reference a date-excluded row.
    ///
    /// The filtering is applied in memory to the rows returned by the existing SELECT, so no SQL
    /// or schema change is needed.
    pub fn export_all_with_date_filter(
        &self,
        kind: Option<&str>,
        favorite_only: bool,
        from_ms: Option<i64>,
        to_ms: Option<i64>,
    ) -> Result<Value, WriteError> {
        self.export_all_impl(kind, favorite_only, from_ms, to_ms)
    }

    /// Shared implementation behind [`Self::export_all_with_filter`] and
    /// [`Self::export_all_with_date_filter`].
    fn export_all_impl(
        &self,
        kind: Option<&str>,
        favorite_only: bool,
        from_ms: Option<i64>,
        to_ms: Option<i64>,
    ) -> Result<Value, WriteError> {
        let connection = self.conn();
        // Always bind both placeholders so the unfiltered path binds exactly as many values as
        // the statement has parameters. A NULL kind/favorite makes its clause a no-op.
        let favorite_param: Option<i32> = if favorite_only { Some(1) } else { None };
        let sql = "SELECT id, kind, title, text_content, html_content, rtf_content, resource_path,
                    preview_path, content_hash, source_app, icon_path, size_bytes,
                    created_at_ms, last_used_at_ms, is_favorite, deleted, deleted_at_ms,
                    modified_at_ms, metadata_json
               FROM clipboard_items
              WHERE deleted = 0
                AND (?1 IS NULL OR kind = ?1)
                AND (?2 IS NULL OR is_favorite = 1)
              ORDER BY last_used_at_ms DESC, id DESC";
        let mut statement = connection
            .prepare(sql)
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map(params![kind, favorite_param], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "kind": row.get::<_, String>(1)?,
                    "title": row.get::<_, String>(2)?,
                    "text_content": row.get::<_, Option<String>>(3)?,
                    "html_content": row.get::<_, Option<String>>(4)?,
                    "rtf_content": row.get::<_, Option<String>>(5)?,
                    "resource_path": row.get::<_, Option<String>>(6)?,
                    "preview_path": row.get::<_, Option<String>>(7)?,
                    "content_hash": row.get::<_, String>(8)?,
                    "source_app": row.get::<_, Option<String>>(9)?,
                    "icon_path": row.get::<_, Option<String>>(10)?,
                    "size_bytes": row.get::<_, i64>(11)?,
                    "created_at_ms": row.get::<_, i64>(12)?,
                    "last_used_at_ms": row.get::<_, Option<i64>>(13)?,
                    "is_favorite": row.get::<_, i32>(14)? != 0,
                    "deleted": row.get::<_, i32>(15)? != 0,
                    "deleted_at_ms": row.get::<_, Option<i64>>(16)?,
                    "modified_at_ms": row.get::<_, Option<i64>>(17)?,
                    "metadata_json": row.get::<_, Option<String>>(18)?,
                }))
            })
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|error| WriteError::Query(error.to_string()))?);
        }

        // Date bounds are applied in memory to the already-selected created_at_ms column. A
        // None bound is unbounded; from >= to naturally keeps nothing (half-open interval).
        let in_range = |created_at_ms: i64| {
            from_ms.is_none_or(|from| created_at_ms >= from)
                && to_ms.is_none_or(|to| created_at_ms < to)
        };
        items.retain(|item| in_range(item["created_at_ms"].as_i64().unwrap_or_default()));
        let exported_ids: HashSet<&str> = items
            .iter()
            .filter_map(|item| item["id"].as_str())
            .collect();

        // Tags for exactly the exported (live, kind/favorite/date-filtered) ids, in one query.
        let mut tags = Map::new();
        let tag_sql = "SELECT item_id, tag FROM item_tags
             WHERE item_id IN (
                 SELECT id FROM clipboard_items
                 WHERE deleted = 0
                   AND (?1 IS NULL OR kind = ?1)
                   AND (?2 IS NULL OR is_favorite = 1)
             )
             ORDER BY item_id, tag";
        let mut tag_statement = connection
            .prepare(tag_sql)
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let tag_rows = tag_statement
            .query_map(params![kind, favorite_param], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| WriteError::Query(error.to_string()))?;
        for pair in tag_rows {
            let (id, tag) = pair.map_err(|error| WriteError::Query(error.to_string()))?;
            if !exported_ids.contains(id.as_str()) {
                continue;
            }
            tags.entry(id)
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .expect("tag map values are always arrays")
                .push(Value::String(tag));
        }

        Ok(json!({
            "version": EXPORT_SCHEMA_VERSION,
            "schema_version": EXPORT_SCHEMA_VERSION,
            "format": EXPORT_FORMAT,
            "items": items,
            "tags": tags,
        }))
    }

    /// Exports all non-deleted rows as an RFC 4180 CSV document.
    ///
    /// The first line is the header `id,kind,title,text,source_app,is_favorite,created_at_ms,size_bytes`.
    /// `text` maps to `text_content` (empty when absent), `is_favorite` is `true`/`false`, and every
    /// field is escaped by [`csv_field`]. Rows use the same order as [`Self::export_all`]; soft-deleted
    /// rows are excluded so only active history is exported. Records end with `\n`.
    pub fn export_csv(&self) -> Result<String, WriteError> {
        self.export_csv_with_filter(None, false)
    }

    /// Filtered variant of [`Self::export_csv`]. `kind` and `favorite_only` have the same
    /// meaning as in [`Self::export_all_with_filter`]; `None`/`false` reproduces the unfiltered
    /// CSV byte-for-byte (same header, escaping and order).
    pub fn export_csv_with_filter(
        &self,
        kind: Option<&str>,
        favorite_only: bool,
    ) -> Result<String, WriteError> {
        self.export_csv_impl(kind, favorite_only, None, None)
    }

    /// Date-filtered variant of [`Self::export_csv_with_filter`]. The half-open interval
    /// `[from_ms, to_ms)` is applied to the already-selected `created_at_ms` column in memory;
    /// `None` bounds are unbounded, `from_ms >= to_ms` emits the header only. The header,
    /// escaping and row order are unchanged.
    pub fn export_csv_with_date_filter(
        &self,
        kind: Option<&str>,
        favorite_only: bool,
        from_ms: Option<i64>,
        to_ms: Option<i64>,
    ) -> Result<String, WriteError> {
        self.export_csv_impl(kind, favorite_only, from_ms, to_ms)
    }

    /// Shared implementation behind [`Self::export_csv_with_filter`] and
    /// [`Self::export_csv_with_date_filter`].
    fn export_csv_impl(
        &self,
        kind: Option<&str>,
        favorite_only: bool,
        from_ms: Option<i64>,
        to_ms: Option<i64>,
    ) -> Result<String, WriteError> {
        use std::fmt::Write as _;

        let connection = self.conn();
        let favorite_param: Option<i32> = if favorite_only { Some(1) } else { None };
        let sql = "SELECT id, kind, title, text_content, source_app, is_favorite,
                    created_at_ms, size_bytes
               FROM clipboard_items
              WHERE deleted = 0
                AND (?1 IS NULL OR kind = ?1)
                AND (?2 IS NULL OR is_favorite = 1)
              ORDER BY last_used_at_ms DESC, id DESC";
        let mut statement = connection
            .prepare(sql)
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map(params![kind, favorite_param], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, i32>(5)? != 0,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            })
            .map_err(|error| WriteError::Query(error.to_string()))?;

        let in_range = |created_at_ms: i64| {
            from_ms.is_none_or(|from| created_at_ms >= from)
                && to_ms.is_none_or(|to| created_at_ms < to)
        };
        let mut output =
            String::from("id,kind,title,text,source_app,is_favorite,created_at_ms,size_bytes\n");
        for row in rows {
            let (id, kind, title, text, source_app, is_favorite, created_at_ms, size_bytes) =
                row.map_err(|error| WriteError::Query(error.to_string()))?;
            if !in_range(created_at_ms) {
                continue;
            }
            writeln!(
                output,
                "{},{},{},{},{},{},{},{}",
                csv_field(&id),
                csv_field(&kind),
                csv_field(&title),
                csv_field(text.as_deref().unwrap_or("")),
                csv_field(source_app.as_deref().unwrap_or("")),
                is_favorite,
                created_at_ms,
                size_bytes,
            )
            .expect("formatting into a String cannot fail");
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_write::StoreStats;
    use crate::history_write::test_support::*;

    #[test]
    fn empty_database_has_zero_stats_and_empty_export() {
        let (_root, store) = store("export-empty");
        assert_eq!(
            store.stats().expect("empty stats"),
            StoreStats {
                total_items: 0,
                deleted_items: 0,
                favorite_items: 0,
                total_bytes: 0,
            }
        );
        let export = store.export_all().expect("empty export");
        assert_eq!(export["version"], EXPORT_SCHEMA_VERSION);
        assert_eq!(export["schema_version"], EXPORT_SCHEMA_VERSION);
        assert_eq!(export["format"], EXPORT_FORMAT);
        assert_eq!(export["items"].as_array().expect("items array").len(), 0);
        assert_eq!(export["tags"].as_object().expect("tags object").len(), 0);
    }

    #[test]
    fn stats_and_export_reflect_rows_soft_delete_favorites_and_tags() {
        let (_root, store) = store("export-populated");
        let live = store.capture("alpha", "test", false).expect("capture");
        store.add_tag(&live.id, "work").expect("tag");
        store.add_tag(&live.id, "zebra").expect("tag");
        store.set_favorite(&live.id, true).expect("favorite");
        let deleted = store.capture("beta", "test", false).expect("capture");
        store
            .add_tag(&deleted.id, "hidden")
            .expect("tag on deleted");
        store.soft_delete(&deleted.id).expect("delete");

        let stats = store.stats().expect("stats");
        assert_eq!(stats.total_items, 2);
        assert_eq!(stats.deleted_items, 1);
        assert_eq!(stats.favorite_items, 1);
        assert_eq!(
            stats.total_bytes,
            "alpha".len() as i64 + "beta".len() as i64
        );

        let export = store.export_all().expect("export");
        let items = export["items"].as_array().expect("items array");
        assert_eq!(items.len(), 1, "soft-deleted rows must be excluded");
        assert_eq!(items[0]["id"], live.id);
        assert_eq!(items[0]["text_content"], "alpha");
        assert_eq!(items[0]["is_favorite"], true);

        let tags = export["tags"].as_object().expect("tags object");
        assert_eq!(tags.len(), 1, "deleted row's tags must be excluded");
        let live_tags = tags[&live.id].as_array().expect("live tags");
        assert_eq!(live_tags, &[json!("work"), json!("zebra")]);
    }

    #[test]
    fn export_csv_empty_database_emits_only_the_header() {
        let (_root, store) = store("csv-empty");
        assert_eq!(
            store.export_csv().expect("empty csv export"),
            "id,kind,title,text,source_app,is_favorite,created_at_ms,size_bytes\n"
        );
    }

    #[test]
    fn export_csv_escapes_special_text_and_excludes_soft_deleted_rows() {
        let (_root, store) = store("csv-special");
        let special = "comma, quote \" and\nnewline";
        let live = store.capture(special, "test,app", false).expect("capture");
        store.set_favorite(&live.id, true).expect("favorite");
        let deleted = store
            .capture("deleted,secret", "test", false)
            .expect("capture");
        store.soft_delete(&deleted.id).expect("delete");

        // Fix the volatile metadata so the expected CSV is fully deterministic.
        store
            .conn()
            .execute(
                "UPDATE clipboard_items SET created_at_ms = 1000, size_bytes = 7
                 WHERE id = ?1",
                [&live.id],
            )
            .expect("fix metadata");

        let csv = store.export_csv().expect("csv export");
        let expected_title: String = special.chars().take(80).collect();
        let expected = format!(
            "id,kind,title,text,source_app,is_favorite,created_at_ms,size_bytes\n\
             {},text,\"{}\",\"{}\",\"test,app\",true,1000,7\n",
            live.id,
            expected_title.replace('"', "\"\""),
            special.replace('"', "\"\""),
        );
        assert_eq!(csv, expected);
        assert!(
            !csv.contains("deleted,secret"),
            "soft-deleted row must be excluded"
        );
    }

    /// Seeds an active row with an explicit kind, favorite flag and activity time. The caller
    /// supplies a unique hash to avoid the `(kind, content_hash)` uniqueness constraint.
    fn seed_kind(
        store: &WriteStore,
        hash: &str,
        kind: &str,
        favorite: bool,
        last_used_at_ms: i64,
    ) -> String {
        let id = format!("{kind}-{hash}");
        store
            .conn()
            .execute(
                "INSERT INTO clipboard_items
                    (id, kind, title, text_content, content_hash, size_bytes,
                     created_at_ms, last_used_at_ms, is_favorite, deleted, metadata_json)
                 VALUES (?1, ?2, ?2, ?2, ?3, 0, 1000, ?4, ?5, 0, '{}')",
                params![id, kind, hash, last_used_at_ms, i32::from(favorite)],
            )
            .expect("seed kind row");
        id
    }

    #[test]
    fn export_all_with_filter_applies_kind_and_favorite_and_keeps_tags_aligned() {
        let (_root, store) = store("export-filter-json");
        let fav_text = seed_kind(&store, "fav-text", "text", true, 300);
        let plain_text = seed_kind(&store, "plain-text", "text", false, 200);
        let fav_link = seed_kind(&store, "fav-link", "link", true, 100);
        store.add_tag(&fav_text, "work").expect("tag fav text");
        store.add_tag(&plain_text, "work").expect("tag plain text");
        store.add_tag(&fav_link, "work").expect("tag fav link");

        // Unfiltered path is unchanged: all three live rows and their tags.
        let all = store.export_all().expect("all");
        assert_eq!(all["items"].as_array().expect("items").len(), 3);
        assert_eq!(all["tags"].as_object().expect("tags").len(), 3);

        // favorite_only keeps just favorites, and drops the non-favorite row's tags.
        let favorites = store
            .export_all_with_filter(None, true)
            .expect("favorite filter");
        let items = favorites["items"].as_array().expect("items");
        assert_eq!(items.len(), 2);
        let ids: Vec<&str> = items
            .iter()
            .map(|item| item["id"].as_str().expect("id"))
            .collect();
        assert!(ids.contains(&fav_text.as_str()));
        assert!(ids.contains(&fav_link.as_str()));
        assert!(!ids.contains(&plain_text.as_str()));
        let tags = favorites["tags"].as_object().expect("tags");
        assert_eq!(tags.len(), 2);
        assert!(tags.contains_key(&fav_text));
        assert!(tags.contains_key(&fav_link));

        // kind filter keeps only that kind regardless of favorite state.
        let texts = store
            .export_all_with_filter(Some("text"), false)
            .expect("kind filter");
        let items = texts["items"].as_array().expect("items");
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|item| item["kind"] == "text"));

        // Combined filters: favorite text only.
        let fav_texts = store
            .export_all_with_filter(Some("text"), true)
            .expect("combined filter");
        let items = fav_texts["items"].as_array().expect("items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], fav_text);
    }

    #[test]
    fn export_csv_with_filter_applies_kind_and_favorite() {
        let (_root, store) = store("export-filter-csv");
        let fav_text = seed_kind(&store, "fav-text", "text", true, 300);
        let plain_text = seed_kind(&store, "plain-text", "text", false, 200);
        let fav_link = seed_kind(&store, "fav-link", "link", true, 100);

        let all = store.export_csv().expect("all csv");
        assert_eq!(all.lines().count(), 4, "header + three live rows");

        let favorites = store
            .export_csv_with_filter(None, true)
            .expect("favorite csv");
        let lines: Vec<&str> = favorites.lines().collect();
        assert_eq!(lines.len(), 3, "header + two favorites");
        assert!(favorites.contains(&fav_text));
        assert!(favorites.contains(&fav_link));
        assert!(!favorites.contains(&plain_text));

        let texts = store
            .export_csv_with_filter(Some("text"), false)
            .expect("kind csv");
        assert_eq!(texts.lines().count(), 3, "header + two text rows");
        assert!(texts.contains(&fav_text));
        assert!(texts.contains(&plain_text));
        assert!(!texts.contains(&fav_link));

        let combined = store
            .export_csv_with_filter(Some("text"), true)
            .expect("combined csv");
        assert_eq!(
            combined.lines().count(),
            2,
            "header + one favorite text row"
        );
        assert!(combined.contains(&fav_text));
        assert!(!combined.contains(&plain_text));
        assert!(!combined.contains(&fav_link));
    }

    /// Like [`seed_kind`] but with an explicit `created_at_ms` so date boundaries are testable.
    fn seed_at(
        store: &WriteStore,
        hash: &str,
        kind: &str,
        favorite: bool,
        last_used_at_ms: i64,
        created_at_ms: i64,
    ) -> String {
        let id = format!("{kind}-{hash}");
        store
            .conn()
            .execute(
                "INSERT INTO clipboard_items
                    (id, kind, title, text_content, content_hash, size_bytes,
                     created_at_ms, last_used_at_ms, is_favorite, deleted, metadata_json)
                 VALUES (?1, ?2, ?2, ?2, ?3, 0, ?4, ?5, ?6, 0, '{}')",
                params![
                    id,
                    kind,
                    hash,
                    created_at_ms,
                    last_used_at_ms,
                    i32::from(favorite)
                ],
            )
            .expect("seed dated row");
        id
    }

    #[test]
    fn export_all_with_date_filter_honors_half_open_bounds_and_keeps_tags_aligned() {
        let (_root, store) = store("export-date-json");
        let before = seed_at(&store, "before", "text", false, 400, 999);
        let at_from = seed_at(&store, "at-from", "text", false, 300, 1000);
        let inside = seed_at(&store, "inside", "text", false, 200, 1500);
        let at_to = seed_at(&store, "at-to", "text", false, 100, 2000);
        for id in [&before, &at_from, &inside, &at_to] {
            store.add_tag(id, "work").expect("tag");
        }

        // No date filter is a zero-regression no-op, byte-for-byte.
        let unfiltered = store.export_all().expect("unfiltered");
        let no_date = store
            .export_all_with_date_filter(None, false, None, None)
            .expect("no date filter");
        assert_eq!(no_date, unfiltered, "no date filter must be a no-op");

        // [1000, 2000) keeps the inclusive lower bound and excludes the exclusive upper bound.
        let ranged = store
            .export_all_with_date_filter(None, false, Some(1000), Some(2000))
            .expect("date range");
        let items = ranged["items"].as_array().expect("items");
        let ids: Vec<&str> = items
            .iter()
            .map(|item| item["id"].as_str().expect("id"))
            .collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&at_from.as_str()));
        assert!(ids.contains(&inside.as_str()));
        assert!(!ids.contains(&before.as_str()));
        assert!(!ids.contains(&at_to.as_str()));
        // Tags follow exactly the exported ids; a date-excluded row's tag is dropped.
        let tags = ranged["tags"].as_object().expect("tags");
        assert_eq!(tags.len(), 2);
        assert!(tags.contains_key(&at_from));
        assert!(tags.contains_key(&inside));
        assert!(!tags.contains_key(&before));
        assert!(!tags.contains_key(&at_to));

        // One-sided bounds.
        let from_only = store
            .export_all_with_date_filter(None, false, Some(1500), None)
            .expect("from only");
        assert_eq!(from_only["items"].as_array().expect("items").len(), 2);
        let to_only = store
            .export_all_with_date_filter(None, false, None, Some(1000))
            .expect("to only");
        assert_eq!(to_only["items"].as_array().expect("items").len(), 1);

        // Invalid / inverted range yields an empty export (items AND tags).
        let invalid = store
            .export_all_with_date_filter(None, false, Some(2000), Some(1000))
            .expect("inverted range");
        assert_eq!(invalid["items"].as_array().expect("items").len(), 0);
        assert_eq!(invalid["tags"].as_object().expect("tags").len(), 0);
        let equal = store
            .export_all_with_date_filter(None, false, Some(1000), Some(1000))
            .expect("equal bounds");
        assert_eq!(equal["items"].as_array().expect("items").len(), 0);
    }

    #[test]
    fn export_csv_with_date_filter_honors_bounds_and_combines_with_other_filters() {
        let (_root, store) = store("export-date-csv");
        seed_at(&store, "before", "text", false, 400, 999);
        let at_from = seed_at(&store, "at-from", "text", false, 300, 1000);
        let inside = seed_at(&store, "inside", "text", false, 200, 1500);
        seed_at(&store, "at-to", "text", false, 100, 2000);

        let all = store.export_csv().expect("all csv");
        assert_eq!(all.lines().count(), 5, "header + four rows");

        // No date filter is byte-for-byte identical to the unfiltered CSV.
        assert_eq!(
            store
                .export_csv_with_date_filter(None, false, None, None)
                .expect("no date"),
            all
        );

        let ranged = store
            .export_csv_with_date_filter(None, false, Some(1000), Some(2000))
            .expect("ranged csv");
        assert_eq!(ranged.lines().count(), 3, "header + two rows");
        assert!(ranged.contains(&at_from));
        assert!(ranged.contains(&inside));
        assert!(!ranged.contains("text-before"));
        assert!(!ranged.contains("text-at-to"));

        // kind + favorite + date combine with AND.
        let fav_link_inside = seed_at(&store, "fav-link", "link", true, 50, 1800);
        let combined = store
            .export_csv_with_date_filter(Some("link"), true, Some(1000), Some(2000))
            .expect("combined csv");
        assert_eq!(combined.lines().count(), 2, "header + one row");
        assert!(combined.contains(&fav_link_inside));
        assert!(!combined.contains(&at_from));

        // Invalid range emits the header only.
        assert_eq!(
            store
                .export_csv_with_date_filter(None, false, Some(2000), Some(1000))
                .expect("invalid csv"),
            "id,kind,title,text,source_app,is_favorite,created_at_ms,size_bytes\n"
        );
    }
}
