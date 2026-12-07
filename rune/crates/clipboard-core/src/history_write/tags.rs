//! Tag association write path and global tag inventory.

use rusqlite::{Transaction, params};

use super::WriteError;
use crate::history_write::WriteStore;

/// Predefined colour names accepted by [`WriteStore::set_tag_color`] in addition to `#RRGGBB`.
/// Matching is case-insensitive; the caller's trimmed spelling is what gets stored.
const PREDEFINED_TAG_COLORS: &[&str] = &[
    "red", "green", "blue", "yellow", "orange", "purple", "gray", "grey", "black", "white",
];

/// Validates a tag colour and returns its trimmed, storable form.
///
/// Contract: `Some("#RRGGBB")` — exactly six ASCII hex digits after a mandatory `#` — or a name
/// from [`PREDEFINED_TAG_COLORS`] (case-insensitive). A blank value yields `Some("")`, i.e. the
/// clear sentinel matching the `tags.color` column's `NOT NULL DEFAULT ''`. Anything else returns
/// `None`, which the caller maps to [`WriteError::Invalid`] before any SQL is issued.
fn validate_tag_color(color: &str) -> Option<&str> {
    let trimmed = color.trim();
    if trimmed.is_empty() {
        return Some(trimmed);
    }
    if let Some(hex) = trimmed.strip_prefix('#') {
        return (hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then_some(trimmed);
    }
    let lowered = trimmed.to_ascii_lowercase();
    PREDEFINED_TAG_COLORS
        .contains(&lowered.as_str())
        .then_some(trimmed)
}

/// Trims and validates a tag name. Shared by every single-tag writer and the bulk wrappers so a
/// blank name is refused before any SQL is issued.
fn tag_name(tag: &str) -> Result<&str, WriteError> {
    let tag = tag.trim();
    if tag.is_empty() {
        return Err(WriteError::Invalid("empty tag name".into()));
    }
    Ok(tag)
}

/// Validates one `(from, to)` rename pair against the single-tag contract.
fn rename_pair<'a>(from: &'a str, to: &'a str) -> Result<(&'a str, &'a str), WriteError> {
    Ok((tag_name(from)?, tag_name(to)?))
}

/// Rename SQL for one pair, run against a caller-owned transaction so several pairs can commit or
/// roll back together. This is the same statement sequence as [`WriteStore::rename_tag`].
fn rename_tag_in_tx(tx: &Transaction<'_>, from: &str, to: &str) -> Result<u32, WriteError> {
    if from == to {
        return Ok(0);
    }
    // Preserve any colour already registered for the target; INSERT OR IGNORE keeps an existing
    // `tags` row authoritative over a fresh default one.
    tx.execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [to])
        .map_err(|error| WriteError::Query(error.to_string()))?;
    // Materialize the affected item ids first: an `INSERT ... SELECT` that reads the same
    // table it writes can skip rows as REPLACE deletes conflicts, so never combine the two
    // in one statement.
    let mut statement = tx
        .prepare("SELECT item_id FROM item_tags WHERE tag = ?1 ORDER BY item_id")
        .map_err(|error| WriteError::Query(error.to_string()))?;
    let rows = statement
        .query_map([from], |row| row.get::<_, String>(0))
        .map_err(|error| WriteError::Query(error.to_string()))?;
    let mut item_ids = Vec::new();
    for row in rows {
        item_ids.push(row.map_err(|error| WriteError::Query(error.to_string()))?);
    }
    drop(statement);

    let removed = tx
        .execute("DELETE FROM item_tags WHERE tag = ?1", [from])
        .map_err(|error| WriteError::Query(error.to_string()))?;
    for item_id in &item_ids {
        tx.execute(
            "INSERT OR IGNORE INTO item_tags (item_id, tag) VALUES (?1, ?2)",
            params![item_id, to],
        )
        .map_err(|error| WriteError::Query(error.to_string()))?;
    }
    let changed = removed as u32;
    tx.execute("DELETE FROM tags WHERE name = ?1", [from])
        .map_err(|error| WriteError::Query(error.to_string()))?;
    Ok(changed)
}

/// Delete SQL for one tag, run against a caller-owned transaction.
fn delete_tag_in_tx(tx: &Transaction<'_>, tag: &str) -> Result<u32, WriteError> {
    let changed = tx
        .execute("DELETE FROM item_tags WHERE tag = ?1", [tag])
        .map_err(|error| WriteError::Query(error.to_string()))? as u32;
    tx.execute("DELETE FROM tags WHERE name = ?1", [tag])
        .map_err(|error| WriteError::Query(error.to_string()))?;
    Ok(changed)
}

