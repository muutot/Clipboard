// Split from `info.rs`. Function bodies, keys, callbacks and comments are preserved
// byte-for-byte; only the module boundary, visibility and cross-module paths changed.

use super::super::cards::small_button;
use super::update_stats::info_card_parts;
use super::update_stats::setting_card_with;
use crate::State;
use crate::palette::Palette;
use rune::tok::type_;
use rune::{El, col, edit_access, row, text, text_input};

/// F44 ignored-application settings card. The release exposes a manageable ignore list under
/// Settings → Capture → Ignored Applications; this card now owns the same edit model: the seeded
/// password-manager defaults are still shown read-only, while a State-owned `text_input` plus Add /
/// Remove buttons manage user-supplied patterns. Each addition is written straight into
/// `state.ignored_apps` — the exact list `write.rs:725` reads — and persisted to the preview
/// settings store, so it gates capture on the very next attempt. The two demo buttons still run
/// `State::run_capture_with_source` so the gate can be observed without editing the list. This is
/// a *rule-model preview only*: there is no OS capture thread in Rune, so nothing is intercepted
/// at the platform layer.
pub(in crate::secondary) fn ignored_apps_card(state: &State, palette: Palette) -> El {
    let apps = state.ignored_apps();
    let description = format!("{}: {}", state.t("capture.ignoredApps"), apps.join(", "));
    // Released label "Ignored Applications" (capture.title) with the preview-only qualifier kept
    // as an English suffix; the El key and card layout are unchanged.
    let title = format!("{} (preview gate)", state.t("capture.title"));
    // Default management rows keep the seeded list visible; every row is shrinkable and the
    // action row wraps so the card never exceeds the 520 px / 720 px detail pane.
    let rows = if apps.is_empty() {
        col()
            .key("ignored-apps-list-empty")
            .w_full()
            .min_w(0.0)
            .child(
                text("No ignored applications — every source is captured.")
                    .font(type_::LABEL)
                    .color(palette.text_faint)
                    .min_w(0.0)
                    .wrap(),
            )
    } else {
        col()
            .key("ignored-apps-list")
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .children(apps.iter().enumerate().map(|(index, app)| {
                row()
                    .key(format!("ignored-apps-item-{index}"))
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        text(app.clone())
                            .key(format!("ignored-apps-item-{index}-label"))
                            .font(type_::LABEL)
                            .color(palette.text_primary)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(small_button(
                        format!("ignored-apps-remove-{index}"),
                        state.t("general.sortRemoveRule"),
                        palette,
                        move |state: &mut crate::State| {
                            if state.remove_ignored_app(index) {
                                state.last_action = Some("ignored app removed".into());
                            }
                        },
                        false,
                    ))
            }))
    };
    setting_card_with(
        "ignored-apps-preview",
        info_card_parts(&title, &description, palette)
            .key("ignored-apps-body")
            .gap(6.0)
            .child(
                text(
                    "Preview gate only; OS-level app-name interception requires the platform layer.",
                )
                .font(type_::LABEL)
                .color(palette.text_faint)
                .min_w(0.0)
                .wrap(),
            )
            .child(rows)
            .child(
                col()
                    .key("ignored-apps-edit-form")
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .child(
                        text("Add an app name or path to ignore its capture.")
                            .font(type_::LABEL)
                            .color(palette.text_muted)
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(
                        text_input(&state.ignored_app_input, type_::BODY)
                            .key("ignored-apps-input")
                            .role("textbox")
                            .label("Ignored app name or path")
                            .placeholder("App name or path", palette.text_faint)
                            .single_line()
                            .w_full()
                            .min_w(0.0)
                            .h(28.0)
                            .px(6.0)
                            .fill(palette.input_bg)
                            .color(palette.text_primary)
                            .on_edit(edit_access(|state: &mut crate::State| {
                                &mut state.ignored_app_input
                            })),
                    )
                    .child(
                        row()
                            .key("ignored-apps-edit-actions")
                            .w_full()
                            .min_w(0.0)
                            .gap(8.0)
                            .flex_wrap()
                            .child(small_button(
                                "ignored-apps-add",
                                "Add",
                                palette,
                                |state: &mut crate::State| {
                                    let raw = state.ignored_app_input.text.clone();
                                    if state.add_ignored_app(&raw) {
                                        state.ignored_app_input.clear();
                                        state.last_action =
                                            Some(format!("ignored app added: {}", raw.trim()));
                                    } else {
                                        state.last_action =
                                            Some("ignored app name is blank or already listed".into());
                                    }
                                },
                                true,
                            ))
                            .child(small_button(
                                "ignored-apps-remove",
                                "Remove",
                                palette,
                                |state: &mut crate::State| {
                                    let raw = state.ignored_app_input.text.clone();
                                    if state.remove_ignored_app_by_name(&raw) {
                                        state.ignored_app_input.clear();
                                        state.last_action =
                                            Some(format!("ignored app removed: {}", raw.trim()));
                                    } else {
                                        state.last_action =
                                            Some("ignored app not found in the list".into());
                                    }
                                },
                                false,
                            )),
                    ),
            )
            .child(
                row()
                    .key("ignored-apps-demo-buttons")
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .flex_wrap()
                    .child(small_button(
                        "ignored-apps-demo-1password",
                        "1Password",
                        palette,
                        |state: &mut crate::State| {
                            let _ = state.run_capture_with_source("1Password");
                        },
                        false,
                    ))
                    .child(small_button(
                        "ignored-apps-demo-notepad",
                        "Notepad",
                        palette,
                        |state: &mut crate::State| {
                            let _ = state.run_capture_with_source("Notepad");
                        },
                        false,
                    )),
            )
            .child(
                text(state.last_action.as_deref().unwrap_or(""))
                    .key("ignored-apps-demo-status")
                    .font(type_::LABEL)
                    .color(palette.text_muted)
                    .min_w(0.0)
                    .wrap(),
            ),
        palette,
    )
}
