//! Writable-store mutations: capture, delete/restore, favorites and batch actions.
//!
//! Every write goes through `ensure_writable` (ADR-06): the released database
//! is opened read-only and is never written.

use clipboard_core::auto_tag::{MatchKind, TagRule, apply_rules};
use clipboard_core::capture_gate::{self, CapturePolicy, CaptureVerdict, SensitiveMatchMode};
use clipboard_core::history::HistoryReader;
use clipboard_core::history_write::WriteStore;
use clipboard_core::ignored_apps::is_ignored;

use crate::State;
use crate::app::setup::now_ms;

/// F25 fallback rule set. Used only when the user has saved no auto-tag rules: the ordered user
/// rules from `State::load_auto_tag_rules` take priority for both new captures and the Retag
/// action. Keeping this set as the empty-list fallback preserves the original preview demo
/// behaviour and its unit tests; source-app / kind conditions are still not modelled here.
///
/// The first rule is a `Regex` demo (`TODO|FIXME`) that reproduces the release's
/// `regex_lite::Regex::new` matching case-sensitively; an invalid pattern is skipped fail-closed
/// by the core engine. The second stays `Contains` as a literal example, proving regex and literal
/// rules coexist in one ordered set. `Contains`/`Prefix` keep their original case-insensitive
/// literal semantics — zero regression for existing callers. A `Prefix` demo would never fire on
/// the preview's generated `"Rune preview capture ..."` text.
fn demo_auto_tag_rules() -> Vec<TagRule> {
    vec![
        TagRule::new("TODO|FIXME", "task", MatchKind::Regex),
        TagRule::new("https://", "link", MatchKind::Contains),
    ]
}

/// The rules actually applied to preview text: the user's persisted rules when present, the
/// demo set only when none were saved. Shared by `run_capture_with_source` and
/// `State::retag_existing_history` so the two paths cannot drift.
pub(crate) fn effective_auto_tag_rules(state: &State) -> Vec<TagRule> {
    let rules = state.load_auto_tag_rules();
    if rules.is_empty() {
        demo_auto_tag_rules()
    } else {
        rules
    }
}

/// Applies `rules` to `text` and attaches each tag to `id`. `add_tag` is `INSERT OR IGNORE`,
/// so a repeated capture of the same id never duplicates an association. Kept as a shared helper
/// so the production path and the F25 unit tests exercise the exact same code.
fn auto_tag_capture(
    store: &WriteStore,
    id: &str,
    text: &str,
    rules: &[TagRule],
) -> Result<Vec<String>, String> {
    let tags = apply_rules(text, rules);
    for tag in &tags {
        store.add_tag(id, tag).map_err(|error| error.to_string())?;
    }
    Ok(tags)
}

/// Deterministic demo sample text keyed by `source`, so each capture button demonstrates one
/// rule and no process-global counter is needed. "Notepad" yields a `TODO` note (`task` tag),
/// "Browser" yields a URL (`link` tag), and any other source is neutral. Adding a `State` field
/// would touch `main.rs`, which is out of scope for this preview wiring.
fn demo_capture_text(source: &str) -> String {
    let suffix = match source {
        "Notepad" => "TODO: review the preview rules",
        "Browser" => "https://example.com/rune-preview",
        _ => "plain preview text, nothing to flag",
    };
    format!("Rune preview capture {suffix} {}", now_ms())
}

/// Mirrors the released inventory keys (`settings-inventory.json:801,878,902`). The preview has no
/// policy-configuration UI yet, but the shared settings store accepts these keys, so values typed
/// into the Tauri build's settings file (or any future Rune panel) are honored on the next capture.
const MAX_TEXT_BYTES_KEY: &str = "general.max-text-capture-size";
const PAUSE_KEY: &str = "recording.pause";
const SENSITIVE_PATTERNS_KEY: &str = "capture.sensitive-patterns";

/// Reads one optional rich clipboard format via Rune's public direct API. A missing format, a
/// worker timeout, or invalid UTF-8 all degrade to `None` without affecting the plain-text capture.
fn read_rich_payload(mime: &str) -> Option<String> {
    decode_rich_payload(rune::clipboard::clipboard_read_format(mime))
}

