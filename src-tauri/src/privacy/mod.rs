use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::config::ConfigStore;

/// Canonical list of password-manager / credential-vault application names.
///
/// Single source of truth consumed by `PrivacyConfig::default` as the seed
/// for the user-editable ignore list (`ignored_applications`), so the docs,
/// the settings UI, and capture behavior cannot drift apart. Sorted
/// alphabetically; matching is case-insensitive and name-normalized by
/// `state.rs`.
pub const PASSWORD_MANAGER_APPS: &[&str] = &[
    "1Password",
    "Apple Passwords",
    "Bitwarden",
    "Dashlane",
    "iCloud Keychain",
    "KeePass",
    "KeePassXC",
    "LastPass",
    "NordPass",
    "Windows Credential Manager",
];

pub fn default_password_manager_apps() -> Vec<String> {
    PASSWORD_MANAGER_APPS
        .iter()
        .map(|name| (*name).to_owned())
        .collect()
}

/// Why a captured text was classified as sensitive. Emitted as the optional
/// `sensitiveKind` field of a `capture-notice` so the user sees which rule
/// matched without revealing any captured text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SensitiveContentKind {
    CardNumber,
    ApiKey,
    Jwt,
    PrivateKey,
    Credential,
    Ssn,
    CustomPattern,
}

const SSN_SENSITIVE_PATTERN: &str = r"\b\d{3}-\d{2}-\d{4}\b";
const PASSWORD_SENSITIVE_PATTERN: &str =
    r#"(?i)\bpassword["']?\s*[=:]\s*(?:["'][^"'\s][^"']*["']|[^"'\s,}\]]+)"#;
const SECRET_SENSITIVE_PATTERN: &str =
    r#"(?i)\bsecret["']?\s*[=:]\s*(?:["'][^"'\s][^"']*["']|[^"'\s,}\]]+)"#;
const API_KEY_SENSITIVE_PATTERN: &str =
    r#"(?i)\bapi[_-]?key["']?\s*[=:]\s*(?:["'][^"'\s][^"']*["']|[^"'\s,}\]]+)"#;
const TOKEN_SENSITIVE_PATTERN: &str =
    r#"(?i)\btoken["']?\s*[=:]\s*(?:["'][^"'\s][^"']*["']|[^"'\s,}\]]+)"#;
// Uppercase PEM headers, including PGP `PRIVATE KEY BLOCK` and arbitrary key
// type words (RSA, EC, DSA, OPENSSH, ENCRYPTED, ...).
const PRIVATE_KEY_SENSITIVE_PATTERN: &str =
    r"-----BEGIN\s+(?:[A-Z0-9]+\s+)*PRIVATE\s+KEY(?:\s+BLOCK)?-----";

/// Default editable sensitive-content regex patterns. Luhn-validated card
/// numbers, common API key prefixes and JWTs are detected by the built-in
/// structured scanner instead of regexes, so they stay precise and always run.
pub const DEFAULT_SENSITIVE_PATTERNS: &[&str] = &[
    SSN_SENSITIVE_PATTERN,
    PASSWORD_SENSITIVE_PATTERN,
    SECRET_SENSITIVE_PATTERN,
    API_KEY_SENSITIVE_PATTERN,
    TOKEN_SENSITIVE_PATTERN,
    PRIVATE_KEY_SENSITIVE_PATTERN,
];

// Only exact untouched historical default lists are eligible for replacement.
// Partial, reordered, empty and custom lists remain user-owned.
pub(crate) const PREVIOUS_SENSITIVE_PATTERNS: &[&str] = &[
    r"\b\d{3}-\d{2}-\d{4}\b",
    r"\b\d{4}[ -]?\d{4}[ -]?\d{4}[ -]?\d{4}\b",
    r#"(?i)\bpassword["']?\s*[=:]\s*(?:["'][^"'\s][^"']*["']|[^"'\s,}\]]+)"#,
    r#"(?i)\bsecret["']?\s*[=:]\s*(?:["'][^"'\s][^"']*["']|[^"'\s,}\]]+)"#,
    r#"(?i)\bapi[_-]?key["']?\s*[=:]\s*(?:["'][^"'\s][^"']*["']|[^"'\s,}\]]+)"#,
    r#"(?i)\btoken["']?\s*[=:]\s*(?:["'][^"'\s][^"']*["']|[^"'\s,}\]]+)"#,
    r"-----BEGIN\s+(?:(?:RSA|EC|DSA|OPENSSH|ENCRYPTED)\s+)?PRIVATE\s+KEY-----",
];

