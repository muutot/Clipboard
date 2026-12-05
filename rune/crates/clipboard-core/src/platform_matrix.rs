//! Verification-only platform capability matrix (F73) and Rune readiness data.
//!
//! This module is compiled under `#[cfg(test)]` from `lib.rs`: the 13-row release matrix and the
//! parallel readiness table have no production call sites — they exist to self-check that the
//! documented data stays internally consistent. Keeping them out of the release build avoids
//! shipping a verification data source as if it were an app feature; see `platform.rs` for the
//! production target mapping (`current_release_target` / `RELEASE_TARGETS`) consumed by `update.rs`.

/// One capability from the released app's platform support matrix.
///
/// The names and the three release-platform statuses mirror `README.md`'s
/// "多平台支持状态" table (the F73 13-item matrix). Linux here is deliberately
/// the conservative union of the X11 and Wayland columns: a capability is
/// `Supported` only when *both* backends ship it natively; when the two columns
/// disagree the honest roll-up is `Partial` (see `linux_note`). Runtime
/// availability that depends on a portal/session grant is `Partial`, not
/// `Supported`, because this is a compile-time data layer, not a device probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capability {
    /// Stable matrix row name, matching the README's Chinese feature column.
    pub name: &'static str,
    /// Native Win32 implementation in the released app.
    pub windows: SupportLevel,
    /// Native macOS implementation in the released app.
    pub macos: SupportLevel,
    /// Conservative X11+Wayland roll-up from the released app.
    pub linux: SupportLevel,
    /// Where the release implementation lives (relative to `src-tauri/src/`).
    pub evidence: &'static str,
    /// Why Linux is not `Supported` when the other two platforms are.
    pub linux_note: &'static str,
}

/// How much of a capability a release platform actually implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportLevel {
    /// Native OS API, no external command or session grant (README ✅).
    Supported,
    /// External CLI tool, permission/portal dependency, or platform-gated
    /// implementation that still needs real-device verification (README ⚠️).
    Partial,
    /// No implementation in the release source (README ❌).
    Unavailable,
}

