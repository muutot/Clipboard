//! Platform target mapping and compile-time self-reporting for the Rune preview build.
//!
//! The released app supports Windows, macOS (Apple Silicon) and Linux (X11 + Wayland); see
//! `rune_adaptor.md` ADR-02 and `docs/PITFALLS.md`. [`Capabilities`] records what the preview
//! build actually compiles on each target instead of pretending a local Windows build covers
//! them; [`RELEASE_TARGETS`] and [`current_release_target`] are consumed by the update client
//! and must never drift from the published manifest targets.
//!
//! A compile-time capability is not proof of runtime behavior: `docs/PITFALLS.md` records a branch
//! that stayed red despite many green local Windows runs. The 13-row release capability matrix
//! and Rune readiness table are verification-only data (no production call sites) and now live
//! in `crate::platform_matrix`, which is compiled under `#[cfg(test)]`. The matching CI job is
//! the only real gate for macOS/Linux halves.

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

/// The manifest target for the platform this binary was built for. Keeping the mapping here means
/// the update client never hand-writes a target string that can drift from `RELEASE_TARGETS`.
pub fn current_release_target() -> Option<&'static str> {
    // Only the three published (OS, arch) pairs are mapped. Other combinations (e.g. Windows
    // ARM64, Intel macOS, BSD) must not silently claim an x86_64/aarch64 asset.
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Some("windows-x86_64")
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some("macos-aarch64")
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Some("linux-x86_64")
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64"),
    )))]
    {
        None
    }
}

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

    #[test]
    fn current_target_is_one_of_the_published_targets() {
        if let Some(target) = current_release_target() {
            assert!(
                RELEASE_TARGETS.contains(&target),
                "unpublished target: {target}"
            );
        }
        // On an unsupported OS the function returns None rather than guessing a target.
    }

    #[test]
    fn current_target_matches_the_supported_os_arch_pair() {
        // Only three (OS, arch) pairs are published. Unsupported combinations (Windows ARM64,
        // Intel macOS, BSD, ...) cannot be triggered on this host and are compiled out by
        // #[cfg]; they are covered by the `None` fallback arm in current_release_target().
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        assert_eq!(current_release_target(), Some("windows-x86_64"));
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        assert_eq!(current_release_target(), Some("macos-aarch64"));
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        assert_eq!(current_release_target(), Some("linux-x86_64"));
        #[cfg(not(any(
            all(target_os = "windows", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "linux", target_arch = "x86_64"),
        )))]
        assert_eq!(current_release_target(), None);
    }
}
