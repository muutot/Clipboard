// Split from `cards.rs`. Function bodies, keys, callbacks and comments are preserved
// byte-for-byte; only the module boundary, visibility and cross-module paths changed.

use rune::tok::type_;
use rune::{El, row, text};
use std::path::PathBuf;

use super::super::info::{info_card_parts, setting_card_with};
use super::small_button;
use crate::State;
use crate::palette::Palette;

/// F61 stage A: file name of the local metadata-only snapshot inside the preview data root.
const BACKUP_SNAPSHOT_FILE: &str = "rune-backup-v1.json";

/// F60: fixed GUI import path inside the preview data root resolved by the same `Paths` as the
/// CLI. Rune has no file dialog, so the user places a JSON export here and presses "Import now";
/// arbitrary paths (and CSV) stay a CLI-only capability (`--cli import <path> [--format json|csv]`).
pub(crate) const IMPORT_FILE: &str = "import.json";

/// Resolver shared by the card body and its button so the displayed path is exactly the one read.
pub(crate) fn preview_import_path() -> PathBuf {
    clipboard_core::Paths::for_current_executable()
        .data_root()
        .join(IMPORT_FILE)
}

/// F61 GUI: fixed path of the Rune-native ZIP archive inside the preview data root — the exact
/// artifact `--cli backup-create-zip` writes and the file the State ZIP wrappers read/restore.
/// Resolved through the same `Paths` as the CLI/snapshot preview so the displayed path is the one
/// actually used. Rune has no file dialog, so there is deliberately no browse button.
pub(crate) fn preview_backup_zip_path() -> PathBuf {
    clipboard_core::Paths::for_current_executable()
        .data_root()
        .join(clipboard_core::backup::BACKUP_ZIP_NAME)
}

/// Honest, read-only preview line for the backup card. The snapshot carries no resource bytes,
/// is not the released app's `.clipbackup`, and `inspect` only validates metadata; none of these
/// facts may be softened into a restore promise. Kept as a pure formatter for a focused UT.
pub(crate) fn backup_snapshot_preview_line(summary: Option<(String, usize)>) -> String {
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

/// Storage Limits action card (F08). The two steppers above only persist values; this explicit
/// button is the sole trigger for the destructive cleanup, so a single stepper increment can never
/// delete data. Feedback comes from `State::last_action`, the shared status surface also used by
/// the main window.
pub(crate) fn retention_action_card(state: &State, palette: Palette) -> El {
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
pub(crate) fn direct_delete_card(state: &State, palette: Palette) -> El {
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
pub(crate) fn integrity_check_card(state: &State, palette: Palette) -> El {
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
pub(crate) fn export_info_card(state: &State, palette: Palette) -> El {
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
pub(crate) fn import_info_card(state: &State, palette: Palette) -> El {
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
pub(crate) fn backup_info_card(state: &State, palette: Palette) -> El {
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