pub(crate) const LEGACY_SENSITIVE_PATTERNS: &[&str] = &[
    r"\b\d{3}-\d{2}-\d{4}\b",
    r"\b\d{4}[ -]?\d{4}[ -]?\d{4}[ -]?\d{4}\b",
    r"\bpassword\s*[=:]\s*\S+",
    r"\bsecret\s*[=:]\s*\S+",
    r"\bapi[_-]?key\s*[=:]\s*\S+",
    r"\btoken\s*[=:]\s*\S+",
    r"-----BEGIN\s+(RSA|EC|DSA|OPENSSH)\s+PRIVATE\s+KEY-----",
];

fn builtin_pattern_kind(pattern: &str) -> SensitiveContentKind {
    if pattern == SSN_SENSITIVE_PATTERN {
        SensitiveContentKind::Ssn
    } else if pattern == PRIVATE_KEY_SENSITIVE_PATTERN {
        SensitiveContentKind::PrivateKey
    } else if [
        PASSWORD_SENSITIVE_PATTERN,
        SECRET_SENSITIVE_PATTERN,
        API_KEY_SENSITIVE_PATTERN,
        TOKEN_SENSITIVE_PATTERN,
    ]
    .contains(&pattern)
    {
        SensitiveContentKind::Credential
    } else {
        SensitiveContentKind::CustomPattern
    }
}

/// A compiled editable sensitive-content regex tagged with the reason reported
/// when it matches. Patterns equal to a current default rule keep their
/// specific reason; every other regex reports `customPattern`.
#[derive(Debug, Clone)]
pub struct SensitivePattern {
    regex: regex_lite::Regex,
    kind: SensitiveContentKind,
}

impl SensitivePattern {
    pub fn compile(pattern: &str) -> Result<Self, regex_lite::Error> {
        Ok(Self {
            regex: regex_lite::Regex::new(pattern)?,
            kind: builtin_pattern_kind(pattern),
        })
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.regex.is_match(text)
    }

    pub(crate) fn kind(&self) -> SensitiveContentKind {
        self.kind
    }
}

pub(crate) fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Runtime recording-pause flags shared by the privacy manager, capture
/// policy, worker, tray, and commands. Keeping one shared instance prevents
/// the timed deadline and one-shot skip from drifting between mirrors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PauseSnapshot {
    pub paused: bool,
    pub pause_until_ms: Option<u64>,
    pub skip_next_capture: bool,
}

#[derive(Debug, Default)]
pub(crate) struct PauseControl {
    state: Mutex<PauseSnapshot>,
}

impl PauseControl {
    fn lock(&self) -> std::sync::MutexGuard<'_, PauseSnapshot> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn snapshot(&self) -> PauseSnapshot {
        *self.lock()
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.lock().paused
    }

    /// Used by storage migration to temporarily stop capture and restore the
    /// previous flag without discarding an active timed deadline.
    pub(crate) fn set_paused_raw(&self, paused: bool) {
        self.lock().paused = paused;
    }

    pub(crate) fn pause_indefinitely(&self) {
        let mut state = self.lock();
        state.paused = true;
        state.pause_until_ms = None;
    }

    pub(crate) fn pause_until(&self, until_ms: u64) {
        let mut state = self.lock();
        state.paused = true;
        state.pause_until_ms = Some(until_ms);
    }

    pub(crate) fn resume(&self) {
        let mut state = self.lock();
        state.paused = false;
        state.pause_until_ms = None;
    }

    pub(crate) fn toggle(&self) -> bool {
        let mut state = self.lock();
        if state.paused {
            state.paused = false;
            state.pause_until_ms = None;
            false
        } else {
            state.paused = true;
            state.pause_until_ms = None;
            true
        }
    }

    pub(crate) fn set_skip_next_capture(&self, armed: bool) -> PauseSnapshot {
        let mut state = self.lock();
        state.skip_next_capture = armed;
        *state
    }

    pub(crate) fn take_skip_next_capture(&self) -> bool {
        let mut state = self.lock();
        std::mem::replace(&mut state.skip_next_capture, false)
    }
}