/// Colour SQL for one tag, run against a caller-owned transaction. Colour validation lives here
/// so the single-tag and bulk paths reject exactly the same values.
fn set_tag_color_in_tx(
    tx: &Transaction<'_>,
    tag: &str,
    color: Option<&str>,
) -> Result<u32, WriteError> {
    let stored = match color {
        None => "",
        Some(value) => validate_tag_color(value)
            .ok_or_else(|| WriteError::Invalid(format!("invalid tag colour: {value}")))?,
    };
    let changed = tx
        .execute(
            "UPDATE tags SET color = ?1 WHERE name = ?2",
            params![stored, tag],
        )
        .map_err(|error| WriteError::Query(error.to_string()))?;
    Ok(changed as u32)
}

impl WriteStore {
    pub fn add_tag(&self, id: &str, tag: &str) -> Result<(), WriteError> {
        let tag = tag.trim();
        if tag.is_empty() {
            return Err(WriteError::Invalid("empty tag".into()));
        }
        self.exists(id)?;
        let mut connection = self.conn();
        let transaction = connection
            .transaction()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        transaction
            .execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [tag])
            .map_err(|error| WriteError::Query(error.to_string()))?;
        transaction
            .execute(
                "INSERT OR IGNORE INTO item_tags (item_id, tag) VALUES (?1, ?2)",
                params![id, tag],
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(())
    }

    pub fn remove_tag(&self, id: &str, tag: &str) -> Result<(), WriteError> {
        self.exists(id)?;
        self.conn()
            .execute(
                "DELETE FROM item_tags WHERE item_id = ?1 AND tag = ?2",
                params![id, tag],
            )
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(())
    }