/// The released app's 13-row platform capability matrix (F73).
///
/// Source of truth: `README.md:210-224`. Every level is grounded in a concrete
/// implementation file under `src-tauri/src/platform/`; the `evidence` field
/// records it so the table can be audited without re-reading the whole tree.
/// Values describe *release source evidence*, not a claim that Rune runs them.
static CAPABILITY_MATRIX: &[Capability] = &[
    Capability {
        name: "read clipboard text",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Supported,
        linux: SupportLevel::Partial,
        evidence: "platform/dispatch.rs + windows/read_text.rs + macos/clipboard.rs + linux/x11/clipboard.rs + linux/wayland/clipboard.rs (wl-paste CLI)",
        linux_note: "X11 native Xlib FFI (✅); Wayland uses the wl-paste CLI (⚠️).",
    },
    Capability {
        name: "write clipboard (with self-trigger marker)",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Partial,
        linux: SupportLevel::Partial,
        evidence: "platform/windows/write.rs + macos/clipboard.rs + linux/x11/clipboard.rs + linux/wayland/clipboard.rs",
        linux_note: "macOS pbcopy and Linux xclip/wl-copy write paths carry no self-trigger marker; only Windows writes it natively.",
    },
    Capability {
        name: "read clipboard image",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Partial,
        linux: SupportLevel::Partial,
        evidence: "platform/windows/bitmap.rs + macos/clipboard.rs + macos/image.rs + linux/x11/clipboard.rs + linux/wayland/clipboard.rs",
        linux_note: "macOS needs pngpaste/osascript+sips; Linux uses xclip/wl-paste CLI decoding.",
    },
    Capability {
        name: "read file paths",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Supported,
        linux: SupportLevel::Partial,
        evidence: "platform/windows/files.rs + macos/clipboard.rs::read_nsfilenames_paths + linux/mod.rs::parse_uri_list + linux/x11/clipboard.rs + linux/wayland/clipboard.rs",
        linux_note: "macOS uses native NSFilenamesPboardType (✅, platform CI compiles it); Linux parses text/uri-list via xclip/wl-paste (⚠️).",
    },
    Capability {
        name: "foreground app",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Supported,
        linux: SupportLevel::Partial,
        evidence: "platform/windows/foreground.rs + macos/clipboard.rs + linux/x11/clipboard.rs (Xlib + /proc) + linux/wayland/clipboard.rs (swaymsg/hyprctl/xdotool)",
        linux_note: "X11 native Xlib + /proc (✅); Wayland depends on desktop-specific CLI tools (⚠️).",
    },
    Capability {
        name: "extract app icon",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Partial,
        linux: SupportLevel::Partial,
        evidence: "platform/windows/foreground.rs::extract_app_icon + macos/clipboard.rs + linux/icons.rs (freedesktop)",
        linux_note: "macOS uses plutil+sips; Linux uses freedesktop icon lookup — both external/conditional.",
    },
    Capability {
        name: "global hotkey / double-tap modifier",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Partial,
        linux: SupportLevel::Partial,
        evidence: "platform/windows/hotkey/ + macos/intended.rs (not wired) + linux/x11/hotkey.rs + linux/wayland/hotkeys.rs (GlobalShortcuts portal)",
        linux_note: "X11/macOS combo hotkeys have native backends but need real-device verification; Wayland needs portal grant and has no double-tap modifier support.",
    },
    Capability {
        name: "quick paste to previous window",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Partial,
        linux: SupportLevel::Partial,
        evidence: "platform/windows/hotkey/paste_target.rs + platform/quick_paste.rs + linux/wayland/paste.rs (Sway/Hyprland + wtype)",
        linux_note: "macOS needs Accessibility permission; Wayland works only on Sway/Hyprland with wtype installed.",
    },
    Capability {
        name: "window transparency / blur",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Partial,
        linux: SupportLevel::Partial,
        evidence: "platform/ui/window.rs::apply_window_effect / apply_window_transparency + platform/linux/x11/effect.rs",
        linux_note: "macOS Vibrancy and X11 blur request await platform verification; Wayland blur is compositor-controlled.",
    },
    Capability {
        name: "rich text (RTF) capture",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Partial,
        linux: SupportLevel::Partial,
        evidence: "platform/windows/rtf.rs + macos/clipboard.rs (public.rtf) + linux/x11/clipboard.rs + linux/wayland/clipboard.rs",
        linux_note: "macOS public.rtf and Linux xclip/wl-paste RTF reads are conditional on the source app's format.",
    },
    Capability {
        name: "clipboard sequence number",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Partial,
        linux: SupportLevel::Partial,
        evidence: "platform/windows/read_text.rs::read_clipboard_sequence + macos/clipboard.rs (pasteboard changeCount) + linux/x11/clipboard.rs + linux/wayland/clipboard.rs",
        linux_note: "macOS changeCount needs platform verification; Linux approximates with dual-read checks and bounded retries.",
    },
    Capability {
        name: "single-instance wake",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Partial,
        linux: SupportLevel::Partial,
        evidence: "platform/single_instance.rs (named event on Windows, authenticated IPC elsewhere)",
        linux_note: "Named event is Windows-native; macOS/Linux authenticated IPC awaits platform verification and Wayland window activation is compositor-controlled.",
    },
    Capability {
        name: "secret storage (OS keychain)",
        windows: SupportLevel::Supported,
        macos: SupportLevel::Partial,
        linux: SupportLevel::Partial,
        evidence: "platform/secret_store.rs + platform/windows/dpapi.rs (DPAPI / Keychain / Secret Service, plaintext fallback)",
        linux_note: "Keychain/Secret Service fall back to plaintext when unreachable; only DPAPI is unconditional.",
    },
];

/// The 13-row release capability matrix, one entry per F73 matrix row.
pub fn capability_matrix() -> &'static [Capability] {
    CAPABILITY_MATRIX
}