pub struct PrivacyManager {
    pause: Arc<PauseControl>,
    pub sensitive_patterns: Vec<SensitivePattern>,
}

impl Default for PrivacyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PrivacyManager {
    pub fn new() -> Self {
        let sensitive_patterns = DEFAULT_SENSITIVE_PATTERNS
            .iter()
            .filter_map(|pattern| SensitivePattern::compile(pattern).ok())
            .collect();
        Self {
            pause: Arc::new(PauseControl::default()),
            sensitive_patterns,
        }
    }

    pub(crate) fn pause_control(&self) -> Arc<PauseControl> {
        self.pause.clone()
    }

    pub(crate) fn pause_snapshot(&self) -> PauseSnapshot {
        self.pause.snapshot()
    }

    pub fn is_paused(&self) -> bool {
        self.pause.is_paused()
    }

    pub fn toggle_pause(&mut self) {
        self.pause.toggle();
    }

    pub(crate) fn pause_indefinitely(&mut self) {
        self.pause.pause_indefinitely();
    }

    pub(crate) fn pause_until(&mut self, until_ms: u64) {
        self.pause.pause_until(until_ms);
    }

    pub(crate) fn resume_pause(&mut self) {
        self.pause.resume();
    }

    pub(crate) fn set_skip_next_capture(&mut self, armed: bool) -> PauseSnapshot {
        self.pause.set_skip_next_capture(armed)
    }

    pub fn is_sensitive_content(&self, text: &str) -> bool {
        self.detect_sensitive_content(text).is_some()
    }

    /// Returns which rule matched so callers can show a reason without the
    /// matched text. Structured built-ins run before configured regexes.
    pub fn detect_sensitive_content(&self, text: &str) -> Option<SensitiveContentKind> {
        detect_sensitive_content(text, &self.sensitive_patterns)
    }

    pub fn sync_with_config(&mut self, config: &ConfigStore) {
        self.sensitive_patterns = compile_sensitive_patterns(config.sensitive_patterns());
        let paused = config.privacy_paused();
        let until = config.privacy_pause_until_ms();
        match (paused, until) {
            (true, Some(until)) if until > now_epoch_ms() => self.pause.pause_until(until),
            (true, Some(_)) | (false, _) => self.pause.resume(),
            (true, None) => self.pause.pause_indefinitely(),
        }
    }
}

/// Compiles the configured sensitive-content patterns, skipping (and loudly
/// reporting) entries that fail to parse so a silently ignored rule cannot
/// leave the user believing a pattern is protecting them.
pub(crate) fn compile_sensitive_patterns(patterns: &[String]) -> Vec<SensitivePattern> {
    let mut compiled = Vec::with_capacity(patterns.len());
    for pattern in patterns {
        match SensitivePattern::compile(pattern) {
            Ok(regex) => compiled.push(regex),
            Err(error) => {
                crate::log_warn!(
                    "[privacy] ignoring invalid sensitive pattern {pattern:?}: {error}"
                );
            }
        }
    }
    compiled
}

/// Detection order: built-in structured secrets, JWTs and Luhn card numbers,
/// then the editable regex list in order. Built-in checks always run, even
/// when the regex list is empty.
pub(crate) fn detect_sensitive_content(
    text: &str,
    patterns: &[SensitivePattern],
) -> Option<SensitiveContentKind> {
    if let Some(kind) = detect_structured_sensitive_content(text) {
        return Some(kind);
    }
    patterns
        .iter()
        .find(|pattern| pattern.is_match(text))
        .map(SensitivePattern::kind)
}

