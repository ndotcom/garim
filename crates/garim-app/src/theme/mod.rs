// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's look in egui: the design tokens, the bundled fonts, and [`apply`],
//! which installs both into a context.
//!
//! Invariants: both themes are installed together and follow the system's
//! theme unless the opener forces one (only the development example does);
//! when the system reports none (winit 0.30 on Linux), the window uses the
//! fallback theme its opener passes to [`apply`]. Widgets take
//! Garim's own colours from [`tokens::palette`]`(ctx.theme())` each pass.

#[cfg(test)]
pub(crate) mod contrast;
pub mod fonts;
pub mod tokens;

use egui::{Shadow, Style, TextStyle, Theme, ThemePreference};

/// Installs Garim's fonts and its light and dark styles into `ctx`, and
/// makes `without_system_theme` the theme used when the system reports none
/// (egui's own fallback is dark). With `forced` `None` the window keeps
/// following the system's theme; `Some` draws it in that theme whatever the
/// system's is (egui also tells the native title bar). Call once, before the
/// first pass.
pub fn apply(ctx: &egui::Context, without_system_theme: Theme, forced: Option<Theme>) {
    ctx.set_fonts(fonts::definitions());
    for theme in [Theme::Light, Theme::Dark] {
        ctx.set_style_of(theme, style(theme));
    }
    ctx.options_mut(|options| {
        options.theme_preference = forced.map_or(ThemePreference::System, ThemePreference::from);
        options.fallback_theme = without_system_theme;
    });
}

/// egui's style for `theme` with Garim's panel colour, text colour and text
/// styles. `override_text_color` wins over the widget visuals for plain
/// text, so a widget that needs another text colour sets it on its text.
/// Selection colours stay egui's per-theme defaults, which keep selected text
/// readable in both themes. Widget metrics stay egui's too: the widgets built
/// on top set their own.
fn style(theme: Theme) -> Style {
    let palette = tokens::palette(theme);
    let mut style = theme.default_style();
    let visuals = &mut style.visuals;
    visuals.panel_fill = palette.bg_layer_basement.color32();
    visuals.override_text_color = Some(palette.fg_neutral.color32());
    // The design's one shadow (`shadow-s3`) belonged to the floating notice
    // card, which is not part of the UI (docs/ui-spec.md section 6).
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    style.text_styles = [
        (TextStyle::Body, &tokens::T5_REGULAR),
        (TextStyle::Button, &tokens::T4_BOLD),
        (TextStyle::Heading, &tokens::T6_BOLD),
        (TextStyle::Small, &tokens::T3_REGULAR),
        (TextStyle::Monospace, &tokens::T4_REGULAR),
    ]
    .into_iter()
    .map(|(style, token)| (style, fonts::font_id(token)))
    .collect();
    // `space-x2`: between blocks, and between a group's name and its control.
    style.spacing.item_spacing = egui::vec2(tokens::space::X2, tokens::space::X2);
    style
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied() -> egui::Context {
        applied_with(Theme::Light)
    }

    fn applied_with(without_system_theme: Theme) -> egui::Context {
        let ctx = egui::Context::default();
        apply(&ctx, without_system_theme, None);
        ctx
    }

    #[test]
    fn a_forced_theme_wins_over_the_systems() {
        for (forced, preference, system) in [
            (Theme::Dark, ThemePreference::Dark, Theme::Light),
            (Theme::Light, ThemePreference::Light, Theme::Dark),
        ] {
            let ctx = egui::Context::default();
            apply(&ctx, Theme::Light, Some(forced));
            assert_eq!(ctx.options(|o| o.theme_preference), preference);
            assert_eq!(ctx.theme(), forced, "before a pass");
            reported(&ctx, system);
            assert_eq!(ctx.theme(), forced, "system {system:?}");
        }
    }

    #[test]
    fn no_forced_theme_follows_the_system() {
        let ctx = egui::Context::default();
        apply(&ctx, Theme::Light, None);
        assert_eq!(ctx.options(|o| o.theme_preference), ThemePreference::System);
        reported(&ctx, Theme::Dark);
        assert_eq!(ctx.theme(), Theme::Dark);
    }

    /// One pass in which the system reports `system_theme`.
    fn reported(ctx: &egui::Context, system_theme: Theme) {
        let input = egui::RawInput {
            system_theme: Some(system_theme),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |_| {});
        // No renderer takes the font atlas here; egui asserts in debug
        // builds that an unhandled texture update is cleared, not dropped.
        output.textures_delta.clear();
    }

    #[test]
    fn light_and_dark_use_their_own_token_values() {
        let ctx = applied();
        for (theme, palette) in [(Theme::Light, &tokens::LIGHT), (Theme::Dark, &tokens::DARK)] {
            let visuals = &ctx.style_of(theme).visuals;
            assert_eq!(
                visuals.panel_fill,
                palette.bg_layer_basement.color32(),
                "{theme:?}"
            );
            let text = Some(palette.fg_neutral.color32());
            assert_eq!(visuals.override_text_color, text, "{theme:?}");
        }
    }

    #[test]
    fn without_a_system_theme_the_window_uses_the_fallback_it_was_given() {
        for fallback in [Theme::Light, Theme::Dark] {
            let ctx = applied_with(fallback);
            let preference = ctx.options(|o| o.theme_preference);
            assert_eq!(preference, ThemePreference::System, "{fallback:?}");
            assert_eq!(ctx.options(|o| o.fallback_theme), fallback);
            assert_eq!(ctx.system_theme(), None);
            assert_eq!(ctx.theme(), fallback);
        }
    }

    #[test]
    fn a_reported_system_theme_wins_over_the_fallback() {
        for (system, fallback) in [(Theme::Dark, Theme::Light), (Theme::Light, Theme::Dark)] {
            let ctx = applied_with(fallback);
            reported(&ctx, system);
            assert_eq!(ctx.theme(), system, "fallback {fallback:?}");
        }
    }

    #[test]
    fn a_dark_system_theme_gives_the_dark_tokens() {
        let ctx = applied();
        reported(&ctx, Theme::Dark);
        assert_eq!(ctx.theme(), Theme::Dark);
        let panel_fill = ctx.global_style().visuals.panel_fill;
        assert_eq!(panel_fill, tokens::DARK.bg_layer_basement.color32());
    }

    #[test]
    fn selected_text_differs_from_its_background() {
        let ctx = applied();
        for theme in [Theme::Light, Theme::Dark] {
            let selection = ctx.style_of(theme).visuals.selection;
            assert_ne!(selection.bg_fill, selection.stroke.color, "{theme:?}");
        }
    }

    #[test]
    fn every_egui_text_style_maps_to_its_token() {
        let ctx = applied();
        let expected = [
            (TextStyle::Body, &tokens::T5_REGULAR),
            (TextStyle::Button, &tokens::T4_BOLD),
            (TextStyle::Heading, &tokens::T6_BOLD),
            (TextStyle::Small, &tokens::T3_REGULAR),
            (TextStyle::Monospace, &tokens::T4_REGULAR),
        ];
        for theme in [Theme::Light, Theme::Dark] {
            let styles = &ctx.style_of(theme).text_styles;
            for (text_style, token) in &expected {
                let font = fonts::font_id(token);
                assert_eq!(styles[text_style], font, "{theme:?} {text_style:?}");
            }
        }
    }
}
