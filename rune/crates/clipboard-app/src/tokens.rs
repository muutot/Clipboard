//! ADR-01's token layer: the full set of `src/app.css` custom properties as data.
//!
//! M0's `palette.rs` painted a subset. This module is the M3 replacement: every `--*` variable in
//! `app.css` (45 names) is an overridable token, so a theme pack (ADR-08) is a JSON object of
//! token names to values. No CSS engine is involved; a token either resolves to a `Color` or to
//! a number/string the view interprets.
//!
//! Values are the `:root` (light) and dark-block defaults from `src/app.css`. Keeping them here
//! is deliberate: the Rune build must not read CSS, and the released build keeps its own copy.
//! `tests::app_css_and_tokens_agree` fails if a variable is added to `app.css` without a token.
//!
//! M3 lands the full token set and theme-pack API ahead of the view migration: the rendering
//! path still consumes `palette::Palette`, so these items are exercised by unit tests until the
//! view switches over. Keep the allow scoped to this module rather than the whole crate.
//!
//! Contract-parity note (2026-12-09): all nine `NumberTokens` fields now drive a real rendered
//! surface. The last two to be wired were `font_size_base` (drives the `HistoryList` empty-state
//! main line in `view::list::history_list`, matching `HistoryList.svelte:262`) and `font_size_tiny`
//! (drives the `OnboardingOverlay` eyebrow and step progress in `view::onboarding_overlay`,
//! matching `OnboardingOverlay.svelte:179/:275`). Both use `sized()` so only `size` follows the
//! token, preserving the semantic weight/family and line box. The full binding set:
//! `font_size_secondary` (list meta line), `font_size_card_title`/`font_size_card_preview` (list
//! row title/preview), `density` (virtual row height), `font_size_search`
//! (`view::search::search_input_style`), `font_size_small` ("History" heading in
//! `view::list::history_list`), `radius_panel` (history row/card corner in
//! `view::list::history_row`, the released runtime `--cbr: 5px` (the CSS `7px` is only the no-prop fallback).
//! The three other hardcoded 7pt corners live in different widgets and stay untouched to avoid
//! semantic drift; closing those is out of scope for the "card corner" item.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;

use rune::Color;
use rune::color::hex;
use serde::{Deserialize, Serialize};

/// Colour tokens. Names mirror `src/app.css` without the leading `--`.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorTokens {
    pub accent: Color,
    pub bg_app: Color,
    pub bg_settings: Color,
    pub border_color: Color,
    pub border_subtle: Color,
    pub card_bg: Color,
    pub danger_color: Color,
    pub favorite_color: Color,
    pub hover_bg: Color,
    pub input_bg: Color,
    pub placeholder_color: Color,
    pub scrollbar_color: Color,
    pub selection_color: Color,
    pub statusbar_bg: Color,
    pub success_color: Color,
    pub surface_bg: Color,
    pub text_faint: Color,
    pub text_muted: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub warning_color: Color,
    pub code_attr: Color,
    pub code_bg: Color,
    pub code_comment: Color,
    pub code_fg: Color,
    pub code_function: Color,
    pub code_gutter_bg: Color,
    pub code_heading: Color,
    pub code_keyword: Color,
    pub code_line_number: Color,
    pub code_meta: Color,
    pub code_number: Color,
    pub code_string: Color,
    pub code_tag: Color,
    pub code_type: Color,
    pub code_variable: Color,
}

impl ColorTokens {
    pub fn light() -> Self {
        let light = |name: &str| hex(name).expect("literal colour from app.css");
        Self {
            accent: light("#1a6ae8"),
            bg_app: light("#f8f8f9"),
            bg_settings: light("#f7f8fa"),
            border_color: light("#cccccc"),
            border_subtle: light("#dddddd"),
            card_bg: light("#ffffff"),
            danger_color: light("#d32f2f"),
            favorite_color: light("#f5c842"),
            hover_bg: light("#e0e0e0"),
            input_bg: light("#f0f0f0"),
            placeholder_color: light("#aaaaaa"),
            scrollbar_color: light("#aaaaaa"),
            selection_color: light("#1a73e8"),
            statusbar_bg: light("#e8e8e8"),
            success_color: light("#388e3c"),
            surface_bg: light("#ffffff"),
            text_faint: light("#999999"),
            text_muted: light("#666666"),
            text_primary: light("#1a1a1a"),
            text_secondary: light("#444444"),
            warning_color: light("#f9a825"),
            // Light code palette from app.css.
            code_attr: light("#9cdcfe"),
            code_bg: light("#f0f0f0"),
            code_comment: light("#6a9955"),
            code_fg: light("#1a1a1a"),
            code_function: light("#dcdcaa"),
            code_gutter_bg: light("#e8e8e8"),
            code_heading: light("#569cd6"),
            code_keyword: light("#569cd6"),
            code_line_number: light("#999999"),
            code_meta: light("#c586c0"),
            code_number: light("#b5cea8"),
            code_string: light("#ce9178"),
            code_tag: light("#569cd6"),
            code_type: light("#4ec9b0"),
            code_variable: light("#9cdcfe"),
        }
    }