fn detect_structured_sensitive_content(text: &str) -> Option<SensitiveContentKind> {
    let bytes = text.as_bytes();
    // The shortest structured match is a 13-digit card number.
    if bytes.len() < 13 {
        return None;
    }
    let mut has_digit = false;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_digit() {
            has_digit = true;
            index += 1;
            continue;
        }
        if has_boundary_before(bytes, index) {
            match byte {
                b's' if match_openai_key(bytes, index) || match_stripe_key(bytes, index) => {
                    return Some(SensitiveContentKind::ApiKey);
                }
                b'r' if match_stripe_key(bytes, index) => {
                    return Some(SensitiveContentKind::ApiKey);
                }
                b'g' if match_github_token(bytes, index)
                    || match_github_pat(bytes, index)
                    || match_gitlab_token(bytes, index) =>
                {
                    return Some(SensitiveContentKind::ApiKey);
                }
                b'A' if match_aws_access_key(bytes, index)
                    || match_google_api_key(bytes, index) =>
                {
                    return Some(SensitiveContentKind::ApiKey);
                }
                b'x' if match_slack_token(bytes, index) => {
                    return Some(SensitiveContentKind::ApiKey);
                }
                b'e' if match_jwt(bytes, index) => {
                    return Some(SensitiveContentKind::Jwt);
                }
                _ => {}
            }
        }
        index += 1;
    }
    (has_digit && contains_card_number(bytes)).then_some(SensitiveContentKind::CardNumber)
}

// MARK: - Structured secret scanners

#[inline]
fn is_alnum(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
}

#[inline]
fn is_upper_alnum(byte: u8) -> bool {
    byte.is_ascii_uppercase() || byte.is_ascii_digit()
}

#[inline]
fn is_word_dash(byte: u8) -> bool {
    is_alnum(byte) || byte == b'_' || byte == b'-'
}

#[inline]
fn is_word_underscore(byte: u8) -> bool {
    is_alnum(byte) || byte == b'_'
}

#[inline]
fn is_alnum_dash(byte: u8) -> bool {
    is_alnum(byte) || byte == b'-'
}

/// Prefixes must follow the start of the text or a character outside
/// `[A-Za-z0-9_-]`, so identifiers such as `prefix_sk-...` do not match.
#[inline]
fn has_boundary_before(bytes: &[u8], index: usize) -> bool {
    index == 0 || !is_word_dash(bytes[index - 1])
}

/// `sk-[A-Za-z0-9_-]{20,}` (OpenAI, Anthropic and compatible providers).
fn match_openai_key(bytes: &[u8], start: usize) -> bool {
    if start + 23 > bytes.len() || bytes[start + 1] != b'k' || bytes[start + 2] != b'-' {
        return false;
    }
    (3..23).all(|offset| is_word_dash(bytes[start + offset]))
}

/// `[rs]k_(?:live|test)_[A-Za-z0-9]{16,}` (Stripe secret/restricted keys).
fn match_stripe_key(bytes: &[u8], start: usize) -> bool {
    if start + 24 > bytes.len()
        || bytes[start + 1] != b'k'
        || bytes[start + 2] != b'_'
        || bytes[start + 7] != b'_'
    {
        return false;
    }
    let mode = &bytes[start + 3..start + 7];
    if mode != b"live" && mode != b"test" {
        return false;
    }
    (8..24).all(|offset| is_alnum(bytes[start + offset]))
}

/// `gh[pousr]_[A-Za-z0-9]{36,}` (GitHub classic tokens).
fn match_github_token(bytes: &[u8], start: usize) -> bool {
    if start + 40 > bytes.len()
        || bytes[start + 1] != b'h'
        || bytes[start + 3] != b'_'
        || !matches!(bytes[start + 2], b'p' | b'o' | b'u' | b's' | b'r')
    {
        return false;
    }
    (4..40).all(|offset| is_alnum(bytes[start + offset]))
}

/// `github_pat_[A-Za-z0-9_]{22,}` (GitHub fine-grained PATs).
fn match_github_pat(bytes: &[u8], start: usize) -> bool {
    if start + 33 > bytes.len() || &bytes[start..start + 11] != b"github_pat_" {
        return false;
    }
    (11..33).all(|offset| is_word_underscore(bytes[start + offset]))
}

