//! Windows login-item registration for the Rune preview (F77).
//!
//! The released app's `general.launch-at-startup` field is a *preference* only: it lives in the
//! settings inventory (`rune/assets/settings-inventory.json:402-412`) and never touches the OS.
//! This module is the narrow platform layer that actually reflects that preference into a
//! per-user Windows Login item: the `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value
//! `ClipboardRune`. `HKCU` is user-scoped, needs no elevation, and is fully reversible (we only
//! ever write/delete our own value name).
//!
//! Implementation deliberately uses the OS-bundled `reg.exe` through `std::process::Command`
//! instead of adding a `winreg` dependency. Non-Windows builds are `Unsupported` via pure `cfg`
//! gates — no FFI, no native imports.
//!
//! Safety boundary: the unit tests below exercise only the *pure* helpers (argv construction,
//! path quoting, output parsing). They never call `autostart_status` / `set_autostart`, so no test
//! can mutate the real login-item registry key.
//!
//! The public API is consumed by the settings UI (`secondary/info.rs` + `secondary.rs::EXTRA_CARDS`),
//! The settings-card UI in `secondary/info.rs` calls `autostart_status` and `set_autostart`, so
//! the public API is live; no dead-code allowance is needed.

/// Per-user Run key. `HKCU` (not `HKLM`) keeps this admin-free and reversible.
pub const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// Our own value name. Delete is always `/v ClipboardRune`, never a wildcard key removal.
pub const VALUE_NAME: &str = "ClipboardRune";

/// Observable state of our own Run-key value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutostartStatus {
    /// `ClipboardRune` exists under the Run key.
    Enabled,
    /// The Run key and/or our value does not exist.
    Disabled,
    /// Not Windows: there is no Run key to query. Retained for cross-platform API completeness;
    /// never constructed on Windows, where the OS path always returns one of the other variants.
    #[allow(dead_code)]
    Unsupported,
    /// `reg.exe` could not be launched, or failed for a reason other than "value missing"
    /// (e.g. an enterprise policy blocking registry writes). Carries the diagnostic text.
    Error(String),
}

// --- Pure helpers ---------------------------------------------------------
// Compiled on Windows for the real implementation and under `test` everywhere so the UTs stay
// runnable on a non-Windows host without producing dead_code warnings in the release build.

#[cfg(any(target_os = "windows", test))]
fn query_args() -> Vec<String> {
    vec![
        "query".to_owned(),
        RUN_KEY.to_owned(),
        "/v".to_owned(),
        VALUE_NAME.to_owned(),
    ]
}

#[cfg(any(target_os = "windows", test))]
fn add_args(value_data: &str) -> Vec<String> {
    vec![
        "add".to_owned(),
        RUN_KEY.to_owned(),
        "/v".to_owned(),
        VALUE_NAME.to_owned(),
        "/t".to_owned(),
        "REG_SZ".to_owned(),
        "/d".to_owned(),
        value_data.to_owned(),
        "/f".to_owned(),
    ]
}

#[cfg(any(target_os = "windows", test))]
fn delete_args() -> Vec<String> {
    vec![
        "delete".to_owned(),
        RUN_KEY.to_owned(),
        "/v".to_owned(),
        VALUE_NAME.to_owned(),
        "/f".to_owned(),
    ]
}

/// Store the exe path as a quoted `REG_SZ`. The quotes are *data*, not shell escaping: they make
/// a path containing spaces survive the launcher. `Command` handles argv escaping separately.
/// Valid Windows paths cannot contain `"`; the replacement is defensive only.
#[cfg(any(target_os = "windows", test))]
fn quoted_run_value(path: &std::path::Path) -> String {
    format!("\"{}\"", path.to_string_lossy().replace('"', "\\\""))
}

