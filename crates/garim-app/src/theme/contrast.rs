// SPDX-License-Identifier: GPL-3.0-or-later
//! Every pair of colours the window draws, held to WCAG 2.2's contrast
//! thresholds in both themes (test-only).
//!
//! The thresholds, in WCAG 2.2's words:
//! - SC 1.4.3: "The visual presentation of text and images of text has a
//!   contrast ratio of at least 4.5:1", except "Large-scale text and images
//!   of large-scale text have a contrast ratio of at least 3:1", and text
//!   "that is part of an inactive user interface component ... [has] no
//!   contrast requirement".
//! - SC 1.4.11: "Visual information required to identify user interface
//!   components and states" has "a contrast ratio of at least 3:1 against
//!   adjacent color(s)", "except for inactive components".
//! - Ratios are compared unrounded: "4.499:1 would not meet the 4.5:1
//!   threshold" (Understanding SC 1.4.3).
//!
//! Large text: WCAG's large scale is "at least 18 point or 14 point bold",
//! and "1pt = 1.333px, therefore 14pt and 18pt are equivalent to
//! approximately 18.5px and 24px" (Understanding SC 1.4.3). An egui point
//! is one CSS px at scale 1 (the tokens' `px`), so of Garim's text styles
//! only `t8-bold` (22 bold) is large; `t6-bold` (18 bold) is not.
//!
//! Inactive components are exempt: the disabled look (`fg-disabled`) is not
//! held to a threshold.
//!
//! Not a row: egui's own scroll bar in Settings, its information screens
//! and Help (their `ScrollArea`). Its colours are egui's, not tokens, so
//! the scan cannot see
//! it. Garim keeps egui 0.37's default, `ScrollStyle::floating`: the bar is
//! not drawn (opacity 0) until the pointer is over the scroll area, then
//! drawn at opacity 0.6 and in full while the pointer is on the bar; its
//! handle takes the widget visuals' `fg_stroke` colour. Scrolling does not
//! depend on it: the wheel and the trackpad scroll the area, and an item
//! the keyboard focuses is brought into view (`group::bring_into_view`). It
//! shows the position only while the pointer is over the area.
//!
//! A pair either meets its threshold or is a recorded exception, pinned with
//! its measured ratio and recorded again in `design/tokens.json`'s
//! `contrast` section. A token the window starts to draw fails
//! [`every_drawn_token_is_in_a_row_or_named`] until it is placed. That scan
//! reads field names in the source text; it cannot see a pair of two tokens
//! that are each already in other rows, nor a row whose background is the
//! wrong one: each row names the functions that draw it, so a reader can
//! check them.

