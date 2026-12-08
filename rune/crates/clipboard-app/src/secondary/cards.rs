// Extracted from `secondary.rs` by the single-file <=800-line split.
// Function bodies, keys, callbacks and comments are preserved byte-for-byte; only the
// module boundary and cross-module visibility changed.

use rune::tok::type_;
use rune::{El, Tx, row, text};
use std::path::PathBuf;

use super::info::{info_card_parts, setting_card_with};
use crate::State;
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
/// Neither button VACUUMs, rebuilds an FTS index or writes the released database. Feedback reuses
/// `State::last_action`, the shared status surface also used by the main window.
pub(super) fn integrity_check_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "integrity-check",
        info_card_parts(
            "Check preview database integrity",
            "The check button is read-only (no VACUUM, no index rebuild). The repair button writes \\
             only the preview database under ADR-06: it deletes orphan tag associations, collapses \\
             fully-identical duplicate-hash rows and clears invalid metadata_json — never the \\
             released database. Neither button rebuilds an FTS index.",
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

/// F59 export capability card (read-only). The GUI now has two honest entries in the main-window
/// action bar: `m2-export-format` cycles JSON → CSV → TEXT (session-only, resets to JSON on
/// restart) and `m2-export` writes the selected format to `<preview data root>/export.<suffix>`
/// through the same core-backed writers the CLI uses (ADR-06, preview store only). The current
/// format and exact output path are shown on the main-window status bar (`m1-status-export`).
/// Rune has no save-file dialog, so the path stays fixed; filters and date bounds remain CLI only
/// and are documented rather than faked as buttons. This card cannot read the view-local format
/// cell (`view::chrome` is private and `view.rs` is outside this task's scope), so it states the
/// mechanism and points to the status bar instead of mirroring a value it cannot see.
pub(super) fn export_info_card(state: &State, palette: Palette) -> El {
    setting_card_with(
        "export-info",
        info_card_parts(
            &format!("{} (formats & filters)", state.t("storage.exportLabel")),
            "GUI (main window): m2-export-format cycles JSON → CSV → TEXT, then m2-export writes \
             the selected format to <preview data root>/export.<suffix> via the same core-backed \
             writers as --cli export (ADR-06, preview store only). The current format and the exact \
             output path are shown in the main-window status bar. Rune has no file picker, so the \
             path is fixed. Formats: JSON (default, plus a <stem>.stats.json sidecar), CSV, plain \
             text (TXT). Filters: favorites-only (--favorite), type/kind (--kind text|link|image|file) \
             and date range (--from/--to, UTC epoch ms or YYYY-MM-DD, half-open [from,to)) are CLI \
             only; there is no GUI date picker. CLI: --cli export [--format json|csv|text] \
             [--favorite] [--kind <kind>] [--from <ms|date>] [--to <ms|date>] <path>.",
            palette,
        )
        .key("export-info-body")
        .gap(4.0)
        .child(
            text("GUI format is session-only (resets to JSON on restart); read the live format and path from the main-window status bar.")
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

/// F61 stage A: read-only preview of a local metadata-only snapshot. If `rune-backup-v1.json`
/// exists under the preview data root and passes metadata validation, its `backup_kind` and
/// `item_count` are shown; otherwise the card says "No local metadata snapshot". There is no
/// restore button: the snapshot holds no image/file resource bytes, is not the released app's
/// `.clipbackup`, and the CLI `backup-inspect` only validates metadata — it cannot recover
/// resource bytes. The description text states those limits verbatim rather than implying a
/// usable backup.
pub(super) fn backup_info_card(_state: &State, palette: Palette) -> El {
    let line = backup_snapshot_preview_line(local_backup_snapshot_summary());
    setting_card_with(
        "backup-info",
        info_card_parts(
            "Backup (metadata-only preview, not restorable)",
            "A local rune-backup-v1.json snapshot is shown only when its metadata validates. \\
             It carries no image/file resource bytes, is not the released app's .clipbackup, \\
             and inspect only validates metadata — it cannot restore or recover resource bytes.",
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
