use std::{fs, path::PathBuf, str::FromStr, time::SystemTime};

use serde_json::{Value, json};

use crate::config::ConfigStore;

#[test]
fn config_writes_preserve_preexisting_staging_and_its_external_alias() {
    for initial_creation in [true, false] {
        let project = temporary_test_directory("config-staging-alias");
        fs::create_dir_all(project.join("conf")).unwrap();
        let mut store = (!initial_creation).then(|| ConfigStore::load(&project).unwrap());
        let unrelated = project.join("unrelated.txt");
        let staging = project.join("conf/.conf.json.tmp");
        fs::write(&unrelated, b"unrelated existing content").unwrap();
        fs::hard_link(&unrelated, &staging).unwrap();
        if let Some(store) = store.as_mut() {
            store.set_close_to_tray(false).unwrap();
        } else {
            ConfigStore::load(&project).unwrap();
        }
        let original = fs::read(&unrelated).unwrap();
        let staged = fs::read(&staging);
        let loaded = ConfigStore::load_existing(&project).unwrap();
        assert_eq!(loaded.close_to_tray(), initial_creation);
        let entries = fs::read_dir(project.join("conf")).unwrap().count();
        fs::remove_dir_all(project).unwrap();
        assert!(
            original == b"unrelated existing content",
            "config write overwrote the external alias"
        );
        assert_eq!(staged.unwrap(), b"unrelated existing content");
        assert_eq!(
            entries, 3,
            "no owned staging should survive a successful write"
        );
    }
}

#[cfg(windows)]
#[test]
fn failed_config_replacement_preserves_state_and_removes_only_owned_staging() {
    use std::os::windows::fs::OpenOptionsExt;
    let project = temporary_test_directory("config-replacement-failure");
    let mut store = ConfigStore::load(&project).unwrap();
    let original = fs::read(store.path()).unwrap();
    let unrelated = project.join("conf/.conf.json.tmp");
    fs::write(&unrelated, b"unrelated existing content").unwrap();
    let before = store.close_to_tray();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(store.path())
        .unwrap();
    let result = store.set_close_to_tray(!before);
    let saved = fs::read(store.path()).unwrap();
    let retained = fs::read(&unrelated).unwrap();
    let entries = fs::read_dir(project.join("conf")).unwrap().count();
    drop(held);
    assert_eq!(store.close_to_tray(), before);
    store.set_close_to_tray(!before).unwrap();
    assert_eq!(
        ConfigStore::load_existing(&project)
            .unwrap()
            .close_to_tray(),
        !before
    );
    fs::remove_dir_all(project).unwrap();
    assert!(result.is_err());
    assert!(
        saved == original,
        "failed replacement changed the saved configuration"
    );
    assert_eq!(retained, b"unrelated existing content");
    assert_eq!(
        entries, 3,
        "failed replacement left its owned staging behind"
    );
}

