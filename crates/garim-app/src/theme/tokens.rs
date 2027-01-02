// SPDX-License-Identifier: GPL-3.0-or-later
//! The design tokens of `design/tokens.json` as Rust constants: colours per
//! theme, text styles, spacing, radii and sizes.
//!
//! Invariants:
//! - Every value equals its token in `design/tokens.json`; the test
//!   `tokens_rs_matches_tokens_json` reads the file and fails on any
//!   difference or any token added on one side only.
//! - The values are committed constants: the binary carries no token parser
//!   and reads no file. This follows catppuccin-egui, which keeps its
//!   palettes as Rust constants (`src/themes.rs`), rather than Rerun, which
//!   parses its token files at start-up
//!   (`crates/ui_tools/re_ui/src/design_tokens.rs`).
//! - The one shadow token, `shadow-s3`, is not carried: its only user, the
//!   floating notice card, is not part of the UI (`docs/ui-spec.md`
//!   section 6).

/// 8-bit RGBA, not premultiplied, as `design/tokens.json` writes it
/// (`#RRGGBB` or `#RRGGBBAA`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    /// The colour as egui draws it (egui premultiplies alpha).
    pub fn color32(self) -> egui::Color32 {
        let [r, g, b, a] = self.0;
        egui::Color32::from_rgba_unmultiplied(r, g, b, a)
    }
}

/// `#RRGGBB`: opaque.
const fn rgb(hex: u32) -> Rgba {
    rgba(hex << 8 | 0xff)
}

/// `#RRGGBBAA`.
const fn rgba(hex: u32) -> Rgba {
    Rgba(hex.to_be_bytes())
}

