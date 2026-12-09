// Split from `info.rs`. Function bodies, keys, callbacks and comments are preserved
// byte-for-byte; only the module boundary, visibility and cross-module paths changed.

use super::update_stats::info_card_parts;
use super::update_stats::setting_card_with;
use crate::State;
use crate::app::autostart::AutostartStatus as PlatformAutostartStatus;
use crate::palette::Palette;
use rune::tok::type_;
use rune::{El, row, text};

/// F77: pure status-line mapping from the platform layer's observable Run-key state. Kept as a
/// module-level helper so every branch — including the graceful-error text — can be unit-tested
/// without touching the registry. The text is intentionally English (no i18n key exists for a
/// live OS-registration state in this preview).
pub(in crate::secondary) fn autostart_status_label(status: &PlatformAutostartStatus) -> String {
    match status {
        PlatformAutostartStatus::Enabled => "Enabled".to_owned(),
        PlatformAutostartStatus::Disabled => "Disabled".to_owned(),
        PlatformAutostartStatus::Unsupported => {
            "Unsupported (autostart registration is Windows-only)".to_owned()
        }
        PlatformAutostartStatus::Error(detail) => format!("Error: {detail}"),
    }
}

/// F77: real autostart toggle card. Unlike the old read-only explanation, this queries the OS
/// through `app::autostart::autostart_status()` on every render and writes through
/// `set_autostart(bool)` on press. The registry state — not the persisted
/// `general.launch-at-startup` preference — is authoritative for the status line and button;
/// after a successful write the next frame re-queries and shows the new state. Feedback (including
/// a failed write) is reported through `State::last_action`, the shared settings status surface.
pub(in crate::secondary) fn autostart_info_card(_state: &State, palette: Palette) -> El {
    let status = crate::app::autostart::autostart_status();
    let label = autostart_status_label(&status);
    // A known Windows state can always be toggled, and an Error is also actionable: reg.exe may
    // have failed for a transient reason, so let the user retry enabling. Only `Unsupported` is
    // omitted — on a non-Windows host there is no Run key to write at all.
    let enabled = matches!(status, PlatformAutostartStatus::Enabled);
    let actionable = !matches!(status, PlatformAutostartStatus::Unsupported);

    let mut body = info_card_parts(
        "Autostart registration",
        "Windows login item via HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run. \\
         Toggling writes only the ClipboardRune value and re-queries on the next frame.",
        palette,
    )
    .key("autostart-info-body")
    .gap(6.0)
    .child(
        text(label)
            .key("autostart-status")
            .font(type_::LABEL)
            .color(if matches!(status, PlatformAutostartStatus::Error(_)) {
                palette.danger
            } else {
                palette.text_muted
            })
            .min_w(0.0)
            .wrap(),
    );

    if actionable {
        let button_label = if enabled { "Turn off" } else { "Turn on" };
        body = body.child(
            row()
                .key("autostart-toggle")
                .role("button")
                .label(button_label)
                .w_full()
                .min_w(0.0)
                .h(26.0)
                .px(10.0)
                .center()
                .radius(5.0)
                .fill(if enabled {
                    palette.accent
                } else {
                    palette.surface_bg
                })
                .hover_fill(if enabled {
                    palette.accent
                } else {
                    palette.hover_bg
                })
                .border(1.0, palette.border_color)
                .on_press(
                    move |state: &mut crate::State| match crate::app::autostart::set_autostart(
                        !enabled,
                    ) {
                        Ok(()) => {
                            state.last_action = Some(format!(
                                "autostart {}; next frame re-queries the registry",
                                if enabled { "disabled" } else { "enabled" }
                            ));
                        }
                        Err(error) => {
                            state.last_action = Some(format!("autostart change failed: {error}"));
                        }
                    },
                )
                .focusable(true)
                .child(
                    text(button_label)
                        .font(type_::LABEL)
                        .color(palette.text_primary),
                ),
        );
    }

    setting_card_with("autostart-info", body, palette)
}