    pub fn dark() -> Self {
        let dark = |name: &str| hex(name).expect("literal colour from app.css");
        Self {
            accent: dark("#2576f8"),
            bg_app: dark("#1b1b1b"),
            bg_settings: dark("#1b1b1b"),
            border_color: dark("#3a3a3a"),
            border_subtle: dark("#292929"),
            card_bg: dark("#1e1e1e"),
            danger_color: dark("#e85d5d"),
            favorite_color: dark("#f5c842"),
            hover_bg: dark("#2c2c2c"),
            input_bg: dark("#1a1a1a"),
            placeholder_color: dark("#6e6e6e"),
            scrollbar_color: dark("#858585"),
            selection_color: dark("#4c8dff"),
            statusbar_bg: dark("#181818"),
            success_color: dark("#51b96b"),
            surface_bg: dark("#1e1e1e"),
            text_faint: dark("#6e6e6e"),
            text_muted: dark("#999999"),
            text_primary: dark("#f5f5f5"),
            text_secondary: dark("#b2b2b2"),
            warning_color: dark("#e2c05d"),
            code_attr: dark("#9cdcfe"),
            code_bg: dark("#1e1e1e"),
            code_comment: dark("#6a9955"),
            code_fg: dark("#d4d4d4"),
            code_function: dark("#dcdcaa"),
            code_gutter_bg: dark("#252526"),
            code_heading: dark("#569cd6"),
            code_keyword: dark("#c586c0"),
            code_line_number: dark("#858585"),
            code_meta: dark("#c586c0"),
            code_number: dark("#b5cea8"),
            code_string: dark("#ce9178"),
            code_tag: dark("#569cd6"),
            code_type: dark("#4ec9b0"),
            code_variable: dark("#9cdcfe"),
        }
    }

    /// Applies a theme-pack override map (e.g. `{"accent":"#ff0000","bg-app":"#101010"}`).
    /// Unknown token names are ignored so a pack written for a newer build still loads.
    pub fn apply(&mut self, overrides: &BTreeMap<String, String>) -> Result<(), TokenError> {
        for (name, value) in overrides {
            if let Some(color) = self.set(name, value)? {
                let _ = color;
            }
        }
        Ok(())
    }

    fn set(&mut self, name: &str, value: &str) -> Result<Option<Color>, TokenError> {
        let color = parse_color(value)?;
        let target = match name {
            "accent" => &mut self.accent,
            "bg-app" => &mut self.bg_app,
            "bg-settings" => &mut self.bg_settings,
            "border-color" => &mut self.border_color,
            "border-subtle" => &mut self.border_subtle,
            "card-bg" => &mut self.card_bg,
            "danger-color" => &mut self.danger_color,
            "favorite-color" => &mut self.favorite_color,
            "hover-bg" => &mut self.hover_bg,
            "input-bg" => &mut self.input_bg,
            "placeholder-color" => &mut self.placeholder_color,
            "scrollbar-color" => &mut self.scrollbar_color,
            "selection-color" => &mut self.selection_color,
            "statusbar-bg" => &mut self.statusbar_bg,
            "success-color" => &mut self.success_color,
            "surface-bg" => &mut self.surface_bg,
            "text-faint" => &mut self.text_faint,
            "text-muted" => &mut self.text_muted,
            "text-primary" => &mut self.text_primary,
            "text-secondary" => &mut self.text_secondary,
            "warning-color" => &mut self.warning_color,
            "code-attr" => &mut self.code_attr,
            "code-bg" => &mut self.code_bg,
            "code-comment" => &mut self.code_comment,
            "code-fg" => &mut self.code_fg,
            "code-function" => &mut self.code_function,
            "code-gutter-bg" => &mut self.code_gutter_bg,
            "code-heading" => &mut self.code_heading,
            "code-keyword" => &mut self.code_keyword,
            "code-line-number" => &mut self.code_line_number,
            "code-meta" => &mut self.code_meta,
            "code-number" => &mut self.code_number,
            "code-string" => &mut self.code_string,
            "code-tag" => &mut self.code_tag,
            "code-type" => &mut self.code_type,
            "code-variable" => &mut self.code_variable,
            _ => return Ok(None), // unknown token: harmless, theme pack may be newer
        };
        *target = color;
        Ok(Some(color))
    }
}