/// One row per colour token: field, JSON name, light value, dark value.
/// The macro keeps the field list, [`Palette::named`], [`LIGHT`] and
/// [`DARK`] from drifting apart.
macro_rules! palette {
    ($($field:ident, $name:literal, $light:expr, $dark:expr;)*) => {
        /// The colour tokens of one theme; field names are the JSON names
        /// with `-` written `_`.
        #[derive(Clone, PartialEq, Eq, Debug)]
        pub struct Palette {
            $(#[doc = concat!("`", $name, "`.")] pub $field: Rgba,)*
        }

        impl Palette {
            /// Every token as (JSON name, value), in the JSON's order.
            pub fn named(&self) -> [(&'static str, Rgba); [$($name),*].len()] {
                [$(($name, self.$field)),*]
            }
        }

        /// The light theme's colours.
        pub const LIGHT: Palette = Palette { $($field: $light,)* };
        /// The dark theme's colours.
        pub const DARK: Palette = Palette { $($field: $dark,)* };
    };
}

palette! {
    bg_layer_basement, "bg-layer-basement", rgb(0xf3f4f5), rgb(0x000000);
    bg_layer_default, "bg-layer-default", rgb(0xffffff), rgb(0x16171b);
    bg_layer_floating, "bg-layer-floating", rgb(0xffffff), rgb(0x1d2025);
    bg_neutral_weak, "bg-neutral-weak", rgb(0xf3f4f5), rgb(0x2b2e35);
    bg_neutral_weak_pressed, "bg-neutral-weak-pressed", rgb(0xeeeff1), rgb(0x393d46);
    bg_neutral_weak_alpha, "bg-neutral-weak-alpha", rgba(0x14273b0d), rgba(0xc8ddff25);
    bg_neutral_solid, "bg-neutral-solid", rgb(0x2a3038), rgb(0xf3f4f5);
    bg_neutral_solid_pressed, "bg-neutral-solid-pressed", rgb(0x555d6d), rgb(0xdcdee3);
    bg_brand_solid, "bg-brand-solid", rgb(0xff6600), rgb(0xff6600);
    fg_brand, "fg-brand", rgb(0xff6600), rgb(0xff6600);
    bg_brand_solid_pressed, "bg-brand-solid-pressed", rgb(0xe14d00), rgb(0xff9e65);
    fg_on_brand_solid, "fg-on-brand-solid", rgb(0xffffff), rgb(0xffffff);
    bg_positive_solid, "bg-positive-solid", rgb(0x068669), rgb(0x117956);
    fg_on_positive_solid, "fg-on-positive-solid", rgb(0xffffff), rgb(0xffffff);
    bg_warning_solid, "bg-warning-solid", rgb(0xfbdc65), rgb(0xdab156);
    fg_on_warning_solid, "fg-on-warning-solid", rgba(0x000000d0), rgba(0x000000d0);
    bg_positive_weak, "bg-positive-weak", rgb(0xedfaf6), rgb(0x202926);
    bg_warning_weak, "bg-warning-weak", rgb(0xfff7de), rgb(0x302819);
    bg_picture_band, "bg-picture-band", rgba(0x000000cc), rgba(0x000000cc);
    bg_on_picture_band_pressed, "bg-on-picture-band-pressed", rgb(0xdcdee3), rgb(0xdcdee3);
    fg_neutral, "fg-neutral", rgb(0x1a1c20), rgb(0xf3f4f5);
    fg_neutral_muted, "fg-neutral-muted", rgb(0x555d6d), rgb(0xdcdee3);
    fg_neutral_subtle, "fg-neutral-subtle", rgb(0x868b94), rgb(0xb0b3ba);
    fg_neutral_inverted, "fg-neutral-inverted", rgb(0xffffff), rgb(0x16171b);
    fg_disabled, "fg-disabled", rgb(0xd1d3d8), rgb(0x5b606a);
    fg_positive, "fg-positive", rgb(0x068669), rgb(0x22b27f);
    fg_positive_contrast, "fg-positive-contrast", rgb(0x075445), rgb(0x93e5c0);
    fg_warning_contrast, "fg-warning-contrast", rgb(0x4f3e1f), rgb(0xe5d49b);
    fg_critical, "fg-critical", rgb(0xfa342c), rgb(0xff6e60);
    stroke_neutral_muted, "stroke-neutral-muted", rgba(0x00000010), rgba(0xffffff17);
    stroke_neutral_weak, "stroke-neutral-weak", rgba(0x000f3323), rgba(0xd0deff46);
    stroke_neutral_contrast, "stroke-neutral-contrast", rgb(0x1a1c20), rgb(0xf3f4f5);
    stroke_focus_ring, "stroke-focus-ring", rgb(0x578ceb), rgb(0x1e82eb);
    palette_gray_00, "palette-gray-00", rgb(0xffffff), rgb(0x000000);
    palette_gray_300, "palette-gray-300", rgb(0xeeeff1), rgb(0x2b2e35);
    palette_gray_400, "palette-gray-400", rgb(0xdcdee3), rgb(0x393d46);
    palette_gray_600, "palette-gray-600", rgb(0xb0b3ba), rgb(0x868b94);
    palette_static_white, "palette-static-white", rgb(0xffffff), rgb(0xffffff);
    palette_static_black, "palette-static-black", rgb(0x1a1c20), rgb(0x1a1c20);
    mask_white, "mask-white", rgb(0xf7f8f9), rgb(0xf7f8f9);
    mask_beige, "mask-beige", rgb(0xe2cfb5), rgb(0xe2cfb5);
    mask_pink, "mask-pink", rgb(0xf3bfcb), rgb(0xf3bfcb);
    mask_blue, "mask-blue", rgb(0x4c7fd6), rgb(0x4c7fd6);
    mask_sky, "mask-sky", rgb(0xa7d4f2), rgb(0xa7d4f2);
    mask_black, "mask-black", rgb(0x26282b), rgb(0x26282b);
}

/// The palette of `theme`. Widgets read Garim's colours once per pass with
/// `palette(ctx.theme())`, so a change of the system theme shows on the
/// next pass.
pub fn palette(theme: egui::Theme) -> &'static Palette {
    match theme {
        egui::Theme::Light => &LIGHT,
        egui::Theme::Dark => &DARK,
    }
}

/// A text style's weight; each maps to one bundled Pretendard JP face.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Weight {
    /// 400.
    Regular,
    /// 500.
    Medium,
    /// 700.
    Bold,
}

/// One text style: size and line height in points (the JSON's `px`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TextToken {
    /// `fontSize`.
    pub size: f32,
    /// `lineHeight`.
    pub line_height: f32,
    /// `fontWeight`.
    pub weight: Weight,
}

const fn text(size: f32, line_height: f32, weight: Weight) -> TextToken {
    TextToken {
        size,
        line_height,
        weight,
    }
}

/// `t8-bold`: the first-run screen's title.
pub const T8_BOLD: TextToken = text(22.0, 30.0, Weight::Bold);
/// `t6-bold`: the top bar's title, the large button.
pub const T6_BOLD: TextToken = text(18.0, 24.0, Weight::Bold);
/// `t5-bold`: the state sentence, a segment of a segmented control.
pub const T5_BOLD: TextToken = text(16.0, 22.0, Weight::Bold);
/// `t5-regular`: body text, list rows.
pub const T5_REGULAR: TextToken = text(16.0, 22.0, Weight::Regular);
/// `t4-bold`: list headers, medium and small buttons.
pub const T4_BOLD: TextToken = text(14.0, 19.0, Weight::Bold);
/// `t4-medium`: a control group's name and chosen value.
pub const T4_MEDIUM: TextToken = text(14.0, 19.0, Weight::Medium);
/// `t4-regular`: the text of a notice box.
pub const T4_REGULAR: TextToken = text(14.0, 19.0, Weight::Regular);
/// `t3-regular`: secondary explanations; nothing smaller is used for prose.
pub const T3_REGULAR: TextToken = text(13.0, 18.0, Weight::Regular);
/// `t2-medium`: badges only.
pub const T2_MEDIUM: TextToken = text(12.0, 16.0, Weight::Medium);

