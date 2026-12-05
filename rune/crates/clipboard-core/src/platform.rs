//! M7 platform capability matrix.
//!
//! The released app supports Windows, macOS (Apple Silicon) and Linux (X11 + Wayland); see
//! `rune_adaptor.md` ADR-02 and `docs/PITFALLS.md`. This module records what the preview build
//! actually compiles on each target instead of pretending a local Windows build covers them.
//!
//! A compile-time capability is not proof of runtime behavior: `docs/PITFALLS.md` records a branch
//! that stayed red despite many green local Windows runs. The matrix here feeds the verification
//! checklist; the matching CI job is the only real gate for macOS/Linux halves.

/// Platform capabilities relevant to the Rune preview shells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub name: &'static str,
    pub system_tray: bool,
    pub global_shortcut: bool,
    pub transparent_window: bool,
    pub always_on_top: bool,
}

impl Capabilities {
    pub const fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self {
                name: "windows",
                system_tray: true,
                global_shortcut: true,
                transparent_window: true,
                always_on_top: true,
            }
        }
        #[cfg(target_os = "macos")]
        {
            Self {
                name: "macos",
                system_tray: true,
                global_shortcut: true,
                transparent_window: true,
                always_on_top: true,
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            Self {
                name: "linux",
                // Rune's SNI tray requires the `dbus` feature; a Wayland session needs the
                // GlobalShortcuts portal. Capability is declared, runtime availability is not.
                system_tray: true,
                global_shortcut: true,
                transparent_window: true,
                always_on_top: true,
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
        {
            Self {
                name: "other",
                system_tray: false,
                global_shortcut: false,
                transparent_window: false,
                always_on_top: false,
            }
        }
    }

    /// A human-readable summary for the About/settings panel or logs.
    pub fn describe(self) -> String {
        format!(
            "{}: tray={}, shortcut={}, transparent={}, on-top={}",
            self.name,
            self.system_tray,
            self.global_shortcut,
            self.transparent_window,
            self.always_on_top
        )
    }
}

/// The three release targets the preview must eventually cover (ADR-11).
pub const RELEASE_TARGETS: [&str; 3] = ["windows-x86_64", "macos-aarch64", "linux-x86_64"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_platform_declares_all_core_capabilities() {
        let capabilities = Capabilities::current();
        assert!(capabilities.system_tray);
        assert!(capabilities.global_shortcut);
        assert!(capabilities.describe().contains(capabilities.name));
    }

    #[test]
    fn release_targets_match_the_existing_matrix() {
        assert_eq!(
            RELEASE_TARGETS,
            ["windows-x86_64", "macos-aarch64", "linux-x86_64"]
        );
    }
}