/// Non-colour tokens M3 needs: font sizes (`src/app.css` `--font-size-*`) and density knobs
/// introduced by ADR-01. Values are points, not CSS pixels; the view converts with its scale.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberTokens {
    /// General UI/body size in points. Drives the `HistoryList` empty-state main line in
    /// `view::list::history_list`; the 14.0 default matches `src/app.css` `--font-size-base: 14px`,
    /// so an uncustomised pack renders exactly as before.
    pub font_size_base: f32,
    /// Search-input font size in points. Drives `view::search::search_input_style`; the 20.0
    /// default matches both the released `SearchHeader.svelte` 20px input and the `font.search`
    /// inventory default, so an uncustomised pack renders exactly as before.
    pub font_size_search: f32,
    pub font_size_secondary: f32,
    /// Smallest-note size in points. Drives the `OnboardingOverlay` eyebrow and step progress in
    /// `view::onboarding_overlay`; the 10.0 default matches `src/app.css` `--font-size-tiny: 10px`.
    pub font_size_tiny: f32,
    pub font_size_card_title: f32,
    pub font_size_card_preview: f32,
    /// "Small text" size in points. Drives the `History` section heading in
    /// `view::list::history_list`; the 12.0 default matches `src/app.css`
    /// `--font-size-small: calc(--font-size-secondary + 1px)` (11 + 1).
    pub font_size_small: f32,
    /// Extra padding multiplier applied to cards/rows; 1.0 is the released default.
    pub density: f32,
    /// Panel corner radius in points. Drives the history row/card corner in
    /// `view::list::history_row` (both the visible corner and its matching clip), so a theme pack
    /// can restyle the card corner. The 5.0 default matches the released Tauri runtime
    /// `--cbr: 5px` (`ClipboardCard.svelte:132` prop default injected at :619); the CSS `7px` in
    /// `border-radius: var(--cbr, 7px)` (:813) is only the no-prop fallback, not the shipped value.
    pub radius_panel: f32,
}

impl Default for NumberTokens {
    fn default() -> Self {
        Self {
            font_size_base: 14.0,
            font_size_search: 20.0,
            font_size_secondary: 11.0,
            font_size_tiny: 10.0,
            font_size_card_title: 13.0,
            font_size_card_preview: 11.0,
            font_size_small: 12.0,
            density: 1.0,
            radius_panel: 5.0,
        }
    }
}

impl NumberTokens {
    /// Applies a numeric override map. Unknown names are ignored; out-of-range values are
    /// rejected so a theme pack cannot make text invisible or a panel unusable.
    pub fn apply(&mut self, overrides: &BTreeMap<String, f32>) -> Result<(), TokenError> {
        for (name, value) in overrides {
            let target = match name.as_str() {
                "font-size-base" => &mut self.font_size_base,
                "font-size-search" => &mut self.font_size_search,
                "font-size-secondary" => &mut self.font_size_secondary,
                "font-size-tiny" => &mut self.font_size_tiny,
                "font-size-cardTitle" => &mut self.font_size_card_title,
                "font-size-cardPreview" => &mut self.font_size_card_preview,
                "font-size-small" => &mut self.font_size_small,
                "density" => &mut self.density,
                "radius-panel" => &mut self.radius_panel,
                _ => continue,
            };
            if !value.is_finite() || *value <= 0.0 {
                return Err(TokenError::InvalidNumber(name.clone()));
            }
            *target = *value;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenError {
    InvalidColor(String),
    InvalidNumber(String),
    Io(String),
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidColor(value) => write!(f, "invalid colour: {value}"),
            Self::InvalidNumber(name) => write!(f, "invalid number for token {name}"),
            Self::Io(reason) => write!(f, "theme pack I/O failed: {reason}"),
        }
    }
}

impl std::error::Error for TokenError {}

fn parse_color(value: &str) -> Result<Color, TokenError> {
    let value = value.trim();
    if !(value.starts_with('#') && (value.len() == 7 || value.len() == 9)) {
        return Err(TokenError::InvalidColor(value.into()));
    }
    hex(value).ok_or_else(|| TokenError::InvalidColor(value.into()))
}

/// A theme pack file: ADR-08/09. Colours and non-colour numbers are both overridable; M3 needs
/// font sizes and density, so shipping a pack with only colours would leave those settings dead.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ThemePack {
    pub name: String,
    #[serde(default)]
    pub colors: BTreeMap<String, String>,
    #[serde(default)]
    pub numbers: BTreeMap<String, f32>,
}