/// Parse `reg.exe query ... /v ClipboardRune` into a status using the process **exit code** as
/// the authoritative signal, so the verdict never depends on the OS display language, locale or
/// code page (notably zh-CN / GBK 936, where `from_utf8_lossy` turns the error text into mojibake).
///
/// `reg query /v` semantics:
/// - exit `0` and stdout lists our value name → `Enabled`;
/// - exit `0` without the value line → `Disabled` (defensive);
/// - exit `1` → key/value not found → `Disabled`, regardless of the localised error text;
/// - any other exit code → `Error`, carrying reg.exe's own diagnostic text.
///
/// `VALUE_NAME` is ASCII, so it survives `String::from_utf8_lossy` unchanged in every code page;
/// stderr/stdout are used only for the `Error` display string, never for the decision.
#[cfg(any(target_os = "windows", test))]
fn parse_query_output(exit_code: i32, stdout: &str, stderr: &str) -> AutostartStatus {
    match exit_code {
        0 => {
            let registered = stdout.lines().any(|line| {
                let trimmed = line.trim_start();
                trimmed == VALUE_NAME
                    || trimmed.starts_with(&format!("{VALUE_NAME} "))
                    || trimmed.starts_with(&format!("{VALUE_NAME}\t"))
            });
            if registered {
                AutostartStatus::Enabled
            } else {
                AutostartStatus::Disabled
            }
        }
        1 => AutostartStatus::Disabled,
        _ => {
            let detail = [stderr.trim(), stdout.trim()]
                .into_iter()
                .find(|text| !text.is_empty())
                .unwrap_or("reg.exe query failed")
                .to_owned();
            AutostartStatus::Error(detail)
        }
    }
}

// --- Platform implementation ---------------------------------------------

#[cfg(target_os = "windows")]
pub fn autostart_status() -> AutostartStatus {
    match std::process::Command::new("reg.exe")
        .args(query_args())
        .output()
    {
        Ok(output) => {
            // `from_utf8_lossy` may mangle GBK/localised text, but it is used only for the Error
            // display string; the verdict itself is derived from the raw process exit code.
            let code = output.status.code().unwrap_or(-1);
            parse_query_output(
                code,
                &String::from_utf8_lossy(&output.stdout),
                &String::from_utf8_lossy(&output.stderr),
            )
        }
        Err(error) => AutostartStatus::Error(format!("failed to launch reg.exe: {error}")),
    }
}

#[cfg(target_os = "windows")]
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let args = if enabled {
        let exe =
            std::env::current_exe().map_err(|error| format!("resolve current exe: {error}"))?;
        add_args(&quoted_run_value(&exe))
    } else {
        delete_args()
    };

    let output = std::process::Command::new("reg.exe")
        .args(&args)
        .output()
        .map_err(|error| format!("failed to launch reg.exe: {error}"))?;
    if output.status.success() {
        return Ok(());
    }

    // Enterprise policy / permission failures land here: surface reg.exe's own text instead of
    // pretending the write succeeded. This is the graceful-error path the UI must display.
    let detail = [
        String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        String::from_utf8_lossy(&output.stdout).trim().to_owned(),
    ]
    .into_iter()
    .find(|text| !text.is_empty())
    .unwrap_or_else(|| format!("reg.exe exited with {}", output.status));
    Err(detail)
}

#[cfg(not(target_os = "windows"))]
pub fn autostart_status() -> AutostartStatus {
    AutostartStatus::Unsupported
}

