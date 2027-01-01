//! Clipboard clearing for Windows: unconditional clear and the
//! revision-guarded conditional clear shared by history clearing and the
//! optional auto-clear timer.

use super::*;

/// Empties the clipboard unconditionally. `EmptyClipboard` releases the
/// handles owned by the previous content, so only the current clipboard
/// payload is discarded; no history record is touched here.
#[cfg(target_os = "windows")]
pub(super) fn clear_clipboard() -> Result<(), String> {
    if !open_clipboard_with_retry() {
        return Err("failed to open the clipboard for clearing".to_owned());
    }
    let _guard = ClipboardGuard;
    if unsafe { EmptyClipboard() } == 0 {
        return Err("failed to clear the clipboard".to_owned());
    }
    Ok(())
}

/// Clears the clipboard only while its system revision still equals
/// `expected`. The revision is checked after `OpenClipboard` succeeded: the
/// open clipboard blocks every other process from replacing the content until
/// `CloseClipboard`, so a copy landing after the check cannot be erased by
/// this call. A copy landing before the check changed the revision, keeps the
/// newer content, and returns `false`.
#[cfg(target_os = "windows")]
pub(super) fn clear_clipboard_if_sequence(expected: u32) -> Result<bool, String> {
    if !open_clipboard_with_retry() {
        return Ok(false);
    }
    let _guard = ClipboardGuard;
    clear_if_sequence_using(read_clipboard_sequence, expected, || {
        if unsafe { EmptyClipboard() } == 0 {
            return Err("failed to clear the clipboard".to_owned());
        }
        Ok(())
    })
}

/// The guarded check separated from the Win32 clipboard lock so the decision
/// logic can be covered without touching the user's clipboard.
#[cfg(target_os = "windows")]
fn clear_if_sequence_using(
    current_sequence: impl FnOnce() -> Option<u32>,
    expected: u32,
    clear: impl FnOnce() -> Result<(), String>,
) -> Result<bool, String> {
    if current_sequence() != Some(expected) {
        return Ok(false);
    }
    clear()?;
    Ok(true)
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn guarded_clear_only_runs_for_the_expected_revision() {
        let mut cleared = 0;
        let result = clear_if_sequence_using(
            || Some(7),
            7,
            || {
                cleared += 1;
                Ok(())
            },
        );
        assert_eq!(result, Ok(true));
        assert_eq!(cleared, 1);

        let result = clear_if_sequence_using(
            || Some(8),
            7,
            || {
                cleared += 1;
                Ok(())
            },
        );
        assert_eq!(result, Ok(false));
        assert_eq!(cleared, 1, "a newer clipboard revision must not be cleared");

        let result = clear_if_sequence_using(
            || None,
            0,
            || {
                cleared += 1;
                Ok(())
            },
        );
        assert_eq!(result, Ok(false));
        assert_eq!(
            cleared, 1,
            "a platform without a revision counter must not clear"
        );
    }

    #[test]
    fn guarded_clear_propagates_native_clear_failure() {
        let result = clear_if_sequence_using(|| Some(4), 4, || Err("empty failed".to_owned()));
        assert_eq!(result, Err("empty failed".to_owned()));
    }
}