/// `glpat-[A-Za-z0-9_-]{20,}` (GitLab personal access tokens).
fn match_gitlab_token(bytes: &[u8], start: usize) -> bool {
    if start + 26 > bytes.len() || &bytes[start..start + 6] != b"glpat-" {
        return false;
    }
    (6..26).all(|offset| is_word_dash(bytes[start + offset]))
}

/// `(?:AKIA|ASIA)[A-Z0-9]{16}(?![A-Za-z0-9])` (AWS access key IDs).
fn match_aws_access_key(bytes: &[u8], start: usize) -> bool {
    if start + 20 > bytes.len()
        || bytes[start + 2] != b'I'
        || bytes[start + 3] != b'A'
        || !matches!(bytes[start + 1], b'K' | b'S')
    {
        return false;
    }
    if !(4..20).all(|offset| is_upper_alnum(bytes[start + offset])) {
        return false;
    }
    !bytes.get(start + 20).is_some_and(|byte| is_alnum(*byte))
}

/// `AIza[A-Za-z0-9_-]{35}(?![A-Za-z0-9_-])` (Google API keys).
fn match_google_api_key(bytes: &[u8], start: usize) -> bool {
    if start + 39 > bytes.len()
        || bytes[start + 1] != b'I'
        || bytes[start + 2] != b'z'
        || bytes[start + 3] != b'a'
    {
        return false;
    }
    if !(4..39).all(|offset| is_word_dash(bytes[start + offset])) {
        return false;
    }
    !bytes
        .get(start + 39)
        .is_some_and(|byte| is_word_dash(*byte))
}

/// `xox[abprs]-[A-Za-z0-9-]{10,}` (Slack tokens).
fn match_slack_token(bytes: &[u8], start: usize) -> bool {
    if start + 15 > bytes.len()
        || bytes[start + 1] != b'o'
        || bytes[start + 2] != b'x'
        || bytes[start + 4] != b'-'
        || !matches!(bytes[start + 3], b'a' | b'b' | b'p' | b'r' | b's')
    {
        return false;
    }
    (5..15).all(|offset| is_alnum_dash(bytes[start + offset]))
}

/// `eyJ[A-Za-z0-9_-]{5,}\.eyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]*` (JWT).
fn match_jwt(bytes: &[u8], start: usize) -> bool {
    if start + 18 > bytes.len() || &bytes[start..start + 3] != b"eyJ" {
        return false;
    }
    let header_start = start + 3;
    let mut position = header_start;
    while position < bytes.len() && is_word_dash(bytes[position]) {
        position += 1;
    }
    if position - header_start < 5
        || position + 4 > bytes.len()
        || &bytes[position..position + 4] != b".eyJ"
    {
        return false;
    }
    position += 4;
    let payload_start = position;
    while position < bytes.len() && is_word_dash(bytes[position]) {
        position += 1;
    }
    position - payload_start >= 5 && position < bytes.len() && bytes[position] == b'.'
}

/// Card numbers: 13-19 digits (single spaces/hyphens allowed between digits)
/// starting with a 3-6 issuer range and passing the Luhn checksum.
fn contains_card_number(bytes: &[u8]) -> bool {
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() || (index > 0 && bytes[index - 1].is_ascii_digit()) {
            index += 1;
            continue;
        }
        let mut digits = [0u8; 19];
        let mut ends = [0usize; 19];
        digits[0] = bytes[index] - b'0';
        ends[0] = index + 1;
        let mut count = 1usize;
        let mut position = index + 1;
        while count < 19 && position < bytes.len() {
            let next = bytes[position];
            if next.is_ascii_digit() {
                digits[count] = next - b'0';
                position += 1;
                ends[count] = position;
                count += 1;
            } else if (next == b' ' || next == b'-')
                && bytes
                    .get(position + 1)
                    .is_some_and(|byte| byte.is_ascii_digit())
            {
                digits[count] = bytes[position + 1] - b'0';
                position += 2;
                ends[count] = position;
                count += 1;
            } else {
                break;
            }
        }
        if count >= 13 {
            let mut len = count;
            while len >= 13 {
                let end = ends[len - 1];
                if end == bytes.len() || !bytes[end].is_ascii_digit() {
                    if (3..=6).contains(&digits[0]) && luhn_valid(&digits[..len]) {
                        return true;
                    }
                    break;
                }
                len -= 1;
            }
        }
        index += 1;
    }
    false
}