/// Pure tail of [`read_rich_payload`], kept separate so the graceful-degradation rules can be
/// unit-tested without touching the real OS clipboard.
fn decode_rich_payload(bytes: Option<Vec<u8>>) -> Option<String> {
    let bytes = bytes?;
    let text = String::from_utf8(bytes).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

/// Per-format ceiling of Rune's clipboard read service (`offer.rs:14`, 32 MiB). Mirrored here so
/// an oversized image is rejected *before* anything is written, with the same number the core
/// store enforces defensively.
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const PNG_MIME: &str = "image/png";

/// Pure verdict for one injected `image/png` read. Kept separate from the OS call so the empty /
/// oversized degradation rules can be unit-tested headlessly. A malformed PNG is deliberately
/// *not* validated here: the read API already returns PNG bytes, and the image decoder reports a
/// bad payload as a preview error rather than rejecting an otherwise valid capture.
enum ImagePayload {
    Ready(Vec<u8>),
    Absent(&'static str),
}

fn classify_image_payload(bytes: Option<Vec<u8>>) -> ImagePayload {
    match bytes {
        None => ImagePayload::Absent("clipboard image capture: no PNG on clipboard"),
        Some(bytes) if bytes.is_empty() => {
            ImagePayload::Absent("clipboard image capture: empty PNG payload")
        }
        Some(bytes) if bytes.len() > MAX_IMAGE_BYTES => {
            ImagePayload::Absent("clipboard image capture: PNG payload exceeds 32 MiB limit")
        }
        Some(bytes) => ImagePayload::Ready(bytes),
    }
}

impl State {
    /// Switches between the released read-only view (M1) and the preview's own writable store
    /// (M2). ADR-06 forbids writing the released database, so writes are only possible here.
    pub(crate) fn toggle_preview(&mut self) -> Result<(), String> {
        if self.store.is_none() {
            return Err("preview store unavailable".into());
        }
        self.use_preview = !self.use_preview;
        self.clear_selection_cascade();
        self.last_action = Some(if self.use_preview {
            "preview database (writable)".into()
        } else {
            "released database (read-only)".into()
        });
        self.refresh();
        Ok(())
    }

    pub(crate) fn ensure_writable(&self) -> Result<&WriteStore, String> {
        if !self.use_preview {
            return Err("switch to the preview database before writing".into());
        }
        self.store
            .as_ref()
            .ok_or_else(|| "preview store unavailable".into())
    }

    /// Builds a pure [`CapturePolicy`] snapshot from the preview settings store. Missing keys fall
    /// back to the release defaults: unpaused, 500_000 UTF-8 bytes, no sensitive patterns. A
    /// malformed value is ignored rather than guessed; one pattern per line, blank lines dropped.
    /// The release's `max-text-capture-size` number is in bytes (inventory default 500000), so no
    /// unit conversion is applied here. Sensitive entries are compiled as case-sensitive
    /// `regex_lite` regexes (`SensitiveMatchMode::Regex`), matching the released build's
    /// `regex_lite::Regex::new`; an invalid pattern is skipped fail-closed by the core engine.
    fn capture_policy(&self) -> CapturePolicy {
        let values = &self.settings.values;
        // F45: the released build compiles sensitive patterns with `regex_lite::Regex::new`
        // (`state.rs:25,33,61`). Default settings-supplied patterns to regex mode so the preview
        // decodes the same values the same way; invalid patterns stay fail-closed in `evaluate`.
        let mut policy = CapturePolicy {
            sensitive_mode: SensitiveMatchMode::Regex,
            ..CapturePolicy::default()
        };
        if let Some(paused) = values
            .values
            .get(PAUSE_KEY)
            .and_then(serde_json::Value::as_bool)
        {
            policy.paused = paused;
        }
        if let Some(max) = values
            .values
            .get(MAX_TEXT_BYTES_KEY)
            .and_then(serde_json::Value::as_u64)
            .and_then(|bytes| usize::try_from(bytes).ok())
        {
            policy.max_text_bytes = max;
        }
        if let Some(patterns) = values
            .values
            .get(SENSITIVE_PATTERNS_KEY)
            .and_then(serde_json::Value::as_str)
        {
            policy.sensitive_patterns = patterns
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
        }
        policy
    }

    /// Applies one capture verdict before any store write: every rejection is a non-error status
    /// in `last_action` (matching F44's ignored-source path) and returns `Ok(())` so the demo
    /// callers do not present a rejected snapshot as a system error. `Allow` returns `None`, which
    /// lets `run_capture_with_source` continue through its original write path.
    fn reject_capture_verdict(&mut self, verdict: CaptureVerdict) -> Option<Result<(), String>> {
        let message = match verdict {
            CaptureVerdict::Allow => return None,
            CaptureVerdict::Paused => "capture rejected: recording paused".to_owned(),
            CaptureVerdict::TooLarge { bytes } => {
                format!("capture rejected: text too large ({bytes} bytes)")
            }
            CaptureVerdict::Sensitive { pattern } => {
                format!("capture rejected: sensitive pattern matched ({pattern})")
            }
        };
        self.last_action = Some(message);
        Some(Ok(()))
    }

    pub(crate) fn capture_test(&mut self) -> Result<(), String> {
        let store = self.ensure_writable()?;
        let text = format!("Rune preview capture {}", now_ms());
        let outcome = store
            .capture(&text, "rune-preview", false)
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!(
            "{} {}",
            if outcome.inserted {
                "captured"
            } else {
                "reused"
            },
            outcome.id
        ));
        self.refresh();
        self.auto_retention_after_capture();
        Ok(())
    }

    /// F44 preview gate: reuse the `capture_test` write path with a caller-supplied source name,
    /// but first check it against the ignored-application patterns, then evaluate the generated
    /// snapshot through `clipboard_core::capture_gate::evaluate` (pause / size / sensitive). This
    /// is an honest *rule-model* demo only — the preview has no OS capture thread, so nothing is
    /// intercepted at the system level; a real password-manager window can still fill the OS
    /// clipboard here, and Paused does not stop any real clipboard listener.
    ///
    /// Every rejection short-circuits with a specific `last_action` status and performs **no**
    /// database write. An allowed source goes through exactly the same `store.capture` + `refresh`
    /// as `capture_test`. `capture_test` itself is kept untouched (fixed "rune-preview" source) so
    /// existing tests and the toolbar demo keep their original behaviour. The policy comes from
    /// the shared settings store; the released DB stays read-only (ADR-06) even on an Allow verdict.
    pub(crate) fn run_capture_with_source(&mut self, source: &str) -> Result<(), String> {
        let text = demo_capture_text(source);
        self.capture_text_with_source(source, &text)
    }

    /// The gated write path shared by the demo (`run_capture_with_source`) and the real Windows
    /// clipboard capture (`capture_from_clipboard`). Takes the payload text explicitly so a real
    /// `Tx::read_clipboard` callback in the main thread can also call it, without faking demo text.
    ///
    /// The order is unchanged from the original demo body: ignored-app source check → `capture_gate`
    /// decision → ADR-06 writable gate → `store.capture` → auto-tag → `refresh`/retention. Every
    /// rejection writes nothing and reports only through `last_action`. Rich payloads are supported
    /// by the inner method; this text-only wrapper deliberately keeps the original `capture`
    /// behavior (it never clears an existing `html_content`/`rtf_content`).
    fn capture_with_source_inner(
        &mut self,
        source: &str,
        text: &str,
        html: Option<&str>,
        rtf: Option<&str>,
    ) -> Result<(), String> {
        if is_ignored(source, &self.ignored_apps) {
            self.last_action = Some(format!("ignored source: {source}"));
            return Ok(());
        }
        // F43/F45: evaluate the snapshot against the policy *before* opening the writable store,
        // so every rejection writes nothing even in preview mode. The ignored-app rule above stays
        // first: its source-only rejection is F44's separate gate.
        let policy = self.capture_policy();
        if let Some(result) = self.reject_capture_verdict(capture_gate::evaluate(text, &policy)) {
            return result;
        }
        // ADR-06: the released read-only database is never written. Report the gate like the
        // other destructive/additive paths so the status line explains the refusal.
        let store = match self.ensure_writable() {
            Ok(store) => store,
            Err(error) => {
                self.last_action = Some(format!("error: {error}"));
                return Err(error);
            }
        };
        // Text-only callers keep `capture` (which never touches the rich columns); a rich caller
        // writes all three payloads. Both share the identical gate/auto-tag/refresh path below.
        let outcome = match (html, rtf) {
            (None, None) => store
                .capture(text, source, false)
                .map_err(|error| error.to_string())?,
            _ => store
                .capture_rich(text, html, rtf, source, false)
                .map_err(|error| error.to_string())?,
        };
        let mut status = format!(
            "{} {}",
            if outcome.inserted {
                "captured"
            } else {
                "reused"
            },
            outcome.id
        );
        // F25 preview wiring: tag the captured row with the user's saved rules (demo rules only
        // as the empty-list fallback). `ensure_writable` already gates this write (ADR-06: never
        // the released database). `add_tag` is `INSERT OR IGNORE`, so a reused id keeps its
        // original associations without duplicates.
        let rules = effective_auto_tag_rules(self);
        let tags = auto_tag_capture(store, &outcome.id, text, &rules)?;
        if tags.is_empty() {
            status.push_str("; no auto-tags");
        } else {
            status.push_str(&format!("; auto-tagged: {}", tags.join(", ")));
        }
        self.last_action = Some(status);
        self.refresh();
        self.auto_retention_after_capture();
        Ok(())
    }

    /// Text-only capture: delegates to [`Self::capture_with_source_inner`] with no rich payload,
    /// preserving the original `store.capture` path (untouched rich columns on dedup).
    pub(crate) fn capture_text_with_source(
        &mut self,
        source: &str,
        text: &str,
    ) -> Result<(), String> {
        self.capture_with_source_inner(source, text, None, None)
    }

    /// Rich capture: same gate/auto-tag/ADR-06 path as [`Self::capture_text_with_source`], but stores
    /// raw HTML/RTF payloads in the three columns via `WriteStore::capture_rich`. Callers must pass
    /// already-decoded UTF-8 strings; a missing format is simply `None`.
    pub(crate) fn capture_rich_text_with_source(
        &mut self,
        source: &str,
        text: &str,
        html: Option<&str>,
        rtf: Option<&str>,
    ) -> Result<(), String> {
        self.capture_with_source_inner(source, text, html, rtf)
    }

    /// F01/F36 (Windows, manual trigger): read the **real** OS clipboard's plain text **and** raw
    /// rich payloads through Rune's public native clipboard API and store them through the same
    /// gated `auto_tag`/ADR-06 path as the demo capture. No Win32 FFI here:
    /// `clipboard_read_format` runs on Rune's shared clipboard worker and returns UTF-8;
    /// Windows maps `text/html` to CF_HTML (unpacked to a fragment) and `text/rtf` to the registered
    /// `Rich Text Format` payload (raw bytes). RTF is read by the direct format API on purpose:
    /// `Tx::read_clipboard`'s `content.rtf()` is always `None` on Windows.
    ///
    /// This is the synchronous "direct" API Rune documents for non-UI-thread callers; it waits on
    /// the worker (5 s timeout), so the intended trigger is a deliberate user action (toolbar /
    /// hotkey), not a per-frame poll. An automatic listener must instead use `Tx::read_clipboard`
    /// from the main thread and pass the delivered text to `capture_text_with_source`.
    ///
    /// An empty read, invalid UTF-8, and empty text are non-error `last_action` statuses: clipboard
    /// content from another app is untrusted input and an empty clipboard is not a failure. The
    /// two rich formats degrade gracefully: a missing format, non-UTF-8 bytes, or an empty payload
    /// is simply stored as `None` without rejecting an otherwise valid plain-text capture. A
    /// privacy rejection is reported by the shared gate through `last_action`.
    ///
    /// PRIVACY BLIND SPOT (deliberate, not broadened here): `capture_gate::evaluate` inspects only
    /// the plain text. HTML/RTF payloads can carry content invisible to that decision. This path
    /// keeps the release's text-only policy on purpose — widening the judgment to rich bodies
    /// would change capture semantics and risk false positives. Store raw payloads; never render
    /// them (ADR §8.4 whitelist renderer is not implemented).
    ///
    /// Reserved for the UI trigger reported to the main thread (toolbar button / hotkey); no
    /// production caller is wired in this change, which is why `dead_code` is allowed here.
    #[allow(dead_code)]
    pub(crate) fn capture_from_clipboard(&mut self) -> Result<(), String> {
        const PLAIN_TEXT_MIME: &str = "text/plain;charset=utf-8";
        const HTML_MIME: &str = "text/html";
        const RTF_MIME: &str = "text/rtf";
        let bytes = match rune::clipboard::clipboard_read_format(PLAIN_TEXT_MIME) {
            Some(bytes) => bytes,
            None => {
                self.last_action = Some("clipboard capture: no readable text on clipboard".into());
                return Ok(());
            }
        };
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                self.last_action = Some("clipboard capture: clipboard text is not UTF-8".into());
                return Ok(());
            }
        };
        if text.trim().is_empty() {
            self.last_action = Some("clipboard capture: clipboard text is empty".into());
            return Ok(());
        }
        // Rich formats are best-effort. A non-UTF-8 or empty payload degrades to `None` rather than
        // discarding a valid plain-text capture; each direct read is independent of the others.
        let html = read_rich_payload(HTML_MIME);
        let rtf = read_rich_payload(RTF_MIME);
        self.capture_rich_text_with_source("clipboard", &text, html.as_deref(), rtf.as_deref())
    }

    /// F01/F36 (Windows, manual trigger): stores a real PNG payload through a caller-supplied
    /// reader seam. The ADR-06 writable gate runs **first**, before the reader is even called, so
    /// a request in the released read-only view can neither read the clipboard nor write bytes.
    /// Every rejection (no image, empty, oversized) is a non-error `last_action` status and writes
    /// nothing, matching the text capture's graceful-degradation contract. Images have no text
    /// body, so auto-tag rules are intentionally skipped (no `text` to match); the row is stored
    /// through `WriteStore::capture_image` and the list is refreshed like every other write.
    ///
    /// PRIVACY BLIND SPOT: `capture_gate::evaluate` only inspects text, so no privacy verdict is
    /// applied to image bytes — the release's text-only policy is preserved on purpose.
    fn capture_image_with_reader(
        &mut self,
        mut reader: impl FnMut(&str) -> Option<Vec<u8>>,
    ) -> Result<(), String> {
        // ADR-06: refuse before touching either the clipboard reader or the filesystem.
        let store = match self.ensure_writable() {
            Ok(store) => store,
            Err(error) => {
                self.last_action = Some(format!("error: {error}"));
                return Err(error);
            }
        };
        let bytes = match classify_image_payload(reader(PNG_MIME)) {
            ImagePayload::Ready(bytes) => bytes,
            ImagePayload::Absent(status) => {
                self.last_action = Some(status.to_owned());
                return Ok(());
            }
        };
        let outcome = store
            .capture_image(&bytes, "clipboard")
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!(
            "{} image {}",
            if outcome.inserted {
                "captured"
            } else {
                "reused"
            },
            outcome.id
        ));
        self.refresh();
        Ok(())
    }

    /// Real Windows clipboard entry point for the PNG payload. `clipboard_read_format` runs on
    /// Rune's shared worker with a 5 s timeout, so the intended trigger is a deliberate user
    /// action, not a per-frame poll. Reserved for the UI trigger reported to the main thread; no
    /// production caller is wired in this change (same status as `capture_from_clipboard`).
    #[allow(dead_code)]
    pub(crate) fn capture_image_from_clipboard(&mut self) -> Result<(), String> {
        self.capture_image_with_reader(rune::clipboard::clipboard_read_format)
    }

    pub(crate) fn toggle_favorite_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let favorite = self
            .rows
            .get(self.selected.expect("selected_id checked"))
            .is_some_and(|row| row.is_favorite);
        let store = self.ensure_writable()?;
        store
            .set_favorite(&id, !favorite)
            .map_err(|error| error.to_string())?;
        self.last_action = Some(format!("favorite {} = {}", id, !favorite));
        self.refresh();
        Ok(())
    }

    pub(crate) fn delete_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let store = self.ensure_writable()?;
        store.soft_delete(&id).map_err(|error| error.to_string())?;
        self.last_action = Some(format!("moved {id} to recycle bin"));
        self.clear_selection_cascade();
        self.refresh();
        Ok(())
    }

    pub(crate) fn restore_selected(&mut self) -> Result<(), String> {
        let id = self.selected_id()?;
        let store = self.ensure_writable()?;
        store.restore(&id).map_err(|error| error.to_string())?;
        self.last_action = Some(format!("restored {id}"));
        self.refresh();
        Ok(())
    }

    /// F27: hard-delete the selected row, skipping the recycle bin (发布版"直接删除") and also
    /// usable from the recycle bin view ("彻底删除"). `ensure_writable` is the ADR-06 hard gate:
    /// the released read-only database can never reach `delete_permanently`, which destroys rows.
    /// The soft-delete / restore paths above are left untouched. Reported through `last_action`
    /// and refreshed like the other write actions; the view layer owns the entry point (button /
    /// context menu) and decides whether to surface a confirmation first.
    pub(crate) fn delete_permanently_selected(&mut self) -> Result<(), String> {
        // ADR-06 gate first: even with no selection, the read-only view must refuse a destructive
        // request before any selection logic can mask the reason.
        if let Err(error) = self.ensure_writable() {
            self.report(Err(error.clone()));
            return Err(error);
        }
        let id = match self.selected_id() {
            Ok(id) => id,
            Err(error) => {
                self.report(Err(error.clone()));
                return Err(error);
            }
        };
        let result = self.ensure_writable().and_then(|store| {
            store
                .delete_permanently(&id)
                .map_err(|error| error.to_string())
        });
        match &result {
            Ok(()) => {
                self.last_action = Some(format!("permanently deleted {id} from preview"));
                self.clear_selection_cascade();
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        result
    }

    /// F27: empty the preview's recycle bin — hard-delete every `deleted = 1` row and return the
    /// number removed (发布版"清空回收站"). Same ADR-06 gate as every other destructive action:
    /// `ensure_writable` refuses while the released database is selected. Live rows (favorites
    /// included) are never touched; only the preview store's recycled rows disappear. Reported
    /// and refreshed in one place; the view layer owns the confirm button / menu entry.
    pub(crate) fn empty_recycle_bin(&mut self) -> Result<u32, String> {
        let result = self
            .ensure_writable()
            .and_then(|store| store.empty_recycle_bin().map_err(|error| error.to_string()));
        match &result {
            Ok(removed) => {
                self.last_action = Some(format!(
                    "emptied recycle bin: {removed} permanently deleted from preview"
                ));
                self.clear_selection_cascade();
            }
            Err(error) => self.report(Err(error.clone())),
        }
        self.refresh();
        result
    }

    /// F-multi batch operations. Each one walks the stable-id set and calls the same single-row
    /// `WriteStore` path used by the toolbar buttons, then refreshes exactly once. Failures never
    /// abort the batch: every id is attempted and the action bar reports success/failure counts.
    /// An empty selection is a no-op with an explicit message rather than a silent write.
    pub(crate) fn batch_write(
        &mut self,
        label: &str,
        mut action: impl FnMut(&WriteStore, &str) -> Result<(), String>,
    ) {
        if self.selected_ids.is_empty() {
            self.last_action = Some(format!("{label}: no rows selected"));
            return;
        }
        // Writable gate shared with the single-row paths (ADR-06: never the released DB).
        if self.ensure_writable().is_err() {
            self.report(Err("switch to the preview database before writing".into()));
            return;
        }
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        let mut ok = 0usize;
        let mut failed = 0usize;
        for id in &ids {
            // Re-borrow the store per id; `action` is an FnMut so it can capture per-row state.
            match action(self.store.as_ref().expect("writable gate checked"), id) {
                Ok(()) => ok += 1,
                Err(_) => failed += 1,
            }
        }
        self.clear_selection_cascade();
        self.refresh();
        self.last_action = Some(format!(
            "{label}: {ok} ok, {failed} failed ({} selected)",
            ids.len()
        ));
    }

    pub(crate) fn delete_selected_ids(&mut self) {
        self.batch_write("delete", |store, id| {
            store.soft_delete(id).map_err(|error| error.to_string())
        });
    }

    /// F27: batch hard-delete of the checked ids, skipping the recycle bin. Reuses `batch_write`
    /// so the same ADR-06 writable gate, per-id failure tolerance and single refresh apply; only
    /// the underlying store action differs from `delete_selected_ids`.
    pub(crate) fn delete_permanently_selected_ids(&mut self) {
        self.batch_write("permanent delete", |store, id| {
            store
                .delete_permanently(id)
                .map_err(|error| error.to_string())
        });
    }

    pub(crate) fn toggle_favorite_selected_ids(&mut self) {
        // Compute the desired state per row from the currently loaded list (a favorite toggle is
        // not idempotent, unlike delete/restore), then apply the same `set_favorite` write path.
        let targets: Vec<(String, bool)> = self
            .rows
            .iter()
            .filter(|row| self.selected_ids.contains(&row.id))
            .map(|row| (row.id.clone(), !row.is_favorite))
            .collect();
        self.batch_write("favorite", move |store, id| {
            let favorite = targets
                .iter()
                .find(|(target, _)| target == id)
                .is_none_or(|(_, favorite)| *favorite);
            store
                .set_favorite(id, favorite)
                .map_err(|error| error.to_string())
        });
    }

    pub(crate) fn restore_selected_ids(&mut self) {
        self.batch_write("restore", |store, id| {
            store.restore(id).map_err(|error| error.to_string())
        });
    }

    /// Copies the text of each checked row to one clipboard text, newest-first queue order. Rows
    /// whose detail cannot be loaded are counted as failures but do not cancel the rest. This is
    /// a read-only batch action: it uses the same database path as the single-row copy, not the
    /// writable store, so it needs no preview switch.
    pub(crate) fn copy_selected_ids(&mut self, tx: &mut rune::Tx) {
        if self.selected_ids.is_empty() {
            self.last_action = Some("copy: no rows selected".into());
            return;
        }
        let path = if self.use_preview {
            &self.preview_database_path
        } else {
            &self.database_path
        };
        let mut parts = Vec::new();
        let mut failed = 0usize;
        for id in self.selected_ids.iter() {
            match HistoryReader::open_file(path).and_then(|reader| reader.detail(id)) {
                Ok(Some(detail)) => parts.push(detail.text),
                Ok(None) => failed += 1,
                Err(_) => failed += 1,
            }
        }
        let copied = parts.len();
        if copied > 0 {
            let text = parts.join("\n");
            tx.copy_then(text, |_: &mut State, _, _| {});
        }
        self.last_action = Some(format!("copy: {copied} ok, {failed} failed"));
    }
}

#[cfg(test)]
mod tests {
    use crate::{State, test_support};
    use clipboard_core::{Paths, PreviewConfig, history::HistoryRow};
    use std::path::PathBuf;

    /// F25: the first demo capture carries `TODO`, the fixed rules emit `task`, and the tag is
    /// written to the preview row (not just reported in `last_action`).
    #[test]
    fn auto_tag_keyword_capture_writes_task_tag() {
        let scratch = test_support::scratch("auto-tag-keyword");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();

        state
            .run_capture_with_source("Notepad")
            .expect("allowed capture writes");
        let report = state.last_action.clone().expect("status");
        assert!(
            report.contains("auto-tagged: task"),
            "status reports the tag: {report}"
        );
        let row = state
            .rows
            .iter()
            .find(|row| row.title.contains("TODO"))
            .expect("the TODO capture is listed");
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&row.id)
            .expect("read tags");
        assert_eq!(tags, vec!["task"], "tag is persisted on the preview row");
    }

    /// F25: a capture with no matching keyword emits no tag and says so, leaving the row untagged.
    #[test]
    fn auto_tag_no_keyword_capture_has_no_tags() {
        let scratch = test_support::scratch("auto-tag-neutral");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();

        state
            .run_capture_with_source("Calculator")
            .expect("allowed capture writes");
        let report = state.last_action.clone().expect("status");
        assert!(
            report.contains("no auto-tags"),
            "status reports no tags: {report}"
        );
        assert_eq!(state.rows.len(), 1, "one neutral row is listed");
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&state.rows[0].id)
            .expect("read tags");
        assert!(tags.is_empty(), "no keyword means no tag is persisted");
    }

    /// F25: capturing the same text twice reuses one row and does not duplicate its tag. The
    /// preview clock can resolve to the same millisecond, so the two capture calls hash to the
    /// same id; the second takes the `reused` branch and skips the `add_tag` writes.
    #[test]
    fn auto_tag_repeated_capture_does_not_duplicate_tags() {
        let scratch = test_support::scratch("auto-tag-repeat");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        let store = state.store.as_ref().expect("preview store");
        let text = "Rune preview capture TODO: review the preview rules 12345";
        let seeded = store.capture(text, "Notepad", false).expect("seed").id;

        // Two calls through the same helper (the production path) must leave one association.
        for _ in 0..2 {
            let tags = super::auto_tag_capture(store, &seeded, text, &super::demo_auto_tag_rules())
                .expect("tag capture");
            assert_eq!(tags, vec!["task"]);
        }
        let tags = store.tags(&seeded).expect("read tags");
        assert_eq!(tags, vec!["task"], "repeated add_tag does not duplicate");

        // A third call with the identical text resolves to the same id via `capture`, so the
        // `reused` branch also leaves the tag set unchanged.
        let reused = store.capture(text, "Notepad", false).expect("reuse");
        assert!(!reused.inserted && reused.id == seeded);
        let _ = super::auto_tag_capture(store, &reused.id, text, &super::demo_auto_tag_rules())
            .expect("retag reused id");
        assert_eq!(store.tags(&seeded).expect("read tags"), vec!["task"]);
    }

    /// F25 + ADR-06: a capture request in the read-only released view is refused before any
    /// database write, so no auto-tag can be attached there either.
    #[test]
    fn auto_tag_read_only_view_never_writes_released_database() {
        let scratch = test_support::scratch("auto-tag-readonly");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        assert!(!state.use_preview, "starts in the released read-only view");
        // Point the read-only view at a scratch fixture, never the user's real released DB.
        let released_db = scratch.join("released.sqlite3");
        std::fs::write(&released_db, b"released fixture bytes").expect("write released fixture");
        state.database_path = released_db.clone();
        let released_before = std::fs::read(&released_db).expect("read fixture");

        let error = state
            .run_capture_with_source("Notepad")
            .expect_err("read-only view refuses capture");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("error:")),
            "refusal is reported: {:?}",
            state.last_action
        );
        let released_after = std::fs::read(&state.database_path).unwrap_or_default();
        assert_eq!(
            released_before, released_after,
            "released database is byte-for-byte untouched"
        );
        assert!(
            state
                .store
                .as_ref()
                .expect("preview store")
                .all_tags()
                .expect("preview tags")
                .is_empty(),
            "no tag was written to the preview store either"
        );
    }

    #[test]
    fn multi_selection_uses_stable_ids_and_select_all() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = vec![
            HistoryRow {
                id: "row-a".into(),
                kind: "text".into(),
                title: "A".into(),
                preview: "a".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 1,
                tags: Vec::new(),
            },
            HistoryRow {
                id: "row-b".into(),
                kind: "text".into(),
                title: "B".into(),
                preview: "b".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 2,
                last_used_at_ms: 2,
                size_bytes: 1,
                tags: Vec::new(),
            },
        ];
        assert!(state.selected_ids().is_empty());
        state.toggle_selected_id("row-a");
        assert!(state.is_selected_id("row-a"));
        state.toggle_selected_id("row-b");
        assert_eq!(state.selected_ids().len(), 2);
        // Toggle again removes; no duplicate ids.
        state.toggle_selected_id("row-a");
        assert!(!state.is_selected_id("row-a"));
        assert_eq!(state.selected_ids().len(), 1);
        // Ctrl+A checks every loaded row, irrespective of order.
        state.select_all_ids();
        assert_eq!(state.selected_ids().len(), 2);
        assert!(state.is_selected_id("row-a") && state.is_selected_id("row-b"));
        state.clear_selected_ids();
        assert!(state.selected_ids().is_empty());
    }

    #[test]
    fn batch_delete_walks_the_checked_ids_and_clears_them() {
        let scratch = test_support::scratch("batch-delete");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        // Seed two distinct rows directly through the store: `capture_test` stamps text with
        // milliseconds and two rapid calls can hash-collide into a single row.
        let store = state.store.as_ref().expect("preview store");
        let a = store
            .capture("batch-a", "test", false)
            .expect("capture a")
            .id;
        let b = store
            .capture("batch-b", "test", false)
            .expect("capture b")
            .id;
        state.refresh();
        let ids: Vec<String> = state.rows.iter().map(|row| row.id.clone()).collect();
        assert!(
            ids.contains(&a) && ids.contains(&b),
            "seeded rows are listed"
        );
        state.toggle_selected_id(&a);
        state.toggle_selected_id(&b);

        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("delete: 2 ok, 0 failed")),
            "batch reported: {:?}",
            state.last_action
        );
        assert!(
            state.selected_ids().is_empty(),
            "selection cleared after batch"
        );
        // The deleted rows are gone from the live list (now in the recycle bin).
        assert!(!state.rows.iter().any(|row| row.id == a));
        assert!(!state.rows.iter().any(|row| row.id == b));
    }

    #[test]
    fn batch_delete_empty_selection_is_a_noop() {
        let scratch = test_support::scratch("batch-empty");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("no rows selected")),
            "empty batch: {:?}",
            state.last_action
        );
    }

    /// The selection cascade must leave neither `selected` nor `selected_ids` populated after a
    /// failed query or a single-row delete. Both branches used to forget one field: the query
    /// failure left `selected` set, and `delete_selected` left `selected_ids` populated.
    #[test]
    fn failed_query_and_delete_clear_both_selection_fields() {
        let scratch = test_support::scratch("cascade-clear");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Seed a real row through the preview store, then select it and check a second id so both
        // selection fields are non-empty before the delete.
        state.use_preview = true;
        state
            .capture_test()
            .expect("capture into the preview store");
        assert!(!state.rows.is_empty(), "capture produced a row");
        state.select(0);
        state.toggle_selected_id("extra-checked-id");
        assert!(state.selected.is_some());
        assert!(!state.selected_ids.is_empty());

        // Single-row delete goes through the cascade and clears both fields.
        state
            .delete_selected()
            .expect("soft-delete the selected row");
        assert!(state.selected.is_none(), "delete clears the index");
        assert!(
            state.selected_ids.is_empty(),
            "delete clears the batch id set"
        );

        // Now force the query-failure branch: a zero-byte file is a valid read-only SQLite
        // database, so `open_file` succeeds but `list_filtered` fails with "no such table".
        // Repopulate both fields, point the released-DB path at that file, and switch back.
        state.selected = Some(0);
        state.toggle_selected_id("extra-checked-id");
        state.use_preview = false;
        let broken = test_support::scratch("cascade-clear-broken-db").join("clipboard.sqlite3");
        std::fs::create_dir_all(broken.parent().expect("file has a parent"))
            .expect("create broken-db directory");
        std::fs::write(&broken, b"").expect("create empty sqlite file");
        state.database_path = broken;
        state.refresh();
        assert!(state.history_error.is_some(), "query failure is reported");
        assert!(state.selected.is_none(), "query failure clears the index");
        assert!(
            state.selected_ids.is_empty(),
            "query failure clears the batch id set"
        );
    }

    #[test]
    fn batch_delete_counts_mixed_success_and_failure() {
        let scratch = test_support::scratch("batch-mixed");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.capture_test().expect("one real row");
        let real_id = state.rows[0].id.clone();
        // One real id plus one nonexistent id: the batch attempts both and sums 1 ok / 1 failed.
        state.toggle_selected_id(&real_id);
        state.toggle_selected_id("definitely-missing-id");
        state.delete_selected_ids();
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("delete: 1 ok, 1 failed")),
            "mixed batch: {:?}",
            state.last_action
        );
        assert!(state.selected_ids().is_empty());
    }

    #[test]
    fn selection_moves_are_clamped() {
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            PathBuf::new(),
            &Paths::resolve(None, None),
        );
        state.rows = vec![
            HistoryRow {
                id: "a".into(),
                kind: "text".into(),
                title: "A".into(),
                preview: "a".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 1,
                last_used_at_ms: 1,
                size_bytes: 1,
                tags: Vec::new(),
            },
            HistoryRow {
                id: "b".into(),
                kind: "text".into(),
                title: "B".into(),
                preview: "b".into(),
                source_app: "test".into(),
                is_favorite: false,
                created_at_ms: 2,
                last_used_at_ms: 2,
                size_bytes: 1,
                tags: Vec::new(),
            },
        ];
        state.move_selection(1);
        assert_eq!(state.selected, Some(0));
        state.move_selection(1);
        assert_eq!(state.selected, Some(1));
        state.move_selection(1);
        assert_eq!(state.selected, Some(1), "selection stays at the last row");
        state.move_selection(-5);
        assert_eq!(state.selected, Some(0), "selection stays at the first row");
    }

    /// F44 preview gate: an ignored source sets `last_action` and writes nothing; an allowed
    /// source goes through the same write path as `capture_test`. No OS interception is implied.
    #[test]
    fn run_capture_with_source_gates_ignored_and_allows_normal() {
        let scratch = test_support::scratch("ignored-capture");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        // `State::new` loaded the released database into `rows` while still in read-only
        // view. Re-read against the freshly created (empty) preview store so the list below
        // reflects only the preview database this test writes to, not the user's real history.
        state.refresh();
        assert!(
            state.rows.is_empty(),
            "preview store starts empty: {:?}",
            state.rows
        );
        assert!(
            state.ignored_apps().iter().any(|app| app == "1Password"),
            "seeded from the release's password-manager defaults"
        );

        // A password manager is ignored: no row written, explicit status.
        state
            .run_capture_with_source("1Password")
            .expect("ignored source is not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: 1Password")
        );
        assert!(state.rows.is_empty(), "ignored capture performs no write");

        // A normal source is allowed and writes through the same path as capture_test.
        state
            .run_capture_with_source("Notepad")
            .expect("allowed source writes");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured")),
            "allowed capture reports an id: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "allowed source wrote one row");
        // Path normalization: a full path with extension is also ignored.
        state
            .run_capture_with_source(r"C:\Tools\KeePass.exe")
            .expect("ignored by normalized path");
        assert_eq!(
            state.last_action.as_deref(),
            Some("ignored source: C:\\Tools\\KeePass.exe")
        );
        assert_eq!(state.rows.len(), 1, "second ignored capture wrote nothing");
    }

    /// F43/F45 preview gate: the generated capture text is evaluated against the settings-store
    /// policy before any database write. Each rejection reports its reason through `last_action`
    /// and leaves the preview store unchanged; an allowed capture keeps the original write path.
    #[test]
    fn capture_gate_rejects_paused_too_large_and_sensitive_but_allows_normal() {
        let scratch = test_support::scratch("capture-gate");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(state.rows.is_empty(), "preview store starts empty");

        // Paused wins over every other rule and writes nothing.
        state
            .settings
            .values
            .set(super::PAUSE_KEY, serde_json::json!(true));
        state
            .run_capture_with_source("Notepad")
            .expect("pause is a status, not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("capture rejected: recording paused")
        );
        assert!(state.rows.is_empty(), "paused capture performs no write");

        // Unpaused, but the generated text is larger than the configured byte ceiling.
        state
            .settings
            .values
            .set(super::PAUSE_KEY, serde_json::json!(false));
        state
            .settings
            .values
            .set(super::MAX_TEXT_BYTES_KEY, serde_json::json!(1));
        state
            .run_capture_with_source("Notepad")
            .expect("oversize is a status, not an error");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.starts_with("capture rejected: text too large (")
                    && s.contains(" bytes)")),
            "size rejection: {:?}",
            state.last_action
        );
        assert!(state.rows.is_empty(), "oversize capture performs no write");

        // Plain patterns are regexes now (F45); these two have no metacharacters, so the first
        // hit still reports "Rune preview" exactly as before.
        state
            .settings
            .values
            .set(super::MAX_TEXT_BYTES_KEY, serde_json::json!(500_000));
        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("Rune preview\nsecret"),
        );
        state
            .run_capture_with_source("Notepad")
            .expect("sensitive hit is a status, not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("capture rejected: sensitive pattern matched (Rune preview)")
        );
        assert!(state.rows.is_empty(), "sensitive capture performs no write");

        // Clear the policy and the same source goes through the original write path.
        state
            .settings
            .values
            .set(super::SENSITIVE_PATTERNS_KEY, serde_json::json!(""));
        state
            .run_capture_with_source("Notepad")
            .expect("allowed source writes");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured") || s.contains("reused")),
            "allowed capture reports an id: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "allowed capture wrote one row");
    }

    /// ADR-06: even an Allow verdict cannot write the released read-only database. The gate is
    /// reported through `last_action`, `rows` stays unchanged, and no preview row is created.
    #[test]
    fn capture_gate_allow_still_refuses_the_read_only_view() {
        let scratch = test_support::scratch("capture-gate-readonly");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        assert!(!state.use_preview, "starts in the released read-only view");
        state.refresh();
        let before = state.rows.len();

        let error = state
            .run_capture_with_source("Notepad")
            .expect_err("write must be refused in the read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("error:") && s.contains("preview database")),
            "reported through last_action: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), before, "no released row was written");
    }

    /// F01/F36 (Windows): the real-clipboard write path stores the supplied payload verbatim —
    /// not demo text — and still runs the same gate, auto-tag and ADR-06 rules as the demo. Tested
    /// through `capture_text_with_source` so the OS clipboard is not touched headlessly; the thin
    /// `capture_from_clipboard` wrapper only adds the `clipboard_read_format` read.
    #[test]
    fn capture_text_with_source_stores_real_payload_and_applies_gate() {
        let scratch = test_support::scratch("real-clipboard-capture");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(state.rows.is_empty(), "preview store starts empty");

        // A real clipboard payload carries a TODO, so the shared path must store it verbatim and
        // emit the same auto-tag a demo capture would.
        let payload = "TODO: copy the release notes from the real clipboard";
        state
            .capture_text_with_source("clipboard", payload)
            .expect("real payload is stored");
        assert_eq!(state.rows.len(), 1, "one row for the real payload");
        assert!(
            state.rows[0].title.contains("TODO: copy the release notes"),
            "exact clipboard text stored: {:?}",
            state.rows[0].title
        );
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("auto-tagged: task")),
            "shared auto-tag path ran: {:?}",
            state.last_action
        );

        // The same path still refuses a sensitive real payload with zero additional writes.
        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("release notes"),
        );
        state
            .capture_text_with_source("clipboard", "TODO: release notes are sensitive")
            .expect("sensitive payload is a status, not an error");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("sensitive pattern matched")),
            "gate ran on the real payload: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "sensitive payload wrote nothing");
    }

    /// F01/F36 (Windows): an injected PNG reader stores an image row through the shared ADR-06
    /// path. The OS clipboard is never touched headlessly; the thin `capture_image_from_clipboard`
    /// wrapper only supplies the real reader. Recapture of identical bytes reuses one row.
    #[test]
    fn capture_image_with_reader_writes_and_dedups_bytes() {
        use clipboard_core::history::HistoryReader;

        let scratch = test_support::scratch("image-capture-write");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(state.rows.is_empty(), "preview store starts empty");

        let bytes = b"\x89PNG\r\n\x1a\ninjected-png-bytes".to_vec();
        let mut reader = |_mime: &str| Some(bytes.clone());
        state
            .capture_image_with_reader(&mut reader)
            .expect("injected image stored");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.starts_with("captured image image-img_")),
            "status reports the image id: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "one image row listed after refresh");
        assert_eq!(state.rows[0].kind, "image");

        // The DB row points at a real PNG file that holds the injected bytes verbatim.
        let detail = HistoryReader::open_file(&state.preview_database_path)
            .expect("open preview store")
            .detail(&state.rows[0].id)
            .expect("read detail")
            .expect("row exists");
        assert_eq!(detail.kind, "image");
        assert!(!detail.resource_path.is_empty(), "resource path is stored");
        assert_eq!(
            std::fs::read(&detail.resource_path).expect("stored PNG exists"),
            bytes,
            "injected bytes landed on disk"
        );

        // Identical bytes reuse the same row (byte-based dedup, no auto-tagging of image bodies).
        state
            .capture_image_with_reader(&mut reader)
            .expect("recapture reuses");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.starts_with("reused image ")),
            "recapture reports reuse: {:?}",
            state.last_action
        );
        assert_eq!(state.rows.len(), 1, "no duplicate image row");
    }

    /// F01/F36: a missing, empty or oversized image read is a non-error status that writes
    /// nothing, and an ADR-06 read-only request short-circuits *before* the reader is called.
    #[test]
    fn capture_image_with_reader_rejects_bad_payloads_and_read_only_view() {
        let scratch = test_support::scratch("image-capture-reject");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // ADR-06 gate first: in the released read-only view the reader must never run.
        let mut called = false;
        let error = state
            .capture_image_with_reader(|_mime| {
                called = true;
                Some(b"\x89PNG\r\n\x1a\n".to_vec())
            })
            .expect_err("read-only view refuses image capture");
        assert!(
            error.contains("preview database"),
            "gate names the switch: {error}"
        );
        assert!(!called, "reader not called when the writable gate refuses");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("error:")),
            "refusal reported: {:?}",
            state.last_action
        );

        state.use_preview = true;
        state.refresh();
        // Missing / empty / oversized all degrade to status with zero writes.
        for (read, expected) in [
            (None, "no PNG on clipboard"),
            (Some(Vec::new()), "empty PNG payload"),
            (
                Some(vec![0u8; super::MAX_IMAGE_BYTES + 1]),
                "exceeds 32 MiB",
            ),
        ] {
            state
                .capture_image_with_reader(|_mime| read.clone())
                .expect("degradation is a status, not an error");
            assert!(
                state
                    .last_action
                    .as_deref()
                    .is_some_and(|s| s.contains(expected)),
                "status names the reason: {:?}",
                state.last_action
            );
        }
        assert_eq!(state.rows.len(), 0, "bad payloads wrote no rows");
        let images_dir = state
            .preview_database_path
            .parent()
            .and_then(|parent| parent.parent())
            .expect("database has storage parent")
            .join("images");
        assert!(
            !images_dir.exists(),
            "no image directory was created by rejected payloads"
        );
    }

    /// F27: the single-row hard delete refreshes the list, clears the selection cascade, reports
    /// through `last_action`, and is gated by ADR-06 — the released read-only DB is refused.
    #[test]
    fn delete_permanently_selected_hard_deletes_and_respects_the_writable_gate() {
        let scratch = test_support::scratch("perm-selected");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view: the gate must refuse before any row can be touched.
        let error = state
            .delete_permanently_selected()
            .expect_err("must refuse in read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );

        // Preview view: seed one row and hard-delete it through the State method.
        state.use_preview = true;
        state.capture_test().expect("capture into preview");
        assert_eq!(state.rows.len(), 1);
        state.select(0);
        state.delete_permanently_selected().expect("hard delete");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("permanently deleted")),
            "reported: {:?}",
            state.last_action
        );
        assert!(state.selected.is_none(), "selection cascade cleared");
        assert_eq!(state.rows.len(), 0, "list refreshed after hard delete");
        let stats = state
            .store
            .as_ref()
            .expect("preview store")
            .stats()
            .expect("stats");
        assert_eq!(stats.total_items, 0, "row is gone, not soft-deleted");
    }

    /// F27: emptying the recycle bin returns the count of removed rows, keeps live rows, reports
    /// and refreshes, and is gated by ADR-06 like every other destructive action.
    #[test]
    fn empty_recycle_bin_removes_only_deleted_rows_and_respects_the_writable_gate() {
        let scratch = test_support::scratch("empty-bin-state");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);

        // Read-only view: refuse before touching the store.
        let error = state
            .empty_recycle_bin()
            .expect_err("must refuse in read-only view");
        assert!(
            error.contains("preview database"),
            "gate names the missing switch: {error}"
        );

        state.use_preview = true;
        let store = state.store.as_ref().expect("preview store");
        let live = store.capture("keep", "test", false).expect("live row").id;
        let trash = store.capture("trash", "test", false).expect("trash row").id;
        store.soft_delete(&trash).expect("soft delete trash");

        let removed = state.empty_recycle_bin().expect("empty bin");
        assert_eq!(removed, 1);
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|text| text.contains("emptied recycle bin: 1")),
            "reported: {:?}",
            state.last_action
        );
        assert_eq!(
            state.rows.len(),
            1,
            "only the live row survives the refresh"
        );
        assert_eq!(state.rows[0].id, live);
        let stats = state
            .store
            .as_ref()
            .expect("preview store")
            .stats()
            .expect("stats");
        assert_eq!(stats.total_items, 1);
        assert_eq!(stats.deleted_items, 0);
    }

    /// A saved user rule replaces the demo set even when it triggers on the same text: only the
    /// user's tag is written, and the demo `task` tag is never added.
    #[test]
    fn user_auto_tag_rules_override_demo_on_capture() {
        let scratch = test_support::scratch("auto-tag-user-override");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(
            state.add_auto_tag_rule("TODO", "user-task", super::MatchKind::Contains),
            "user rule persisted"
        );
        assert_eq!(state.load_auto_tag_rules().len(), 1);

        state
            .run_capture_with_source("Notepad")
            .expect("allowed capture writes");
        let report = state.last_action.clone().expect("status");
        assert!(
            report.contains("auto-tagged: user-task"),
            "user tag wins: {report}"
        );
        assert!(
            !report.contains("auto-tagged: task"),
            "demo tag is not emitted: {report}"
        );
        let row = state
            .rows
            .iter()
            .find(|row| row.title.contains("TODO"))
            .expect("TODO capture is listed");
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&row.id)
            .expect("read tags");
        assert_eq!(tags, vec!["user-task"], "only the user tag is persisted");
    }

    /// No user rules saved: capture falls back to the F25 demo rules, so the pre-existing preview
    /// behaviour and its tests are preserved.
    #[test]
    fn empty_user_auto_tag_rules_fall_back_to_demo_on_capture() {
        let scratch = test_support::scratch("auto-tag-empty-fallback");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(
            state.load_auto_tag_rules().is_empty(),
            "no user rules on a fresh store"
        );

        state
            .run_capture_with_source("Notepad")
            .expect("allowed capture writes");
        let report = state.last_action.clone().expect("status");
        assert!(
            report.contains("auto-tagged: task"),
            "demo fallback still fires: {report}"
        );
        let row = state
            .rows
            .iter()
            .find(|row| row.title.contains("TODO"))
            .expect("TODO capture is listed");
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&row.id)
            .expect("read tags");
        assert_eq!(tags, vec!["task"], "demo tag is persisted on the row");
    }

    /// A user rule that does not match suppresses the demo rules completely: with user rules
    /// present, the demo set is not merged back in.
    #[test]
    fn non_matching_user_rules_disable_demo_tags() {
        let scratch = test_support::scratch("auto-tag-user-no-match");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        assert!(state.add_auto_tag_rule("never-matches", "unused", super::MatchKind::Contains));

        state
            .run_capture_with_source("Notepad")
            .expect("allowed capture writes");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|report| report.contains("no auto-tags")),
            "demo TODO rule is disabled: {:?}",
            state.last_action
        );
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&state.rows[0].id)
            .expect("read tags");
        assert!(tags.is_empty(), "no demo tag leaked onto the row");
    }

    /// F45: settings-supplied sensitive patterns are compiled as case-sensitive regexes. A regex
    /// metacharacter pattern really rejects a capture (the old Literal default could not).
    #[test]
    fn sensitive_regex_valid_pattern_rejects_capture() {
        let scratch = test_support::scratch("sensitive-regex-hit");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();
        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("Rune preview [a-z]+"),
        );
        assert_eq!(
            state.capture_policy().sensitive_mode,
            clipboard_core::capture_gate::SensitiveMatchMode::Regex,
            "settings patterns default to regex mode"
        );

        state
            .run_capture_with_source("Notepad")
            .expect("regex hit is a status, not an error");
        assert_eq!(
            state.last_action.as_deref(),
            Some("capture rejected: sensitive pattern matched (Rune preview [a-z]+)")
        );
        assert!(
            state.rows.is_empty(),
            "regex-sensitive capture writes nothing"
        );
    }

    /// F45: an invalid regex never rejects (fail-closed) and does not stop later valid patterns.
    #[test]
    fn sensitive_regex_invalid_pattern_is_skipped_fail_closed() {
        let scratch = test_support::scratch("sensitive-regex-invalid");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();

        // "([" is invalid → skipped; "Rune preview" after it still rejects.
        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("([\nRune preview"),
        );
        state
            .run_capture_with_source("Notepad")
            .expect("valid pattern after invalid still rejects");
        assert_eq!(
            state.last_action.as_deref(),
            Some("capture rejected: sensitive pattern matched (Rune preview)")
        );

        // An all-invalid set allows the same capture through (no panic, no false rejection).
        state
            .settings
            .values
            .set(super::SENSITIVE_PATTERNS_KEY, serde_json::json!("([\n["));
        state
            .run_capture_with_source("Notepad")
            .expect("invalid-only set allows");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured")),
            "invalid-only set allows: {:?}",
            state.last_action
        );
    }

    /// F45: regex matching is case-sensitive (release parity). Lowercase "rune preview" misses
    /// the generated "Rune preview ..." text; an inline (?i) flag opts back in.
    #[test]
    fn sensitive_regex_is_case_sensitive() {
        let scratch = test_support::scratch("sensitive-regex-case");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        state.use_preview = true;
        state.refresh();

        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("rune preview"),
        );
        state
            .run_capture_with_source("Notepad")
            .expect("case-mismatched regex misses");
        assert!(
            state
                .last_action
                .as_deref()
                .is_some_and(|s| s.contains("captured")),
            "lowercase pattern misses uppercase text: {:?}",
            state.last_action
        );

        state.settings.values.set(
            super::SENSITIVE_PATTERNS_KEY,
            serde_json::json!("(?i)rune preview"),
        );
        state
            .run_capture_with_source("Notepad")
            .expect("inline case-insensitive flag hits");
        assert_eq!(
            state.last_action.as_deref(),
            Some("capture rejected: sensitive pattern matched ((?i)rune preview)")
        );
    }

    /// F25 + F45: a saved Regex rule really tags captures on the production path, and its
    /// `MatchKind::Regex` survives a settings save/load roundtrip (preview mirror key).
    #[test]
    fn regex_auto_tag_rule_tags_capture_and_survives_reload() {
        let scratch = test_support::scratch("auto-tag-regex-roundtrip");
        let paths = Paths::resolve(None, Some(scratch.clone()));
        let mut state = State::new(
            PreviewConfig::default(),
            String::new(),
            scratch.clone(),
            &paths,
        );
        state.use_preview = true;
        state.refresh();
        assert!(state.add_auto_tag_rule(
            "TODO|FIXME",
            "regex-task",
            clipboard_core::auto_tag::MatchKind::Regex
        ));

        state
            .run_capture_with_source("Notepad")
            .expect("allowed capture writes");
        let report = state.last_action.clone().expect("status");
        assert!(
            report.contains("auto-tagged: regex-task"),
            "regex rule fired on capture: {report}"
        );
        let row = state
            .rows
            .iter()
            .find(|row| row.title.contains("TODO"))
            .expect("TODO capture is listed");
        let tags = state
            .store
            .as_ref()
            .expect("preview store")
            .tags(&row.id)
            .expect("read tags");
        assert_eq!(
            tags,
            vec!["regex-task"],
            "regex tag is persisted on the row"
        );

        // A fresh State over the same settings store reloads the rule with its Regex kind.
        let mut reloaded = State::new(PreviewConfig::default(), String::new(), scratch, &paths);
        reloaded.settings.load();
        assert_eq!(
            reloaded.load_auto_tag_rules(),
            vec![clipboard_core::auto_tag::TagRule::new(
                "TODO|FIXME",
                "regex-task",
                clipboard_core::auto_tag::MatchKind::Regex
            )],
            "regex kind survives the save/load roundtrip"
        );
        // The reloaded rule still behaves as a regex on the capture path.
        reloaded.use_preview = true;
        reloaded.refresh();
        reloaded
            .run_capture_with_source("Notepad")
            .expect("reloaded capture writes");
        let reloaded_report = reloaded.last_action.clone().expect("status");
        assert!(
            reloaded_report.contains("auto-tagged: regex-task"),
            "reloaded regex rule still fires: {reloaded_report}"
        );
    }
}
