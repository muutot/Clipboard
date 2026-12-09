// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.
// Storage/setup card bodies live in `cards/{storage,setup}.rs`; this root keeps the shared
// button helpers, the `cards::*` re-exports and the in-file test module.

pub(crate) mod setup;
pub(crate) mod storage;

use rune::tok::type_;
use rune::{El, Tx, row, text};

#[cfg(test)]
use crate::State;
use crate::palette::Palette;

pub(crate) use setup::{api_settings_card, data_directory_info_card, replay_onboarding_card};
#[cfg(test)]
pub(crate) use setup::{data_directory_explanation, data_directory_migration_note};
#[cfg(test)]
pub(crate) use storage::{
    IMPORT_FILE, backup_snapshot_preview_line, preview_backup_zip_path, preview_import_path,
};
pub(crate) use storage::{
    backup_info_card, direct_delete_card, export_info_card, import_info_card, integrity_check_card,
    retention_action_card,
};

pub(super) fn small_button(
    key: impl Into<String>,
    label: &str,
    palette: Palette,
    action: impl Fn(&mut crate::State) + 'static,
    accent: bool,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(6.0)
        // Tauri quiet action buttons (`.settings-action-btn`,
        // settings-shared.css:221-245) are transparent at rest and paint
        // `--hover-bg` on hover; only the accent variant is filled.
        .fill(if accent {
            palette.accent
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(if accent {
            palette.accent
        } else {
            palette.hover_bg
        })
        .border(
            1.0,
            if accent {
                palette.accent
            } else {
                palette.border_color
            },
        )
        .on_press(action)
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.text_primary))
}