#[test]
fn system_theme_is_the_fresh_and_legacy_missing_default() {
    let project = temporary_test_directory("system-theme-default");
    let store = ConfigStore::load(&project).unwrap();
    assert_eq!(store.general_settings().theme, "system");
    let missing: super::types::GeneralConfig = serde_json::from_value(json!({})).unwrap();
    assert_eq!(missing.theme, "system");
    assert_eq!(missing.theme_background(false), "#f8f8f9");
    assert_eq!(missing.theme_background(true), "#1b1b1b");
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn system_theme_ignores_a_saved_palette_from_another_system_appearance() {
    let settings: super::types::GeneralConfig = serde_json::from_value(json!({
        "theme": "system", "themeColors": {"bg": "#123456"}
    }))
    .unwrap();
    assert_eq!(settings.theme_background(false), "#f8f8f9");
    assert_eq!(settings.theme_background(true), "#1b1b1b");
}

#[test]
fn system_theme_default_preserves_explicit_persisted_choices() {
    let project = temporary_test_directory("system-theme-choices");
    let mut store = ConfigStore::load(&project).unwrap();
    for mode in ["light", "dark", "custom", "system"] {
        let mut settings = store.general_settings().clone();
        settings.theme = mode.into();
        store.set_general_settings(settings).unwrap();
        assert_eq!(
            ConfigStore::load_existing(&project)
                .unwrap()
                .general_settings()
                .theme,
            mode
        );
    }
    for (mode, background) in [
        ("light", "#f8f8f9"),
        ("dark", "#1b1b1b"),
        ("custom", "#1b1b1b"),
    ] {
        let preset: super::types::GeneralConfig =
            serde_json::from_value(json!({"theme": mode})).unwrap();
        assert_eq!(preset.theme_background(false), background);
        assert_eq!(preset.theme_background(true), background);
        let saved: super::types::GeneralConfig = serde_json::from_value(json!({
            "theme": mode, "themeColors": {"bg": "#123456"}
        }))
        .unwrap();
        assert_eq!(saved.theme_background(false), "#123456");
        assert_eq!(saved.theme_background(true), "#123456");
    }
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn theme_is_dark_matches_the_resolved_palette() {
    let config = |value: serde_json::Value| -> super::types::GeneralConfig {
        serde_json::from_value(value).unwrap()
    };
    assert!(!config(json!({"theme": "light"})).theme_is_dark(true));
    assert!(config(json!({"theme": "dark"})).theme_is_dark(false));
    assert!(config(json!({"theme": "system"})).theme_is_dark(true));
    assert!(!config(json!({"theme": "system"})).theme_is_dark(false));
    // Custom palettes follow their background luminance, like the frontend.
    assert!(
        config(json!({"theme": "custom", "themeColors": {"bg": "#1b1b1b"}})).theme_is_dark(false)
    );
    assert!(
        !config(json!({"theme": "custom", "themeColors": {"bg": "#f8f8f9"}})).theme_is_dark(true)
    );
    assert!(config(json!({"theme": "custom"})).theme_is_dark(false));
}

#[test]
fn stale_config_save_cannot_remove_another_instances_privacy_changes() {
    let project = temporary_test_directory("stale-store-save");
    let mut first = ConfigStore::load(&project).unwrap();
    let mut stale = ConfigStore::load(&project).unwrap();
    first
        .set_ignored_applications(vec!["Protected Application".into()])
        .unwrap();
    let saved = fs::read(first.path()).unwrap();
    let previous = stale.close_to_tray();
    let result = stale.set_close_to_tray(!previous);
    assert!(
        result.is_err(),
        "a stale instance must not silently replace the newer configuration"
    );
    assert_eq!(stale.close_to_tray(), previous);
    assert_eq!(fs::read(first.path()).unwrap(), saved);
    assert_eq!(
        ConfigStore::load_existing(&project)
            .unwrap()
            .ignored_applications(),
        &["Protected Application"]
    );
    assert!(
        stale.set_max_items(50_000).is_err(),
        "retrying another setter must also preserve external changes"
    );
    assert_eq!(fs::read(first.path()).unwrap(), saved);
    let mut refreshed = ConfigStore::load(&project).unwrap();
    refreshed.set_close_to_tray(!previous).unwrap();
    assert_eq!(refreshed.ignored_applications(), &["Protected Application"]);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn concurrent_config_stores_commit_only_one_write_from_the_same_revision() {
    use std::sync::{Arc, Barrier};
    let project = temporary_test_directory("concurrent-store-save");
    let first = ConfigStore::load(&project).unwrap();
    let second = ConfigStore::load(&project).unwrap();
    let barrier = Arc::new(Barrier::new(2));
    // Both values must stay inside the setter's 1..=365 clamp: the winner's
    // requested value is compared against the persisted file byte-for-byte,
    // so a clamped value (e.g. 366 persisting as 365) would fail depending
    // on which thread happens to win the race.
    let handles: Vec<_> = [(first, 300), (second, 301)]
        .into_iter()
        .map(|(mut store, retention)| {
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                let success = store.set_retention_days(retention).is_ok();
                (success, store.retention_days(), retention)
            })
        })
        .collect();
    let outcomes: Vec<_> = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();
    assert_eq!(
        outcomes.iter().filter(|(success, _, _)| *success).count(),
        1
    );
    let winner = outcomes.iter().find(|(success, _, _)| *success).unwrap();
    assert_eq!(
        ConfigStore::load_existing(&project)
            .unwrap()
            .retention_days(),
        winner.2
    );
    let loser = outcomes.iter().find(|(success, _, _)| !*success).unwrap();
    assert_eq!(loser.1, 30);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn existing_policy_load_never_creates_missing_configuration() {
    let project = temporary_test_directory("missing-policy");
    assert!(ConfigStore::load_existing(&project).is_err());
    assert!(!project.exists());
}

#[test]
fn existing_policy_load_never_quarantines_or_replaces_invalid_configuration() {
    let project = temporary_test_directory("invalid-policy");
    fs::create_dir_all(project.join("conf")).unwrap();
    let path = project.join("conf/conf.json");
    for bytes in [
        b"{truncated".as_slice(),
        b"{\"history\":\"wrong type\"}".as_slice(),
    ] {
        fs::write(&path, bytes).unwrap();
        assert!(ConfigStore::load_existing(&project).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read_dir(project.join("conf")).unwrap().count(), 1);
    }
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn existing_policy_load_reads_saved_values_without_rewriting_the_file() {
    let project = temporary_test_directory("valid-policy");
    let mut original = ConfigStore::load(&project).unwrap();
    original.set_retention_days(365).unwrap();
    original.set_max_items(20_000).unwrap();
    let bytes = fs::read(original.path()).unwrap();
    let loaded = ConfigStore::load_existing(&project).unwrap();
    assert_eq!(loaded.retention_days(), 365);
    assert_eq!(loaded.max_items(), 20_000);
    assert_eq!(fs::read(original.path()).unwrap(), bytes);
    fs::remove_dir_all(project).unwrap();
}

#[cfg(target_os = "windows")]
#[test]
fn corrupt_config_must_be_preserved_before_loading_defaults() {
    use std::os::windows::fs::OpenOptionsExt;
    let project = temporary_test_directory("locked-corrupt");
    fs::create_dir_all(project.join("conf")).unwrap();
    let path = project.join("conf/conf.json");
    let bytes = b"{\"storage\":{\"dataDirectory\":\"recover-this\"},";
    fs::write(&path, bytes).unwrap();
    // Permit reads while denying rename/delete, as an antivirus or editor can.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert!(ConfigStore::load(&project).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    drop(held);
    let store = ConfigStore::load(&project).unwrap();
    assert!(store.path().exists());
    assert!(
        fs::read_dir(project.join("conf"))
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with("conf.json.corrupt-")
                && fs::read(entry.path()).unwrap() == bytes)
    );
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn consecutive_corrupt_configs_preserve_every_quarantined_generation() {
    let project = temporary_test_directory("corrupt-generations");
    fs::create_dir_all(project.join("conf")).unwrap();
    for bytes in [
        b"first truncated".as_slice(),
        b"second truncated".as_slice(),
    ] {
        fs::write(project.join("conf/conf.json"), bytes).unwrap();
        ConfigStore::load(&project).unwrap();
    }
    let mut quarantined = fs::read_dir(project.join("conf"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("conf.json.corrupt-")
        })
        .map(|entry| fs::read(entry.path()).unwrap())
        .collect::<Vec<_>>();
    quarantined.sort();
    assert_eq!(
        quarantined,
        vec![b"first truncated".to_vec(), b"second truncated".to_vec()]
    );
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn creates_the_single_project_configuration_file() {
    let project = temporary_test_directory("default");

    let store = ConfigStore::load(&project).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();

    assert_eq!(store.path(), project.join("conf/conf.json"));
    assert_eq!(saved["storage"]["dataDirectory"], Value::Null);
    assert_eq!(saved["storage"]["maxFileCopySizeBytes"], 104_857_600);
    assert_eq!(saved["storage"]["maxScreenshotSizeBytes"], 52_428_800);
    assert_eq!(saved["history"]["maxItems"], 10_000);
    assert_eq!(saved["history"]["retentionDays"], 30);
    assert_eq!(saved["history"]["favoritesExempt"], true);
    assert_eq!(saved["history"]["recycleBinDays"], 7);
    assert_eq!(saved["privacy"]["localOnly"], true);
    assert_eq!(
        saved["privacy"]["sensitivePatterns"]
            .as_array()
            .map(|patterns| patterns.len()),
        Some(6)
    );
    assert_eq!(saved["privacy"]["paused"], false);
    assert_eq!(saved["permissions"]["allowNetworkAccess"], false);
    assert_eq!(saved["window"]["launchAtStartup"], false);
    assert_eq!(saved["window"]["closeToTray"], true);
    assert_eq!(saved["window"]["singleInstance"], true);
    assert_eq!(saved["general"]["language"], "system");
    assert_eq!(saved["general"]["customCssEnabled"], false);
    assert_eq!(saved["general"]["customCss"], "");
    assert_eq!(saved["general"]["fontSizes"]["base"], 14);
    assert_eq!(saved["general"]["fontSizes"]["secondary"], 11);
    assert_eq!(saved["general"]["display"]["showSecondaryText"], true);
    assert_eq!(saved["general"]["display"]["maxTextLines"], 3);
    assert_eq!(saved["general"]["windowTransparency"], 95);
    assert_eq!(saved["general"]["windowEffect"], "off");
    assert_eq!(saved["general"]["windowOpacityAffectsText"], false);
    assert_eq!(saved["general"]["cardPaddingTop"], 3);
    assert_eq!(saved["general"]["cardPaddingBottom"], 3);
    assert_eq!(saved["general"]["cardGap"], 2);
    assert_eq!(saved["general"]["cardTextHeight"], 42);
    assert_eq!(saved["general"]["cardTallTextHeight"], 42);
    assert_eq!(saved["general"]["cardImageHeight"], 80);
    assert_eq!(saved["general"]["searchHeight"], 30);
    assert_eq!(saved["general"]["searchFontSize"], 20);
    assert_eq!(saved["general"]["cardBorderRadius"], 5);
    assert_eq!(saved["general"]["showToastNotifications"], true);
    assert_eq!(saved["general"]["viewerBackdropOpacity"], 92);
    assert_eq!(saved["general"]["searchSuggestionMode"], "off");
    assert_eq!(saved["general"]["searchHistoryEnabled"], false);
    assert_eq!(saved["general"]["showSettingsCloseButton"], true);
    assert_eq!(saved["general"]["pageSizeLimit"], 500);
    assert_eq!(saved["general"]["searchPageSizeLimit"], 500);
    assert_eq!(saved["general"]["maxTextCaptureBytes"], 500_000);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn custom_css_persists_exactly_and_rejects_oversized_updates_atomically() {
    let project = temporary_test_directory("custom-css");
    let mut store = ConfigStore::load(&project).unwrap();
    let mut settings = store.general_settings().clone();
    settings.custom_css_enabled = true;
    settings.custom_css = "/* 中文 */\n:root { --accent: #123456; }\n".into();
    store.set_general_settings(settings.clone()).unwrap();
    assert_eq!(
        ConfigStore::load(&project).unwrap().general_settings(),
        &settings
    );
    let previous = fs::read(store.path()).unwrap();
    let mut too_large = settings.clone();
    // Rust UTF-8 bytes and JavaScript UTF-16 lengths differ for this character.
    too_large.custom_css = "😀".repeat(32_769);
    assert!(store.set_general_settings(too_large).is_err());
    assert_eq!(fs::read(store.path()).unwrap(), previous);
    assert_eq!(store.general_settings(), &settings);
    settings.custom_css_enabled = false;
    store.set_general_settings(settings.clone()).unwrap();
    assert_eq!(
        ConfigStore::load(&project).unwrap().general_settings(),
        &settings
    );
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn clamps_a_hand_edited_auto_sync_interval_on_read() {
    let project = temporary_test_directory("auto-sync-clamp");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        serde_json::to_vec(&json!({ "sync": { "autoSyncIntervalSecs": u64::MAX } })).unwrap(),
    )
    .unwrap();

    let store = ConfigStore::load(&project).unwrap();
    assert_eq!(store.auto_sync_interval_secs(), 86_400);

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn quarantines_a_corrupt_configuration_file_and_starts_with_defaults() {
    let project = temporary_test_directory("corrupt");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(config_directory.join("conf.json"), b"{ not valid json").unwrap();

    let store = ConfigStore::load(&project).unwrap();

    // Defaults are active again and the rewritten file exists.
    assert_eq!(store.general_settings().language, "system");
    assert!(store.path().exists());

    let entries: Vec<String> = fs::read_dir(&config_directory)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        entries
            .iter()
            .any(|name| name.starts_with("conf.json.corrupt-")),
        "corrupt file was not quarantined: {entries:?}"
    );
    assert!(
        entries.iter().any(|name| name == "conf.json"),
        "default config file was not recreated: {entries:?}"
    );
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_general_settings_as_one_configuration_group() {
    let project = temporary_test_directory("general");
    let mut store = ConfigStore::load(&project).unwrap();
    let mut settings = store.general_settings().clone();
    settings.language = "en".to_owned();
    settings.font_sizes.base = 17;
    settings.display.show_secondary_text = false;
    settings.display.max_text_lines = 7;
    settings.show_toast_notifications = false;
    settings.theme = "light".to_owned();
    settings.image_fullscreen_mode = "desktop".to_owned();
    settings.viewer_backdrop_opacity = 64;
    settings.search_suggestion_mode = "inline".to_owned();
    settings.search_history_enabled = true;
    settings.show_settings_close_button = false;
    settings.window_effect = "acrylic".to_owned();
    settings.window_opacity_affects_text = true;
    settings.search_index_sync_mode = "background".to_owned();
    settings.max_text_capture_bytes = 2_000_000;
    settings.local_api_enabled = false;

    store.set_general_settings(settings.clone()).unwrap();

    assert!(store.has_general_settings());
    assert_eq!(store.general_settings(), &settings);
    let reloaded = ConfigStore::load(&project).unwrap();
    assert!(reloaded.has_general_settings());
    assert_eq!(reloaded.general_settings(), &settings);

    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["general"]["language"], "en");
    assert_eq!(saved["general"]["fontSizes"]["base"], 17);
    assert_eq!(saved["general"]["display"]["showSecondaryText"], false);
    assert_eq!(saved["general"]["display"]["maxTextLines"], 7);
    assert_eq!(saved["general"]["showToastNotifications"], false);
    assert_eq!(saved["general"]["windowEffect"], "acrylic");
    assert_eq!(saved["general"]["theme"], "light");
    assert_eq!(saved["general"]["imageFullscreenMode"], "desktop");
    assert_eq!(saved["general"]["viewerBackdropOpacity"], 64);
    assert_eq!(saved["general"]["searchSuggestionMode"], "inline");
    assert_eq!(saved["general"]["searchHistoryEnabled"], true);
    assert_eq!(saved["general"]["showSettingsCloseButton"], false);
    assert_eq!(saved["general"]["searchIndexSyncMode"], "background");
    assert_eq!(saved["general"]["localApiEnabled"], false);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn existing_general_settings_default_search_preferences_to_disabled() {
    let project = temporary_test_directory("search-preferences-defaults");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        serde_json::to_vec_pretty(&json!({
            "general": {
                "language": "en"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let store = ConfigStore::load(&project).unwrap();
    assert_eq!(store.general_settings().search_suggestion_mode, "off");
    assert!(!store.general_settings().search_history_enabled);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn legacy_compact_layout_keys_still_load_after_rename() {
    let project = temporary_test_directory("legacy-compact-keys");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        serde_json::to_vec_pretty(&json!({
            "general": {
                "language": "en",
                "compactMode": true,
                "compactPaddingTop": 3,
                "compactCardGap": 4,
                "compactTextHeight": 50,
                "compactImageHeight": 96,
                "compactSearchHeight": 34,
                "compactSearchFontSize": 18,
                "compactCardBorderRadius": 8
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let store = ConfigStore::load(&project).unwrap();
    let settings = store.general_settings();
    assert_eq!(settings.card_padding_top, 3);
    assert_eq!(settings.card_gap, 4);
    assert_eq!(settings.card_text_height, 50);
    assert_eq!(settings.card_image_height, 96);
    assert_eq!(settings.search_height, 34);
    assert_eq!(settings.search_font_size, 18);
    assert_eq!(settings.card_border_radius, 8);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn existing_general_settings_default_to_visible_settings_close_button() {
    let project = temporary_test_directory("settings-close-button-default");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        serde_json::to_vec_pretty(&json!({
            "general": {
                "language": "en"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let store = ConfigStore::load(&project).unwrap();
    assert!(store.general_settings().show_settings_close_button);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn existing_general_settings_default_to_mono_ui_font_family() {
    let project = temporary_test_directory("ui-font-family-default");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        serde_json::to_vec_pretty(&json!({
            "general": {
                "language": "en"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let store = ConfigStore::load(&project).unwrap();
    assert_eq!(store.general_settings().ui_font_family, "mono");
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_ui_font_family_in_the_general_settings_group() {
    let project = temporary_test_directory("ui-font-family-roundtrip");
    let mut store = ConfigStore::load(&project).unwrap();
    let mut settings = store.general_settings().clone();
    settings.ui_font_family = "system".to_owned();
    store.set_general_settings(settings).unwrap();

    let reloaded = ConfigStore::load(&project).unwrap();
    assert_eq!(reloaded.general_settings().ui_font_family, "system");
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_ocr_runtime_settings_as_one_configuration_group() {
    let project = temporary_test_directory("ocr-settings");
    let mut store = ConfigStore::load(&project).unwrap();

    store
        .set_ocr_settings("ppocr".to_owned(), "medium".to_owned(), 0.4, 0.7, 2.0, 600)
        .unwrap();

    let reloaded = ConfigStore::load(&project).unwrap();
    assert_eq!(reloaded.ocr_engine(), "ppocr");
    assert_eq!(reloaded.ppocr_model_variant(), "medium");
    assert_eq!(reloaded.det_score_threshold(), 0.4);
    assert_eq!(reloaded.det_box_threshold(), 0.7);
    assert_eq!(reloaded.det_unclip_ratio(), 2.0);
    assert_eq!(reloaded.ocr_idle_release_secs(), 600);

    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["ocr"]["engine"], "ppocr");
    assert_eq!(saved["ocr"]["ppocrModelVariant"], "medium");
    assert_eq!(saved["ocr"]["detScoreThreshold"], json!(0.4_f32));
    assert_eq!(saved["ocr"]["detBoxThreshold"], json!(0.7_f32));
    assert_eq!(saved["ocr"]["detUnclipRatio"], json!(2.0_f32));
    assert_eq!(saved["ocr"]["idleReleaseSecs"], json!(600_u64));

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn ocr_idle_release_secs_normalizes_unknown_values() {
    let project = temporary_test_directory("ocr-idle-release");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    let write_config = |value: u64| {
        fs::write(
            config_directory.join("conf.json"),
            serde_json::to_vec_pretty(&json!({ "ocr": { "idleReleaseSecs": value } })).unwrap(),
        )
        .unwrap();
    };

    for supported in [0_u64, 30, 60, 180, 300, 600, u64::MAX] {
        write_config(supported);
        let store = ConfigStore::load(&project).unwrap();
        assert_eq!(
            store.ocr_idle_release_secs(),
            supported,
            "supported idle values must survive a load round-trip"
        );
    }

    // Hand-edited or stale values must not disable the release or thrash the
    // engine with arbitrary thresholds; they fall back to the 10-minute default.
    for unsupported in [1_u64, 45, 61, 1000, u64::MAX - 1] {
        write_config(unsupported);
        let store = ConfigStore::load(&project).unwrap();
        assert_eq!(
            store.ocr_idle_release_secs(),
            600,
            "unsupported idle value {unsupported} must fall back to the default"
        );
    }

    // Absent field (a pre-1.8.6 config) defaults to 600.
    fs::write(
        config_directory.join("conf.json"),
        serde_json::to_vec_pretty(&json!({})).unwrap(),
    )
    .unwrap();
    let store = ConfigStore::load(&project).unwrap();
    assert_eq!(store.ocr_idle_release_secs(), 600);

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn old_configuration_without_general_settings_stays_compatible_until_migrated() {
    let project = temporary_test_directory("legacy-general");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        serde_json::to_vec_pretty(&json!({
            "storage": { "copySizeLimitMb": 128 },
            "window": { "useSystemTitlebar": false }
        }))
        .unwrap(),
    )
    .unwrap();

    let mut store = ConfigStore::load(&project).unwrap();
    assert!(!store.has_general_settings());
    assert_eq!(store.general_settings().language, "system");

    store.set_max_items(123).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert!(saved.get("general").is_none());
    assert_eq!(saved["history"]["maxItems"], 123);

    let mut settings = store.general_settings().clone();
    settings.language = "en".to_owned();
    store.set_general_settings(settings).unwrap();
    assert!(store.has_general_settings());
    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["general"]["language"], "en");
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn preserves_other_settings_when_the_storage_directory_changes() {
    let project = temporary_test_directory("preserve");
    let config_directory = project.join("conf");
    let custom_data = project.join("custom-data");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        serde_json::to_vec_pretty(&json!({
            "storage": {
                "dataDirectory": null,
                "copySizeLimitMb": 128
            },
            "window": {
                "useSystemTitlebar": false
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let mut store = ConfigStore::load(&project).unwrap();

    store
        .set_storage_directory(Some(custom_data.clone()))
        .unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();

    assert_eq!(store.storage_directory(), Some(custom_data.as_path()));
    assert_eq!(saved["storage"]["copySizeLimitMb"], 128);
    assert_eq!(saved["window"]["useSystemTitlebar"], false);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_independent_resource_storage_paths() {
    let project = temporary_test_directory("resource-paths");
    let image_path = project.join("screenshots");
    let file_path = project.join("managed-files");
    let mut store = ConfigStore::load(&project).unwrap();

    store
        .set_resource_storage_paths(Some(image_path.clone()), Some(file_path.clone()))
        .unwrap();

    assert_eq!(store.image_storage_path(), Some(image_path.as_path()));
    assert_eq!(store.file_storage_path(), Some(file_path.as_path()));
    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(
        saved["storage"]["imageStoragePath"],
        image_path.to_string_lossy().to_string()
    );
    assert_eq!(
        saved["storage"]["fileStoragePath"],
        file_path.to_string_lossy().to_string()
    );

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn rejects_relative_or_shared_resource_storage_paths() {
    let project = temporary_test_directory("invalid-resource-paths");
    let mut store = ConfigStore::load(&project).unwrap();
    let shared = project.join("resources");

    assert!(
        store
            .set_resource_storage_paths(Some(PathBuf::from("relative")), None)
            .is_err()
    );
    assert!(
        store
            .set_resource_storage_paths(Some(shared.clone()), Some(shared))
            .is_err()
    );

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn normalizes_and_persists_ignored_applications() {
    let project = temporary_test_directory("ignored-apps");
    let mut store = ConfigStore::load(&project).unwrap();

    let saved = store
        .set_ignored_applications(vec![
            " KeePass ".to_owned(),
            "keepass".to_owned(),
            "Bitwarden".to_owned(),
            "".to_owned(),
        ])
        .unwrap();
    let persisted: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();

    assert_eq!(saved, vec!["Bitwarden", "KeePass"]);
    assert_eq!(store.ignored_applications(), saved);
    assert_eq!(
        persisted["privacy"]["ignoredApplications"],
        json!(["Bitwarden", "KeePass"])
    );
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_window_position() {
    let project = temporary_test_directory("window-pos");
    let mut store = ConfigStore::load(&project).unwrap();

    store.set_window_position(100, 200, 800, 600).unwrap();

    assert_eq!(store.window_position(), Some((100, 200, 800, 600)));

    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["window"]["x"], 100);
    assert_eq!(saved["window"]["y"], 200);
    assert_eq!(saved["window"]["width"], 800);
    assert_eq!(saved["window"]["height"], 600);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_float_panel_bounds() {
    let project = temporary_test_directory("float-panel-bounds");
    let mut store = ConfigStore::load(&project).unwrap();

    assert_eq!(store.float_panel_bounds(), None);

    store.set_float_panel_bounds(120, -40, 360, 520).unwrap();
    assert_eq!(store.float_panel_bounds(), Some((120, -40, 360, 520)));

    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(
        saved["window"]["floatPanelBounds"],
        json!({ "x": 120, "y": -40, "width": 360, "height": 520 })
    );

    let reloaded = ConfigStore::load(&project).unwrap();
    assert_eq!(reloaded.float_panel_bounds(), Some((120, -40, 360, 520)));
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_privacy_settings() {
    let project = temporary_test_directory("privacy");
    let mut store = ConfigStore::load(&project).unwrap();

    assert!(!store.privacy_paused());

    store.set_privacy_paused(true).unwrap();
    assert!(store.privacy_paused());

    store
        .set_privacy_master_password_hash(Some("hash123".to_owned()))
        .unwrap();
    assert_eq!(store.privacy_master_password_hash(), Some("hash123"));

    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["privacy"]["paused"], true);
    assert_eq!(saved["privacy"]["masterPasswordHash"], "hash123");
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_timed_privacy_pause_and_normalizes_expired_deadlines() {
    let project = temporary_test_directory("privacy-timed");
    let mut store = ConfigStore::load(&project).unwrap();
    assert_eq!(store.privacy_pause_until_ms(), None);

    let deadline = 1_800_000_000_000;
    store.set_privacy_pause(true, Some(deadline)).unwrap();
    assert!(store.privacy_paused());
    assert_eq!(store.privacy_pause_until_ms(), Some(deadline));
    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["privacy"]["pauseUntilMs"], deadline);

    // An active deadline survives startup normalization without a rewrite.
    assert!(!store.normalize_privacy_pause(deadline - 1).unwrap());
    assert_eq!(store.privacy_pause_until_ms(), Some(deadline));

    // An expired deadline resumes capture and clears both persisted fields.
    assert!(store.normalize_privacy_pause(deadline).unwrap());
    assert!(!store.privacy_paused());
    assert_eq!(store.privacy_pause_until_ms(), None);
    let reloaded = ConfigStore::load(&project).unwrap();
    assert!(!reloaded.privacy_paused());
    assert_eq!(reloaded.privacy_pause_until_ms(), None);
    let saved: Value = serde_json::from_slice(&fs::read(reloaded.path()).unwrap()).unwrap();
    assert_eq!(saved["privacy"]["paused"], false);
    assert_eq!(saved["privacy"]["pauseUntilMs"], Value::Null);

    // A resumed state cannot retain a deadline, and an indefinite pause clears it.
    store.set_privacy_pause(false, Some(deadline)).unwrap();
    assert_eq!(store.privacy_pause_until_ms(), None);
    store.set_privacy_pause(true, Some(deadline)).unwrap();
    store.set_privacy_paused(true).unwrap();
    assert_eq!(store.privacy_pause_until_ms(), None);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_privacy_flags_and_sensitive_patterns() {
    let project = temporary_test_directory("privacy-patterns");
    let mut store = ConfigStore::load(&project).unwrap();

    assert!(store.privacy_local_only());
    assert_eq!(store.sensitive_patterns().len(), 6);
    assert_eq!(
        store.sensitive_patterns(),
        crate::privacy::DEFAULT_SENSITIVE_PATTERNS
    );

    store.set_privacy_local_only(false).unwrap();
    let stored = store
        .set_sensitive_patterns(vec![
            "  \\bpassword\\s*[=:]\\s*\\S+  ".to_owned(),
            "".to_owned(),
            "   ".to_owned(),
            "\\bpassword\\s*[=:]\\s*\\S+".to_owned(),
            "internal-id-\\d+".to_owned(),
        ])
        .unwrap();

    // Trimming, blank dropping and deduplication all apply; order is kept.
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0], r"\bpassword\s*[=:]\s*\S+");
    assert_eq!(stored[1], r"internal-id-\d+");

    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["privacy"]["localOnly"], false);
    assert_eq!(
        saved["privacy"]["sensitivePatterns"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_auto_tag_rules_with_normalization() {
    use super::types::AutoTagRule;

    let project = temporary_test_directory("auto-tag-rules");
    let mut store = ConfigStore::load(&project).unwrap();
    assert!(store.auto_tag_rules().is_empty());

    let rule = |pattern: &str, tag: &str| AutoTagRule {
        pattern: pattern.to_owned(),
        tag: tag.to_owned(),
        ..AutoTagRule::default()
    };
    let stored = store
        .set_auto_tag_rules(vec![
            rule("  TODO|FIXME  ", "  todo "),
            rule("", "empty-pattern"),
            rule("TODO|FIXME", "todo"),
            rule("no-tag", "   "),
            rule(r"BUG-\d+", "bug"),
        ])
        .unwrap();

    // Trimming, blank dropping and pair deduplication apply; order is kept.
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].pattern, "TODO|FIXME");
    assert_eq!(stored[0].tag, "todo");
    assert_eq!(stored[1].tag, "bug");

    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(
        saved["tags"]["autoTagRules"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(saved["tags"]["autoTagRules"][0]["tag"], "todo");
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_source_mapping_rules_with_normalization() {
    use super::types::SourceMappingRule;

    let project = temporary_test_directory("source-mapping-rules");
    let mut store = ConfigStore::load(&project).unwrap();
    assert!(store.source_mapping_rules().is_empty());

    let rule = |domain: &str, keyword: &str, name: &str| SourceMappingRule {
        domain: domain.to_owned(),
        title_keyword: keyword.to_owned(),
        name: name.to_owned(),
    };
    let stored = store
        .set_source_mapping_rules(vec![
            rule("  GitHub.com  ", "  Pull Request ", "  GitHub PRs "),
            rule("", "", "no-matcher"),
            rule("github.com", "Pull Request", "GitHub PRs"),
            rule("", "RFC", "RFC Docs"),
            rule("example.com", "", "   "),
        ])
        .unwrap();

    // Trimming, domain lowercasing, blank dropping and deduplication apply;
    // order is kept.
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].domain, "github.com");
    assert_eq!(stored[0].title_keyword, "Pull Request");
    assert_eq!(stored[0].name, "GitHub PRs");
    assert_eq!(stored[1].name, "RFC Docs");

    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(
        saved["sourceMapping"]["rules"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(saved["sourceMapping"]["rules"][0]["name"], "GitHub PRs");
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn legacy_config_with_removed_telemetry_flag_still_loads() {
    let project = temporary_test_directory("privacy-legacy");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        r#"{"privacy":{"telemetryEnabled":true,"localOnly":false}}"#,
    )
    .unwrap();

    let store = ConfigStore::load(&project).unwrap();
    assert!(!store.privacy_local_only());
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn persists_scheduled_backup_settings_and_protects_password() {
    use crate::config::AutoBackupConfig;
    use crate::platform::secret_store::is_protected;

    let project = temporary_test_directory("auto-backup");
    let mut store = ConfigStore::load(&project).unwrap();
    let defaults = store.auto_backup_config();
    assert!(!defaults.enabled);
    assert_eq!(defaults.interval_hours, 24);
    assert_eq!(defaults.keep_count, 3);
    assert!(defaults.directory.is_none());
    assert!(defaults.password.is_none());
    assert!(defaults.next_run_ms(1_000).is_none());

    let directory = project.join("scheduled");
    let mut next = AutoBackupConfig::default();
    next.enabled = true;
    next.interval_hours = 6;
    next.directory = Some(directory.to_string_lossy().into_owned());
    next.keep_count = 5;
    next.password = Some("scheduled fixture password".into());
    store.set_auto_backup_config(next.clone(), 10_000).unwrap();
    let saved = store.auto_backup_config();
    assert!(saved.enabled);
    assert_eq!(saved.interval_hours, 6);
    assert_eq!(saved.directory, next.directory);
    assert_eq!(saved.keep_count, 5);
    assert_eq!(
        saved.password.as_deref(),
        Some("scheduled fixture password")
    );
    assert_eq!(saved.enabled_at_ms, Some(10_000));
    assert_eq!(saved.next_run_ms(10_000), Some(10_000 + 6 * 3_600_000));

    let first_bytes = fs::read(store.path()).unwrap();
    let raw: Value = serde_json::from_slice(&first_bytes).unwrap();
    let stored_password = raw["export"]["autoBackup"]["password"]
        .as_str()
        .expect("stored password envelope");
    assert!(is_protected(stored_password));
    assert_ne!(stored_password, "scheduled fixture password");

    // A failed save restores the previous schedule and password envelope.
    let mut changed = saved.clone();
    changed.password = Some("changed fixture password".into());
    changed.keep_count = 9;
    fs::rename(project.join("conf"), project.join("saved-conf")).unwrap();
    assert!(store.set_auto_backup_config(changed, 30_000).is_err());
    assert_eq!(
        store.auto_backup_config().password.as_deref(),
        Some("scheduled fixture password")
    );
    assert_eq!(store.auto_backup_config().keep_count, 5);
    fs::rename(project.join("saved-conf"), project.join("conf")).unwrap();
    assert_eq!(fs::read(store.path()).unwrap(), first_bytes);

    // Re-saving with the same password reuses the stored envelope, and an
    // enabled schedule keeps its original anchor.
    let mut resaved = store.auto_backup_config();
    resaved.keep_count = 4;
    store.set_auto_backup_config(resaved, 20_000).unwrap();
    let raw_again: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(
        raw_again["export"]["autoBackup"]["password"],
        raw["export"]["autoBackup"]["password"]
    );
    let resaved = store.auto_backup_config();
    assert_eq!(resaved.enabled_at_ms, Some(10_000));
    assert_eq!(resaved.keep_count, 4);

    // The worker records results without touching the schedule or password.
    store
        .record_auto_backup_result(50_000, "success", Some("/tmp/backup.clipbackup"), None)
        .unwrap();
    let after = store.auto_backup_config();
    assert_eq!(after.last_run_ms, Some(50_000));
    assert_eq!(after.last_status.as_deref(), Some("success"));
    assert_eq!(after.last_path.as_deref(), Some("/tmp/backup.clipbackup"));
    assert!(after.last_error.is_none());
    assert_eq!(
        after.password.as_deref(),
        Some("scheduled fixture password")
    );
    assert_eq!(after.next_run_ms(50_000), Some(50_000 + 6 * 3_600_000));

    store
        .record_auto_backup_result(60_000, "failed", None, Some("disk full"))
        .unwrap();
    let failed = store.auto_backup_config();
    assert_eq!(failed.last_status.as_deref(), Some("failed"));
    assert!(failed.last_path.is_none());
    assert_eq!(failed.last_error.as_deref(), Some("disk full"));

    // Disabling clears the anchor and next run, keeping the last report.
    let mut disabled = failed;
    disabled.enabled = false;
    store.set_auto_backup_config(disabled, 70_000).unwrap();
    let off = store.auto_backup_config();
    assert!(!off.enabled);
    assert!(off.enabled_at_ms.is_none());
    assert!(off.next_run_ms(70_000).is_none());
    assert_eq!(off.last_run_ms, Some(60_000));
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn scheduled_backup_settings_normalize_invalid_values() {
    let project = temporary_test_directory("auto-backup-normalize");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        r#"{"export":{"autoBackup":{"enabled":true,"intervalHours":0,"keepCount":999,"directory":"  ","password":"","lastStatus":"weird"}}}"#,
    )
    .unwrap();
    let store = ConfigStore::load(&project).unwrap();
    let auto = store.auto_backup_config();
    assert_eq!(auto.interval_hours, 24);
    assert_eq!(auto.keep_count, 20);
    assert!(auto.directory.is_none());
    assert!(auto.password.is_none());
    assert!(auto.last_status.is_none());
    // Enabled without an anchor is due immediately; the first tick establishes one.
    assert_eq!(auto.next_run_ms(5_000), Some(5_000));
    assert!(auto.is_due(5_000));
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn sync_settings_use_documented_defaults() {
    let project = temporary_test_directory("sync-defaults");
    let store = ConfigStore::load(&project).unwrap();
    let sync = store.sync_config();

    assert!(!sync.auto_sync);
    assert_eq!(sync.auto_sync_interval_secs, 300);
    assert_eq!(sync.remote_path.as_deref(), Some("clipboard-sync"));
    assert_eq!(sync.s3_region.as_deref(), Some("us-east-1"));
    assert_eq!(sync.segment_max_entries, 512);
    assert_eq!(sync.resource_gc_mode, "off");
    assert_eq!(sync.max_sync_image_bytes, 5_242_880);
    assert_eq!(sync.max_sync_file_bytes, 10_485_760);
    assert!(!sync.allow_plaintext_upload);
    assert_eq!(sync.last_sync_skipped_resources, 0);

    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["sync"]["autoSyncIntervalSecs"], 300);
    assert_eq!(saved["sync"]["segmentMaxEntries"], 512);
    assert_eq!(saved["sync"]["resourceGcMode"], "off");
    assert_eq!(saved["sync"]["maxSyncImageBytes"], 5_242_880);
    assert_eq!(saved["sync"]["maxSyncFileBytes"], 10_485_760);
    assert_eq!(saved["sync"]["allowPlaintextUpload"], false);
    assert_eq!(saved["sync"]["lastSyncSkippedResources"], 0);
    assert!(saved["sync"].get("maxRemoteOplogFiles").is_none());
    assert!(saved["sync"].get("oplogRolloverEntries").is_none());
    assert!(saved["sync"].get("oplogRolloverSizeBytes").is_none());

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn partial_sync_settings_use_current_defaults() {
    let project = temporary_test_directory("partial-sync-defaults");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        serde_json::to_vec_pretty(&json!({
            "sync": {
                "provider": "off"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let sync = ConfigStore::load(&project).unwrap().sync_config();
    assert_eq!(sync.auto_sync_interval_secs, 300);
    assert_eq!(sync.remote_path.as_deref(), Some("clipboard-sync"));
    assert_eq!(sync.s3_region.as_deref(), Some("us-east-1"));
    assert_eq!(sync.segment_max_entries, 512);
    assert_eq!(sync.resource_gc_mode, "off");
    assert_eq!(sync.max_sync_image_bytes, 5_242_880);
    assert_eq!(sync.max_sync_file_bytes, 10_485_760);
    assert!(!sync.allow_plaintext_upload);
    assert_eq!(sync.last_sync_skipped_resources, 0);

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn sync_status_persists_skipped_resources_and_plaintext_opt_in() {
    let project = temporary_test_directory("sync-status");
    let mut store = ConfigStore::load(&project).unwrap();
    let mut sync = store.sync_config();
    sync.allow_plaintext_upload = true;
    store.set_sync_config(sync).unwrap();

    store
        .update_sync_status("partial", 1_700_000_000_000, 3)
        .unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["sync"]["allowPlaintextUpload"], true);
    assert_eq!(saved["sync"]["lastSyncStatus"], "partial");
    assert_eq!(saved["sync"]["lastSyncMs"], 1_700_000_000_000i64);
    assert_eq!(saved["sync"]["lastSyncSkippedResources"], 3);

    let reloaded = ConfigStore::load(&project).unwrap().sync_config();
    assert!(reloaded.allow_plaintext_upload);
    assert_eq!(reloaded.last_sync_skipped_resources, 3);
    assert_eq!(reloaded.last_sync_status.as_deref(), Some("partial"));
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn search_index_sync_mode_defaults_to_lazy_and_round_trips() {
    let project = temporary_test_directory("search-sync-mode");
    let mut store = ConfigStore::load(&project).unwrap();

    // Default is lazy (current behavior) for existing/legacy configurations.
    assert_eq!(
        store.search_index_sync_mode(),
        crate::config::SearchIndexSyncMode::Lazy
    );

    let mut settings = store.general_settings().clone();
    settings.search_index_sync_mode = "background".to_owned();
    store.set_general_settings(settings.clone()).unwrap();
    assert_eq!(
        store.search_index_sync_mode(),
        crate::config::SearchIndexSyncMode::Background
    );

    let reloaded = ConfigStore::load(&project).unwrap();
    assert_eq!(
        reloaded.search_index_sync_mode(),
        crate::config::SearchIndexSyncMode::Background
    );

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn search_index_sync_mode_parses_unknown_values_as_lazy() {
    use crate::config::SearchIndexSyncMode;
    assert_eq!(
        SearchIndexSyncMode::from_str("lazy"),
        Ok(SearchIndexSyncMode::Lazy)
    );
    assert_eq!(
        SearchIndexSyncMode::from_str("background"),
        Ok(SearchIndexSyncMode::Background)
    );
    assert_eq!(
        SearchIndexSyncMode::from_str("anything-else"),
        Ok(SearchIndexSyncMode::Lazy)
    );
    assert_eq!(SearchIndexSyncMode::Lazy.as_str(), "lazy");
    assert_eq!(SearchIndexSyncMode::Background.as_str(), "background");
}

#[test]
fn update_source_defaults_to_gitcode_and_round_trips() {
    let project = temporary_test_directory("update-source");
    let mut store = ConfigStore::load(&project).unwrap();

    // Default is gitcode (current behavior) for fresh/legacy configurations.
    assert_eq!(store.update_source(), crate::config::UpdateSource::Gitcode);

    let mut settings = store.general_settings().clone();
    settings.update_source = "github".to_owned();
    store.set_general_settings(settings.clone()).unwrap();
    assert_eq!(store.update_source(), crate::config::UpdateSource::Github);

    let reloaded = ConfigStore::load(&project).unwrap();
    assert_eq!(
        reloaded.update_source(),
        crate::config::UpdateSource::Github
    );

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn update_source_parses_unknown_values_as_gitcode() {
    use crate::config::UpdateSource;
    assert_eq!(UpdateSource::from_str("github"), Ok(UpdateSource::Github));
    assert_eq!(UpdateSource::from_str("gitcode"), Ok(UpdateSource::Gitcode));
    assert_eq!(
        UpdateSource::from_str("anything-else"),
        Ok(UpdateSource::Gitcode)
    );
    assert_eq!(UpdateSource::Github.as_str(), "github");
    assert_eq!(UpdateSource::Gitcode.as_str(), "gitcode");
}

#[test]
fn log_level_defaults_to_info_and_round_trips() {
    let project = temporary_test_directory("log-level");
    let mut store = ConfigStore::load(&project).unwrap();

    // Fresh and legacy configurations default to info so diagnostics are not
    // silently suppressed after an upgrade.
    assert_eq!(store.log_level(), crate::logging::LogLevel::Info);

    let mut settings = store.general_settings().clone();
    settings.log_level = "debug".to_owned();
    store.set_general_settings(settings).unwrap();
    assert_eq!(store.log_level(), crate::logging::LogLevel::Debug);

    let reloaded = ConfigStore::load(&project).unwrap();
    assert_eq!(reloaded.log_level(), crate::logging::LogLevel::Debug);

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn local_api_enabled_defaults_to_true_and_round_trips() {
    let project = temporary_test_directory("local-api-enabled");
    let mut store = ConfigStore::load(&project).unwrap();

    // Existing installs depend on the loopback API starting automatically, so
    // both fresh and legacy configurations default to enabled.
    assert!(store.local_api_enabled());

    store.set_local_api_enabled(false).unwrap();
    assert!(!store.local_api_enabled());
    let reloaded = ConfigStore::load(&project).unwrap();
    assert!(!reloaded.local_api_enabled());

    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    assert_eq!(saved["general"]["localApiEnabled"], false);

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn existing_general_settings_default_local_api_to_enabled() {
    let project = temporary_test_directory("local-api-default");
    let config_directory = project.join("conf");
    fs::create_dir_all(&config_directory).unwrap();
    fs::write(
        config_directory.join("conf.json"),
        serde_json::to_vec_pretty(&json!({
            "general": {
                "language": "en"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let store = ConfigStore::load(&project).unwrap();
    assert!(store.local_api_enabled());
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn history_limits_clamp_out_of_range_values() {
    let project = temporary_test_directory("history-clamp");
    let mut store = ConfigStore::load(&project).unwrap();

    store.set_max_items(0).unwrap();
    assert_eq!(store.max_items(), 100);
    store.set_max_items(500_000_000).unwrap();
    assert_eq!(store.max_items(), 1_000_000);
    store.set_retention_days(0).unwrap();
    assert_eq!(store.retention_days(), 1);
    store.set_retention_days(100_000).unwrap();
    assert_eq!(store.retention_days(), 365);
    store.set_recycle_bin_days(1_000).unwrap();
    assert_eq!(store.recycle_bin_days(), 365);

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn history_config_readers_never_observe_a_partially_saved_request() {
    use std::sync::{
        Arc, Barrier,
        atomic::{AtomicBool, Ordering},
    };

    let project = temporary_test_directory("history-atomic-reader");
    let mut store = ConfigStore::load(&project).unwrap();
    let original = (
        store.max_items(),
        store.retention_days(),
        store.recycle_bin_days(),
    );
    let updated = (42000, 240, 120);
    let path = store.path().to_path_buf();
    let finished = Arc::new(AtomicBool::new(false));
    let barrier = Arc::new(Barrier::new(2));
    let reader_finished = finished.clone();
    let reader_barrier = barrier.clone();
    let reader = std::thread::spawn(move || {
        let mut partial = None;
        let mut samples = 0;
        while !reader_finished.load(Ordering::Acquire) {
            // The scheduled cleanup loader also reads without the write lock.
            // Read actual atomically published bytes, never a mock save count.
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            let history = &value["history"];
            let policy = (
                history["maxItems"].as_u64().unwrap() as u32,
                history["retentionDays"].as_u64().unwrap() as u32,
                history["recycleBinDays"].as_u64().unwrap() as u32,
            );
            samples += 1;
            if samples == 1 {
                // Establish a real sample before releasing the writer, even
                // when the machine schedules one thread for a long time.
                reader_barrier.wait();
            }
            if policy != original && policy != updated {
                partial = Some(policy);
            }
        }
        (samples, partial)
    });
    barrier.wait();
    let mut rejected_policy = None;
    for i in 0..32 {
        let previous = (
            store.max_items(),
            store.retention_days(),
            store.recycle_bin_days(),
        );
        let (max_items, retention, recycle) = if i % 2 == 0 { updated } else { original };
        // Native file readers can make a replacement fail on Windows. This
        // must retain the complete previous request, not its first field.
        if store
            .set_history_config(Some(max_items), Some(retention), Some(recycle))
            .is_err()
        {
            rejected_policy = Some((
                (
                    store.max_items(),
                    store.retention_days(),
                    store.recycle_bin_days(),
                ),
                previous,
            ));
            break;
        }
    }
    finished.store(true, Ordering::Release);
    let (samples, partial) = reader.join().unwrap();
    let saved = ConfigStore::load_existing(&project).unwrap();
    let saved_policy = (
        saved.max_items(),
        saved.retention_days(),
        saved.recycle_bin_days(),
    );
    let local_policy = (
        store.max_items(),
        store.retention_days(),
        store.recycle_bin_days(),
    );
    fs::remove_dir_all(project).unwrap();
    assert!(
        samples > 0,
        "the concurrent reader must actually inspect saved policies"
    );
    assert_eq!(
        partial, None,
        "a cleanup reader must see only complete old/new policies"
    );
    assert_eq!(
        saved_policy, local_policy,
        "disk and memory retain the same policy"
    );
    if let Some((policy, previous)) = rejected_policy {
        assert_eq!(
            policy, previous,
            "failed request must retain its entire previous policy"
        );
    }
}

#[test]
fn history_config_preserves_optional_fields_and_clamps_one_request() {
    let project = temporary_test_directory("history-request-contract");
    let mut store = ConfigStore::load(&project).unwrap();
    let original_recycle = store.recycle_bin_days();
    store
        .set_history_config(Some(0), Some(u32::MAX), None)
        .unwrap();
    let saved = ConfigStore::load_existing(&project).unwrap();
    assert_eq!(
        (
            saved.max_items(),
            saved.retention_days(),
            saved.recycle_bin_days()
        ),
        (100, 365, original_recycle)
    );
    store
        .set_history_config(Some(u32::MAX), Some(0), Some(u32::MAX))
        .unwrap();
    let saved = ConfigStore::load_existing(&project).unwrap();
    assert_eq!(
        (
            saved.max_items(),
            saved.retention_days(),
            saved.recycle_bin_days()
        ),
        (1_000_000, 1, 365)
    );
    let bytes = fs::read(store.path()).unwrap();
    store.set_history_config(None, None, None).unwrap();
    assert_eq!(fs::read(store.path()).unwrap(), bytes);
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn history_config_failed_save_preserves_all_fields_and_allows_retry() {
    let project = temporary_test_directory("history-request-rollback");
    let mut store = ConfigStore::load(&project).unwrap();
    let original = (
        store.max_items(),
        store.retention_days(),
        store.recycle_bin_days(),
    );
    let bytes = fs::read(store.path()).unwrap();
    fs::rename(project.join("conf"), project.join("saved-conf")).unwrap();
    assert!(
        store
            .set_history_config(Some(42000), Some(240), Some(120))
            .is_err()
    );
    assert_eq!(
        (
            store.max_items(),
            store.retention_days(),
            store.recycle_bin_days()
        ),
        original
    );
    fs::rename(project.join("saved-conf"), project.join("conf")).unwrap();
    assert_eq!(fs::read(store.path()).unwrap(), bytes);
    store
        .set_history_config(Some(42000), Some(240), Some(120))
        .unwrap();
    let saved = ConfigStore::load_existing(&project).unwrap();
    assert_eq!(
        (
            saved.max_items(),
            saved.retention_days(),
            saved.recycle_bin_days()
        ),
        (42000, 240, 120)
    );
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn loaded_out_of_range_limits_are_clamped_before_use() {
    let project = temporary_test_directory("loaded-limit-clamp");
    fs::create_dir_all(project.join("conf")).unwrap();
    fs::write(
        project.join("conf/conf.json"),
        br#"{
            "history": {
                "maxItems": 1,
                "retentionDays": 0,
                "recycleBinDays": 9999
            },
            "storage": {
                "maxFileCopySizeBytes": 0,
                "maxScreenshotSizeBytes": 0
            }
        }"#,
    )
    .unwrap();

    let store = ConfigStore::load(&project).unwrap();
    assert_eq!(store.max_items(), 100);
    assert_eq!(store.retention_days(), 1);
    assert_eq!(store.recycle_bin_days(), 365);
    assert_eq!(store.max_file_copy_size_bytes(), 1);
    assert_eq!(store.max_screenshot_size_bytes(), 1);

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn max_file_copy_size_clamps_out_of_range_values() {
    let project = temporary_test_directory("file-copy-clamp");
    let mut store = ConfigStore::load(&project).unwrap();

    // 0 must never persist: the capture worker reads 0 as unlimited.
    store.set_max_file_copy_size_bytes(0).unwrap();
    assert_eq!(store.max_file_copy_size_bytes(), 1);
    store.set_max_file_copy_size_bytes(u64::MAX).unwrap();
    assert_eq!(
        store.max_file_copy_size_bytes(),
        super::MAX_FILE_COPY_SIZE_BYTES
    );

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn failed_save_rolls_back_the_in_memory_value() {
    let project = temporary_test_directory("rollback");
    let mut store = ConfigStore::load(&project).unwrap();
    let before = store.launch_at_startup();

    // Removing the conf directory makes the atomic write fail, so the setter
    // must return an error and leave the in-memory value untouched.
    fs::remove_dir_all(project.join("conf")).unwrap();
    assert!(store.set_launch_at_startup(!before).is_err());
    assert_eq!(store.launch_at_startup(), before);

    let retention_before = store.retention_days();
    assert!(store.set_retention_days(retention_before + 1).is_err());
    assert_eq!(store.retention_days(), retention_before);

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn sync_secret_updates_preserve_profiles_and_failed_save_values() {
    let project = temporary_test_directory("secret-generations");
    let other_project = temporary_test_directory("other-secret-generations");
    let mut store = ConfigStore::load(&project).unwrap();
    let mut other = ConfigStore::load(&other_project).unwrap();
    let mut sync = store.sync_config();
    sync.s3_secret_key = Some("first fixture key".into());
    sync.sync_password = Some("first fixture password".into());
    store.set_sync_config(sync.clone()).unwrap();
    let first_bytes = fs::read(store.path()).unwrap();
    // Re-saving ordinary sync settings must reuse unchanged protected entries.
    store.set_sync_config(sync.clone()).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
    let first: Value = serde_json::from_slice(&first_bytes).unwrap();
    assert_eq!(saved["sync"]["s3SecretKey"], first["sync"]["s3SecretKey"]);
    assert_eq!(saved["sync"]["syncPassword"], first["sync"]["syncPassword"]);
    let mut changed = sync.clone();
    changed.s3_secret_key = Some("second fixture key".into());
    changed.sync_password = Some("second fixture password".into());
    other.set_sync_config(changed.clone()).unwrap();
    assert_eq!(store.sync_config().sync_password, sync.sync_password);
    fs::rename(project.join("conf"), project.join("saved-conf")).unwrap();
    assert!(store.set_sync_config(changed).is_err());
    assert_eq!(store.sync_config().s3_secret_key, sync.s3_secret_key);
    assert_eq!(store.sync_config().sync_password, sync.sync_password);
    fs::rename(project.join("saved-conf"), project.join("conf")).unwrap();
    assert_eq!(fs::read(store.path()).unwrap(), first_bytes);
    assert_eq!(
        ConfigStore::load(&project)
            .unwrap()
            .sync_config()
            .sync_password,
        sync.sync_password
    );
    fs::remove_dir_all(project).unwrap();
    fs::remove_dir_all(other_project).unwrap();
}

fn temporary_test_directory(label: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();

    std::env::temp_dir().join(format!(
        "clipboard-config-{label}-{}-{unique}",
        std::process::id()
    ))
}

#[test]
fn upgrades_only_untouched_historical_sensitive_defaults() {
    use crate::privacy::{
        DEFAULT_SENSITIVE_PATTERNS, LEGACY_SENSITIVE_PATTERNS, PREVIOUS_SENSITIVE_PATTERNS,
    };
    let project = temporary_test_directory("privacy-default-upgrade");
    for historical in [LEGACY_SENSITIVE_PATTERNS, PREVIOUS_SENSITIVE_PATTERNS] {
        let mut writer = ConfigStore::load(&project).unwrap();
        writer
            .set_sensitive_patterns(historical.iter().map(|p| p.to_string()).collect())
            .unwrap();
        let before = fs::read(writer.path()).unwrap();
        let mut loaded = ConfigStore::load(&project).unwrap();
        assert_eq!(loaded.sensitive_patterns(), DEFAULT_SENSITIVE_PATTERNS);
        // Load is read-only for an existing healthy config; next successful save persists it.
        assert_eq!(fs::read(loaded.path()).unwrap(), before);
        assert_eq!(
            ConfigStore::load_existing(&project)
                .unwrap()
                .sensitive_patterns(),
            DEFAULT_SENSITIVE_PATTERNS
        );
        loaded.set_privacy_paused(true).unwrap();
        assert_eq!(
            ConfigStore::load(&project).unwrap().sensitive_patterns(),
            DEFAULT_SENSITIVE_PATTERNS
        );
    }
    let mut loaded = ConfigStore::load(&project).unwrap();
    for patterns in [
        vec![],
        vec!["CaseSensitive=\\S+".to_owned()],
        LEGACY_SENSITIVE_PATTERNS[1..]
            .iter()
            .map(|p| p.to_string())
            .collect(),
        PREVIOUS_SENSITIVE_PATTERNS[1..]
            .iter()
            .map(|p| p.to_string())
            .collect(),
    ] {
        loaded.set_sensitive_patterns(patterns.clone()).unwrap();
        assert_eq!(
            ConfigStore::load(&project).unwrap().sensitive_patterns(),
            patterns
        );
    }
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn restored_preferences_merge_local_first_and_keep_bounds() {
    use super::saved_searches::{SavedSearch, SavedSearchSortRule};
    use super::types::AutoTagRule;

    let project = temporary_test_directory("restored-preferences");
    let mut store = ConfigStore::load(&project).unwrap();
    let rule = |pattern: &str, tag: &str| AutoTagRule {
        pattern: pattern.to_owned(),
        tag: tag.to_owned(),
        ..AutoTagRule::default()
    };
    let search = |id: &str, name: &str| SavedSearch {
        id: id.to_owned(),
        name: name.to_owned(),
        query: "needle".to_owned(),
        active_filter: "all".to_owned(),
        tag_filter: None,
        source_app_filter: String::new(),
        date_filter: "all".to_owned(),
        sort_rules: vec![SavedSearchSortRule {
            field: "lastUsedAt".to_owned(),
            direction: "desc".to_owned(),
        }],
    };
    store
        .set_auto_tag_rules(vec![rule("LOCAL", "local")])
        .unwrap();
    let mut general = store.general_settings().clone();
    general.set_saved_searches(&[search("shared", "Local Name")]);
    store.set_general_settings(general).unwrap();

    let outcome = store
        .merge_restored_preferences(
            &[rule("TODO", "todo"), rule("LOCAL", "local")],
            &[search("shared", "Backup Name"), search("backup", "Backup")],
        )
        .unwrap();
    assert!(outcome.auto_tag_rules_changed);
    assert!(outcome.saved_searches_changed);
    assert_eq!(
        outcome.auto_tag_rules,
        vec![rule("LOCAL", "local"), rule("TODO", "todo")]
    );
    let saved = store.general_settings().saved_searches();
    assert_eq!(
        saved
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Local Name", "Backup"]
    );

    let reloaded = ConfigStore::load(&project).unwrap();
    assert_eq!(reloaded.auto_tag_rules(), outcome.auto_tag_rules.as_slice());
    assert_eq!(reloaded.general_settings().saved_searches(), saved);

    let repeated = store
        .merge_restored_preferences(&outcome.auto_tag_rules, &[search("shared", "Backup Name")])
        .unwrap();
    assert!(!repeated.auto_tag_rules_changed);
    assert!(!repeated.saved_searches_changed);

    // The cap is shared by local and restored entries; local entries stay first.
    let cap_project = temporary_test_directory("restored-preferences-cap");
    let mut capped = ConfigStore::load(&cap_project).unwrap();
    let local_rules: Vec<AutoTagRule> = (0..ConfigStore::MAX_AUTO_TAG_RULES - 1)
        .map(|index| rule(&format!("LOCAL-{index}"), "local"))
        .collect();
    capped.set_auto_tag_rules(local_rules.clone()).unwrap();
    let backup_rules: Vec<AutoTagRule> = (0..3)
        .map(|index| rule(&format!("BACKUP-{index}"), "backup"))
        .collect();
    let outcome = capped
        .merge_restored_preferences(&backup_rules, &[])
        .unwrap();
    assert!(outcome.auto_tag_rules_changed);
    assert_eq!(
        outcome.auto_tag_rules.len(),
        ConfigStore::MAX_AUTO_TAG_RULES
    );
    assert_eq!(
        &outcome.auto_tag_rules[..local_rules.len()],
        local_rules.as_slice()
    );
    assert_eq!(outcome.auto_tag_rules.last().unwrap().pattern, "BACKUP-0");

    fs::remove_dir_all(project).unwrap();
    fs::remove_dir_all(cap_project).unwrap();
}
