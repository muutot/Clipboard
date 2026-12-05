//! The first slice of ADR-01's token set.
//!
//! Values are copied verbatim from `src/app.css` (`:root` and the dark theme block); they are not
//! re-derived from a design system, so this is a faithful starting point for the later token
//! migration rather than a new visual language. ADR-08 theme packs override any mapped token.

use rune::Color;
use rune::color::hex;

// `src/app.css` defines 21 colour custom properties in `:root` (plus the dark block). The first
// 17 fields below are the original painted subset; the remaining ones are the colours the
// skeleton would need as the view migration widens. Names keep the original snake_case so the
// existing view/secondary/ui_detail call sites do not change.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_app: Color,
    pub bg_settings: Color,
    pub card_bg: Color,
    pub surface_bg: Color,
    pub statusbar_bg: Color,
    pub hover_bg: Color,
    pub input_bg: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub text_faint: Color,
    pub border_color: Color,
    pub border_subtle: Color,
    pub accent: Color,
    pub danger: Color,
    pub warning: Color,
    pub success: Color,
    // Remaining `app.css` colour tokens (added by F66; values from `:root`/dark block).
    pub placeholder: Color,
    pub selection: Color,
    pub favorite: Color,
    pub scrollbar: Color,
    pub modal_scrim: Color,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            bg_app: hex("#1b1b1b").expect("literal colour"),
            bg_settings: hex("#1b1b1b").expect("literal colour"),
            card_bg: hex("#1e1e1e").expect("literal colour"),
            surface_bg: hex("#1e1e1e").expect("literal colour"),
            statusbar_bg: hex("#181818").expect("literal colour"),
            hover_bg: hex("#2c2c2c").expect("literal colour"),
            input_bg: hex("#1a1a1a").expect("literal colour"),
            text_primary: hex("#f5f5f5").expect("literal colour"),
            text_secondary: hex("#b2b2b2").expect("literal colour"),
            text_muted: hex("#999999").expect("literal colour"),
            text_faint: hex("#6e6e6e").expect("literal colour"),
            border_color: hex("#3a3a3a").expect("literal colour"),
            border_subtle: hex("#292929").expect("literal colour"),
            accent: hex("#2576f8").expect("literal colour"),
            danger: hex("#e85d5d").expect("literal colour"),
            warning: hex("#e2c05d").expect("literal colour"),
            success: hex("#51b96b").expect("literal colour"),
            placeholder: hex("#6e6e6e").expect("literal colour"),
            selection: hex("#4c8dff").expect("literal colour"),
            favorite: hex("#f5c842").expect("literal colour"),
            scrollbar: hex("#858585").expect("literal colour"),
            modal_scrim: hex("#00000085").expect("literal colour"),
        }
    }

    pub fn light() -> Self {
        Self {
            bg_app: hex("#f8f8f9").expect("literal colour"),
            bg_settings: hex("#f7f8fa").expect("literal colour"),
            card_bg: hex("#ffffff").expect("literal colour"),
            surface_bg: hex("#ffffff").expect("literal colour"),
            statusbar_bg: hex("#e8e8e8").expect("literal colour"),
            hover_bg: hex("#e0e0e0").expect("literal colour"),
            input_bg: hex("#f0f0f0").expect("literal colour"),
            text_primary: hex("#1a1a1a").expect("literal colour"),
            text_secondary: hex("#444444").expect("literal colour"),
            text_muted: hex("#666666").expect("literal colour"),
            text_faint: hex("#999999").expect("literal colour"),
            border_color: hex("#cccccc").expect("literal colour"),
            border_subtle: hex("#dddddd").expect("literal colour"),
            accent: hex("#1a6ae8").expect("literal colour"),
            danger: hex("#d32f2f").expect("literal colour"),
            warning: hex("#f9a825").expect("literal colour"),
            success: hex("#388e3c").expect("literal colour"),
            placeholder: hex("#aaaaaa").expect("literal colour"),
            selection: hex("#1a73e8").expect("literal colour"),
            favorite: hex("#f5c842").expect("literal colour"),
            scrollbar: hex("#aaaaaa").expect("literal colour"),
            modal_scrim: hex("#00000085").expect("literal colour"),
        }
    }

    pub fn resolve(theme: &str, system_dark: bool) -> Self {
        match theme.trim().to_ascii_lowercase().as_str() {
            "dark" | "custom" => Self::dark(),
            "light" => Self::light(),
            // "system" and any unrecognised value follow the OS, matching the frontend.
            _ => {
                if system_dark {
                    Self::dark()
                } else {
                    Self::light()
                }
            }
        }
    }

    /// Applies a validated ADR-08 theme pack to this palette. Unknown token names are ignored, so
    /// a pack written for a newer build cannot break rendering in an older preview.
    pub fn apply_pack(&mut self, pack: &crate::tokens::ThemePack) {
        // The default pack has no overrides: skip BTreeMap lookups on every palette build.
        if pack.colors.is_empty() {
            return;
        }
        let set = |target: &mut rune::Color, name: &str| {
            if let Some(value) = pack.colors.get(name)
                && let Some(color) = rune::color::hex(value)
            {
                *target = color;
            }
        };
        set(&mut self.accent, "accent");
        set(&mut self.bg_app, "bg-app");
        set(&mut self.bg_settings, "bg-settings");
        set(&mut self.card_bg, "card-bg");
        set(&mut self.surface_bg, "surface-bg");
        set(&mut self.statusbar_bg, "statusbar-bg");
        set(&mut self.input_bg, "input-bg");
        set(&mut self.hover_bg, "hover-bg");
        set(&mut self.border_color, "border-color");
        set(&mut self.border_subtle, "border-subtle");
        set(&mut self.text_primary, "text-primary");
        set(&mut self.text_secondary, "text-secondary");
        set(&mut self.text_muted, "text-muted");
        set(&mut self.text_faint, "text-faint");
        // Tokens that were previously only in `app.css`/`tokens.rs`. Names mirror the CSS
        // custom-property names (without `--`); `danger`/`warning`/`success` keep their
        // no-suffix aliases in the original mapping above.
        set(&mut self.placeholder, "placeholder-color");
        set(&mut self.selection, "selection-color");
        set(&mut self.favorite, "favorite-color");
        set(&mut self.scrollbar, "scrollbar-color");
        set(&mut self.modal_scrim, "modal-scrim");
        set(&mut self.danger, "danger-color");
        set(&mut self.warning, "warning-color");
        set(&mut self.success, "success-color");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_theme_wins_over_system_appearance() {
        let light = Palette::resolve("light", true);
        let dark = Palette::resolve("dark", false);
        assert_eq!(light.bg_app, Palette::light().bg_app);
        assert_eq!(dark.bg_app, Palette::dark().bg_app);
    }

    #[test]
    fn system_theme_follows_the_os() {
        assert_eq!(
            Palette::resolve("system", true).bg_app,
            Palette::dark().bg_app
        );
        assert_eq!(
            Palette::resolve("system", false).bg_app,
            Palette::light().bg_app
        );
        assert_eq!(
            Palette::resolve("unexpected", true).bg_app,
            Palette::dark().bg_app
        );
    }

    #[test]
    fn a_theme_pack_overrides_painted_colours() {
        let mut pack = crate::tokens::ThemePack::default();
        pack.colors.insert("accent".into(), "#ff0000".into());
        let mut palette = Palette::light();
        palette.apply_pack(&pack);
        assert_eq!(
            palette.accent,
            rune::color::hex("#ff0000").expect("literal")
        );
        assert_eq!(
            palette.bg_app,
            Palette::light().bg_app,
            "unlisted token unchanged"
        );
    }

    #[test]
    fn the_palette_keeps_the_project_colours() {
        assert_eq!(
            Palette::dark().accent,
            hex("#2576f8").expect("literal colour")
        );
        assert_eq!(
            Palette::light().bg_app,
            hex("#f8f8f9").expect("literal colour")
        );
    }

    #[test]
    fn new_tokens_default_to_the_app_css_values() {
        let light = Palette::light();
        let dark = Palette::dark();
        let equals = |palette: Color, hex_value: &str| {
            assert_eq!(palette, hex(hex_value).expect("literal colour"));
        };
        equals(light.placeholder, "#aaaaaa");
        equals(light.selection, "#1a73e8");
        equals(light.favorite, "#f5c842");
        equals(light.scrollbar, "#aaaaaa");
        equals(light.modal_scrim, "#00000085");
        equals(light.danger, "#d32f2f");
        equals(light.warning, "#f9a825");
        equals(light.success, "#388e3c");

        equals(dark.placeholder, "#6e6e6e");
        equals(dark.selection, "#4c8dff");
        equals(dark.favorite, "#f5c842");
        equals(dark.scrollbar, "#858585");
        equals(dark.modal_scrim, "#00000085");
        equals(dark.danger, "#e85d5d");
        equals(dark.warning, "#e2c05d");
        equals(dark.success, "#51b96b");
    }

    #[test]
    fn a_theme_pack_overrides_the_new_tokens() {
        let mut pack = crate::tokens::ThemePack::default();
        for (name, value) in [
            ("placeholder-color", "#010203"),
            ("selection-color", "#111213"),
            ("favorite-color", "#212223"),
            ("scrollbar-color", "#313233"),
            ("modal-scrim", "#00000040"),
            ("danger-color", "#414243"),
            ("warning-color", "#515253"),
            ("success-color", "#616263"),
        ] {
            pack.colors.insert(name.into(), value.into());
        }
        let mut palette = Palette::dark();
        palette.apply_pack(&pack);
        let equals = |palette: Color, hex_value: &str| {
            assert_eq!(palette, hex(hex_value).expect("literal colour"));
        };
        equals(palette.placeholder, "#010203");
        equals(palette.selection, "#111213");
        equals(palette.favorite, "#212223");
        equals(palette.scrollbar, "#313233");
        equals(palette.modal_scrim, "#00000040");
        equals(palette.danger, "#414243");
        equals(palette.warning, "#515253");
        equals(palette.success, "#616263");
        assert_eq!(
            palette.bg_app,
            Palette::dark().bg_app,
            "unlisted token unchanged"
        );
    }

    #[test]
    fn a_theme_pack_keeps_the_original_aliases_and_ignores_unknown_tokens() {
        let mut pack = crate::tokens::ThemePack::default();
        pack.colors.insert("accent".into(), "#ff0000".into());
        pack.colors.insert("danger".into(), "#00ff00".into());
        pack.colors.insert("success".into(), "#0000ff".into());
        pack.colors.insert("future-token".into(), "#ffffff".into());
        let mut palette = Palette::light();
        palette.apply_pack(&pack);
        assert_eq!(palette.accent, hex("#ff0000").expect("literal colour"));
        assert_eq!(palette.danger, hex("#d32f2f").expect("literal colour"));
        assert_eq!(palette.success, hex("#388e3c").expect("literal colour"));
        assert_eq!(palette.placeholder, Palette::light().placeholder);
        assert_eq!(palette.scrollbar, Palette::light().scrollbar);
    }
}
