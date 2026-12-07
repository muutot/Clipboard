//! Pure capture-gate decision rules for the Rune preview build (matrix F43/F45).
//!
//! This module reproduces the **decision layer** of the released build's
//! `CaptureState::reject_manual_text` (`src-tauri/src/state.rs:169-188`) as one
//! pure function: given a text snapshot and a [`CapturePolicy`] snapshot,
//! [`evaluate`] returns a [`CaptureVerdict`]. There is no clipboard access, no
//! config I/O, no shared lock or atomic, and no thread — the caller supplies
//! all policy values. Zero I/O; `regex-lite` is the sole dependency and is only
//! used by the opt-in regex mode.
//!
//! Short-circuit order is copied verbatim from `state.rs:175-188`:
//! `Paused` → `TooLarge` → `Sensitive` → `Allow`. The ceiling uses `text.len()`
//! (UTF-8 bytes), matching `state.rs:179` (`text.len() as u64 >
//! max_text_capture_bytes()`); equality is **allowed** because the release
//! compares with a strict `>`.
//!
//! ## Deliberate semantic difference: literal substring, not regex
//!
//! The release compiles each sensitive pattern with `regex_lite::Regex::new`
//! (`state.rs:25,33,61`; `src-tauri/src/privacy/mod.rs:31-39`) and matches with
//! regex semantics. This crate has no regex dependency
//! (`clipboard-core/Cargo.toml`), so [`evaluate`] approximates each pattern as
//! a **case-insensitive literal substring** (`to_lowercase().contains`). This
//! follows the degraded-approximation precedent set by `auto_tag.rs:13-18`:
//!
//! - regex metacharacters are matched literally — `\d{3}-\d{2}-\d{4}` does
//!   **not** match `123-45-6789`;
//! - matching here is always case-insensitive, while release regexes are
//!   case-sensitive unless authored with an inline `(?i)` flag;
//! - an empty pattern matches every text under substring semantics (an empty
//!   regex also matches everywhere in the release).
//!
//! Full regex parity is available opt-in via [`SensitiveMatchMode::Regex`],
//! which compiles the patterns with `regex_lite` exactly like the release.
//! The default stays [`SensitiveMatchMode::Literal`] so existing callers keep
//! the behavior documented below.
//!
//! ## Boundary: decision rule, not capture control
//!
//! This is the "判定规则" layer only. It does **not** pause or resume an OS
//! capture thread, intercept system clipboard events, read the system
//! clipboard, or detect the source application — those need the platform
//! capture layer and real-device verification (see
//! `dsh/rune-capture-pause-design.md` §4: "本机闭合的是判定规则，不是采集控制").
//! It also does not check `ignored_apps`: the release's manual path passes an
//! empty ignore list (`state.rs:182-186`), and source filtering stays F44's
//! separate job in `ignored_apps::is_ignored`.

/// How a policy's `sensitive_patterns` are matched against captured text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SensitiveMatchMode {
    /// Case-insensitive literal substring (the original preview behavior).
    /// Kept as the default so existing callers are unchanged.
    #[default]
    Literal,
    /// Full `regex_lite` regex semantics, case-sensitive, matching the release
    /// build's `regex_lite::Regex::new` (`state.rs:25,33,61`). Invalid patterns
    /// are skipped (fail-closed): they never match.
    Regex,
}

/// Snapshot of the privacy policy inputs consumed by [`evaluate`].
///
/// Plain caller-owned data: this module never reads config, settings, locks or
/// atomics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturePolicy {
    /// When true, every text is rejected before any other rule runs.
    pub paused: bool,
    /// Maximum accepted text size in **UTF-8 bytes** (release default 500_000).
    pub max_text_bytes: usize,
    /// Sensitive patterns, matched in declaration order; the first hit is
    /// reported. Matching follows `sensitive_mode`.
    pub sensitive_patterns: Vec<String>,
    /// Selects literal (default) or regex matching for `sensitive_patterns`.
    pub sensitive_mode: SensitiveMatchMode,
}

impl Default for CapturePolicy {
    fn default() -> Self {
        Self {
            paused: false,
            max_text_bytes: 500_000,
            sensitive_patterns: Vec::new(),
            sensitive_mode: SensitiveMatchMode::Literal,
        }
    }
}