use super::tokens::{DARK, LIGHT, Palette, Rgba};
use crate::window::test_support::{code_above_the_test_module, names};
use egui::Color32;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// WCAG 2.2's relative luminance of an opaque sRGB colour.
pub(crate) fn luminance([r, g, b]: [u8; 3]) -> f64 {
    let channel = |value: u8| {
        let c = f64::from(value) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

/// WCAG's contrast ratio of two opaque colours, either order, unrounded.
pub(crate) fn ratio(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `top` (straight alpha, as the tokens write it) painted over the opaque
/// `under`: each channel blended in sRGB bytes and rounded to nearest, as
/// egui blends in gamma space.
pub(crate) fn over(Rgba([r, g, b, a]): Rgba, under: [u8; 3]) -> [u8; 3] {
    let alpha = f64::from(a) / 255.0;
    let blend = |top: u8, under: u8| {
        (f64::from(top) * alpha + f64::from(under) * (1.0 - alpha)).round() as u8
    };
    [blend(r, under[0]), blend(g, under[1]), blend(b, under[2])]
}

/// What a pair must reach.
#[derive(Clone, Copy)]
enum Kind {
    /// Text below large scale: 4.5 (SC 1.4.3).
    Text,
    /// Large-scale text: 3.0 (SC 1.4.3).
    LargeText,
    /// A mark needed to identify a control or its state: 3.0 (SC 1.4.11).
    Mark,
}

impl Kind {
    fn threshold(self) -> f64 {
        match self {
            Kind::Text => 4.5,
            Kind::LargeText | Kind::Mark => 3.0,
        }
    }
}

#[derive(Clone, Copy)]
enum Expect {
    Meets,
    /// A recorded exception: the ratio measured in each theme where it
    /// misses its threshold (`None`: that theme meets it).
    Below {
        light: Option<f64>,
        dark: Option<f64>,
        criterion: &'static str,
        why: &'static str,
    },
}

/// One drawn pair: `a` against `b`, tokens by JSON name. A translucent `a`
/// is painted over `b`, or over `a_on` where it is drawn inside another
/// fill and compared with the `b` beside it; a translucent `b` is painted
/// over `under` first.
#[derive(Clone, Copy)]
struct Row {
    a: &'static str,
    b: &'static str,
    under: Option<&'static str>,
    a_on: Option<&'static str>,
    kind: Kind,
    /// Where it is drawn.
    what: &'static str,
    expect: Expect,
}

const fn pair(a: &'static str, b: &'static str, kind: Kind, what: &'static str) -> Row {
    Row {
        a,
        b,
        under: None,
        a_on: None,
        kind,
        what,
        expect: Expect::Meets,
    }
}

impl Row {
    const fn on(self, under: &'static str) -> Row {
        Row {
            under: Some(under),
            ..self
        }
    }

    const fn painted_on(self, a_on: &'static str) -> Row {
        Row {
            a_on: Some(a_on),
            ..self
        }
    }

    const fn below(
        self,
        (light, dark): (Option<f64>, Option<f64>),
        criterion: &'static str,
        why: &'static str,
    ) -> Row {
        let expect = Expect::Below {
            light,
            dark,
            criterion,
            why,
        };
        Row { expect, ..self }
    }

    fn name(&self) -> String {
        format!("{} on {}", self.a, self.b)
    }
}

const KEPT_ACCENT: &str = "the maintainer kept it (2026-12-09)";
const ACCENT_MARKS: &str = "ADR-0005: the accent is limited to the bold label of a screen's main \
                            button and to non-text marks; white on it is 2.9:1";
const PRESSED: &str = "a transient state of the same button; reported 2026-12-09";
const CHOSEN_LOOK: &str =
    "the maintainer chose today's look over a 3:1 version, having seen both (2026-12-09)";

const SWATCH_EDGE: &str = "the same faint stroke as the unselected radio's ring; recorded with \
                           it by the coordinator, who told the maintainer (2026-12-09)";

const TRACK: &str = "bg-neutral-weak-alpha";
const BLOCK: &str = "bg-layer-default";

use Kind::{LargeText, Mark, Text};

const ROWS: &[Row] = &[
    pair(
        "fg-neutral",
        BLOCK,
        Text,
        "chrome::title; settings_view::text; info_view::text; the \
         icons of chrome's Painted::button, settings_view::info_link_row and info_view::link_row, \
         and controls::shape_outline (marks, held to the text's 4.5)",
    ),
    pair(
        "fg-neutral",
        BLOCK,
        LargeText,
        "setup_view::text_block's headline (t8-bold)",
    ),
    pair(
        "fg-neutral-muted",
        BLOCK,
        Text,
        "controls::label_row; settings_view::text and settings_view::note, muted; \
         info_view::text, muted; setup_view::text_block's sentence; setup_view::progress_bar's \
         step label",
    ),
    pair(
        "fg-neutral",
        "bg-layer-floating",
        Text,
        "settings_view::warning_strip; select::paint_row's label",
    ),
    pair(
        "fg-neutral",
        "bg-layer-floating",
        Mark,
        "select::paint_row's tick on the chosen row",
    ),
    pair(
        "stroke-focus-ring",
        "bg-layer-floating",
        Mark,
        "group::focus_ring inside select::paint_row's highlighted row, against the list around it",
    ),
    pair(
        "fg-neutral",
        "bg-neutral-weak",
        Text,
        "select::paint_row's label on the highlighted row (its fill over the floating layer)",
    ),
    pair(
        "fg-neutral",
        "bg-neutral-weak",
        Mark,
        "select::paint_row's tick on the highlighted row",
    ),
    // 3.0002:1 in light, as the segment's ring on the track: it meets by
    // that much.
    pair(
        "stroke-focus-ring",
        "bg-neutral-weak",
        Mark,
        "group::focus_ring inside select::paint_row's highlighted row, against its fill",
    ),
    pair(
        "fg-neutral",
        "bg-neutral-weak-pressed",
        Text,
        "select::paint_field, hovered or held: the label and the chevron (a mark, held to the \
         text's 4.5)",
    ),
    // The open list's edge: in the light theme the floating layer is the
    // block's white and no shadow is drawn, so the edge is what sets the
    // list apart (1.4.11's boundary).
    pair(
        "stroke-neutral-contrast",
        BLOCK,
        Mark,
        "select::list's 1 pt edge against the block under it",
    ),
    pair(
        "stroke-neutral-contrast",
        "bg-layer-basement",
        Mark,
        "select::list's 1 pt edge against the band between Settings' groups, where the list \
         lies over it",
    ),
    // The strip on the preview: a translucent band whose ground is the camera
    // picture. Light text over a picture is measured where the picture gives
    // the least contrast (WCAG failure F83), which for white text on a
    // darkened band is a white picture. The band's alpha, 204,
    // is the value WebVTT gives a cue's background (rgba(0,0,0,0.8)); the
    // focus ring drawn on it would fall below 3:1 under about 0.78. As egui
    // does, `over` blends in sRGB bytes; in linear light these ratios differ.
    pair(
        "palette-static-white",
        "bg-picture-band",
        Text,
        "main_view::strip's sentence over the lightest picture",
    )
    .on("palette-static-white"),
    pair(
        "palette-static-white",
        "bg-picture-band",
        Mark,
        "main_view::close_button's cross over the lightest picture",
    )
    .on("palette-static-white"),
    pair(
        "palette-static-black",
        "palette-static-white",
        Text,
        "main_view::solid_button on the strip (main_view::button_label)",
    ),
    pair(
        "palette-static-black",
        "bg-on-picture-band-pressed",
        Text,
        "main_view::solid_button on the strip, hovered or held",
    ),
    pair(
        "palette-static-white",
        "bg-picture-band",
        Mark,
        "the strip's button against the band (main_view::solid_button)",
    )
    .on("palette-static-white"),
    pair(
        "bg-on-picture-band-pressed",
        "bg-picture-band",
        Mark,
        "the strip's button against the band, hovered or held (main_view::solid_button)",
    )
    .on("palette-static-white"),
    pair(
        "stroke-focus-ring",
        "bg-picture-band",
        Mark,
        "main_view::close_button and the strip's button, ring on the band",
    )
    .on("palette-static-white"),
    pair(
        "fg-on-positive-solid",
        "bg-positive-solid",
        Text,
        "main_view::badge, positive",
    ),
    pair(
        "fg-on-warning-solid",
        "bg-warning-solid",
        Text,
        "main_view::badge, warning",
    ),
    pair(
        "fg-neutral-inverted",
        "bg-neutral-solid",
        Text,
        "main_view::badge, neutral; main_view::solid_button on the panel \
         (main_view::button_label)",
    ),
    pair(
        "fg-neutral-inverted",
        "bg-neutral-solid-pressed",
        Text,
        "main_view::solid_button on the panel, hovered or held",
    ),
    pair(
        "fg-warning-contrast",
        "bg-warning-weak",
        Text,
        "main_view::panel's title and body",
    ),
    pair(
        "fg-neutral",
        "palette-gray-00",
        Text,
        "controls::segment, the chosen name on its pill",
    ),
    pair(
        "fg-neutral-muted",
        TRACK,
        Text,
        "controls::segment, an unchosen name on the track",
    )
    .on(BLOCK),
    pair(
        "fg-neutral",
        TRACK,
        Text,
        "controls::paint_link, hovered: the link's text and its chevron (a mark, held to the \
         text's 4.5) on the hover fill",
    )
    .on(BLOCK),
    pair(
        "fg-neutral",
        "bg-neutral-weak",
        Text,
        "info_view::weak_button, enabled; select::paint_field: the label and the chevron (a \
         mark, held to the text's 4.5)",
    ),
    pair(
        "stroke-focus-ring",
        BLOCK,
        Mark,
        "group::focus_ring round rows, swatches, tiles, links and setup_view::brand_button; \
         chrome's Painted::button; select::paint_field",
    ),
    pair(
        "stroke-focus-ring",
        "bg-warning-weak",
        Mark,
        "main_view::solid_button on the panel",
    ),
    // 3.0002:1 in light: it meets by that much.
    pair(
        "stroke-focus-ring",
        TRACK,
        Mark,
        "group::focus_ring round controls::segment",
    )
    .on(BLOCK),
    // The brand accent.
    pair(
        "fg-on-brand-solid",
        "bg-brand-solid",
        Text,
        "setup_view::brand_button's label",
    )
    .below((Some(2.94), Some(2.94)), "1.4.3", KEPT_ACCENT),
    pair(
        "fg-on-brand-solid",
        "bg-brand-solid-pressed",
        Text,
        "setup_view::brand_button's label, hovered or held",
    )
    .below((Some(3.99), Some(2.03)), "1.4.3", PRESSED),
    pair(
        "bg-brand-solid",
        BLOCK,
        Mark,
        "settings_view::radiomark, on",
    )
    .below((Some(2.94), None), "1.4.11", ACCENT_MARKS),
    pair(
        "bg-brand-solid",
        BLOCK,
        Mark,
        "setup_view::progress_bar's reached segments",
    )
    .below((Some(2.94), None), "1.4.11", ACCENT_MARKS),
    pair(
        "bg-brand-solid",
        BLOCK,
        Mark,
        "setup_view::ring, the waiting frames' ring",
    )
    .below((Some(2.94), None), "1.4.11", ACCENT_MARKS),
    pair(
        "bg-brand-solid",
        "palette-static-white",
        Mark,
        "controls::badge's disc on its edge",
    )
    .below((Some(2.94), Some(2.94)), "1.4.11", ACCENT_MARKS),
    pair(
        "fg-on-brand-solid",
        "bg-brand-solid",
        Mark,
        "settings_view::radiomark's dot; controls::badge's tick",
    )
    .below((Some(2.94), Some(2.94)), "1.4.11", ACCENT_MARKS),
    // Faint boundaries in stroke-neutral-weak.
    pair(
        "stroke-neutral-weak",
        BLOCK,
        Mark,
        "settings_view::radiomark, off",
    )
    .below((Some(1.35), Some(2.15)), "1.4.11", CHOSEN_LOOK),
    pair(
        "stroke-neutral-weak",
        BLOCK,
        Mark,
        "the pale mask-colour swatch's edge (controls::swatch): the white swatch on the light \
         block",
    )
    .painted_on("mask-white")
    .below((Some(1.43), None), "1.4.11", SWATCH_EDGE),
    pair(
        "stroke-neutral-weak",
        BLOCK,
        Mark,
        "the pale mask-colour swatch's edge (controls::swatch): the beige swatch on the light \
         block",
    )
    .painted_on("mask-beige")
    .below((Some(2.01), None), "1.4.11", SWATCH_EDGE),
    pair(
        "stroke-neutral-weak",
        BLOCK,
        Mark,
        "the pale mask-colour swatch's edge (controls::swatch): the pink swatch on the light \
         block",
    )
    .painted_on("mask-pink")
    .below((Some(2.11), None), "1.4.11", SWATCH_EDGE),
    pair(
        "stroke-neutral-weak",
        BLOCK,
        Mark,
        "the pale mask-colour swatch's edge (controls::swatch): the sky swatch on the light \
         block",
    )
    .painted_on("mask-sky")
    .below((Some(2.08), None), "1.4.11", SWATCH_EDGE),
    pair(
        "stroke-neutral-weak",
        BLOCK,
        Mark,
        "the pale mask-colour swatch's edge (controls::swatch): the black swatch on the dark \
         block",
    )
    .painted_on("mask-black")
    .below((None, Some(2.59)), "1.4.11", SWATCH_EDGE),
    // The segmented control's chosen state.
    pair(
        "palette-gray-00",
        TRACK,
        Mark,
        "controls::segment, the chosen pill against the track",
    )
    .on(BLOCK)
    .below((Some(1.10), Some(1.68)), "1.4.11", CHOSEN_LOOK),
    pair(
        "fg-neutral",
        "fg-neutral-muted",
        Mark,
        "controls::segment, the chosen name against an unchosen one",
    )
    .below((Some(2.58), Some(1.22)), "1.4.11", CHOSEN_LOOK),
    pair(
        "stroke-neutral-muted",
        TRACK,
        Mark,
        "controls::segment, the chosen pill's 1 pt edge against the track",
    )
    .on(BLOCK)
    .painted_on("palette-gray-00")
    .below((Some(1.04), Some(1.44)), "1.4.11", CHOSEN_LOOK),
    pair(
        "stroke-neutral-muted",
        "palette-gray-00",
        Mark,
        "controls::segment, the chosen pill's 1 pt edge against the pill",
    )
    .below((Some(1.15), Some(1.17)), "1.4.11", CHOSEN_LOOK),
];

const THEMES: [(&str, &Palette); 2] = [("light", &LIGHT), ("dark", &DARK)];

fn token(palette: &Palette, name: &str) -> Rgba {
    let found = palette.named().into_iter().find(|(each, _)| *each == name);
    found.unwrap_or_else(|| panic!("no token {name}")).1
}

fn solid(Rgba([r, g, b, a]): Rgba) -> [u8; 3] {
    assert_eq!(a, 0xff, "a translucent ground needs an `under`");
    [r, g, b]
}

fn measure(row: &Row, palette: &Palette) -> f64 {
    let b = token(palette, row.b);
    let ground = match row.under {
        Some(under) => over(b, solid(token(palette, under))),
        None => solid(b),
    };
    let a_ground = row.a_on.map_or(ground, |name| solid(token(palette, name)));
    ratio(over(token(palette, row.a), a_ground), ground)
}

/// The ratio recorded for `row` in `theme`, if it is an exception there.
fn pinned(row: &Row, theme: &str) -> Option<f64> {
    match row.expect {
        Expect::Meets => None,
        Expect::Below { light, dark, .. } => {
            if theme == "light" {
                light
            } else {
                dark
            }
        }
    }
}

#[test]
fn the_formula_matches_wcags_own_values() {
    const WHITE: [u8; 3] = [0xff; 3];
    assert!((ratio([0; 3], WHITE) - 21.0).abs() < 1e-9);
    assert_eq!(ratio(WHITE, WHITE), 1.0);
    // The best-known boundary pair of WCAG's 4.5:1.
    assert!(ratio([0x76; 3], WHITE) >= 4.5);
    assert!(ratio([0x77; 3], WHITE) < 4.5);
    // The segmented track over the light block.
    let track = Rgba([0x14, 0x27, 0x3b, 0x0d]);
    assert_eq!(over(track, WHITE), [0xf3, 0xf4, 0xf5]);
    // Alpha 0x80 keeps 127/255 of white: 127 exactly.
    assert_eq!(over(Rgba([0, 0, 0, 0x80]), WHITE), [0x7f; 3]);
    assert_eq!(over(Rgba([1, 2, 3, 0xff]), WHITE), [1, 2, 3]);
}

#[test]
fn every_drawn_pair_meets_its_threshold_or_is_a_recorded_exception() {
    let mut wrong = Vec::new();
    for row in ROWS {
        if let Expect::Below {
            light: None,
            dark: None,
            ..
        } = row.expect
        {
            wrong.push(format!(
                "{} ({}): an exception in no theme",
                row.name(),
                row.what
            ));
        }
        for (theme, palette) in THEMES {
            let measured = measure(row, palette);
            let threshold = row.kind.threshold();
            let at = format!("{} ({}), {theme}: {measured:.4}", row.name(), row.what);
            match pinned(row, theme) {
                None if measured < threshold => {
                    wrong.push(format!("{at} is below {threshold}"));
                }
                None => {}
                Some(_) if measured >= threshold => {
                    wrong.push(format!("{at} meets {threshold}: remove the exception"));
                }
                Some(recorded) if (measured - recorded).abs() > 0.005 => {
                    wrong.push(format!("{at} is not the recorded {recorded}"));
                }
                Some(_) => {}
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The swatches' fills. `each_swatch_tick_has_3_to_1_contrast`
/// (window/controls/tests.rs) holds only the tick against its swatch. The
/// swatch against the block is held here: by an edge row where the fill
/// alone is below 3:1 (the pale ones, recorded), and otherwise by the
/// fill's own contrast;
/// [`every_swatch_stands_apart_from_the_block_by_its_fill_or_an_edge_row`]
/// checks that every swatch is one or the other in both themes.
const SWATCHES: &str = "the swatches: the tick by each_swatch_tick_has_3_to_1_contrast, the \
                        swatch against the block by its fill or an edge row here";

/// Drawn tokens whose pairs another test holds.
const OWN_TEST: &[(&str, &str)] = &[
    ("mask-white", SWATCHES),
    ("mask-beige", SWATCHES),
    ("mask-pink", SWATCHES),
    ("mask-blue", SWATCHES),
    ("mask-sky", SWATCHES),
    ("mask-black", SWATCHES),
    (
        "palette-static-black",
        "the dark swatch tick (controls::tick_colour), held by \
         each_swatch_tick_has_3_to_1_contrast; the strip's button text, held by rows here",
    ),
];

/// Drawn tokens that no threshold applies to. The setup screen's mask
/// picture (`setup_view::mask`, `bg-brand-solid` on the block) is
/// decoration too, but its token is placed by other rows, so this list
/// cannot hold it. So is the mask-shape buttons' round edge
/// (`controls::shape_group`, `stroke-neutral-weak` on the block): each
/// button is identified by its outline in `fg-neutral`, which meets the
/// text's 4.5 on the block, and WCAG's Understanding of 1.4.11 asks no 3:1
/// of a boundary where the control is identified by its icon. So is the
/// 1-point line of `controls::mask_row` (`stroke-neutral-weak` on the
/// block): 1.4.11 asks 3:1 of user interface components and of graphics
/// needed to understand the content, and a line between groups is
/// neither: the shape buttons and the swatches identify themselves. So is
/// the window's edge on Windows (`chrome::edge`, `stroke-neutral-weak`
/// over the block and, at the bottom corners, the base): it marks where
/// the window ends against whatever lies behind it and is not needed to
/// identify a control or its state. So is
/// the closed select's field (`select::paint_field`, `bg-neutral-weak` on
/// the block, with no edge): it is identified by its icon, the chevron, and
/// its text in `fg-neutral`, which meet the text's 4.5 on its fill; its
/// fill's token is placed by other rows.
const DECORATION: &[(&str, &str)] = &[
    (
        "palette-gray-300",
        "main_view::fill, the preview's placeholder: no text or mark of its own",
    ),
    (
        "bg-layer-basement",
        "chrome::frame and egui's panel fill, behind the bar and the block, and \
         settings_view::divider, the band between Settings' groups: nothing is drawn on it \
         (an open select's list may lie over it; its edge's row is above)",
    ),
    (
        "fg-disabled",
        "info_view::weak_button, disabled: an inactive component is exempt",
    ),
    (
        "bg-neutral-weak-alpha",
        "setup_view::progress_bar's unreached segments: the step is also given in text \
         beside the bar (the step label), so the bar is not needed to know the step; if that \
         label goes, this becomes a state cue",
    ),
];

#[test]
fn every_swatch_stands_apart_from_the_block_by_its_fill_or_an_edge_row() {
    let swatches = LIGHT.named().map(|(name, _)| name);
    let mut bare = Vec::new();
    for name in swatches.iter().filter(|name| name.starts_with("mask-")) {
        let edged = ROWS
            .iter()
            .any(|row| row.a == "stroke-neutral-weak" && row.b == BLOCK && row.a_on == Some(*name));
        for (theme, palette) in THEMES {
            let fill = ratio(solid(token(palette, name)), solid(token(palette, BLOCK)));
            if fill < 3.0 && !edged {
                bare.push(format!("{name}, {theme}: fill {fill:.4} and no edge row"));
            }
        }
    }
    assert!(bare.is_empty(), "\n{}", bare.join("\n"));
}

/// The `.rs` files under `dir`, at any depth, but those named `tests.rs`.
fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension() == Some("rs".as_ref())
            && path.file_name() != Some("tests.rs".as_ref())
        {
            found.push(path);
        }
    }
}

/// Each colour token whose field the window's code names (above each
/// file's test module, outside `//` comment lines), with those files.
fn drawn_tokens() -> BTreeMap<&'static str, BTreeSet<String>> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![src.join("theme").join("mod.rs")];
    rust_files(&src.join("window"), &mut files);
    let mut drawn = BTreeMap::<_, BTreeSet<_>>::new();
    for path in files {
        let source = fs::read_to_string(&path).unwrap();
        let code = code_above_the_test_module(&source);
        let relative = path.strip_prefix(&src).unwrap().components();
        let file = relative
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let lines = code
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"));
        for line in lines {
            for (name, _) in LIGHT.named() {
                if names(line, &name.replace('-', "_")) {
                    drawn.entry(name).or_default().insert(file.clone());
                }
            }
        }
    }
    drawn
}

#[test]
fn every_drawn_token_is_in_a_row_or_named() {
    let drawn = drawn_tokens();
    // A scan that sees nothing would pass anything.
    for (name, file) in [
        ("stroke-focus-ring", "window/group.rs"),
        ("bg-brand-solid", "window/controls.rs"),
    ] {
        let files = drawn.get(name);
        assert!(
            files.is_some_and(|f| f.contains(file)),
            "{name} not seen in {file}"
        );
    }
    let mut placed: BTreeSet<&str> = ROWS
        .iter()
        .flat_map(|row| [Some(row.a), Some(row.b), row.under])
        .flatten()
        .collect();
    for (name, why) in OWN_TEST.iter().chain(DECORATION) {
        token(&LIGHT, name);
        assert!(!why.is_empty(), "{name}");
        placed.insert(name);
    }
    let unplaced: Vec<_> = drawn
        .iter()
        .filter(|(name, _)| !placed.contains(*name))
        .map(|(name, files)| format!("{name} (drawn in {files:?})"))
        .collect();
    assert!(unplaced.is_empty(), "not in a row: {unplaced:?}");
}

fn opaque(colour: Color32) -> [u8; 3] {
    assert_eq!(colour.a(), 0xff, "{colour:?}");
    [colour.r(), colour.g(), colour.b()]
}

/// egui 0.37 lays out a button's plain text in the style's
/// `override_text_color` when it has one, and in the widget state's
/// `fg_stroke` colour only when it has none (`WidgetText::into_galley_impl`
/// gives the override, the atom layout's fallback colour replaces only the
/// placeholder). Garim's style sets the override, so the dialogs' buttons
/// read in `fg-neutral`; the focused button takes the `active` look, whose
/// 1-point stroke is its focus indicator.
#[test]
fn the_dialogs_buttons_are_legible_in_egui_s_own_colours() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let visuals = super::style(theme).visuals;
        let widgets = &visuals.widgets;
        // A modal's default frame is `Frame::popup`, filled with this.
        let window = opaque(visuals.window_fill());
        let states = [
            ("inactive", &widgets.inactive),
            ("hovered", &widgets.hovered),
            ("active", &widgets.active),
        ];
        for (state, widget) in states {
            let text = visuals
                .override_text_color
                .unwrap_or(widget.fg_stroke.color);
            for (ground, fill) in [("window", window), (state, opaque(widget.weak_bg_fill))] {
                let measured = ratio(opaque(text), fill);
                assert!(
                    measured >= 4.5,
                    "{theme:?} {state} text on {ground}: {measured}"
                );
            }
        }
        let focused = widgets.active.bg_stroke;
        assert!(
            focused.width > 0.0,
            "{theme:?}: the focused look has no stroke"
        );
        for (ground, fill) in [
            ("window", window),
            ("active", opaque(widgets.active.weak_bg_fill)),
        ] {
            let measured = ratio(opaque(focused.color), fill);
            assert!(
                measured >= 3.0,
                "{theme:?} focus stroke on {ground}: {measured}"
            );
        }
    }
}

/// One exception as `design/tokens.json` records it and as [`ROWS`] holds
/// it: pair, where, light, dark, criterion, why.
type Exception = (String, String, Option<f64>, Option<f64>, String, String);

#[test]
fn the_recorded_exceptions_are_the_tests_own() {
    let json: serde_json::Value =
        serde_json::from_str(include_str!("../../../../design/tokens.json")).unwrap();
    let contrast = &json["contrast"];
    assert_eq!(contrast["standard"], "WCAG 2.2");
    let text = |value: &serde_json::Value| value.as_str().unwrap().to_owned();
    let recorded: Vec<Exception> = contrast["exceptions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| {
            let (light, dark) = (each["light"].as_f64(), each["dark"].as_f64());
            let (pair, what) = (text(&each["pair"]), text(&each["what"]));
            (
                pair,
                what,
                light,
                dark,
                text(&each["criterion"]),
                text(&each["why"]),
            )
        })
        .collect();
    let ours: Vec<Exception> = ROWS
        .iter()
        .filter_map(|row| match row.expect {
            Expect::Meets => None,
            Expect::Below {
                light,
                dark,
                criterion,
                why,
            } => Some((
                row.name(),
                row.what.into(),
                light,
                dark,
                criterion.into(),
                why.into(),
            )),
        })
        .collect();
    assert_eq!(recorded, ours);
}
