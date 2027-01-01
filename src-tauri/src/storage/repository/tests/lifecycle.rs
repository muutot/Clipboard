//! Text edits, favorites, soft delete and kind deletion scenarios.

use super::*;

#[test]
fn update_text_item_replaces_payload_and_preserves_record_metadata() {
    let database = Database::open_in_memory().unwrap();
    let mut original = text_item("editable", "old-hash", 100);
    original.last_used_at_ms = Some(150);
    original.is_favorite = true;
    original.icon_path = Some("icons/test.png".to_owned());
    original.metadata_json = Some(r#"{"custom":"value"}"#.to_owned());
    database.save_item(&original).unwrap();

    assert!(
        database
            .update_text_item(&TextItemUpdate {
                id: "editable",
                kind: ClipboardKind::Link,
                title: "updated title",
                text_content: "https://example.com",
                content_hash: "new-hash",
                size_bytes: 19,
                custom_title: None,
                html_content: None,
                rtf_content: None,
            })
            .unwrap()
    );

    let saved = database.get_item("editable").unwrap().unwrap();
    assert_eq!(saved.kind, ClipboardKind::Link);
    assert_eq!(saved.title, "updated title");
    assert_eq!(saved.text_content.as_deref(), Some("https://example.com"));
    assert_eq!(saved.content_hash, "new-hash");
    assert_eq!(saved.size_bytes, 19);
    assert_eq!(saved.source_app, original.source_app);
    assert_eq!(saved.created_at_ms, original.created_at_ms);
    assert_eq!(saved.last_used_at_ms, original.last_used_at_ms);
    assert_eq!(saved.is_favorite, original.is_favorite);
    assert_eq!(saved.icon_path, original.icon_path);
    assert_eq!(saved.metadata_json, original.metadata_json);
    assert_eq!(database.read_search_outbox(20).unwrap().len(), 2);
}

#[test]
fn update_text_item_preserves_rich_content_when_replacements_are_omitted() {
    let database = Database::open_in_memory().unwrap();
    let mut original = text_item("rich-edit", "old-rich-hash", 100);
    original.html_content = Some("<p>old html</p>".to_owned());
    original.rtf_content = Some("{\\rtf old}".to_owned());
    database.save_item(&original).unwrap();

    assert!(
        database
            .update_text_item(&TextItemUpdate {
                id: "rich-edit",
                kind: ClipboardKind::Text,
                title: "edited",
                text_content: "edited body",
                content_hash: "new-rich-hash",
                size_bytes: 11,
                custom_title: None,
                html_content: None,
                rtf_content: None,
            })
            .unwrap()
    );

    let saved = database.get_item("rich-edit").unwrap().unwrap();
    assert_eq!(saved.text_content.as_deref(), Some("edited body"));
    assert_eq!(saved.html_content.as_deref(), Some("<p>old html</p>"));
    assert_eq!(saved.rtf_content.as_deref(), Some("{\\rtf old}"));
}

#[test]
fn update_text_item_replaces_rich_content_when_snapshots_are_supplied() {
    let database = Database::open_in_memory().unwrap();
    let mut original = text_item("rich-replace", "old-rich-replace-hash", 100);
    original.html_content = Some("<p>old html</p>".to_owned());
    original.rtf_content = Some("{\\rtf old}".to_owned());
    database.save_item(&original).unwrap();

    assert!(
        database
            .update_text_item(&TextItemUpdate {
                id: "rich-replace",
                kind: ClipboardKind::Text,
                title: "edited",
                text_content: "edited body",
                content_hash: "new-rich-replace-hash",
                size_bytes: 11,
                custom_title: None,
                html_content: Some("edited body"),
                rtf_content: Some("{\\rtf1\\ansi\\uc1 edited body}"),
            })
            .unwrap()
    );

    let saved = database.get_item("rich-replace").unwrap().unwrap();
    assert_eq!(saved.html_content.as_deref(), Some("edited body"));
    assert_eq!(
        saved.rtf_content.as_deref(),
        Some("{\\rtf1\\ansi\\uc1 edited body}")
    );
}

#[test]
fn update_text_item_rejects_oversized_rich_snapshot_without_mutation() {
    let database = Database::open_in_memory().unwrap();
    let mut original = text_item("rich-limit", "rich-limit-hash", 100);
    original.html_content = Some("<p>small</p>".to_owned());
    database.save_item(&original).unwrap();
    let oversized = "x".repeat(10_000_001);

    let result = database.update_text_item(&TextItemUpdate {
        id: "rich-limit",
        kind: ClipboardKind::Text,
        title: "edited",
        text_content: "edited body",
        content_hash: "rich-limit-new-hash",
        size_bytes: 11,
        custom_title: None,
        html_content: Some(&oversized),
        rtf_content: None,
    });

    assert!(result.is_err());
    let saved = database.get_item("rich-limit").unwrap().unwrap();
    assert_eq!(saved.text_content.as_deref(), Some("content-rich-limit"));
    assert_eq!(saved.html_content.as_deref(), Some("<p>small</p>"));
}

#[test]
fn update_text_item_merges_custom_title_without_dropping_other_metadata() {
    let database = Database::open_in_memory().unwrap();
    let mut original = text_item("metadata-edit", "old-metadata-hash", 100);
    original.metadata_json = Some(r#"{"width":120,"custom":"value"}"#.to_owned());
    database.save_item(&original).unwrap();

    assert!(
        database
            .update_text_item(&TextItemUpdate {
                id: "metadata-edit",
                kind: ClipboardKind::Text,
                title: "Custom heading",
                text_content: "body text",
                content_hash: "new-metadata-hash",
                size_bytes: 9,
                custom_title: Some(true),
                html_content: None,
                rtf_content: None,
            })
            .unwrap()
    );

    let saved = database.get_item("metadata-edit").unwrap().unwrap();
    let metadata: serde_json::Value =
        serde_json::from_str(saved.metadata_json.as_deref().unwrap()).unwrap();
    assert_eq!(metadata["width"], 120);
    assert_eq!(metadata["custom"], "value");
    assert_eq!(metadata["customTitle"], true);
}

fn text_edit_after_metadata_change(change_tags: bool, clear: bool) {
    let root =
        std::env::temp_dir().join(format!("clipboard-edit-metadata-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let database = Database::open(root.join("fixture.sqlite3")).unwrap();
    let other = Database::open(root.join("fixture.sqlite3")).unwrap();
    let mut original = text_item("editable", "old-hash", 100);
    original.metadata_json = Some(
        serde_json::json!({"tags": ["before"], "codeLanguage": "Python", "custom": "keep"})
            .to_string(),
    );
    database.save_item(&original).unwrap();

    // Use the same source lookup/title preparation as update_clipboard_text.
    let source = database
        .get_items_by_ids(&["editable".into()])
        .unwrap()
        .remove(0);
    let custom_title = crate::commands::clipboard::resolve_custom_title(
        "Custom heading",
        "edited body",
        source.metadata_json.as_deref(),
    );
    if change_tags {
        let tags = if clear {
            vec![]
        } else {
            vec!["after".to_owned()]
        };
        assert!(other.set_tags("editable", &tags).unwrap());
    } else {
        assert!(
            other
                .set_code_language("editable", (!clear).then_some("Rust"))
                .unwrap()
        );
    }
    let latest = other.get_item("editable").unwrap().unwrap();
    let tags_before = other.list_all_tags().unwrap();
    let mut expected: serde_json::Value =
        serde_json::from_str(latest.metadata_json.as_deref().unwrap()).unwrap();
    expected["customTitle"] = custom_title.into();
    assert!(
        database
            .update_text_item(&TextItemUpdate {
                id: "editable",
                kind: source.kind,
                title: "Custom heading",
                text_content: "edited body",
                content_hash: "edited-hash",
                size_bytes: 11,
                custom_title: Some(custom_title),
                html_content: None,
                rtf_content: None,
            })
            .unwrap()
    );
    let stored = database.get_item("editable").unwrap().unwrap();
    let actual: serde_json::Value =
        serde_json::from_str(stored.metadata_json.as_deref().unwrap()).unwrap();
    let tags_after = other.list_all_tags().unwrap();
    drop(other);
    drop(database);
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(
        actual, expected,
        "text edit overwrote a later metadata commit"
    );
    assert_eq!(tags_after, tags_before);
    assert_eq!(stored.text_content.as_deref(), Some("edited body"));
    assert_eq!(stored.title, "Custom heading");
}

#[test]
fn update_text_item_preserves_concurrent_tag_change() {
    text_edit_after_metadata_change(true, false);
}

#[test]
fn update_text_item_preserves_concurrent_tag_clear() {
    text_edit_after_metadata_change(true, true);
}

#[test]
fn update_text_item_preserves_concurrent_language_change() {
    text_edit_after_metadata_change(false, false);
}

#[test]
fn update_text_item_preserves_concurrent_language_clear() {
    text_edit_after_metadata_change(false, true);
}

#[test]
fn update_text_item_custom_title_is_boolean_and_preserves_metadata_shapes() {
    for raw in [
        None,
        Some("{broken"),
        Some("[]"),
        Some(r#""scalar""#),
        Some(r#"{"custom":"keep","customTitle":true,"tags":["keep"]}"#),
    ] {
        for flag in [None, Some(true), Some(false)] {
            let database = Database::open_in_memory().unwrap();
            let mut original = text_item("editable", "old-hash", 100);
            original.metadata_json = raw.map(str::to_owned);
            database.save_item(&original).unwrap();
            let tags_before = database.list_all_tags().unwrap();
            assert!(
                database
                    .update_text_item(&TextItemUpdate {
                        id: "editable",
                        kind: ClipboardKind::Text,
                        title: "edited",
                        text_content: "edited body",
                        content_hash: "edited-hash",
                        size_bytes: 11,
                        custom_title: flag,
                        html_content: None,
                        rtf_content: None,
                    })
                    .unwrap()
            );
            let stored = database.get_item("editable").unwrap().unwrap();
            if let Some(flag) = flag {
                let mut expected = raw
                    .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok())
                    .filter(serde_json::Value::is_object)
                    .unwrap_or_else(|| serde_json::json!({}));
                expected["customTitle"] = flag.into();
                let actual: serde_json::Value =
                    serde_json::from_str(stored.metadata_json.as_deref().unwrap()).unwrap();
                assert_eq!(actual, expected);
                assert_eq!(
                    crate::commands::clipboard::metadata_custom_title(
                        stored.metadata_json.as_deref()
                    ),
                    Some(flag)
                );
            } else {
                assert_eq!(stored.metadata_json, original.metadata_json);
            }
            assert_eq!(database.list_all_tags().unwrap(), tags_before);
        }
    }
}

#[test]
fn update_text_item_rejects_hash_collisions_without_partial_changes() {
    let database = Database::open_in_memory().unwrap();
    let original = text_item("original", "original-hash", 100);
    let existing = text_item("existing", "existing-hash", 200);
    database.save_item(&original).unwrap();
    database.save_item(&existing).unwrap();

    let result = database.update_text_item(&TextItemUpdate {
        id: "original",
        kind: ClipboardKind::Text,
        title: "colliding title",
        text_content: "colliding content",
        content_hash: "existing-hash",
        size_bytes: 17,
        custom_title: Some(true),
        html_content: None,
        rtf_content: None,
    });

    assert!(matches!(result, Err(StorageError::Sqlite(_))));
    assert_eq!(
        database.get_item("original").unwrap().unwrap(),
        ClipboardItem {
            last_used_at_ms: Some(original.created_at_ms),
            ..original
        }
    );
    assert_eq!(database.read_search_outbox(20).unwrap().len(), 2);
}

#[test]
fn favorite_must_be_removed_before_direct_deletion() {
    let database = Database::open_in_memory().unwrap();
    database.save_item(&text_item("item", "hash", 100)).unwrap();
    assert!(database.set_favorite("item", true).unwrap());

    assert!(matches!(
        database.delete_item("item"),
        Err(StorageError::FavoriteMustBeRemoved(id)) if id == "item"
    ));
    assert!(database.set_favorite("item", false).unwrap());
    assert!(database.delete_item("item").unwrap());
    assert_eq!(database.item_count().unwrap(), 0);
}

#[test]
fn favorite_ignores_soft_deleted_rows() {
    let database = Database::open_in_memory().unwrap();
    database
        .save_item(&text_item("active", "hash-active", 100))
        .unwrap();
    database
        .save_item(&text_item("deleted", "hash-deleted", 200))
        .unwrap();
    assert!(database.soft_delete("deleted").unwrap());

    // A deleted row must not become favorited: favorites are exempt from
    // recycle-bin expiry, so this would pin invisible data forever.
    assert!(!database.set_favorite("deleted", true).unwrap());
    assert!(
        !database
            .set_favorite_batch(&["active".to_owned(), "deleted".to_owned()], true)
            .unwrap()
    );
    assert!(!database.get_item("deleted").unwrap().unwrap().is_favorite);
    assert!(!database.get_item("active").unwrap().unwrap().is_favorite);
}

#[test]
fn merge_text_item_soft_deletes_source_and_refreshes_survivor_usage() {
    let database = Database::open_in_memory().unwrap();
    let mut edited = text_item("edited", "hash-edited", 100);
    edited.last_used_at_ms = Some(150);
    let mut survivor = text_item("survivor", "hash-survivor", 200);
    survivor.last_used_at_ms = Some(250);
    survivor.is_favorite = true;
    database.save_item(&edited).unwrap();
    database.save_item(&survivor).unwrap();

    assert!(
        database
            .merge_text_item(&TextItemMerge {
                survivor_id: "survivor".to_owned(),
                merged_id: "edited".to_owned(),
            })
            .unwrap()
    );

    // The edited row moved to the recycle bin; the survivor kept every
    // content field but received the fresh usage stamp.
    let active = database
        .list_recent(50, 0, &HistoryFilter::default())
        .unwrap();
    assert_eq!(
        active
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["survivor"]
    );
    let recycled = database.list_deleted(50, 0).unwrap();
    assert_eq!(
        recycled
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["edited"]
    );
    let kept = &active[0];
    assert_eq!(kept.content_hash, "hash-survivor");
    assert!(kept.is_favorite);
    assert!(kept.last_used_at_ms.unwrap() > 250);

    // Search index follows both transitions: a delete for the merged row and
    // the survivor stays addressable (usage is not a search field, so no
    // upsert is required for it).
    let outbox = database.read_search_outbox(20).unwrap();
    assert!(
        outbox
            .iter()
            .any(|event| event.item_id == "edited" && event.operation == SearchOperation::Delete)
    );
}

#[test]
fn merge_text_item_transfers_favorite_and_refuses_identical_ids() {
    let database = Database::open_in_memory().unwrap();
    database
        .save_item(&text_item("kept", "hash-kept", 100))
        .unwrap();
    let mut favorite = text_item("favorite", "hash-favorite", 200);
    favorite.is_favorite = true;
    database.save_item(&favorite).unwrap();

    // A favorite edit that collides merges instead of refusing: the content
    // survives, so the favorite protection must survive with it (mirroring
    // the capture upsert's `MAX(old, new)`).
    assert!(
        database
            .merge_text_item(&TextItemMerge {
                survivor_id: "kept".to_owned(),
                merged_id: "favorite".to_owned(),
            })
            .unwrap()
    );
    let active = database
        .list_recent(50, 0, &HistoryFilter::default())
        .unwrap();
    assert_eq!(
        active
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["kept"]
    );
    assert!(active[0].is_favorite);
    let recycled = database.list_deleted(50, 0).unwrap();
    assert_eq!(
        recycled
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["favorite"]
    );

    // Same id on both sides is a programming error, not a self-delete.
    let self_merge = database.merge_text_item(&TextItemMerge {
        survivor_id: "kept".to_owned(),
        merged_id: "kept".to_owned(),
    });
    assert!(self_merge.is_err());
    assert_eq!(
        database
            .list_recent(50, 0, &HistoryFilter::default())
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn merge_text_item_restores_a_recycled_survivor() {
    let database = Database::open_in_memory().unwrap();
    database
        .save_item(&text_item("edited", "hash-edited", 100))
        .unwrap();
    database
        .save_item(&text_item("recycled", "hash-survivor", 200))
        .unwrap();
    assert!(database.soft_delete("recycled").unwrap());

    // The unique key covers soft-deleted rows, so an edit can collide with a
    // recycled record; merging resurrects it, matching capture dedup.
    assert!(
        database
            .merge_text_item(&TextItemMerge {
                survivor_id: "recycled".to_owned(),
                merged_id: "edited".to_owned(),
            })
            .unwrap()
    );
    let active = database
        .list_recent(50, 0, &HistoryFilter::default())
        .unwrap();
    assert_eq!(
        active
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["recycled"]
    );
    // The survivor left the recycle bin; the merged row is its only tenant.
    assert_eq!(
        database
            .list_deleted(50, 0)
            .unwrap()
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["edited"]
    );
}

#[test]
fn batch_favorite_is_atomic_and_deduplicates_ids() {
    let database = Database::open_in_memory().unwrap();
    database
        .save_item(&text_item("first", "hash-first", 100))
        .unwrap();
    database
        .save_item(&text_item("second", "hash-second", 200))
        .unwrap();

    assert!(
        database
            .set_favorite_batch(
                &["first".to_owned(), "first".to_owned(), "second".to_owned()],
                true,
            )
            .unwrap()
    );
    assert!(database.get_item("first").unwrap().unwrap().is_favorite);
    assert!(database.get_item("second").unwrap().unwrap().is_favorite);

    // A stale id must not leave a partially updated batch behind.
    assert!(
        !database
            .set_favorite_batch(&["first".to_owned(), "missing".to_owned()], false)
            .unwrap()
    );
    assert!(database.get_item("first").unwrap().unwrap().is_favorite);
}

#[test]
fn batch_soft_delete_protects_favorites_without_partial_changes() {
    let database = Database::open_in_memory().unwrap();
    database
        .save_item(&text_item("regular", "hash-regular", 100))
        .unwrap();
    database
        .save_item(&text_item("favorite", "hash-favorite", 200))
        .unwrap();
    database.set_favorite("favorite", true).unwrap();

    let result = database.soft_delete_batch(&["regular".to_owned(), "favorite".to_owned()]);
    assert!(matches!(
        result,
        Err(StorageError::FavoriteMustBeRemoved(id)) if id == "favorite"
    ));
    assert!(database.get_item("regular").unwrap().is_some());
    assert!(database.get_item("favorite").unwrap().is_some());

    assert!(
        database
            .soft_delete_batch(&["regular".to_owned(), "regular".to_owned()])
            .unwrap()
    );
    assert!(database.get_item("regular").unwrap().is_some());
    assert!(
        !database
            .list_recent(10, 0, &HistoryFilter::default())
            .unwrap()
            .iter()
            .any(|item| item.id == "regular")
    );
}

#[test]
fn batch_lookup_excludes_soft_deleted_items() {
    let database = Database::open_in_memory().unwrap();
    database
        .save_item(&text_item("active", "hash-active", 100))
        .unwrap();
    database
        .save_item(&text_item("deleted", "hash-deleted", 200))
        .unwrap();
    database.soft_delete("deleted").unwrap();

    let ids = vec!["deleted".to_owned(), "active".to_owned()];
    let items = database.get_items_by_ids(&ids).unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["active"]
    );
}

#[test]
fn favorite_survives_unfavorited_history_cleanup() {
    let database = Database::open_in_memory().unwrap();
    database
        .save_item(&text_item("favorite", "favorite-hash", 100))
        .unwrap();
    database
        .save_item(&text_item("regular", "regular-hash", 200))
        .unwrap();
    database.set_favorite("favorite", true).unwrap();

    database
        .with_connection(|connection| {
            connection.execute("DELETE FROM clipboard_items WHERE is_favorite = 0", [])?;
            Ok(())
        })
        .unwrap();

    let stored = database.get_item("favorite").unwrap().unwrap();
    assert!(stored.is_favorite);
    assert_eq!(stored.title, "record-favorite");
    assert!(database.get_item("regular").unwrap().is_none());
    assert_eq!(database.item_count().unwrap(), 1);

    database
        .with_connection(|connection| {
            let last_operation: String = connection.query_row(
                "SELECT operation FROM search_outbox ORDER BY sequence DESC LIMIT 1",
                [],
                |row| row.get(0),
            )?;

            assert_eq!(last_operation, "delete");
            Ok(())
        })
        .unwrap();
}

#[test]
fn kind_deletion_scope_controls_favorites_and_recycle_bin_records() {
    let database = Database::open_in_memory().unwrap();
    let mut active = text_item("active", "hash-active", 100);
    active.size_bytes = 10;
    let mut favorite = text_item("favorite", "hash-favorite", 200);
    favorite.size_bytes = 20;
    favorite.is_favorite = true;
    let mut recycled = text_item("recycled", "hash-recycled", 300);
    recycled.size_bytes = 30;
    let mut link = text_item("link", "hash-link", 400);
    link.kind = ClipboardKind::Link;
    link.size_bytes = 40;
    database.save_item(&active).unwrap();
    database.save_item(&favorite).unwrap();
    database.save_item(&recycled).unwrap();
    database.save_item(&link).unwrap();
    database.soft_delete("recycled").unwrap();

    assert_eq!(
        database
            .kind_storage_stats(
                ClipboardKind::Text,
                KindDeleteScope {
                    include_favorites: false,
                    include_deleted: false,
                },
            )
            .unwrap(),
        KindStorageStats {
            item_count: 1,
            size_bytes: 10,
        }
    );
    assert_eq!(
        database
            .kind_storage_stats(
                ClipboardKind::Text,
                KindDeleteScope {
                    include_favorites: true,
                    include_deleted: false,
                },
            )
            .unwrap(),
        KindStorageStats {
            item_count: 2,
            size_bytes: 30,
        }
    );
    assert_eq!(
        database
            .kind_storage_stats(
                ClipboardKind::Text,
                KindDeleteScope {
                    include_favorites: false,
                    include_deleted: true,
                },
            )
            .unwrap(),
        KindStorageStats {
            item_count: 2,
            size_bytes: 40,
        }
    );
    assert_eq!(
        database
            .kind_storage_stats(ClipboardKind::Text, KindDeleteScope::all())
            .unwrap(),
        KindStorageStats {
            item_count: 3,
            size_bytes: 60,
        }
    );

    let deleted = database
        .permanently_delete_by_kind(
            ClipboardKind::Text,
            KindDeleteScope {
                include_favorites: false,
                include_deleted: true,
            },
        )
        .unwrap();

    assert_eq!(
        deleted,
        KindDeleteResult {
            stats: KindStorageStats {
                item_count: 2,
                size_bytes: 40,
            },
            deleted_ids: vec!["active".to_owned(), "recycled".to_owned()],
        }
    );
    assert!(database.get_item("active").unwrap().is_none());
    assert!(database.get_item("recycled").unwrap().is_none());
    assert!(database.get_item("favorite").unwrap().is_some());
    assert!(database.get_item("link").unwrap().is_some());
}

#[test]
fn kind_deletion_cascades_ocr_queues_search_deletes_and_drops_references() {
    let database = Database::open_in_memory().unwrap();
    let image = ClipboardItem {
        id: "image".to_owned(),
        kind: ClipboardKind::Image,
        title: "captured image".to_owned(),
        text_content: None,
        html_content: None,
        rtf_content: None,
        resource_path: Some("C:\\managed\\image.png".to_owned()),
        preview_path: Some("C:\\managed\\preview.jpg".to_owned()),
        content_hash: "image-hash".to_owned(),
        source_app: Some("test-suite".to_owned()),
        size_bytes: 25,
        created_at_ms: 100,
        last_used_at_ms: None,
        is_favorite: true,
        icon_path: None,
        metadata_json: None,
    };
    database.save_item(&image).unwrap();
    database
        .save_ocr_result(&OcrResult {
            item_id: image.id.clone(),
            status: OcrStatus::Completed,
            engine: "test".to_owned(),
            model_version: "1".to_owned(),
            language: Some("en".to_owned()),
            full_text: "recognized".to_owned(),
            blocks: Vec::new(),
            image_hash: image.content_hash.clone(),
            created_at_ms: 100,
            completed_at_ms: Some(200),
            error_message: None,
        })
        .unwrap();
    database
        .with_connection(|connection| {
            connection.execute("DELETE FROM search_outbox", [])?;
            Ok(())
        })
        .unwrap();

    let deleted = database
        .permanently_delete_by_kind(ClipboardKind::Image, KindDeleteScope::all())
        .unwrap();

    assert_eq!(
        deleted,
        KindDeleteResult {
            stats: KindStorageStats {
                item_count: 1,
                size_bytes: 25,
            },
            deleted_ids: vec!["image".to_owned()],
        }
    );
    assert!(database.get_item("image").unwrap().is_none());
    assert!(database.get_ocr_result("image").unwrap().is_none());

    let events = database.read_search_outbox(20).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].item_id, "image");
    assert_eq!(events[0].operation, SearchOperation::Delete);
    assert_eq!(
        database.list_storage_file_references().unwrap(),
        Default::default()
    );
}
