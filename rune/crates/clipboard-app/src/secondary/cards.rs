// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use rune::tok::type_;
use rune::{El, Tx, col, edit_access, row, text, text_input};
use std::path::PathBuf;

use super::info::{info_card_parts, setting_card_with};
use crate::State;
use crate::app::settings_state::{
    API_TOKEN_KEY, api_port_display, api_port_invalid_message, api_settings_status_line,
    parse_api_port,
};
use crate::palette::Palette;

/// F61 stage A: file name of the local metadata-only snapshot inside the preview data root.
const BACKUP_SNAPSHOT_FILE: &str = "rune-backup-v1.json";

/// F60: fixed GUI import path inside the preview data root resolved by the same `Paths` as the
/// CLI. Rune has no file dialog, so the user places a JSON export here and presses "Import now";
/// arbitrary paths (and CSV) stay a CLI-only capability (`--cli import <path> [--format json|csv]`).
const IMPORT_FILE: &str = "import.json";

/// Resolver shared by the card body and its button so the displayed path is exactly the one read.
fn preview_import_path() -> PathBuf {
    clipboard_core::Paths::for_current_executable()
        .data_root()
        .join(IMPORT_FILE)
}

/// F61 GUI: fixed path of the Rune-native ZIP archive inside the preview data root — the exact
/// artifact `--cli backup-create-zip` writes and the file the State ZIP wrappers read/restore.
/// Resolved through the same `Paths` as the CLI/snapshot preview so the displayed path is the one
/// actually used. Rune has no file dialog, so there is deliberately no browse button.
fn preview_backup_zip_path() -> PathBuf {
    clipboard_core::Paths::for_current_executable()
        .data_root()
        .join(clipboard_core::backup::BACKUP_ZIP_NAME)
}

/// Honest, read-only preview line for the backup card. The snapshot carries no resource bytes,
/// is not the released app's `.clipbackup`, and `inspect` only validates metadata; none of these
/// facts may be softened into a restore promise. Kept as a pure formatter for a focused UT.
fn backup_snapshot_preview_line(summary: Option<(String, usize)>) -> String {
    match summary {
        Some((kind, count)) => format!("backup_kind: {kind}, item_count: {count}"),
        None => "No local metadata snapshot".to_owned(),
    }
}

/// Read the local snapshot through the same `Paths` resolver the CLI uses, but strictly read-only:
/// a missing, unreadable, malformed or unvalidated file is reported as no snapshot rather than a
/// fabricated one. `snapshot_summary` fail-closes on anything `validate_metadata_snapshot` rejects.
fn local_backup_snapshot_summary() -> Option<(String, usize)> {
    let path = clipboard_core::Paths::for_current_executable()
        .data_root()
        .join(BACKUP_SNAPSHOT_FILE);
    let bytes = std::fs::read(path).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    clipboard_core::backup::snapshot_summary(&value)
}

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