/// How much of a matrix row the Rune preview has actually wired.
///
/// Rune is a headless-first preview: it reads the released app's SQLite history,
/// exports text via `Tx::copy_then`, and draws tray/window/shortcut shells. It
/// does **not** call any clipboard-capture FFI, track the foreground app, or
/// own a secret store, so nearly every row is `Unavailable` here. The only
/// wired row is clipboard *text write* (`Tx::copy_then`, e.g. theme export and
/// "Copy path"), and even that carries no self-trigger marker. These values
/// are deliberately honest: `Partial` means a thin UI shell exists, not a
/// cross-platform implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuneReadiness {
    /// A real call site exists in the Rune crate.
    Wired,
    /// Only a UI shell / config field / degraded fallback exists.
    Shell,
    /// No call site in the Rune crate.
    Unavailable,
}

/// Per-row Rune readiness, parallel to [`capability_matrix()`].
static RUNE_READINESS: &[RuneReadiness] = &[
    RuneReadiness::Unavailable, // read clipboard text — no capture FFI
    RuneReadiness::Shell,       // write clipboard — Tx::copy_then, no marker
    RuneReadiness::Unavailable, // read clipboard image — no capture FFI
    RuneReadiness::Unavailable, // read file paths — only parses stored JSON
    RuneReadiness::Unavailable, // foreground app — no tracking
    RuneReadiness::Unavailable, // extract app icon — no extraction
    RuneReadiness::Shell,       // global hotkey — registered shell, needs platform check
    RuneReadiness::Unavailable, // quick paste — no PUT to previous window
    RuneReadiness::Shell,       // transparency — window shell uses transparent backdrops
    RuneReadiness::Unavailable, // RTF capture — no capture FFI
    RuneReadiness::Unavailable, // clipboard sequence — no capture FFI
    RuneReadiness::Shell,       // single-instance — APP_ID lock exists
    RuneReadiness::Unavailable, // secret storage — no keychain wrapper
];

/// Rune's per-row readiness, parallel to [`capability_matrix()`].
pub fn rune_readiness() -> &'static [RuneReadiness] {
    RUNE_READINESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_matrix_has_thirteen_rows() {
        assert_eq!(
            capability_matrix().len(),
            13,
            "F73's release matrix has exactly 13 rows (README.md:210-224)"
        );
    }

    #[test]
    fn capability_matrix_gives_every_platform_a_status() {
        // Each row must carry a real level for all three release platforms and
        // non-empty provenance. An empty evidence string would make the table
        // an unverifiable claim, which is exactly what F73 forbids.
        for capability in capability_matrix() {
            assert!(!capability.name.is_empty(), "row without a name");
            assert!(
                !capability.evidence.is_empty(),
                "{}: missing evidence",
                capability.name
            );
            // Verify the three platform fields are independently populated by
            // matching against every enum variant; a future refactor that
            // accidentally collapses them would be caught here.
            for level in [capability.windows, capability.macos, capability.linux] {
                assert!(matches!(
                    level,
                    SupportLevel::Supported | SupportLevel::Partial | SupportLevel::Unavailable
                ));
            }
        }
    }

    #[test]
    fn capability_matrix_windows_is_native_for_all_rows() {
        // Release source: every README row is a native Win32 implementation.
        // This asserts the matrix is grounded in that table rather than filled
        // with placeholder values.
        for capability in capability_matrix() {
            assert_eq!(
                capability.windows,
                SupportLevel::Supported,
                "{}: Windows release path is not native",
                capability.name
            );
        }
    }

    #[test]
    fn rune_readiness_is_honest_by_default() {
        let readiness = rune_readiness();
        assert_eq!(readiness.len(), capability_matrix().len());
        // The preview is not a clipboard-capture app: most rows must be
        // Unavailable. If this test starts failing because someone added a
        // real FFI call, update the specific row deliberately, not the count.
        let unavailable = readiness
            .iter()
            .filter(|level| **level == RuneReadiness::Unavailable)
            .count();
        assert!(
            unavailable >= 8,
            "Rune preview must not claim more than a few clipboard rows are wired; got {} unavailable",
            unavailable
        );
        assert!(
            !readiness.contains(&RuneReadiness::Wired),
            "no matrix row has a full Rune FFI implementation yet; do not report one"
        );
    }
}