impl ThemePack {
    pub fn load(path: &Path) -> Result<Self, TokenError> {
        let bytes = std::fs::read(path).map_err(|error| TokenError::Io(error.to_string()))?;
        serde_json::from_slice(&bytes).map_err(|error| TokenError::Io(error.to_string()))
    }

    pub fn save(&self, path: &Path) -> Result<(), TokenError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| TokenError::Io(error.to_string()))?;
        }
        let bytes =
            serde_json::to_vec_pretty(self).map_err(|error| TokenError::Io(error.to_string()))?;
        std::fs::write(path, bytes).map_err(|error| TokenError::Io(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_css_and_tokens_agree() {
        // From rune/crates/clipboard-app/src/ up four levels reaches the repo root.
        let css = include_str!("../../../../src/app.css");
        let names: std::collections::BTreeSet<String> = css
            .lines()
            .filter_map(|line| {
                let trimmed = line.trim_start();
                let definition = trimmed.strip_prefix("--")?;
                let (name, _) = definition.split_once(':')?;
                let name = name.trim();
                // A `var(--token, fallback)` continuation line can start with `--`, but it is
                // not a definition: the name carries a trailing comma and no `:` after it.
                if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    return None;
                }
                Some(name.to_owned())
            })
            .collect();
        let color_names = [
            "accent",
            "bg-app",
            "bg-settings",
            "border-color",
            "border-subtle",
            "card-bg",
            "danger-color",
            "favorite-color",
            "hover-bg",
            "input-bg",
            "placeholder-color",
            "scrollbar-color",
            "selection-color",
            "statusbar-bg",
            "success-color",
            "surface-bg",
            "text-faint",
            "text-muted",
            "text-primary",
            "text-secondary",
            "warning-color",
            "code-attr",
            "code-bg",
            "code-comment",
            "code-fg",
            "code-function",
            "code-gutter-bg",
            "code-heading",
            "code-keyword",
            "code-line-number",
            "code-meta",
            "code-number",
            "code-string",
            "code-tag",
            "code-type",
            "code-variable",
        ];
        for name in color_names {
            assert!(names.contains(name), "app.css no longer defines --{name}");
        }
        assert_eq!(
            names.len(),
            45,
            "app.css gained or lost a variable; update the token set"
        );
    }

    #[test]
    fn theme_pack_overrides_only_named_color_tokens() {
        let mut tokens = ColorTokens::dark();
        let mut overrides = BTreeMap::new();
        overrides.insert("accent".to_owned(), "#ff0000".to_owned());
        overrides.insert("future-token".to_owned(), "#00ff00".to_owned());
        tokens.apply(&overrides).expect("apply");
        assert_eq!(tokens.accent, hex("#ff0000").expect("literal"));
        assert_eq!(
            tokens.bg_app,
            ColorTokens::dark().bg_app,
            "unrelated token unchanged"
        );
    }

    #[test]
    fn invalid_colors_are_rejected_instead_of_silently_defaulting() {
        let mut tokens = ColorTokens::light();
        let mut overrides = BTreeMap::new();
        overrides.insert("accent".to_owned(), "red".to_owned());
        assert!(matches!(
            tokens.apply(&overrides),
            Err(TokenError::InvalidColor(_))
        ));
    }

    #[test]
    fn number_tokens_apply_font_size_and_density_and_reject_bad_values() {
        let mut numbers = NumberTokens::default();
        let mut overrides = BTreeMap::new();
        overrides.insert("font-size-base".to_owned(), 18.0);
        overrides.insert("density".to_owned(), 1.2);
        numbers.apply(&overrides).expect("apply");
        assert_eq!(numbers.font_size_base, 18.0);
        assert_eq!(numbers.density, 1.2);

        overrides.insert("density".to_owned(), 0.0);
        assert!(matches!(
            numbers.apply(&overrides),
            Err(TokenError::InvalidNumber(_))
        ));
    }

    /// F50 last mile: `font-size-base` now drives a real render surface, so pin the same
    /// finite/positive gate and pack round trip the other consumed number tokens already have.
    #[test]
    fn number_tokens_applies_font_size_base_and_round_trips_through_a_pack() {
        let mut overrides = BTreeMap::new();
        overrides.insert("font-size-base".to_owned(), 18.0);
        let mut applied = NumberTokens::default();
        applied.apply(&overrides).expect("apply");
        assert_eq!(applied.font_size_base, 18.0);
        assert_eq!(applied.font_size_tiny, 10.0, "unrelated token unchanged");

        let pack = ThemePack {
            name: "base".into(),
            colors: BTreeMap::new(),
            numbers: overrides,
        };
        let json = serde_json::to_string(&pack).expect("serialize");
        let loaded: ThemePack = serde_json::from_str(&json).expect("deserialize");
        let mut restored = NumberTokens::default();
        restored.apply(&loaded.numbers).expect("apply loaded pack");
        assert_eq!(restored.font_size_base, 18.0);

        for bad in [0.0, -3.0, f32::INFINITY, f32::NAN] {
            let mut candidate = BTreeMap::new();
            candidate.insert("font-size-base".to_owned(), bad);
            assert!(
                matches!(applied.apply(&candidate), Err(TokenError::InvalidNumber(_))),
                "font-size-base={bad} must be rejected"
            );
            assert_eq!(applied.font_size_base, 18.0, "bad value must not overwrite");
        }
    }

    /// F50 last mile: `font-size-tiny` now drives the onboarding eyebrow/progress, so pin the
    /// same finite/positive gate and pack round trip as `font-size-base`.
    #[test]
    fn number_tokens_applies_font_size_tiny_and_round_trips_through_a_pack() {
        let mut overrides = BTreeMap::new();
        overrides.insert("font-size-tiny".to_owned(), 16.0);
        let mut applied = NumberTokens::default();
        applied.apply(&overrides).expect("apply");
        assert_eq!(applied.font_size_tiny, 16.0);
        assert_eq!(applied.font_size_base, 14.0, "unrelated token unchanged");

        let pack = ThemePack {
            name: "tiny".into(),
            colors: BTreeMap::new(),
            numbers: overrides,
        };
        let json = serde_json::to_string(&pack).expect("serialize");
        let loaded: ThemePack = serde_json::from_str(&json).expect("deserialize");
        let mut restored = NumberTokens::default();
        restored.apply(&loaded.numbers).expect("apply loaded pack");
        assert_eq!(restored.font_size_tiny, 16.0);

        for bad in [0.0, -3.0, f32::INFINITY, f32::NAN] {
            let mut candidate = BTreeMap::new();
            candidate.insert("font-size-tiny".to_owned(), bad);
            assert!(
                matches!(applied.apply(&candidate), Err(TokenError::InvalidNumber(_))),
                "font-size-tiny={bad} must be rejected"
            );
            assert_eq!(applied.font_size_tiny, 16.0, "bad value must not overwrite");
        }
    }

    #[test]
    fn font_size_search_default_matches_released_search_header() {
        // SearchHeader.svelte paints a 20px input, the font.search inventory default is 20, and
        // the old Rune style hardcoded 20.0. An uncustomised pack must render byte-for-byte as
        // before — not inherit font_size_base's 14.0.
        assert_eq!(NumberTokens::default().font_size_search, 20.0);
    }

    #[test]
    fn number_tokens_applies_font_size_search_and_round_trips_through_a_pack() {
        let mut numbers = NumberTokens::default();
        let mut overrides = BTreeMap::new();
        overrides.insert("font-size-search".to_owned(), 24.0);
        numbers.apply(&overrides).expect("apply");
        assert_eq!(numbers.font_size_search, 24.0);
        assert_eq!(numbers.font_size_base, 14.0, "unrelated token unchanged");

        // The exact apply key survives a ThemePack serialize/deserialize round trip.
        let pack = ThemePack {
            name: "search".into(),
            colors: BTreeMap::new(),
            numbers: overrides,
        };
        let json = serde_json::to_string(&pack).expect("serialize");
        let loaded: ThemePack = serde_json::from_str(&json).expect("deserialize");
        let mut applied = NumberTokens::default();
        applied.apply(&loaded.numbers).expect("apply loaded pack");
        assert_eq!(applied.font_size_search, 24.0);

        // Same finite/positive gate as every other number token: a bad value never overwrites.
        let mut bad = BTreeMap::new();
        bad.insert("font-size-search".to_owned(), 0.0);
        assert!(matches!(
            applied.apply(&bad),
            Err(TokenError::InvalidNumber(_))
        ));
        assert_eq!(applied.font_size_search, 24.0);
    }

    #[test]
    fn font_size_small_default_matches_app_css_secondary_plus_one() {
        // src/app.css: `--font-size-small: calc(var(--font-size-secondary, 11px) + 1px)`.
        // An uncustomised pack must keep the released 11 + 1 = 12pt heading text.
        assert_eq!(NumberTokens::default().font_size_small, 12.0);
    }

    #[test]
    fn number_tokens_applies_font_size_small_and_round_trips_through_a_pack() {
        let mut numbers = NumberTokens::default();
        let mut overrides = BTreeMap::new();
        overrides.insert("font-size-small".to_owned(), 15.0);
        numbers.apply(&overrides).expect("apply");
        assert_eq!(numbers.font_size_small, 15.0);
        assert_eq!(
            numbers.font_size_secondary, 11.0,
            "unrelated token unchanged"
        );

        let pack = ThemePack {
            name: "small".into(),
            colors: BTreeMap::new(),
            numbers: overrides,
        };
        let json = serde_json::to_string(&pack).expect("serialize");
        let loaded: ThemePack = serde_json::from_str(&json).expect("deserialize");
        let mut applied = NumberTokens::default();
        applied.apply(&loaded.numbers).expect("apply loaded pack");
        assert_eq!(applied.font_size_small, 15.0);

        // Same finite/positive gate as every other number token: a bad value never overwrites.
        let mut bad = BTreeMap::new();
        bad.insert("font-size-small".to_owned(), 0.0);
        assert!(matches!(
            applied.apply(&bad),
            Err(TokenError::InvalidNumber(_))
        ));
        assert_eq!(applied.font_size_small, 15.0);
    }

    #[test]
    fn radius_panel_default_matches_tauri_5px_card_radius() {
        // Locked at 5.0 so the default card corner agrees with the released Tauri runtime
        // `--cbr: 5px` (prop default at `ClipboardCard.svelte:132`, injected at :619); the CSS
        // `7px` in `border-radius: var(--cbr, 7px)` (:813) is only the no-prop fallback.
        // The field is consumed by `view::list::history_row`, so this also pins the zero-regression default.
        assert_eq!(NumberTokens::default().radius_panel, 5.0);
    }

    #[test]
    fn number_tokens_applies_radius_panel_and_fail_closes_on_bad_values() {
        // A theme pack can override the card corner; the same finite/positive gate as every
        // other number token keeps a malformed value from producing an invalid radius.
        let mut overrides = BTreeMap::new();
        overrides.insert("radius-panel".to_owned(), 12.0);
        let mut applied = NumberTokens::default();
        applied.apply(&overrides).expect("apply");
        assert_eq!(applied.radius_panel, 12.0);
        assert_eq!(applied.density, 1.0, "unrelated token unchanged");

        // Round-trip through the serialised pack, the path a theme import uses.
        let pack = ThemePack {
            name: "round".into(),
            colors: BTreeMap::new(),
            numbers: overrides,
        };
        let json = serde_json::to_string(&pack).expect("serialize");
        let loaded: ThemePack = serde_json::from_str(&json).expect("deserialize");
        let mut restored = NumberTokens::default();
        restored.apply(&loaded.numbers).expect("apply loaded pack");
        assert_eq!(restored.radius_panel, 12.0);

        // Zero, negative, infinity and NaN are all rejected; the previous value survives.
        for bad in [0.0, -3.0, f32::INFINITY, f32::NAN] {
            let mut candidate = BTreeMap::new();
            candidate.insert("radius-panel".to_owned(), bad);
            assert!(
                matches!(applied.apply(&candidate), Err(TokenError::InvalidNumber(_))),
                "radius-panel={bad} must be rejected"
            );
            assert_eq!(applied.radius_panel, 12.0, "bad value must not overwrite");
        }
    }

    #[test]
    fn theme_pack_round_trips() {
        let directory = crate::test_support::scratch("theme-pack");
        let path = directory.join("pack.json");
        let mut colors = BTreeMap::new();
        colors.insert("accent".to_owned(), "#123456".to_owned());
        let mut numbers = BTreeMap::new();
        numbers.insert("font-size-base".to_owned(), 16.0);
        let pack = ThemePack {
            name: "test".into(),
            colors,
            numbers,
        };
        pack.save(&path).expect("save");
        let loaded = ThemePack::load(&path).expect("load");
        assert_eq!(loaded, pack);
        let _ = std::fs::remove_dir_all(&directory);
    }
}