fn luhn_valid(digits: &[u8]) -> bool {
    let mut sum = 0u32;
    let mut double = false;
    for digit in digits.iter().rev() {
        let mut value = u32::from(*digit);
        if double {
            value *= 2;
            if value > 9 {
                value -= 9;
            }
        }
        sum += value;
        double = !double;
    }
    sum % 10 == 0
}

#[cfg(test)]
mod tests {
    use super::{
        PauseSnapshot, PrivacyManager, SensitiveContentKind, compile_sensitive_patterns,
        detect_sensitive_content, now_epoch_ms,
    };

    #[test]
    fn default_ignored_apps_include_apple_passwords_and_stay_sorted() {
        let apps = super::default_password_manager_apps();
        assert!(apps.iter().any(|app| app == "Apple Passwords"));
        let mut sorted = apps.clone();
        sorted.sort_by_key(|app| app.to_lowercase());
        assert_eq!(apps, sorted);
    }

    #[test]
    fn skips_invalid_patterns_without_dropping_valid_ones() {
        let patterns = vec![
            r"\btoken\s*[=:]\s*\S+".to_owned(),
            "(unclosed[".to_owned(),
            r"\bpassword\s*[=:]\s*\S+".to_owned(),
        ];
        let compiled = compile_sensitive_patterns(&patterns);
        assert_eq!(compiled.len(), 2);
        assert!(compiled.iter().any(|re| re.is_match("token: abc")));
        assert!(compiled.iter().any(|re| re.is_match("password=x")));
    }

    #[test]
    fn detects_luhn_valid_credit_card_numbers() {
        let manager = PrivacyManager::new();
        for text in [
            "card: 4111 1111 1111 1111",
            "卡号：6222-0212-3456-7894，有效期 12/28",
            "5500005555555559",
            "378282246310005",
            "订单附言 1234 4111 1111 1111 1111",
        ] {
            assert_eq!(
                manager.detect_sensitive_content(text),
                Some(SensitiveContentKind::CardNumber),
                "missed {text:?}"
            );
        }
        assert!(!manager.is_sensitive_content("hello world"));
    }

    #[test]
    fn ignores_numbers_that_fail_luhn_or_look_like_non_card_numbers() {
        let manager = PrivacyManager::new();
        for text in [
            // Luhn checksum fails.
            "card: 4111 1111 1111 1112",
            "legacy fixture 1234-5678-9012-3456",
            // Millisecond timestamps and order numbers are outside card ranges.
            "1793000000123",
            "订单号 2026103012345678",
            // Too short, too long, or a plain phone number.
            "4111 1111 1111",
            "41111111111111111111111",
            "电话 138 0013 8000",
            "4111--1111-1111-1111",
            "04111-1111-1111-1111",
        ] {
            assert_eq!(
                manager.detect_sensitive_content(text),
                None,
                "false positive {text:?}"
            );
        }
    }

    #[test]
    fn detects_common_api_key_prefixes_and_jwt_with_reasons() {
        let manager = PrivacyManager::new();
        let openai = format!("sk-{}", "a1".repeat(10));
        let stripe_restricted = format!("rk_test_{}", "Ab1".repeat(6));
        let github = format!("ghp_{}", "1234567890".repeat(4));
        let github_pat = format!("github_pat_{}", "1".repeat(22));
        let gitlab = format!("glpat-{}", "a".repeat(20));
        let aws = format!("AKIA{}", "IOSFODNN7EXAMPLE");
        let google = format!("AIza{}", "a".repeat(35));
        let slack = format!("xoxb-{}", "1".repeat(10));
        let jwt = format!("eyJ{}.eyJ{}.{}", "a".repeat(5), "b".repeat(5), "signature");
        for text in [
            format!("OPENAI_API_KEY={openai}"),
            format!("token: {openai}"),
            format!("sk_live_{}", "Ab".repeat(8)),
            stripe_restricted,
            format!("gho_{}", "1234567890".repeat(4)),
            github,
            github_pat,
            gitlab,
            format!("aws_access_key_id = {aws}"),
            google,
            slack,
            format!("xoxs-{}", "9".repeat(10)),
        ] {
            assert_eq!(
                manager.detect_sensitive_content(&text),
                Some(SensitiveContentKind::ApiKey),
                "missed {text:?}"
            );
        }
        assert_eq!(
            manager.detect_sensitive_content(&format!("Authorization: Bearer {jwt}")),
            Some(SensitiveContentKind::Jwt)
        );
    }