#[cfg(not(target_os = "windows"))]
pub fn set_autostart(_enabled: bool) -> Result<(), String> {
    Err("autostart registration is only supported on Windows".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn query_args_are_scoped_to_our_value() {
        assert_eq!(
            query_args(),
            vec!["query", RUN_KEY, "/v", VALUE_NAME],
            "query must name the HKCU Run key and our value only"
        );
    }

    #[test]
    fn add_args_embed_quoted_exe_as_reg_sz() {
        let args = add_args("\"C:\\Program Files\\Clipboard\\clipboard-rune.exe\"");
        assert_eq!(
            args,
            vec![
                "add",
                RUN_KEY,
                "/v",
                VALUE_NAME,
                "/t",
                "REG_SZ",
                "/d",
                "\"C:\\Program Files\\Clipboard\\clipboard-rune.exe\"",
                "/f",
            ],
            "the quoted path is stored as REG_SZ data; /f forces a rewrite of our own value"
        );
    }

    #[test]
    fn delete_args_never_remove_the_whole_key() {
        assert_eq!(
            delete_args(),
            vec!["delete", RUN_KEY, "/v", VALUE_NAME, "/f"],
            "delete targets one value name, never the Run key itself"
        );
    }

    #[test]
    fn quoted_run_value_wraps_spaced_path_and_escapes_quotes() {
        assert_eq!(
            quoted_run_value(Path::new(r"C:\Program Files\Clipboard\clipboard-rune.exe")),
            "\"C:\\Program Files\\Clipboard\\clipboard-rune.exe\""
        );
        assert_eq!(
            quoted_run_value(Path::new(r"C:\tools\clipboard.exe")),
            "\"C:\\tools\\clipboard.exe\"",
            "paths without spaces are quoted too, so the value stays uniform"
        );
        assert_eq!(
            quoted_run_value(Path::new("C:\\odd\\name\".exe")),
            "\"C:\\odd\\name\\\".exe\"",
            "an embedded quote is escaped defensively"
        );
    }

    #[test]
    fn parse_query_output_reads_registered_value() {
        let stdout = concat!(
            "\r\n",
            "HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n",
            "    ClipboardRune    REG_SZ    \"C:\\Program Files\\Clipboard\\clipboard-rune.exe\"\r\n",
            "\r\n"
        );
        assert_eq!(parse_query_output(0, stdout, ""), AutostartStatus::Enabled);
    }

    #[test]
    fn parse_query_output_reads_missing_value() {
        // reg query /v exits 1 with this English message when the value is absent.
        let stderr =
            "ERROR: The system was unable to find the specified registry key or value.\r\n";
        assert_eq!(
            parse_query_output(1, "", stderr),
            AutostartStatus::Disabled,
            "exit 1 means 'value not found' and must not look like an error"
        );
        // A success exit with no matching value line is also Disabled (defensive).
        assert_eq!(
            parse_query_output(0, "HKEY_CURRENT_USER\\...\\Run\r\n", ""),
            AutostartStatus::Disabled
        );
    }

    #[test]
    fn parse_query_output_keeps_policy_failure_as_error() {
        let stderr =
            "ERROR: Access is denied. An enterprise policy may block registry changes.\r\n";
        assert_eq!(
            parse_query_output(5, "", stderr),
            AutostartStatus::Error(stderr.trim().to_owned()),
            "an unrecognised failure is surfaced, never reported as Enabled/Disabled"
        );
    }

    #[test]
    fn parse_query_output_exit_one_ignores_gbk_mojibake() {
        // Real GBK bytes of "错误: 系统找不到指定的注册表项或值。\r\n" (zh-CN reg.exe, code page 936).
        // `String::from_utf8_lossy` turns these into mojibake; the old locale-text matcher failed
        // to recognise it and fell into Error. Exit-code 1 must yield Disabled regardless of the
        // decoded text.
        let gbk = [
            0xb4, 0xed, 0xce, 0xf3, 0x3a, 0x20, 0xcf, 0xb5, 0xcd, 0xb3, 0xd5, 0xd2, 0xb2, 0xbb,
            0xb5, 0xbd, 0xd6, 0xb8, 0xb6, 0xa8, 0xb5, 0xc4, 0xd7, 0xa2, 0xb2, 0xe1, 0xb1, 0xed,
            0xcf, 0xee, 0xbb, 0xf2, 0xd6, 0xb5, 0xa1, 0xa3, 0x0d, 0x0a,
        ];
        let mojibake = String::from_utf8_lossy(&gbk);
        assert!(
            !mojibake.contains("找不到"),
            "sanity: GBK bytes are mojibake in UTF-8"
        );
        assert_eq!(
            parse_query_output(1, "", &mojibake),
            AutostartStatus::Disabled,
            "exit 1 = value absent even when the localised stderr is undecodable"
        );
    }

    #[test]
    fn parse_query_output_accepts_utf8_chinese_text_zero_regression() {
        // The previous UTF-8 Chinese sample must still pass — proves no regression for the
        // already-handled case and that the exit-code path is authoritative either way.
        let stderr = "错误: 系统找不到指定的注册表项或值。\r\n";
        assert_eq!(
            parse_query_output(1, "", stderr),
            AutostartStatus::Disabled,
            "UTF-8 zh-CN text still maps to Disabled on exit 1"
        );
    }
}