/// Every text style as (JSON name, token).
pub const TEXT: [(&str, TextToken); 9] = [
    ("t8-bold", T8_BOLD),
    ("t6-bold", T6_BOLD),
    ("t5-bold", T5_BOLD),
    ("t5-regular", T5_REGULAR),
    ("t4-bold", T4_BOLD),
    ("t4-medium", T4_MEDIUM),
    ("t4-regular", T4_REGULAR),
    ("t3-regular", T3_REGULAR),
    ("t2-medium", T2_MEDIUM),
];

/// `space-*`, in points.
pub mod space {
    /// `space-x1`.
    pub const X1: f32 = 4.0;
    /// `space-x2`: between blocks, between a group's name and its control.
    pub const X2: f32 = 8.0;
    /// `space-x3`.
    pub const X3: f32 = 12.0;
    /// `space-x4`: the window's side margins and a block's padding.
    pub const X4: f32 = 16.0;
    /// `space-x5`.
    pub const X5: f32 = 20.0;
    /// `space-x6`.
    pub const X6: f32 = 24.0;
}

/// `radius-*`, in points. `radius-full` has no constant: it means half the
/// shape's height.
pub mod radius {
    /// `radius-r1_5`.
    pub const R1_5: f32 = 6.0;
    /// `radius-r2`.
    pub const R2: f32 = 8.0;
    /// `radius-r2_5`.
    pub const R2_5: f32 = 10.0;
    /// `radius-r3`.
    pub const R3: f32 = 12.0;
    /// `radius-r4`.
    pub const R4: f32 = 16.0;
}

/// `size-*`, in points.
pub mod size {
    /// `size-window-width`.
    pub const WINDOW_WIDTH: f32 = 420.0;
    /// `size-topbar`.
    pub const TOPBAR: f32 = 52.0;
    /// `size-button-large`.
    pub const BUTTON_LARGE: f32 = 52.0;
    /// `size-button-medium`.
    pub const BUTTON_MEDIUM: f32 = 40.0;
    /// `size-button-small`.
    pub const BUTTON_SMALL: f32 = 36.0;
    /// `size-row-min`.
    pub const ROW_MIN: f32 = 46.0;
    /// `size-icon`.
    pub const ICON: f32 = 22.0;
    /// `size-swatch`.
    pub const SWATCH: f32 = 32.0;
}