    #[test]
    fn ignores_ordinary_text_and_partial_key_like_fragments() {
        let manager = PrivacyManager::new();
        for text in [
            "ask-me-anything-about-this-project".to_owned(),
            "risk-assessment-template-2026-final".to_owned(),
            "-----BEGIN PUBLIC KEY-----".to_owned(),
            "AKIA 是一个前缀".to_owned(),
            "eyJ 开头的文字".to_owned(),
            "普通的一段话，没有任何密钥。".to_owned(),
            format!("prefix_sk-{}", "a".repeat(24)),
            format!("prefix-sk-{}", "a".repeat(24)),
            format!("sk-{}", "a".repeat(19)),
            format!("sk_live_{}", "a".repeat(15)),
            format!("ghx_{}", "a".repeat(36)),
            format!("AKIA{}", "A".repeat(17)),
            format!("AIza{}x", "a".repeat(35)),
            format!("xoxz-{}", "1".repeat(10)),
            format!("eyJ{}.eyJ{}.sig", "a".repeat(2), "b".repeat(5)),
        ] {
            assert_eq!(
                manager.detect_sensitive_content(&text),
                None,
                "false positive {text:?}"
            );
        }
    }

    #[test]
    fn built_in_structured_detection_runs_even_with_an_empty_pattern_list() {
        let mut manager = PrivacyManager::new();
        manager.sensitive_patterns.clear();
        assert_eq!(
            manager.detect_sensitive_content("4111 1111 1111 1111"),
            Some(SensitiveContentKind::CardNumber)
        );
        assert_eq!(
            manager.detect_sensitive_content(&format!("sk-{}", "a".repeat(20))),
            Some(SensitiveContentKind::ApiKey)
        );
        assert_eq!(
            manager.detect_sensitive_content(&format!(
                "eyJ{}.eyJ{}.sig",
                "a".repeat(5),
                "b".repeat(5)
            )),
            Some(SensitiveContentKind::Jwt)
        );
        // Editable regex rules are off, so their categories do not match.
        assert_eq!(manager.detect_sensitive_content("password=value"), None);
    }

    #[test]
    fn default_pattern_matches_report_their_rule_category() {
        let manager = PrivacyManager::new();
        assert_eq!(
            manager.detect_sensitive_content("123-45-6789"),
            Some(SensitiveContentKind::Ssn)
        );
        assert_eq!(
            manager.detect_sensitive_content("password=value"),
            Some(SensitiveContentKind::Credential)
        );
        assert_eq!(
            manager.detect_sensitive_content("-----BEGIN PGP PRIVATE KEY BLOCK-----"),
            Some(SensitiveContentKind::PrivateKey)
        );
        let custom = compile_sensitive_patterns(&["internal-id-\\d+".to_owned()]);
        assert_eq!(
            detect_sensitive_content("internal-id-42", &custom),
            Some(SensitiveContentKind::CustomPattern)
        );
    }

    #[test]
    fn detects_credential_patterns() {
        let manager = PrivacyManager::new();
        assert!(manager.is_sensitive_content("password=supersecret123"));
        assert!(manager.is_sensitive_content("api_key = abcdefgh"));
        assert!(manager.is_sensitive_content("token: eyJhbGciOiJIUzI1NiJ9"));
    }

    #[test]
    fn detects_private_key_patterns() {
        let manager = PrivacyManager::new();
        assert!(
            manager.is_sensitive_content("-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQE...")
        );
    }