    pub fn tags(&self, id: &str) -> Result<Vec<String>, WriteError> {
        let connection = self.conn();
        let mut statement = connection
            .prepare("SELECT tag FROM item_tags WHERE item_id = ?1 ORDER BY tag")
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map([id], |row| row.get(0))
            .map_err(|error| WriteError::Query(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| WriteError::Query(error.to_string()))
    }

    /// Lists every distinct tag in use across all items, ordered by name.
    ///
    /// Unlike [`Self::tags`], which is scoped to one item, this is the global tag inventory the
    /// released app's `listAllTags` panel shows: a single tag attached to many items appears once.
    /// The list is derived from live `item_tags` associations, so a tag vanishes only when no
    /// item carries it any more; soft-deleting a row does not by itself remove its tags.
    pub fn all_tags(&self) -> Result<Vec<String>, WriteError> {
        let connection = self.conn();
        let mut statement = connection
            .prepare("SELECT DISTINCT tag FROM item_tags ORDER BY tag")
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let rows = statement
            .query_map([], |row| row.get(0))
            .map_err(|error| WriteError::Query(error.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| WriteError::Query(error.to_string()))
    }

    /// Renames a global tag across every item that carries it, returning the number of
    /// `item_tags` rows changed (cross-item count, not the number of distinct items). The target
    /// name is also registered in the `tags` table so colour metadata can follow it. Existing
    /// associations already using `to` are collapsed by `INSERT OR IGNORE`, so the operation is
    /// idempotent: a second call finds no `from` rows and returns 0. Blank inputs are rejected and
    /// `from == to` is a no-op returning 0, so a typo cannot wipe associations.
    pub fn rename_tag(&self, from: &str, to: &str) -> Result<u32, WriteError> {
        let (from, to) = rename_pair(from, to)?;
        let mut connection = self.conn();
        let transaction = connection
            .transaction()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let changed = rename_tag_in_tx(&transaction, from, to)?;
        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(changed)
    }

    /// Deletes a global tag from every item that carries it, returning the number of `item_tags`
    /// rows removed. The `tags` registry row is removed too, so the tag no longer appears in
    /// [`Self::all_tags`] (which derives the inventory from live associations). A tag that is not
    /// attached to any item returns 0 even if a stale `tags` registry row exists — harmless
    /// because the inventory never reads that table.
    pub fn delete_tag(&self, tag: &str) -> Result<u32, WriteError> {
        let tag = tag_name(tag)?;
        let mut connection = self.conn();
        let transaction = connection
            .transaction()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let changed = delete_tag_in_tx(&transaction, tag)?;
        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(changed)
    }

    /// Sets (or clears) the colour metadata of a global tag, returning the number of `tags`
    /// registry rows changed — `0` when the tag is not registered. `None` (or a blank string)
    /// clears the colour back to the column's `''` default; `Some` values are checked by
    /// [`validate_tag_color`] and malformed formats are rejected with [`WriteError::Invalid`]
    /// before any row write is issued.
    ///
    /// `tags.color` is the released build's per-tag colour metadata. This preview keeps it in the
    /// local `tags` registry that [`Self::add_tag`] populates; the tag inventory is still derived
    /// from live `item_tags`, so a colour change never adds or removes a tag from the list.
    pub fn set_tag_color(&self, tag: &str, color: Option<&str>) -> Result<u32, WriteError> {
        let tag = tag_name(tag)?;
        let mut connection = self.conn();
        let transaction = connection
            .transaction()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let changed = set_tag_color_in_tx(&transaction, tag, color)?;
        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(changed)
    }

    /// Applies every `(from, to)` rename in one transaction. All pairs are validated up front;
    /// any failure (invalid input or SQL error) drops the transaction and rolls back **all**
    /// earlier pairs. Returns the summed `item_tags` row count (cross-item rows, not items).
    /// An empty batch is a successful no-op returning 0.
    pub fn bulk_rename_tags(&self, pairs: &[(String, String)]) -> Result<u32, WriteError> {
        if pairs.is_empty() {
            return Ok(0);
        }
        let validated = pairs
            .iter()
            .map(|(from, to)| rename_pair(from, to))
            .collect::<Result<Vec<_>, _>>()?;
        let mut connection = self.conn();
        let transaction = connection
            .transaction()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let mut total = 0u32;
        for (from, to) in validated {
            total = total.saturating_add(rename_tag_in_tx(&transaction, from, to)?);
        }
        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(total)
    }

    /// Sets (or clears) every tag colour in one transaction, reusing the same validation and SQL
    /// as [`Self::set_tag_color`]. A malformed colour in any pair rolls the whole batch back.
    /// Returns the summed changed-row count (SQLite counts matched rows even when the stored value
    /// is unchanged). An empty batch is a successful no-op returning 0.
    pub fn bulk_set_tag_colors(
        &self,
        pairs: &[(String, Option<String>)],
    ) -> Result<u32, WriteError> {
        if pairs.is_empty() {
            return Ok(0);
        }
        let validated = pairs
            .iter()
            .map(|(tag, color)| {
                let tag = tag_name(tag)?;
                match color.as_deref() {
                    None => Ok((tag, None)),
                    Some(value) => validate_tag_color(value)
                        .map(|stored| (tag, Some(stored)))
                        .ok_or_else(|| WriteError::Invalid(format!("invalid tag colour: {value}"))),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut connection = self.conn();
        let transaction = connection
            .transaction()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let mut total = 0u32;
        for (tag, color) in validated {
            total = total.saturating_add(set_tag_color_in_tx(&transaction, tag, color)?);
        }
        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(total)
    }

    /// Deletes every global tag in one transaction with the same all-or-nothing guarantee as the
    /// other bulk writers. Returns the summed `item_tags` row count; an empty batch returns 0.
    pub fn bulk_delete_tags(&self, tags: &[String]) -> Result<u32, WriteError> {
        if tags.is_empty() {
            return Ok(0);
        }
        let validated = tags
            .iter()
            .map(|tag| tag_name(tag))
            .collect::<Result<Vec<_>, _>>()?;
        let mut connection = self.conn();
        let transaction = connection
            .transaction()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        let mut total = 0u32;
        for tag in validated {
            total = total.saturating_add(delete_tag_in_tx(&transaction, tag)?);
        }
        transaction
            .commit()
            .map_err(|error| WriteError::Query(error.to_string()))?;
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_write::test_support::*;

    #[test]
    fn edit_and_tags_round_trip() {
        let (_root, store) = store("edit-tags");
        let outcome = store.capture("old", "test", false).expect("capture");
        store.edit_text(&outcome.id, "new").expect("edit");
        let text: String = store
            .conn()
            .query_row(
                "SELECT text_content FROM clipboard_items WHERE id = ?1",
                [&outcome.id],
                |row| row.get(0),
            )
            .expect("read text");
        assert_eq!(text, "new");
        store.add_tag(&outcome.id, "work").expect("add tag");
        store
            .add_tag(&outcome.id, "work")
            .expect("duplicate tag is ignored");
        assert_eq!(store.tags(&outcome.id).expect("tags"), vec!["work"]);
        store.remove_tag(&outcome.id, "work").expect("remove tag");
        assert!(store.tags(&outcome.id).expect("tags").is_empty());
    }

    #[test]
    fn all_tags_lists_distinct_tags_across_items_in_name_order() {
        let (_root, store) = store("all-tags");
        // Empty inventory is a valid read, not an error.
        assert!(store.all_tags().expect("empty all_tags").is_empty());

        let first = store.capture("alpha", "test", false).expect("capture");
        let second = store.capture("beta", "test", false).expect("capture");
        store.add_tag(&first.id, "zebra").expect("tag");
        store.add_tag(&first.id, "work").expect("tag");
        store.add_tag(&second.id, "work").expect("tag"); // duplicate across items
        store.add_tag(&second.id, "alpha").expect("tag");

        // "work" is attached to two items but must appear once; order is by tag name.
        assert_eq!(
            store.all_tags().expect("all_tags"),
            vec!["alpha", "work", "zebra"]
        );

        // Removing one item's association keeps the tag while any other item still carries it.
        store.remove_tag(&first.id, "work").expect("remove tag");
        assert_eq!(
            store.all_tags().expect("all_tags"),
            vec!["alpha", "work", "zebra"]
        );
        store.remove_tag(&second.id, "work").expect("remove tag");
        assert_eq!(store.all_tags().expect("all_tags"), vec!["alpha", "zebra"]);
    }

    /// F23: rename_tag rewrites every item association, returns the affected row count, is
    /// idempotent, and rejects invalid/no-op rename requests.
    #[test]
    fn rename_tag_updates_cross_item_associations_and_is_idempotent() {
        let (_root, store) = store("rename-tag-global");
        let first = store.capture("alpha", "test", false).expect("capture");
        let second = store.capture("beta", "test", false).expect("capture");
        store.add_tag(&first.id, "work").expect("tag");
        store.add_tag(&second.id, "work").expect("tag");
        store.add_tag(&second.id, "keep").expect("tag");

        // Two item associations carry "work"; the count is rows, not distinct items.
        assert_eq!(store.rename_tag("work", "job").expect("rename"), 2);
        assert_eq!(store.tags(&first.id).expect("tags"), vec!["job"]);
        assert_eq!(store.tags(&second.id).expect("tags"), vec!["job", "keep"]);
        assert_eq!(
            store.all_tags().expect("all_tags"),
            vec!["job", "keep"],
            "old tag vanishes from the global inventory"
        );

        // Idempotent: a second call finds no "work" rows and returns 0 without changing anything.
        assert_eq!(store.rename_tag("work", "job").expect("idempotent"), 0);
        assert_eq!(store.all_tags().expect("all_tags"), vec!["job", "keep"]);

        // A tag that does not exist returns 0; a no-op rename returns 0; blank names are rejected.
        assert_eq!(store.rename_tag("missing", "x").expect("missing"), 0);
        assert_eq!(store.rename_tag("job", "job").expect("no-op"), 0);
        assert!(matches!(
            store.rename_tag(" ", "x"),
            Err(WriteError::Invalid(_))
        ));
        assert!(matches!(
            store.rename_tag("job", "  "),
            Err(WriteError::Invalid(_))
        ));
    }

    /// F23: rename_tag merges cleanly when the target tag already exists on some items.
    #[test]
    fn rename_tag_merges_into_an_existing_target_without_duplicates() {
        let (_root, store) = store("rename-tag-merge");
        let first = store.capture("alpha", "test", false).expect("capture");
        let second = store.capture("beta", "test", false).expect("capture");
        store.add_tag(&first.id, "old").expect("tag");
        store.add_tag(&second.id, "new").expect("tag");
        store.add_tag(&second.id, "old").expect("tag");

        assert_eq!(store.rename_tag("old", "new").expect("merge"), 2);
        assert_eq!(store.tags(&first.id).expect("tags"), vec!["new"]);
        assert_eq!(store.tags(&second.id).expect("tags"), vec!["new"]);
        assert_eq!(store.all_tags().expect("all_tags"), vec!["new"]);
    }

    /// F23: delete_tag removes every association, returns the affected row count, and is
    /// idempotent for absent tags.
    #[test]
    fn delete_tag_removes_cross_item_associations_and_is_idempotent() {
        let (_root, store) = store("delete-tag-global");
        let first = store.capture("alpha", "test", false).expect("capture");
        let second = store.capture("beta", "test", false).expect("capture");
        store.add_tag(&first.id, "work").expect("tag");
        store.add_tag(&second.id, "work").expect("tag");
        store.add_tag(&second.id, "keep").expect("tag");

        assert_eq!(store.delete_tag("work").expect("delete"), 2);
        assert!(store.tags(&first.id).expect("tags").is_empty());
        assert_eq!(store.tags(&second.id).expect("tags"), vec!["keep"]);
        assert_eq!(store.all_tags().expect("all_tags"), vec!["keep"]);

        // Absent tag returns 0; blank name is rejected; remaining tags are untouched.
        assert_eq!(store.delete_tag("work").expect("idempotent"), 0);
        assert_eq!(store.delete_tag("missing").expect("missing"), 0);
        assert!(matches!(store.delete_tag(" "), Err(WriteError::Invalid(_))));
        assert_eq!(store.all_tags().expect("all_tags"), vec!["keep"]);
    }

    /// F23 second round: `set_tag_color` validates the `#RRGGBB` / predefined-name contract,
    /// clears on `None`, returns 0 for an absent tag, and never persists a rejected value.
    #[test]
    fn set_tag_color_validates_stores_and_clears() {
        let (_root, store) = store("set-tag-color");
        let first = store.capture("alpha", "test", false).expect("capture");
        store.add_tag(&first.id, "work").expect("tag");
        store.add_tag(&first.id, "keep").expect("tag");

        let read_color = |name: &str| -> String {
            store
                .conn()
                .query_row("SELECT color FROM tags WHERE name = ?1", [name], |row| {
                    row.get(0)
                })
                .expect("read colour")
        };

        // Valid hex is stored trimmed and exactly one registry row changes.
        assert_eq!(
            store
                .set_tag_color("work", Some(" #1A6AE8 "))
                .expect("set hex"),
            1
        );
        assert_eq!(read_color("work"), "#1A6AE8");
        assert_eq!(read_color("keep"), "", "an unrelated tag keeps its default");

        // Predefined names are accepted case-insensitively, stored in the caller's spelling.
        assert_eq!(
            store.set_tag_color("work", Some("Red")).expect("set name"),
            1
        );
        assert_eq!(read_color("work"), "Red");

        // None and blank strings clear back to the NOT NULL DEFAULT '' sentinel.
        assert_eq!(store.set_tag_color("work", None).expect("clear"), 1);
        assert_eq!(read_color("work"), "");
        assert_eq!(
            store
                .set_tag_color("work", Some("   "))
                .expect("blank clear"),
            1
        );
        assert_eq!(read_color("work"), "");

        // Absent tag returns 0; blank tag names and malformed colours are rejected before SQL.
        assert_eq!(
            store
                .set_tag_color("missing", Some("#1a6ae8"))
                .expect("absent"),
            0
        );
        assert!(matches!(
            store.set_tag_color(" ", Some("#1a6ae8")),
            Err(WriteError::Invalid(_))
        ));
        for bad in [
            "rgb(1, 2, 3)",
            "#12",
            "#12345",
            "not-a-colour",
            "#gggggg",
            "#",
        ] {
            assert!(
                matches!(
                    store.set_tag_color("work", Some(bad)),
                    Err(WriteError::Invalid(_))
                ),
                "{bad} must be rejected"
            );
        }
        assert_eq!(read_color("work"), "", "rejected writes never persist");
    }

    /// F23 round 4: bulk_rename_tags applies every pair, returns the cross-item row count and is
    /// idempotent for pairs whose source no longer exists.
    #[test]
    fn bulk_rename_tags_applies_all_pairs_and_is_idempotent() {
        let (_root, store) = store("bulk-rename");
        let a = store.capture("alpha", "test", false).expect("a").id;
        let b = store.capture("beta", "test", false).expect("b").id;
        store.add_tag(&a, "work").expect("tag");
        store.add_tag(&b, "work").expect("tag");
        store.add_tag(&b, "keep").expect("tag");

        let pairs = vec![
            ("work".to_owned(), "job".to_owned()),
            ("keep".to_owned(), "saved".to_owned()),
        ];
        assert_eq!(store.bulk_rename_tags(&pairs).expect("bulk"), 3);
        assert_eq!(store.tags(&a).expect("tags"), vec!["job"]);
        assert_eq!(store.tags(&b).expect("tags"), vec!["job", "saved"]);
        assert_eq!(store.all_tags().expect("all"), vec!["job", "saved"]);

        // Re-applying the same pairs finds no sources: idempotent, no new rows.
        assert_eq!(store.bulk_rename_tags(&pairs).expect("idempotent"), 0);
        assert_eq!(store.all_tags().expect("all"), vec!["job", "saved"]);
    }

    /// F23 round 4: a bad second pair rolls the first (already successful) pair back entirely.
    #[test]
    fn bulk_rename_tags_rolls_back_every_pair_on_invalid_input() {
        let (_root, store) = store("bulk-rename-rollback");
        let a = store.capture("alpha", "test", false).expect("a").id;
        let b = store.capture("beta", "test", false).expect("b").id;
        store.add_tag(&a, "work").expect("tag");
        store.add_tag(&b, "job").expect("tag");

        let bad = vec![
            ("work".to_owned(), "job".to_owned()),
            ("job".to_owned(), "  ".to_owned()),
        ];
        assert!(matches!(
            store.bulk_rename_tags(&bad),
            Err(WriteError::Invalid(_))
        ));
        assert_eq!(store.tags(&a).expect("tags a"), vec!["work"]);
        assert_eq!(store.tags(&b).expect("tags b"), vec!["job"]);
        assert_eq!(store.all_tags().expect("all"), vec!["job", "work"]);
    }

    /// F23 round 4: bulk_set_tag_colors applies all pairs, and a malformed colour in the second
    /// pair must not leave the first pair's write behind.
    #[test]
    fn bulk_set_tag_colors_applies_all_and_rolls_back_on_bad_colour() {
        let (_root, store) = store("bulk-colour");
        let a = store.capture("alpha", "test", false).expect("a").id;
        store.add_tag(&a, "work").expect("tag");
        store.add_tag(&a, "keep").expect("tag");
        let read_color = |name: &str| -> String {
            store
                .conn()
                .query_row("SELECT color FROM tags WHERE name = ?1", [name], |row| {
                    row.get(0)
                })
                .expect("colour")
        };

        let pairs = vec![
            ("work".to_owned(), Some("#1A6AE8".to_owned())),
            ("keep".to_owned(), Some("Red".to_owned())),
        ];
        assert_eq!(store.bulk_set_tag_colors(&pairs).expect("bulk"), 2);
        assert_eq!(read_color("work"), "#1A6AE8");
        assert_eq!(read_color("keep"), "Red");

        let bad = vec![
            ("work".to_owned(), Some("Green".to_owned())),
            ("keep".to_owned(), Some("rgb(1,2,3)".to_owned())),
        ];
        assert!(matches!(
            store.bulk_set_tag_colors(&bad),
            Err(WriteError::Invalid(_))
        ));
        assert_eq!(read_color("work"), "#1A6AE8");
        assert_eq!(read_color("keep"), "Red");

        // None clears both; SQLite counts matched rows even when the value was already ''.
        let clear = vec![("work".to_owned(), None), ("keep".to_owned(), None)];
        assert_eq!(store.bulk_set_tag_colors(&clear).expect("clear"), 2);
        assert_eq!(read_color("work"), "");
        assert_eq!(read_color("keep"), "");
    }

    /// F23 round 4: empty batches are successful no-ops, and bulk_delete_tags shares the same
    /// all-or-nothing guarantee.
    #[test]
    fn bulk_tag_writes_handle_empty_batches_and_delete() {
        let (_root, store) = store("bulk-empty-delete");
        let a = store.capture("alpha", "test", false).expect("a").id;
        let b = store.capture("beta", "test", false).expect("b").id;
        store.add_tag(&a, "work").expect("tag");
        store.add_tag(&b, "work").expect("tag");

        assert_eq!(store.bulk_rename_tags(&[]).expect("empty rename"), 0);
        assert_eq!(store.bulk_set_tag_colors(&[]).expect("empty colour"), 0);
        assert_eq!(store.bulk_delete_tags(&[]).expect("empty delete"), 0);
        assert_eq!(store.all_tags().expect("all"), vec!["work"]);

        let bad_delete = vec!["work".to_owned(), " ".to_owned()];
        assert!(matches!(
            store.bulk_delete_tags(&bad_delete),
            Err(WriteError::Invalid(_))
        ));
        assert_eq!(store.all_tags().expect("all"), vec!["work"]);

        assert_eq!(
            store
                .bulk_delete_tags(&["work".to_owned()])
                .expect("bulk delete"),
            2
        );
        assert!(store.all_tags().expect("all").is_empty());
    }
}
