// Split from `cards.rs`. Function bodies, keys, callbacks and comments are preserved
// byte-for-byte; only the module boundary, visibility and cross-module paths changed.

use rune::tok::type_;
use rune::{El, col, edit_access, row, text, text_input};

use super::super::info::{info_card_parts, setting_card_with};
use super::small_button;
use crate::State;
use crate::app::settings_state::{
    API_TOKEN_KEY, api_port_display, api_port_invalid_message, api_settings_status_line,
    parse_api_port,
};
use crate::palette::Palette;

/// F53 honest preview: the environment variable that actually selects the preview data root.
/// `Paths::for_current_executable()` reads it once at startup; no inventory value is consulted.
pub(crate) const DATA_DIR_ENV: &str = "CLIPBOARD_RUNE_DATA_DIR";

/// F53: read-only explanation for the two inert storage `path` fields. Pure string so the honest
/// limitations (env-controlled, restart required, dedicated empty dir, ADR-06 released-root ban)
/// can be asserted directly in a UT instead of depending on a rendered label.
pub(crate) fn data_directory_explanation() -> String {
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
pub(crate) fn data_directory_migration_note() -> &'static str {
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
pub(crate) fn data_directory_info_card(state: &State, palette: Palette) -> El {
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
pub(crate) fn replay_onboarding_card(state: &State, palette: Palette) -> El {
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
pub(crate) fn api_settings_card(state: &State, palette: Palette) -> El {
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