    #[test]
    fn default_patterns_cover_structured_credentials_and_key_types() {
        let manager = PrivacyManager::new();
        for text in [
            "PASSWORD=synthetic",
            r#"{"password":"synthetic"}"#,
            r#"{"SECRET": "synthetic"}"#,
            r#"{"api_key": "synthetic"}"#,
            "'API-KEY': 'synthetic'",
            r#"{"token":"synthetic"}"#,
            "-----BEGIN PRIVATE KEY-----",
            "-----BEGIN ENCRYPTED PRIVATE KEY-----",
            "-----BEGIN EC PRIVATE KEY-----",
        ] {
            assert!(manager.is_sensitive_content(text), "missed {text:?}");
        }
    }

    #[test]
    fn default_patterns_keep_empty_values_and_ordinary_text() {
        let manager = PrivacyManager::new();
        for text in [
            r#"{"password":""}"#,
            r#"{"token": " "}"#,
            "password=",
            "tokenizer=ordinary",
            "The password field is required.",
            r#"{"name":"example","enabled":true}"#,
            "-----BEGIN PUBLIC KEY-----",
        ] {
            assert!(
                !manager.is_sensitive_content(text),
                "false positive {text:?}"
            );
        }
    }

    #[test]
    fn toggles_pause_state() {
        let mut manager = PrivacyManager::new();
        assert!(!manager.is_paused());
        manager.toggle_pause();
        assert!(manager.is_paused());
        manager.toggle_pause();
        assert!(!manager.is_paused());
    }

    #[test]
    fn pause_control_tracks_timed_pause_and_skip_next() {
        let mut manager = PrivacyManager::new();
        let control = manager.pause_control();
        assert_eq!(manager.pause_snapshot(), PauseSnapshot::default());

        manager.pause_until(1_700_000_000_000);
        assert!(control.is_paused());
        assert_eq!(
            control.snapshot(),
            PauseSnapshot {
                paused: true,
                pause_until_ms: Some(1_700_000_000_000),
                skip_next_capture: false,
            }
        );
        assert!(control.set_skip_next_capture(true).skip_next_capture);
        assert!(control.take_skip_next_capture());
        assert!(!control.take_skip_next_capture());

        manager.toggle_pause();
        assert_eq!(manager.pause_snapshot(), PauseSnapshot::default());
        assert!(!control.is_paused());
    }

    #[test]
    fn sync_with_config_applies_indefinite_timed_and_expired_pause() {
        let root = std::env::temp_dir().join(format!(
            "clipboard-privacy-pause-sync-{}",
            uuid::Uuid::new_v4()
        ));
        let mut store = crate::config::ConfigStore::load(&root).unwrap();
        let mut manager = PrivacyManager::new();

        store.set_privacy_pause(true, None).unwrap();
        manager.sync_with_config(&store);
        assert_eq!(
            manager.pause_snapshot(),
            PauseSnapshot {
                paused: true,
                pause_until_ms: None,
                skip_next_capture: false,
            }
        );

        let until = now_epoch_ms() + 60_000;
        store.set_privacy_pause(true, Some(until)).unwrap();
        manager.sync_with_config(&store);
        assert_eq!(
            manager.pause_snapshot(),
            PauseSnapshot {
                paused: true,
                pause_until_ms: Some(until),
                skip_next_capture: false,
            }
        );

        // Syncing does not discard a separately armed one-shot skip.
        manager.set_skip_next_capture(true);
        manager.sync_with_config(&store);
        assert!(manager.pause_snapshot().skip_next_capture);
        manager.set_skip_next_capture(false);

        let expired = now_epoch_ms().saturating_sub(1);
        store.set_privacy_pause(true, Some(expired)).unwrap();
        manager.sync_with_config(&store);
        assert_eq!(manager.pause_snapshot(), PauseSnapshot::default());

        store.set_privacy_pause(true, None).unwrap();
        manager.sync_with_config(&store);
        assert!(manager.is_paused());
        store.set_privacy_paused(false).unwrap();
        manager.sync_with_config(&store);
        assert_eq!(manager.pause_snapshot(), PauseSnapshot::default());

        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }
}