/// Outcome of evaluating one text against a [`CapturePolicy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureVerdict {
    /// The text may be stored.
    Allow,
    /// Capture is paused; every text is rejected (`state.rs:176-178`).
    Paused,
    /// The text exceeds the byte ceiling; `bytes` is its actual UTF-8 length.
    TooLarge { bytes: usize },
    /// A sensitive pattern matched; `pattern` is the original first-hit string.
    Sensitive { pattern: String },
}

/// Evaluate `text` against a policy snapshot, short-circuiting in the release
/// order: paused → too large → sensitive → allow.
///
/// Zero I/O: no logging, no config access, no locks, no capture. In
/// [`SensitiveMatchMode::Literal`] mode (the default) no regex is compiled;
/// [`SensitiveMatchMode::Regex`] uses `regex-lite` with case-insensitivity off.
pub fn evaluate(text: &str, policy: &CapturePolicy) -> CaptureVerdict {
    if policy.paused {
        return CaptureVerdict::Paused;
    }

    let bytes = text.len();
    if bytes > policy.max_text_bytes {
        return CaptureVerdict::TooLarge { bytes };
    }

    let lowered = text.to_lowercase();
    for pattern in &policy.sensitive_patterns {
        let matched = match policy.sensitive_mode {
            SensitiveMatchMode::Literal => lowered.contains(&pattern.to_lowercase()),
            SensitiveMatchMode::Regex => match regex_lite::RegexBuilder::new(pattern)
                .case_insensitive(false)
                .build()
            {
                Ok(regex) => regex.is_match(text),
                Err(_) => false, // fail-closed: an invalid pattern never rejects
            },
        };
        if matched {
            return CaptureVerdict::Sensitive {
                pattern: pattern.clone(),
            };
        }
    }

    CaptureVerdict::Allow
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(paused: bool, max: usize, patterns: &[&str]) -> CapturePolicy {
        CapturePolicy {
            paused,
            max_text_bytes: max,
            sensitive_patterns: patterns.iter().map(|s| (*s).to_owned()).collect(),
            sensitive_mode: SensitiveMatchMode::Literal,
        }
    }

    fn regex_policy(patterns: &[&str]) -> CapturePolicy {
        CapturePolicy {
            sensitive_mode: SensitiveMatchMode::Regex,
            ..policy(false, 500_000, patterns)
        }
    }

    #[test]
    fn paused_rejects_everything() {
        let p = policy(true, 500_000, &[]);
        assert_eq!(evaluate("ordinary text", &p), CaptureVerdict::Paused);
        // Even empty, otherwise-allowed text is rejected while paused.
        assert_eq!(evaluate("", &p), CaptureVerdict::Paused);
    }

    #[test]
    fn byte_ceiling_boundary_is_strictly_greater() {
        let p = policy(false, 500_000, &[]);
        assert_eq!(evaluate(&"a".repeat(499_999), &p), CaptureVerdict::Allow);
        assert_eq!(evaluate(&"a".repeat(500_000), &p), CaptureVerdict::Allow);
        assert_eq!(
            evaluate(&"a".repeat(500_001), &p),
            CaptureVerdict::TooLarge { bytes: 500_001 }
        );
    }

    #[test]
    fn sensitive_pattern_hit_and_miss() {
        let p = policy(false, 500_000, &["password", "SECRET"]);
        assert_eq!(
            evaluate("my PASSWORD is hidden", &p),
            CaptureVerdict::Sensitive {
                pattern: "password".to_owned()
            }
        );
        assert_eq!(
            evaluate("a secret value", &p),
            CaptureVerdict::Sensitive {
                pattern: "SECRET".to_owned()
            }
        );
        assert_eq!(evaluate("nothing to see here", &p), CaptureVerdict::Allow);
    }

    #[test]
    fn first_matching_pattern_is_reported() {
        let p = policy(false, 500_000, &["secret", "PASSWORD"]);
        assert_eq!(
            evaluate("password and secret", &p),
            CaptureVerdict::Sensitive {
                pattern: "secret".to_owned()
            }
        );
    }

    #[test]
    fn chinese_text_counts_utf8_bytes_not_chars() {
        let text = "中文"; // 2 chars, 6 UTF-8 bytes
        assert_eq!(text.len(), 6);
        assert_eq!(
            evaluate(text, &policy(false, 5, &[])),
            CaptureVerdict::TooLarge { bytes: 6 }
        );
        assert_eq!(
            evaluate(text, &policy(false, 6, &[])),
            CaptureVerdict::Allow
        );
    }

    #[test]
    fn short_circuit_order_is_paused_then_size_then_sensitive() {
        // Paused wins over both oversize and sensitive.
        let p = policy(true, 1, &["secret"]);
        assert_eq!(evaluate("secret secret secret", &p), CaptureVerdict::Paused);
        // Oversize wins over sensitive when not paused.
        let p = policy(false, 1, &["secret"]);
        assert_eq!(
            evaluate("secret secret", &p), // 13 bytes > 1
            CaptureVerdict::TooLarge { bytes: 13 }
        );
    }

    #[test]
    fn default_policy_is_unpaused_with_empty_patterns_and_500k_ceiling() {
        let p = CapturePolicy::default();
        assert!(!p.paused);
        assert_eq!(p.max_text_bytes, 500_000);
        assert!(p.sensitive_patterns.is_empty());
        assert_eq!(evaluate("hello", &p), CaptureVerdict::Allow);
        assert_eq!(
            evaluate(&"a".repeat(500_001), &p),
            CaptureVerdict::TooLarge { bytes: 500_001 }
        );
    }

    #[test]
    fn regex_metacharacters_are_matched_literally() {
        // Deliberate degraded semantics: this crate has no regex engine.
        let p = policy(false, 500_000, &[r"\d{3}-\d{2}-\d{4}"]);
        assert_eq!(evaluate("SSN 123-45-6789", &p), CaptureVerdict::Allow);
        assert_eq!(
            evaluate(r"literal \d{3}-\d{2}-\d{4} here", &p),
            CaptureVerdict::Sensitive {
                pattern: r"\d{3}-\d{2}-\d{4}".to_owned()
            }
        );
    }

    #[test]
    fn empty_pattern_matches_every_text() {
        let p = policy(false, 500_000, &[""]);
        assert_eq!(
            evaluate("anything", &p),
            CaptureVerdict::Sensitive {
                pattern: String::new()
            }
        );
    }

    #[test]
    fn regex_mode_uses_full_regex_semantics() {
        let p = regex_policy(&[r"\d{3}-\d{2}-\d{4}", r"TODO|FIXME"]);
        // Regex metacharacters are active in Regex mode (the Literal mode test
        // above proves they are not in the default mode).
        assert_eq!(
            evaluate("SSN 123-45-6789", &p),
            CaptureVerdict::Sensitive {
                pattern: r"\d{3}-\d{2}-\d{4}".to_owned()
            }
        );
        assert_eq!(
            evaluate("FIXME later", &p),
            CaptureVerdict::Sensitive {
                pattern: r"TODO|FIXME".to_owned()
            }
        );
        assert_eq!(evaluate("nothing relevant", &p), CaptureVerdict::Allow);
    }

    #[test]
    fn regex_mode_is_case_sensitive() {
        let p = regex_policy(&["SECRET"]);
        assert_eq!(
            evaluate("my SECRET is hidden", &p),
            CaptureVerdict::Sensitive {
                pattern: "SECRET".to_owned()
            }
        );
        assert_eq!(evaluate("my secret is hidden", &p), CaptureVerdict::Allow);
        // Inline (?i) restores case-insensitivity, exactly like the release.
        let p = regex_policy(&["(?i)SECRET"]);
        assert_eq!(
            evaluate("my secret is hidden", &p),
            CaptureVerdict::Sensitive {
                pattern: "(?i)SECRET".to_owned()
            }
        );
    }

    #[test]
    fn regex_mode_skips_invalid_patterns_fail_closed() {
        let p = regex_policy(&[r"([", r"valid"]);
        // The broken pattern never panics and never rejects; the valid one after it still fires.
        assert_eq!(
            evaluate("this is valid text", &p),
            CaptureVerdict::Sensitive {
                pattern: "valid".to_owned()
            }
        );
        let all_bad = regex_policy(&[r"[", r"("]);
        assert_eq!(evaluate("anything", &all_bad), CaptureVerdict::Allow);
    }
}