pub(super) fn small_button_tx(
    key: impl Into<String>,
    label: &str,
    palette: Palette,
    action: impl Fn(&mut crate::State, &mut Tx) + 'static,
    accent: bool,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(6.0)
        // Same transparent rest / hover-fill rule as `small_button`.
        .fill(if accent {
            palette.accent
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(if accent {
            palette.accent
        } else {
            palette.hover_bg
        })
        .border(
            1.0,
            if accent {
                palette.accent
            } else {
                palette.border_color
            },
        )
        .on_press_tx(action)
        .focusable(true)
        .child(text(label).font(type_::LABEL).color(palette.text_primary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};

    /// F53: headless root that frames the real `data_directory_info_card` at a given width so the
    /// card's stable keys and on-window bounds are proven at both 520 and 720 px (same pattern as
    /// the OCR tab mount test in `view::ui_detail::tabs`).
    fn data_directory_card_root(state: &State, cx: &mut Cx<State>) -> El {
        let palette = state.palette(cx.system_dark());
        data_directory_info_card(state, palette)
    }

    fn assert_data_directory_card_at_width(width: f32) {
        let state = crate::State::placeholder_init();
        let mut runtime = Runtime::new(
            state,
            data_directory_card_root,
            (width, 700.0),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        for key in [
            "data-directory-info",
            "data-directory-info-current",
            "data-directory-info-migration",
        ] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "card key {key} mounts once at {width}px");
            assert!(
                found[0].rect[0] >= -0.5 && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                "card key {key} overflows the {width}px window: {:?}",
                found[0].rect
            );
        }
    }

    /// F53: the explanation and migration note must stay honest — env name, restart, manual/lossy
    /// text-link-only migration and the ADR-06 released-root warning are all load-bearing.
    #[test]
    fn data_directory_card_text_states_env_restart_and_lossy_migration() {
        let explanation = data_directory_explanation();
        assert!(explanation.contains("CLIPBOARD_RUNE_DATA_DIR"));
        assert!(explanation.contains("restart"));
        assert!(explanation.contains("NOT live"));
        assert!(
            explanation.contains("ADR-06"),
            "must warn against released root"
        );
        let migration = data_directory_migration_note();
        // Rust's `\` string continuation preserves interior whitespace, so compare on a
        // whitespace-collapsed copy to assert the user-visible command text is intact.
        let collapsed: String = migration.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(collapsed.contains("--cli export"), "{collapsed}");
        assert!(collapsed.contains("--cli import"), "{collapsed}");
        assert!(collapsed.contains("--cli backup-create-zip"), "{collapsed}");
        assert!(collapsed.contains("--cli backup-restore"), "{collapsed}");
        assert!(
            migration.contains("manual and lossy"),
            "must not promise a full migration"
        );
        assert!(
            migration.contains("text/link"),
            "must scope the write to text/link"
        );
        assert!(
            migration.contains("import.json"),
            "GUI import fixed path caveat"
        );
    }

    /// F52 follow-up: the compact button mounts once with a stable key and the whole integrity
    /// card (three stacked action buttons + status) stays inside the 520 px and 720 px detail
    /// panes. Keys `integrity-check-button` / `integrity-repair` are unchanged (zero regression).
    fn integrity_card_root(state: &State, cx: &mut Cx<State>) -> El {
        let palette = state.palette(cx.system_dark());
        integrity_check_card(state, palette)
    }

    fn assert_integrity_card_at_width(width: f32) {
        let state = crate::State::placeholder_init();
        let mut runtime = Runtime::new(
            state,
            integrity_card_root,
            (width, 700.0),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        for key in [
            "integrity-check",
            "integrity-check-button",
            "integrity-repair",
            "integrity-compact",
            "integrity-check-status",
        ] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "card key {key} mounts once at {width}px");
            assert!(
                found[0].rect[0] >= -0.5 && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                "card key {key} overflows the {width}px window: {:?}",
                found[0].rect
            );
        }
    }

    /// F64 UI: headless root that frames the real `api_settings_card` at a given width so its
    /// stable keys and on-window bounds are proven at both 520 and 720 px (same pattern as the
    /// other card mount tests).
    fn api_settings_card_root(state: &State, cx: &mut Cx<State>) -> El {
        let palette = state.palette(cx.system_dark());
        api_settings_card(state, palette)
    }

    fn assert_api_settings_card_at_width(width: f32) {
        let state = crate::State::placeholder_init();
        let mut runtime = Runtime::new(
            state,
            api_settings_card_root,
            (width, 700.0),
            Env::new(true, 1.0),
        );
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        for key in [
            "api-settings",
            "api-settings-token-field",
            "api-settings-port-field",
            "api-settings-status",
        ] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "card key {key} mounts once at {width}px");
            assert!(
                found[0].rect[0] >= -0.5 && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                "card key {key} overflows the {width}px window: {:?}",
                found[0].rect
            );
        }
    }

    #[test]
    fn api_settings_card_mounts_and_fits_520_and_720() {
        assert_api_settings_card_at_width(520.0);
        assert_api_settings_card_at_width(720.0);
    }

    /// F64 UI: the masked-input keys and the honest notes must be present: the token editor is
    /// never a plain-text field, and the "API starts before GUI / restart required", env-first and
    /// no-endpoint-switch limits are load-bearing.
    #[test]
    fn api_settings_card_states_masking_and_honest_limits() {
        let source = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/secondary/cards/setup.rs"),
        )
        .expect("read cards.rs source");
        let card = source
            .split("pub(crate) fn api_settings_card")
            .nth(1)
            .expect("api_settings_card exists")
            .split("#[cfg(test)]")
            .next()
            .expect("card body ends before tests");
        for needle in [
            ".secure()",
            "restart is required",
            "overrides the stored token",
            "no UI switch",
        ] {
            assert!(card.contains(needle), "card must state/preserve {needle:?}");
        }
    }

    #[test]
    fn integrity_card_mounts_compact_button_and_fits_520_and_720() {
        assert_integrity_card_at_width(520.0);
        assert_integrity_card_at_width(720.0);
    }

    #[test]
    fn data_directory_card_mounts_and_fits_520_and_720() {
        assert_data_directory_card_at_width(520.0);
        assert_data_directory_card_at_width(720.0);
    }

    #[test]
    fn backup_preview_reports_kind_and_count() {
        let line = backup_snapshot_preview_line(Some(("metadata-only".to_owned(), 3)));
        assert_eq!(line, "backup_kind: metadata-only, item_count: 3");
    }

    #[test]
    fn backup_preview_is_honest_without_a_snapshot() {
        assert_eq!(
            backup_snapshot_preview_line(None),
            "No local metadata snapshot"
        );
    }

    /// F60: the GUI's displayed path and the path the button reads are the same fixed
    /// `<preview data root>/import.json`, never a fabricated browse result.
    #[test]
    fn import_fixed_path_is_the_preview_roots_import_json() {
        let path = preview_import_path();
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some(IMPORT_FILE)
        );
        assert_eq!(
            path.parent(),
            Some(clipboard_core::Paths::for_current_executable().data_root()),
        );
    }

    /// F61: the ZIP path shown on the backup card is the same fixed `<preview data root>/
    /// backup-v1.zip` the State ZIP wrappers read/restore and `--cli backup-create-zip` writes.
    #[test]
    fn backup_zip_fixed_path_is_the_preview_roots_artifact() {
        let path = preview_backup_zip_path();
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some(clipboard_core::backup::BACKUP_ZIP_NAME)
        );
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("backup-v1.zip")
        );
        let root = path.parent().expect("fixed path has a parent root");
        assert!(!root.as_os_str().is_empty(), "fixed path is rooted");
        // Stronger, fully deterministic contract: whatever root the shared resolver picks, the
        // card's displayed path is byte-identical to the pure State-side helper the buttons use.
        // Avoid re-resolving `Paths::for_current_executable()` here: its writability probe races
        // under parallel tests, so a second resolution can legitimately pick a different root.
        assert_eq!(crate::app::history::backup_zip_path(root), path);
    }

    /// F61: headless root that frames the real `backup_info_card` at a given width so all three
    /// action buttons, the fixed-path note and the status line are proven mounted and on-window
    /// at 520 and 720 px (same pattern as the F53 card mount test above).
    fn backup_card_root(state: &State, cx: &mut Cx<State>) -> El {
        let palette = state.palette(cx.system_dark());
        backup_info_card(state, palette)
    }

    fn assert_backup_card_at_width(width: f32) {
        let state = crate::State::placeholder_init();
        let mut runtime =
            Runtime::new(state, backup_card_root, (width, 700.0), Env::new(true, 1.0));
        for _ in 0..2 {
            runtime.frame(1.0 / 60.0);
        }
        let elements = runtime.elements();
        for key in [
            "backup-info",
            "backup-info-preview",
            "backup-info-zip-path",
            "backup-zip-create",
            "backup-zip-preview",
            "backup-zip-restore",
            "backup-info-status",
        ] {
            let found = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some(key))
                .collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "card key {key} mounts once at {width}px");
            assert!(
                found[0].rect[0] >= -0.5 && found[0].rect[0] + found[0].rect[2] <= width + 0.5,
                "card key {key} overflows the {width}px window: {:?}",
                found[0].rect
            );
        }
        for button in [
            "backup-zip-create",
            "backup-zip-preview",
            "backup-zip-restore",
        ] {
            let element = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(button))
                .unwrap_or_else(|| panic!("{button} missing at {width}px"));
            assert_eq!(element.role, "button", "{button} must be a real button");
        }
    }

    #[test]
    fn backup_card_mounts_three_zip_buttons_and_fits_520_and_720() {
        assert_backup_card_at_width(520.0);
        assert_backup_card_at_width(720.0);
    }

    /// F61: the honest overwrite caveat must be present in the card body and the existing
    /// preview/restore keys must mount unchanged (zero regression from agent-406's buttons).
    #[test]
    fn backup_card_states_overwrite_and_keeps_existing_zip_keys() {
        let source = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/secondary/cards/storage.rs"),
        )
        .expect("read cards.rs source");
        let card = source
            .split("pub(crate) fn backup_info_card")
            .nth(1)
            .expect("backup_info_card exists")
            .split("#[cfg(test)]")
            .next()
            .expect("card body ends before tests");
        // Rust's `\` string continuation preserves interior whitespace, so compare on a
        // whitespace-collapsed copy to assert the user-visible overwrites caveat is intact.
        let collapsed: String = card.split_whitespace().collect::<Vec<_>>().join(" ");
        for needle in [
            "Create overwrites the",
            "fixed archive after the ADR-06 switch",
            "\"backup-zip-create\"",
            "\"backup-zip-preview\"",
            "\"backup-zip-restore\"",
            "state.backup_zip_create()",
        ] {
            assert!(
                card.contains(needle) || collapsed.contains(needle),
                "card must state/preserve {needle:?}"
            );
        }
    }
}
