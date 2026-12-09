//! Loopback API card domain: preview-store keys, pure port/token helpers and the
//! `State` methods that back the API settings card.
//!
//! Mechanically extracted from `super::settings_state` (zero behaviour change).
//! The four functions and four constants are re-exported by the parent so existing
//! call sites (`secondary/cards`, tests) stay untouched; all eleven methods are
//! inherent `State` methods, so they need no re-export.

/// F64 UI: preview-owned settings-store keys for the loopback API's bearer token and fixed port.
/// These mirror `api.rs::TOKEN_KEY` / `api.rs::PORT_KEY` byte-for-byte (`api.rs:64-65`); that module
/// is owned by a different worker, so the literals are repeated here rather than widening its
/// private constants. Both are unknown to the 163-field inventory, which keeps unknown keys on
/// `load()` (`settings_inventory.rs:127-146`), so saving from the settings window round-trips into
/// `api::read_api_config` on the next launch. ADR-06: only this preview store is ever written.
pub(crate) const API_TOKEN_KEY: &str = "api.token";
pub(crate) const API_PORT_KEY: &str = "api.port";

/// Draft ids for the API card's single shared `SettingsState::text_draft`. Two ids let one editor
/// serve both the secret and the port without ever sharing typed text (the same per-field lesson
/// as `detail_draft` / `title_draft`).
pub(crate) const API_TOKEN_DRAFT_ID: &str = "api-settings.token";
pub(crate) const API_PORT_DRAFT_ID: &str = "api-settings.port";

/// Parse the API port draft. `0`, an empty string and `dynamic` all mean the OS-assigned
/// ephemeral bind (the historical behaviour); `1..=65535` is a fixed loopback port. Anything else
/// — negative, oversized, fractional or junk — is rejected so the raw draft can never reach the
/// settings store. Kept pure for a focused UT.
pub(crate) fn parse_api_port(raw: &str) -> Result<u16, ()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("dynamic") || trimmed == "0" {
        return Ok(0);
    }
    let value = trimmed.parse::<u32>().map_err(|_| ())?;
    if (1..=u16::MAX as u32).contains(&value) {
        Ok(value as u16)
    } else {
        Err(())
    }
}

/// Display form of a persisted port, and the inverse of [`parse_api_port`]: `0` is shown as
/// `dynamic`, every other value as its decimal number.
pub(crate) fn api_port_display(port: u16) -> String {
    if port == 0 {
        "dynamic".to_owned()
    } else {
        port.to_string()
    }
}

/// Report string for an invalid port draft. Kept pure (no `State`) so the exact user-facing
/// feedback is covered by a UT; the raw draft is quoted verbatim so the user sees what failed.
pub(crate) fn api_port_invalid_message(raw: &str) -> String {
    format!("API port invalid ({raw:?}); use 1..=65535, 0 or dynamic")
}

/// Honest rendered status line for the API card. The token value is never included — only
/// whether the preview store carries one — because `CLIPBOARD_RUNE_API_TOKEN` may still override
/// it at serve time and the card must not imply it knows the effective secret. Kept pure for a
/// focused UT.
pub(crate) fn api_settings_status_line(token_configured: bool, port: u16) -> String {
    let token = if token_configured {
        "configured (value hidden)"
    } else {
        "not set in store"
    };
    let port = if port == 0 {
        "dynamic (OS-assigned)".to_owned()
    } else {
        port.to_string()
    };
    format!("token: {token}, port: {port}")
}

impl crate::State {
    /// F64 UI: persist the loopback API bearer token into the preview-owned settings store under
    /// `api.rs::TOKEN_KEY` (ADR-06: never the released `conf/api.token`). A blank token removes the
    /// key entirely, which `api.rs::api_token_from_value` reads as no token (only `/health` is
    /// exposed). A non-blank token is stored byte-for-byte — deliberately **not** trimmed — so a
    /// spaced secret still matches what `bearer_token` extracts from the header, exactly as
    /// `api.rs::api_token_from_value` decodes it. The outcome is reported through `last_action`;
    /// an in-memory save failure does not fabricate success.
    ///
    /// The API server starts before the GUI (`app/setup.rs::run_pre_gui_exits`), so a change here
    /// takes effect only after a restart — the status string says so honestly.
    pub(crate) fn set_api_token(&mut self, token: &str) {
        if token.trim().is_empty() {
            self.settings.values.values.remove(API_TOKEN_KEY);
        } else {
            self.settings
                .values
                .set(API_TOKEN_KEY, serde_json::Value::String(token.to_owned()));
        }
        match self.settings.save() {
            Ok(()) => {
                self.last_action = Some("API token saved; restart required".to_owned());
            }
            Err(error) => {
                self.last_action = Some(format!("API token save failed: {error}"));
            }
        }
    }