/// The window's first height (`docs/ui-spec.md` section 4); not a token of
/// the JSON.
pub const WINDOW_HEIGHT: f32 = 588.0;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::collections::BTreeMap;

    const JSON: &str = include_str!("../../../../design/tokens.json");

    fn json() -> Value {
        serde_json::from_str(JSON).unwrap()
    }

    fn tokens<'a>(json: &'a Value, family: &str) -> &'a [Value] {
        json[family]["tokens"].as_array().unwrap()
    }

    fn hex(value: &Value) -> Rgba {
        let digits = value.as_str().unwrap().strip_prefix('#').unwrap();
        let full = match digits.len() {
            6 => format!("{digits}ff"),
            8 => digits.to_owned(),
            _ => panic!("not #RRGGBB or #RRGGBBAA: {value}"),
        };
        Rgba(u32::from_str_radix(&full, 16).unwrap().to_be_bytes())
    }

    fn px(value: &Value) -> f32 {
        value
            .as_str()
            .unwrap()
            .strip_suffix("px")
            .unwrap()
            .parse()
            .unwrap()
    }

    fn colours(json: &Value, theme: &str) -> BTreeMap<String, Rgba> {
        tokens(json, "color")
            .iter()
            .map(|t| {
                (
                    t["name"].as_str().unwrap().to_owned(),
                    hex(&t["value"][theme]),
                )
            })
            .collect()
    }

    fn named(palette: &Palette) -> BTreeMap<String, Rgba> {
        let pairs = palette.named();
        let map: BTreeMap<_, _> = pairs.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect();
        assert_eq!(map.len(), pairs.len(), "a name repeats in Palette::named");
        map
    }

    fn lengths(json: &Value, family: &str) -> BTreeMap<String, f32> {
        tokens(json, family)
            .iter()
            .map(|t| (t["name"].as_str().unwrap().to_owned(), px(&t["value"])))
            .collect()
    }

    fn ours(pairs: &[(&str, f32)]) -> BTreeMap<String, f32> {
        pairs.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect()
    }

    fn weight(value: &Value) -> Weight {
        match value.as_u64().unwrap() {
            400 => Weight::Regular,
            500 => Weight::Medium,
            700 => Weight::Bold,
            other => panic!("no face for weight {other}"),
        }
    }

    fn text_styles(json: &Value) -> BTreeMap<String, TextToken> {
        let groups = json["type"]["groups"].as_array().unwrap();
        let styles = groups.iter().flat_map(|g| g["styles"].as_array().unwrap());
        styles
            .map(|s| {
                let token = text(
                    px(&s["fontSize"]),
                    px(&s["lineHeight"]),
                    weight(&s["fontWeight"]),
                );
                (s["name"].as_str().unwrap().to_owned(), token)
            })
            .collect()
    }

    #[test]
    fn tokens_rs_matches_tokens_json() {
        let json = json();
        assert_eq!(named(&LIGHT), colours(&json, "light"));
        assert_eq!(named(&DARK), colours(&json, "dark"));

        let ours_text: BTreeMap<_, _> = TEXT.iter().map(|(n, t)| ((*n).to_owned(), *t)).collect();
        assert_eq!(ours_text.len(), TEXT.len(), "a text style repeats");
        assert_eq!(ours_text, text_styles(&json));

        use space::*;
        let spacing = [
            ("space-x1", X1),
            ("space-x2", X2),
            ("space-x3", X3),
            ("space-x4", X4),
            ("space-x5", X5),
            ("space-x6", X6),
        ];
        assert_eq!(ours(&spacing), lengths(&json, "spacing"));

        use radius::*;
        let mut radii = lengths(&json, "radius");
        assert!(radii.remove("radius-full").is_some(), "radius-full is gone");
        let ours_radii = [
            ("radius-r1_5", R1_5),
            ("radius-r2", R2),
            ("radius-r2_5", R2_5),
            ("radius-r3", R3),
            ("radius-r4", R4),
        ];
        assert_eq!(ours(&ours_radii), radii);

        use size::*;
        let sizes = [
            ("size-window-width", WINDOW_WIDTH),
            ("size-topbar", TOPBAR),
            ("size-button-large", BUTTON_LARGE),
            ("size-button-medium", BUTTON_MEDIUM),
            ("size-button-small", BUTTON_SMALL),
            ("size-row-min", ROW_MIN),
            ("size-icon", ICON),
            ("size-swatch", SWATCH),
        ];
        assert_eq!(ours(&sizes), lengths(&json, "size"));

        let shadows: Vec<_> = tokens(&json, "shadow").iter().map(|t| &t["name"]).collect();
        assert_eq!(
            shadows,
            ["shadow-s3"],
            "a shadow token this module does not carry"
        );
    }

    #[test]
    fn light_and_dark_palettes_differ_where_the_json_differs() {
        assert_ne!(LIGHT.bg_layer_basement, DARK.bg_layer_basement);
        assert_ne!(LIGHT.fg_neutral, DARK.fg_neutral);
        let light = colours(&json(), "light");
        let dark = colours(&json(), "dark");
        for ((name, ours_light), (_, ours_dark)) in LIGHT.named().iter().zip(DARK.named()) {
            assert_eq!(
                ours_light == &ours_dark,
                light[*name] == dark[*name],
                "{name}"
            );
        }
    }

    /// The band under text on the camera picture, and the pressed fill of a
    /// button on it, look the same in both themes: the picture, not the
    /// window, lies under them.
    #[test]
    fn the_picture_band_is_the_same_in_both_themes() {
        let light = colours(&json(), "light");
        let dark = colours(&json(), "dark");
        for name in ["bg-picture-band", "bg-on-picture-band-pressed"] {
            assert_eq!(light.get(name), dark.get(name), "{name}");
        }
        assert_eq!(LIGHT.bg_picture_band, DARK.bg_picture_band);
        assert_eq!(LIGHT.bg_picture_band, Rgba([0, 0, 0, 204]));
        let pressed = Rgba([0xdc, 0xde, 0xe3, 0xff]);
        assert_eq!(LIGHT.bg_on_picture_band_pressed, pressed);
        assert_eq!(DARK.bg_on_picture_band_pressed, pressed);
    }

    #[test]
    fn color32_reads_rgba_in_that_order() {
        use egui::Color32;
        let focus = Color32::from_rgb(0x57, 0x8c, 0xeb);
        assert_eq!(LIGHT.stroke_focus_ring.color32(), focus);
        let warning = LIGHT.fg_on_warning_solid.color32();
        assert_eq!(warning, Color32::from_rgba_unmultiplied(0, 0, 0, 0xd0));
        assert_eq!(warning.a(), 0xd0);
        // Translucent and not black, so a premultiplied reading shows.
        let track = LIGHT.bg_neutral_weak_alpha.color32();
        assert_eq!(
            track,
            Color32::from_rgba_unmultiplied(0x14, 0x27, 0x3b, 0x0d)
        );
        assert_ne!(
            track,
            Color32::from_rgba_premultiplied(0x14, 0x27, 0x3b, 0x0d)
        );
    }
}