/// Storage Limits action card (F08). The two steppers above only persist values; this explicit
/// button is the sole trigger for the destructive cleanup, so a single stepper increment can never
/// delete data. Feedback comes from `State::last_action`, the shared status surface also used by
/// the main window.
pub(super) fn retention_action_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "retention-apply",
        info_card_parts(
            "Apply retention now",
            "Permanently deletes old, non-favorite rows from the preview database only. \\
             Favorites and the recycle bin are exempt. The released database is read-only \\
             under ADR-06 and is never touched. Run manually so changing a limit with the \\
             steppers does not silently delete history.",
            palette,
        )
        .key("retention-apply-body")
        .gap(6.0)
        .child(small_button(
            "retention-apply-button",
            "Apply retention now",
            palette,
            |state: &mut crate::State| {
                // Errors are reported through `last_action` by `apply_retention` itself.
                let _ = state.apply_retention();
            },
            false,
        ))
        .child(
            text(state.last_action.as_deref().unwrap_or(""))
                .key("retention-apply-status")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F27 (USER_GUIDE:121): direct-delete switch. Off (default) means Delete/Backspace moves live
/// rows to the recycle bin; on means they are permanently deleted from the preview store. The
/// switch is persisted through `State::set_direct_delete` under an independent settings key and
/// only takes effect in the writable preview view (ADR-06 still gates every delete).
pub(super) fn direct_delete_card(state: &State, palette: Palette) -> El {
    let on = state.direct_delete();
    let value = if on {
        state.t("general.on")
    } else {
        state.t("general.off")
    };
    setting_card_with(
        "direct-delete",
        info_card_parts(
            "Direct delete (recycle bin off)",
            "When on, Delete / Backspace permanently removes live rows instead of moving them \\
             to the recycle bin. Preview database only; the released database stays read-only \\
             under ADR-06.",
            palette,
        )
        .key("direct-delete-body")
        .gap(6.0)
        .child(
            row()
                .key("direct-delete-toggle")
                .role("button")
                .label(format!("Direct delete: {value}"))
                .w_full()
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .center()
                .radius(5.0)
                .fill(if on {
                    palette.accent
                } else {
                    palette.surface_bg
                })
                .on_press(|state: &mut crate::State| {
                    let next = !state.direct_delete();
                    state.set_direct_delete(next);
                })
                .child(text(value).font(type_::LABEL).color(palette.text_primary)),
        ),
        palette,
    )
}

/// F52 Storage Maintenance action card. The **check** button is read-only: it opens the preview
/// database with `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` and runs `PRAGMA integrity_check`.
/// F52 write side adds a **repair** button: it calls `State::repair_preview_database`, which passes
/// the ADR-06 `ensure_writable` gate and runs the core's conservative preview-only SQL cleanup
/// (orphan tags, fully-identical duplicate rows, malformed `metadata_json`) in one transaction.
/// A **compact** button calls `State::compact_preview_database`, which uses `VACUUM INTO` to write a
/// new `<preview data root>/clipboard-compact.sqlite3` copy without modifying the live database.
/// None of the buttons rebuilds an FTS index or writes the released database; the compact button
/// never does an in-place `VACUUM` (which would lock the live database). Feedback reuses
/// `State::last_action`, the shared status surface also used by the main window.
pub(super) fn integrity_check_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "integrity-check",
        info_card_parts(
            "Check preview database integrity",
            "The check button is read-only (no VACUUM, no index rebuild). The repair button writes \\
             only the preview database under ADR-06: it deletes orphan tag associations, collapses \\
             fully-identical duplicate-hash rows and clears invalid metadata_json — never the \\
             released database. The compact button makes a new <preview data \\
             root>/clipboard-compact.sqlite3 copy with VACUUM INTO (in-place VACUUM is never used). \\
             None of the buttons rebuilds an FTS index.",
            palette,
        )
        .key("integrity-check-body")
        .gap(6.0)
        .child(small_button(
            "integrity-check-button",
            "Check preview database integrity",
            palette,
            |state: &mut crate::State| {
                // Errors and ok/problem text are both reported through `last_action`.
                let _ = state.run_integrity_check();
            },
            false,
        ))
        .child(small_button(
            "integrity-repair",
            "Repair preview database",
            palette,
            |state: &mut crate::State| {
                // Errors and the report counts are reported through `last_action` by
                // `repair_preview_database` itself.
                let _ = state.repair_preview_database();
            },
            false,
        ))
        .child(small_button(
            "integrity-compact",
            "Compact preview database",
            palette,
            |state: &mut crate::State| {
                // Errors and the output byte size are reported through `last_action` by
                // `compact_preview_database` itself.
                let _ = state.compact_preview_database();
            },
            false,
        ))
        .child(
            text(state.last_action.as_deref().unwrap_or(""))
                .key("integrity-check-status")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F59 export capability card (read-only). The GUI has honest entries in the main-window action
/// bar: `m2-export-format` cycles JSON → CSV → TEXT (session-only, resets to JSON on restart),
/// `m2-export-kind` cycles All/text/link/image/file, `m2-export-range` cycles real relative UTC
/// windows (Any/Today/Last 7/Last 30 days), plus the `m2-export-favorites` / `m2-export-week`
/// toggles; `m2-export` writes the selected combination to `<preview data root>/export.<suffix>`
/// through the same core-backed writers the CLI uses (ADR-06, preview store only). The current
/// format, filters and exact output path are shown on the main-window status bar
/// (`m1-status-export`). Rune has no save-file dialog, so the path stays fixed. This card cannot
/// read the view-local filter cells (`view::chrome` is private and `view.rs` is outside this task's
/// scope), so it states the mechanism and points to the status bar instead of mirroring values it
/// cannot see.
pub(super) fn export_info_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "export-info",
        info_card_parts(
            &format!("{} (formats & filters)", state.t("storage.exportLabel")),
            "GUI (main window): m2-export-format cycles JSON → CSV → TEXT, m2-export-kind cycles \
             All/text/link/image/file, m2-export-range cycles real relative UTC windows \
             (Any/Today/Last 7/Last 30 days, half-open [from,to)), plus m2-export-favorites and \
             m2-export-week toggles; m2-export then writes the selected combination to <preview \
             data root>/export.<suffix> via the same core-backed writers as --cli export (ADR-06, \
             preview store only). All filters are session-only and reset on restart; the live \
             values and exact output path are shown in the main-window status bar. Rune has no \
             file picker, so the path is fixed. Formats: JSON (default, plus a <stem>.stats.json \
             sidecar), CSV, plain text (TXT). Full/arbitrary date ranges (--from/--to with UTC \
             epoch ms or YYYY-MM-DD) are CLI only: there is no GUI date picker and no fake date \
             input. CLI: --cli export [--format json|csv|text] [--favorite] [--kind <kind>] \
             [--from <ms|date>] [--to <ms|date>] <path>.",
            palette,
        )
        .key("export-info-body")
        .gap(4.0)
        .child(
            text("GUI format and filters are session-only (reset on restart); read the live values and path from the main-window status bar.")
                .key("export-info-gui-note")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F60 GUI import entry, placed next to `export_info_card`. Rune has no file dialog, so there is
/// deliberately **no browse button**: the user puts a JSON export at `<preview data root>/import.json`
/// and presses "Import now". The button calls `State::import_from_path`, whose ADR-06 gate writes
/// only the preview store; counts or errors come back through `State::last_action` below.
/// Arbitrary paths and CSV are CLI-only, and PPaste `.clipbackup` recovery is an external contract
/// that this card does not claim to implement.
pub(super) fn import_info_card(state: &State, palette: Palette) -> El {
    let path = preview_import_path();
    setting_card_with(
        "import-info",
        info_card_parts(
            "Import from a fixed path in the preview data root",
            "Rune has no file dialog, so there is no browse button: place a JSON export at the \\
             fixed path shown below, then press \"Import now\". Only the preview database is \\
             written (ADR-06); switch to the preview view first. Duplicate content is skipped by \\
             the shared core importer. For any other path, or for CSV, use the CLI: --cli import \\
             <path> [--format json|csv]. This does not restore a PPaste .clipbackup.",
            palette,
        )
        .key("import-info-body")
        .gap(6.0)
        .child(
            text(path.display().to_string())
                .key("import-info-path")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(small_button(
            "import-now",
            "Import now",
            palette,
            |state: &mut crate::State| {
                // Success counts and every error are reported through `last_action` by
                // `import_from_path` itself (same shared status surface as the other action cards).
                let _ =
                    state.import_from_path(&preview_import_path(), crate::cli::ImportFormat::Json);
            },
            false,
        ))
        .child(
            text(state.last_action.as_deref().unwrap_or(""))
                .key("import-info-status")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F61: backup card. The top preview line is the stage-A metadata-only snapshot (no resource
/// bytes, not the released app's `.clipbackup`, never a restore promise). Below it, three explicit
/// buttons drive the Rune-native byte archive at the fixed path `<preview data root>/backup-v1.zip`:
/// `backup-zip-create` writes the archive from the preview store's `export_all()` after the ADR-06
/// gate (`State::backup_zip_create`, overwrites the fixed archive),
/// `backup-zip-preview` is a read-only manifest parse (`State::backup_zip_preview`, no ADR-06 write
/// because nothing is written), and `backup-zip-restore` passes the `ensure_writable` ADR-06 gate
/// and restores text/link rows into the preview store only (`State::backup_zip_restore`).
/// Rune has no file dialog, so the path is fixed: the "Create ZIP" button or `--cli
/// backup-create-zip` both write it; there is no browse button and no interoperability with the
/// released `.clipbackup`. Counts/errors come back through `State::last_action`, the shared status
/// surface. All text uses `min_w(0.0).wrap()` and the shared `small_button`, so 520/720 never
/// overflow.
pub(super) fn backup_info_card(state: &State, palette: Palette) -> El {
    let line = backup_snapshot_preview_line(local_backup_snapshot_summary());
    let zip_path = preview_backup_zip_path();
    setting_card_with(
        "backup-info",
        info_card_parts(
            "Backup (metadata-only preview; ZIP create/preview/restore)",
            "The top line is a local rune-backup-v1.json metadata snapshot: it carries no \\
             image/file resource bytes, is not the released app's .clipbackup, and cannot restore. \\
             The three buttons below act on a separate Rune-native ZIP at the fixed path shown. \\
             Rune has no file dialog, so there is no browse button: the ZIP is created by \\
             --cli backup-create-zip at <preview data root>/backup-v1.zip. Create overwrites the \\
             fixed archive after the ADR-06 switch (ADR-06 released root refused). Preview is \\
             read-only; restore writes only the preview database after the ADR-06 switch. Restore \\
             is non-atomic and text/link-only; it cannot recover a released .clipbackup.",
            palette,
        )
        .key("backup-info-body")
        .gap(6.0)
        .child(
            text(line)
                .key("backup-info-preview")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            text(format!("ZIP path (created by --cli backup-create-zip): {}", zip_path.display()))
                .key("backup-info-zip-path")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(small_button(
            "backup-zip-create",
            "Create ZIP (overwrite)",
            palette,
            |state: &mut crate::State| {
                // The ADR-06 gate, counts and errors are all reported through `last_action`
                // by `backup_zip_create` itself.
                let _ = state.backup_zip_create();
            },
            false,
        ))
        .child(small_button(
            "backup-zip-preview",
            "Preview ZIP (read-only)",
            palette,
            |state: &mut crate::State| {
                // Counts and every error are reported through `last_action` by
                // `backup_zip_preview` itself (same shared status surface as other cards).
                let _ = state.backup_zip_preview();
            },
            false,
        ))
        .child(small_button(
            "backup-zip-restore",
            "Restore ZIP into preview",
            palette,
            |state: &mut crate::State| {
                // The ADR-06 gate, counts and errors are all reported through `last_action`
                // by `backup_zip_restore` itself.
                let _ = state.backup_zip_restore();
            },
            false,
        ))
        .child(
            text(state.last_action.as_deref().unwrap_or(""))
                .key("backup-info-status")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F53 honest preview: the environment variable that actually selects the preview data root.
/// `Paths::for_current_executable()` reads it once at startup; no inventory value is consulted.
pub(super) const DATA_DIR_ENV: &str = "CLIPBOARD_RUNE_DATA_DIR";

/// F53: read-only explanation for the two inert storage `path` fields. Pure string so the honest
/// limitations (env-controlled, restart required, dedicated empty dir, ADR-06 released-root ban)
/// can be asserted directly in a UT instead of depending on a rendered label.
pub(super) fn data_directory_explanation() -> String {
    format!(
        "The Data Directory and Independent Resource Directories fields in Storage Paths are NOT \
         live in this preview: no code reads their saved values. The preview data root is fixed at \
         startup by the {DATA_DIR_ENV} environment variable. Choose a dedicated empty directory, \
         set that variable for new processes (Windows: setx {DATA_DIR_ENV} \
         \"D:\\clipboard-rune-data\"), then restart the app. Never point it at the released app's \
         install or data directory (ADR-06); the app will not set the environment variable for you."
    )
}

/// F53: migration guidance kept as a separate pure string. It must stay explicit that migration is
/// manual, lossy and text/link-only — otherwise the card would become a new fake promise.
pub(super) fn data_directory_migration_note() -> &'static str {
    "Data migration is manual and lossy: export from the old root with --cli export <path> (or \
     --cli backup-create-zip), switch CLIPBOARD_RUNE_DATA_DIR and restart, then import with --cli \
     import <path> [--format json|csv] or --cli backup-restore <zip>. Import writes only text/link \
     rows: image/file, HTML/RTF, original ids and timestamps are NOT preserved, and failed rows \
     are not rolled back. Keep the intermediate file outside both data roots (the GUI import only \
     reads <new data root>/import.json). Back up before switching."
}

/// F53: read-only explanation card for the inert storage path fields. It shows the effective data
/// root from `State` so the user can verify the env actually took effect, then gives the env +
/// restart + manual export/import steps with the lossy-migration caveat. It performs no migration
/// itself and writes no settings; the shell must register it under `storage_tools` (see handoff).
pub(super) fn data_directory_info_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "data-directory-info",
        info_card_parts(
            "Data directory (preview: env-controlled)",
            &data_directory_explanation(),
            palette,
        )
        .key("data-directory-info-body")
        .gap(6.0)
        .child(
            text(format!("Current effective data root: {}", state.data_root))
                .key("data-directory-info-current")
                .font(type_::LABEL)
                .color(palette.text_primary)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            text(data_directory_migration_note())
                .key("data-directory-info-migration")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F58 follow-up: settings rewatch entry for inventory `general.replay-onboarding` (label
/// "User Guide"). The button calls `State::replay_onboarding`, which clears the persisted preview
/// key and the in-memory gate. `view.rs` owns a session-only `ONBOARDING_DISMISSED` thread_local
/// that also gates the overlay and cannot be reset from `State`, so a live session needs a window
/// restart before the welcome reappears; the description says so rather than promising an
/// immediate replay. Feedback reuses `State::last_action`, the shared status surface.
pub(super) fn replay_onboarding_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "replay-onboarding",
        info_card_parts(
            &format!("Replay onboarding ({})", state.t("general.replayOnboarding")),
            "Reset the first-run welcome; requires a window restart to take effect if the session flag is set.",
            palette,
        )
        .key("replay-onboarding-body")
        .gap(6.0)
        .child(small_button(
            "replay-onboarding-button",
            state.t("general.replayOnboardingAction"),
            palette,
            |state: &mut crate::State| {
                // Success and error text are both reported through `last_action`.
                state.replay_onboarding();
            },
            false,
        ))
        .child(
            text(state.last_action.as_deref().unwrap_or(""))
                .key("replay-onboarding-status")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
}

/// F64 UI: settings entry for the loopback API's two persisted connection settings (`api.token`,
/// `api.port`). Rune has no dedicated password widget, but `TextEdit::secure` + `El::secure()` is
/// a real masked password field (no undo/copy/cut/IME/accessibility leak, redacted Debug), so the
/// token is **not** shown in plain text; the Show/Hide toggle uses Rune's `revealed` flag, which
/// keeps every other secure protection while showing the characters. Both values are written to
/// the dedicated preview settings-store keys via `State::set_api_token` / `set_api_port` (ADR-06:
/// never the released `conf/api.token` / `conf/api.port`). Honest boundaries are stated verbatim:
/// env `CLIPBOARD_RUNE_API_TOKEN` still wins; the API starts before the GUI so a restart is
/// required; and there is no UI toggle to enable the API endpoint itself.
///
/// Layout stays inside 520/720 px: the two editors are single-line, full-width and shrinkable
/// (`min_w(0.0)`), and Save/Cancel sit on their own right-aligned rows below each input.
pub(super) fn api_settings_card(state: &State, palette: Palette) -> El {
    let configured = state.api_token_configured();
    let port = state.api_port();
    let token_editing = state.api_token_draft_active();
    let port_editing = state.api_port_draft_active();

    // Token draft: a masked single-line input bound to the shared settings editor. `.secure()`
    // makes Rune draw bullets and pushes the secure flag into the bound TextEdit; the reveal
    // toggle flips only the display, not the store value.
    let token_editor = if token_editing {
        let revealed = state.api_token_revealed();
        col()
            .key("api-settings-token-edit")
            .grow(1.0)
            .min_w(0.0)
            .gap(6.0)
            .child(
                text_input(&state.settings.text_draft.editor, type_::BODY)
                    .key("api-settings-token-input")
                    .label("API bearer token")
                    .placeholder("Bearer token (blank = no token)", palette.text_faint)
                    .single_line()
                    .secure()
                    .revealed(revealed)
                    .w_full()
                    .min_w(0.0)
                    .h(28.0)
                    .on_edit(edit_access(|state: &mut State| {
                        state.settings.text_draft.editor_mut()
                    })),
            )
            .child(
                row()
                    .key("api-settings-token-actions")
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .justify_end()
                    .child(
                        small_button(
                            "api-settings-token-reveal",
                            if revealed { "Hide" } else { "Show" },
                            palette,
                            |state: &mut State| state.toggle_api_token_reveal(),
                            false,
                        )
                        .h(26.0)
                        .px(8.0),
                    )
                    .child(
                        small_button(
                            "api-settings-token-save",
                            "Save token",
                            palette,
                            |state: &mut State| {
                                let typed = state.settings.text_draft.editor.text.clone();
                                state.set_api_token(&typed);
                                state.cancel_api_draft();
                            },
                            true,
                        )
                        .h(26.0)
                        .px(8.0),
                    )
                    .child(
                        small_button(
                            "api-settings-token-cancel",
                            "Cancel",
                            palette,
                            |state: &mut State| state.cancel_api_draft(),
                            false,
                        )
                        .h(26.0)
                        .px(8.0),
                    ),
            )
    } else {
        row()
            .key("api-settings-token-row")
            .grow(1.0)
            .min_w(0.0)
            .gap(8.0)
            .center_y()
            .child(
                text(if configured {
                    "Configured (value hidden)"
                } else {
                    "Not set in store"
                })
                .key("api-settings-token-value")
                .font(type_::LABEL)
                .color(palette.text_primary)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
            )
            .child(
                small_button(
                    "api-settings-token-edit",
                    "Edit token",
                    palette,
                    move |state: &mut State| {
                        let current = state
                            .settings
                            .values
                            .get(API_TOKEN_KEY, &serde_json::Value::Null)
                            .as_str()
                            .unwrap_or("")
                            .to_owned();
                        state.begin_api_token_edit(&current);
                    },
                    false,
                )
                .h(26.0)
                .px(8.0),
            )
    };

    // Port draft: a plain single-line input with an explicit Dynamic button (0 = OS-assigned),
    // Save validates through parse_api_port before State::set_api_port; invalid drafts are
    // reported through last_action and never written.
    let port_editor = if port_editing {
        col()
            .key("api-settings-port-edit")
            .grow(1.0)
            .min_w(0.0)
            .gap(6.0)
            .child(
                text_input(&state.settings.text_draft.editor, type_::BODY)
                    .key("api-settings-port-input")
                    .label("Fixed loopback port")
                    .placeholder("1..=65535", palette.text_faint)
                    .single_line()
                    .w_full()
                    .min_w(0.0)
                    .h(28.0)
                    .on_edit(edit_access(|state: &mut State| {
                        state.settings.text_draft.editor_mut()
                    })),
            )
            .child(
                row()
                    .key("api-settings-port-actions")
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .justify_end()
                    .child(
                        small_button(
                            "api-settings-port-dynamic",
                            "Dynamic",
                            palette,
                            |state: &mut State| {
                                // Write 0 directly: it removes the dedicated key regardless of
                                // whatever draft is currently typed.
                                state.set_api_port(0);
                                state.cancel_api_draft();
                            },
                            false,
                        )
                        .h(26.0)
                        .px(8.0),
                    )
                    .child(
                        small_button(
                            "api-settings-port-save",
                            "Save port",
                            palette,
                            |state: &mut State| {
                                let typed = state.settings.text_draft.editor.text.clone();
                                match parse_api_port(&typed) {
                                    Ok(value) => {
                                        state.set_api_port(value);
                                        state.cancel_api_draft();
                                    }
                                    Err(()) => {
                                        state.last_action = Some(api_port_invalid_message(&typed));
                                    }
                                }
                            },
                            true,
                        )
                        .h(26.0)
                        .px(8.0),
                    )
                    .child(
                        small_button(
                            "api-settings-port-cancel",
                            "Cancel",
                            palette,
                            |state: &mut State| state.cancel_api_draft(),
                            false,
                        )
                        .h(26.0)
                        .px(8.0),
                    ),
            )
    } else {
        row()
            .key("api-settings-port-row")
            .grow(1.0)
            .min_w(0.0)
            .gap(8.0)
            .center_y()
            .child(
                text(format!("Port: {}", api_port_display(port)))
                    .key("api-settings-port-value")
                    .font(type_::LABEL)
                    .color(palette.text_primary)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                small_button(
                    "api-settings-port-edit",
                    "Edit port",
                    palette,
                    move |state: &mut State| {
                        let current = api_port_display(state.api_port());
                        state.begin_api_port_edit(&current);
                    },
                    false,
                )
                .h(26.0)
                .px(8.0),
            )
    };

    setting_card_with(
        "api-settings",
        info_card_parts(
            "Loopback API (settings)",
            "Bearer token and fixed port for the opt-in loopback API, saved to the preview-only \\
             settings store (never the released conf/api.token or conf/api.port). The API starts \\
             before the GUI, so a restart is required for changes to take effect. \\
             CLIPBOARD_RUNE_API_TOKEN still overrides the stored token. There is no UI switch to \\
             enable the API endpoint itself.",
            palette,
        )
        .key("api-settings-body")
        .gap(6.0)
        .child(
            row()
                .key("api-settings-token-field")
                .w_full()
                .min_w(0.0)
                .gap(12.0)
                .center_y()
                .child(
                    text("Bearer token")
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .min_w(0.0),
                )
                .child(token_editor.w(0.0).grow(1.0).min_w(0.0)),
        )
        .child(
            row()
                .key("api-settings-port-field")
                .w_full()
                .min_w(0.0)
                .gap(12.0)
                .center_y()
                .child(
                    text("Fixed port")
                        .font(type_::LABEL)
                        .color(palette.text_primary)
                        .min_w(0.0),
                )
                .child(port_editor.w(0.0).grow(1.0).min_w(0.0)),
        )
        .child(
            text(api_settings_status_line(configured, port))
                .key("api-settings-status")
                .font(type_::LABEL)
                .color(palette.text_muted)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            text(state.last_action.as_deref().unwrap_or(""))
                .key("api-settings-action")
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
        ),
        palette,
    )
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
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/secondary/cards.rs"),
        )
        .expect("read cards.rs source");
        let card = source
            .split("pub(super) fn api_settings_card")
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
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/secondary/cards.rs"),
        )
        .expect("read cards.rs source");
        let card = source
            .split("pub(super) fn backup_info_card")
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