    /// F64 UI: persist the loopback API fixed port under `api.rs::PORT_KEY` (ADR-06: never the
    /// released `conf/api.port`). `port == 0` removes the key, which `api.rs::api_port_from_value`
    /// reads as the OS-assigned ephemeral bind; any `1..=65535` value is stored as a JSON number.
    /// Validation from the raw draft happens in [`parse_api_port`] before this method is called;
    /// `u16` already bounds the accepted range here. The outcome is reported through
    /// `last_action`, and the status string states that a restart is required.
    pub(crate) fn set_api_port(&mut self, port: u16) {
        if port == 0 {
            self.settings.values.values.remove(API_PORT_KEY);
        } else {
            self.settings
                .values
                .set(API_PORT_KEY, serde_json::json!(port));
        }
        match self.settings.save() {
            Ok(()) => {
                self.last_action = Some("API port saved; restart required".to_owned());
            }
            Err(error) => {
                self.last_action = Some(format!("API port save failed: {error}"));
            }
        }
    }

    /// F64 UI: whether the preview store currently carries a non-blank API token. Uses the same
    /// blank rule as `api.rs::api_token_from_value`, so the card never claims a token is effective
    /// when only whitespace is stored. This is a *store* view only: `CLIPBOARD_RUNE_API_TOKEN` may
    /// still override it at serve time, which the card's description states explicitly.
    pub(crate) fn api_token_configured(&self) -> bool {
        self.settings
            .values
            .get(API_TOKEN_KEY, &serde_json::Value::Null)
            .as_str()
            .is_some_and(|token| !token.trim().is_empty())
    }

    /// F64 UI: the currently persisted fixed port, normalized through the same `0 = dynamic` rule
    /// as `api.rs::api_port_from_value`, so a hand-edited store cannot show a bogus value.
    pub(crate) fn api_port(&self) -> u16 {
        crate::api::api_port_from_value(self.settings.values.values.get(API_PORT_KEY))
    }

    /// F64 UI: start (or re-enter) a draft for the token field, seeded from the store. The editor
    /// is marked secure on every call so Rune renders bullets (no undo/copy/IME/A11Y leak) and
    /// pushes the secure flag into the state-owned `TextEdit`; re-entering the same id preserves
    /// in-progress typing, exactly like the other settings text fields.
    pub(crate) fn begin_api_token_edit(&mut self, current: &str) {
        self.settings
            .text_draft
            .begin(API_TOKEN_DRAFT_ID, current, true);
        self.settings.text_draft.editor_mut().set_secure(true);
    }

    /// F64 UI: start (or re-enter) a draft for the port field. Explicitly clears the secure flag
    /// so the port is never rendered as bullets after switching away from the token draft (the
    /// card shares one `text_draft` across both fields, keyed by draft id).
    pub(crate) fn begin_api_port_edit(&mut self, current: &str) {
        self.settings
            .text_draft
            .begin(API_PORT_DRAFT_ID, current, true);
        self.settings.text_draft.editor_mut().set_secure(false);
    }

    /// F64 UI: whether the shared draft editor is currently bound to the token field. The card
    /// uses this to render the reveal toggle only for the secret, never for the port draft.
    pub(crate) fn api_token_draft_active(&self) -> bool {
        self.settings.text_draft.active_id() == Some(API_TOKEN_DRAFT_ID)
    }

    /// F64 UI: whether the shared draft editor is currently bound to the port field.
    pub(crate) fn api_port_draft_active(&self) -> bool {
        self.settings.text_draft.active_id() == Some(API_PORT_DRAFT_ID)
    }

    /// F64 UI: abandon the active API draft. Used by the card's Cancel buttons so a typed-but-not-
    /// saved secret never lingers in the shared editor.
    pub(crate) fn cancel_api_draft(&mut self) {
        self.settings.cancel_text_edit();
    }

    /// F64 UI: whether the token draft is showing plaintext. Rune's `text_input` reads this from
    /// the bound `TextEdit` on the next render, so flipping it here changes the mask without any
    /// element-level override state.
    pub(crate) fn api_token_revealed(&self) -> bool {
        self.settings.text_draft.editor.is_revealed()
    }

    /// F64 UI: toggle the token draft's reveal flag. Other secure protections (no undo/copy/cut,
    /// no IME, redacted `Debug`, zeroized buffers) stay in force while revealed.
    pub(crate) fn toggle_api_token_reveal(&mut self) {
        let next = !self.api_token_revealed();
        self.settings.text_draft.editor.set_revealed(next);
    }
}
