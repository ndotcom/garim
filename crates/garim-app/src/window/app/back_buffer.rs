// SPDX-License-Identifier: GPL-3.0-or-later
//! MEASURING BRANCH, never merged: whether the window's frame reaches the
//! OpenGL back buffer.
//!
//! With `GARIM_MEASURE_BACK_BUFFER=1` (`start::measuring_back_buffer`) the
//! window asks eframe for the back buffer on the drawn passes of
//! [`ASK_AT`]. eframe 0.37 reads it right after the paint and before the
//! swap (`glow_integration.rs`, `read_screen_rgba` then `swap_buffers`)
//! and hands it to the command's callback, which logs one line: the
//! image's size, `pixels_per_point`, whether two points Garim itself
//! painted hold the colour it painted there and their alpha, and three
//! counts over the image. No colour value of any pixel is logged or kept:
//! the window shows the camera's picture. The image is dropped once the
//! line is made; nothing is written to a file.

use egui::{Color32, ColorImage, Id, Pos2, Rect, Ui, ViewportCommand};

use crate::theme::tokens;

/// MEASURING BRANCH, never merged: the drawn passes on which the back
/// buffer is read, the first counted as 1.
pub(super) const ASK_AT: [u32; 3] = [3, 30, 120];

/// MEASURING BRANCH, never merged: two points of Garim's own paint, in
/// points, each with the colour painted there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Points {
    /// The centre of the top bar: only the bar's fill is painted there
    /// (the name ends near the left edge, the buttons sit at the right).
    pub(super) bar: (Pos2, Color32),
    /// The middle of the block's bottom margin: the block's fill, and
    /// nothing else, lies between its last content and its bottom edge.
    pub(super) base: (Pos2, Color32),
}

/// MEASURING BRANCH, never merged: the reads of one window.
#[derive(Debug, Default)]
pub(super) struct BackBuffer {
    /// The drawn passes counted so far.
    drawn: u32,
}

fn armed() -> Id {
    Id::unique("garim-measure-back-buffer-armed")
}

pub(super) fn points_id() -> Id {
    Id::unique("garim-measure-back-buffer-points")
}

/// MEASURING BRANCH, never merged: under a minimal window mode, the one
/// point read: the measuring page's panel, in points, with its fill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Panel(pub(super) (Pos2, Color32));

pub(super) fn panel_id() -> Id {
    Id::unique("garim-measure-back-buffer-panel")
}

impl BackBuffer {
    /// Before a drawn pass's paint: the paint is to note its points
    /// ([`note`], [`note_panel`]), and an earlier pass's points are dropped.
    pub(super) fn arm(&self, ctx: &egui::Context) {
        ctx.data_mut(|data| {
            data.insert_temp(armed(), true);
            data.remove::<Points>(points_id());
            data.remove::<Panel>(panel_id());
        });
    }

    /// After a drawn pass: counts it; on the first, logs the font atlas'
    /// line ([`atlas_line`]); on a pass of [`ASK_AT`], asks for the back
    /// buffer with this pass's points.
    pub(super) fn drawn(&mut self, ctx: &egui::Context) {
        self.drawn = self.drawn.saturating_add(1);
        if self.drawn == 1 {
            let side = ctx.input(|input| input.max_texture_side);
            let atlas = ctx.fonts(|fonts| fonts.font_image_size());
            tracing::info!("{}", atlas_line(side, atlas));
        }
        let Some(index) = ASK_AT.iter().position(|pass| *pass == self.drawn) else {
            return;
        };
        let (read, pass) = (index + 1, self.drawn);
        let points = ctx.data(|data| data.get_temp::<Points>(points_id()));
        let panel = ctx.data(|data| data.get_temp::<Panel>(panel_id()));
        let pixels_per_point = ctx.pixels_per_point();
        let callback = egui::ScreenshotCallback::new(move |image| {
            let line = match (points, panel) {
                (None, Some(panel)) => reading_panel(&image, pixels_per_point, panel),
                _ => reading(&image, pixels_per_point, points),
            };
            drop(image);
            tracing::info!("back buffer read={read} pass={pass} {line}");
        });
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(callback));
    }
}

/// MEASURING BRANCH, never merged: called by the measuring page with its
/// panel's rect and fill; notes the panel's centre when armed. The page's
/// label sits at the panel's top left, so the centre holds the fill alone.
pub(super) fn note_panel(ctx: &egui::Context, panel: Rect, fill: Color32) {
    if ctx.data(|data| data.get_temp::<bool>(armed()).unwrap_or(false)) {
        ctx.data_mut(|data| data.insert_temp(panel_id(), Panel((panel.center(), fill))));
    }
}

/// MEASURING BRANCH, never merged: called by the main screen's paint with
/// the bar's rect and the rect of the bar and the block together; notes
/// the two [`Points`] when armed, and does nothing otherwise.
pub(super) fn note(ui: &Ui, bar: Rect, painted: Rect) {
    let ctx = ui.ctx();
    if !ctx.data(|data| data.get_temp::<bool>(armed()).unwrap_or(false)) {
        return;
    }
    // The colour both the bar (`chrome::paint_bar`) and the block
    // (`app::block`) are filled with.
    let fill = tokens::palette(ctx.theme()).bg_layer_default.color32();
    let base = Pos2::new(
        painted.center().x,
        painted.bottom() - tokens::space::X4 / 2.0,
    );
    let points = Points {
        bar: (bar.center(), fill),
        base: (base, fill),
    };
    ctx.data_mut(|data| data.insert_temp(points_id(), points));
}

/// What one point of the image says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Point {
    /// The pixel, or `None` when the point lies outside the image.
    at: Option<[usize; 2]>,
    /// The pixel's RGB is the painted colour's within ±2 per channel.
    as_painted: bool,
    /// The pixel's alpha.
    alpha: Option<u8>,
}

/// MEASURING BRANCH, never merged: what one read of the back buffer
/// says, with no colour value of any pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Reading {
    size: [usize; 2],
    pixels_per_point: f32,
    /// `None` when the pass painted no main screen.
    points: Option<[Point; 2]>,
    /// Under a minimal window mode, the panel's one point instead.
    panel: Option<Point>,
    /// Pixels exactly (0, 0, 0, 0).
    clear: usize,
    /// Pixels exactly (0, 0, 0, 255).
    black: usize,
    /// All others.
    other: usize,
}

/// MEASURING BRANCH, never merged: the reading of `image` for `points`,
/// placed by `pixels_per_point`.
pub(super) fn reading(
    image: &ColorImage,
    pixels_per_point: f32,
    points: Option<Points>,
) -> Reading {
    let (mut clear, mut black) = (0, 0);
    for pixel in &image.pixels {
        if *pixel == Color32::TRANSPARENT {
            clear += 1;
        } else if *pixel == Color32::BLACK {
            black += 1;
        }
    }
    let point = |(pos, colour): (Pos2, Color32)| look(image, pos * pixels_per_point, colour);
    Reading {
        size: image.size,
        pixels_per_point,
        points: points.map(|points| [point(points.bar), point(points.base)]),
        panel: None,
        clear,
        black,
        other: image.pixels.len() - clear - black,
    }
}

/// MEASURING BRANCH, never merged: the reading of `image` under a minimal
/// window mode, for its one point `panel`.
pub(super) fn reading_panel(image: &ColorImage, pixels_per_point: f32, panel: Panel) -> Reading {
    let (pos, colour) = panel.0;
    Reading {
        panel: Some(look(image, pos * pixels_per_point, colour)),
        ..reading(image, pixels_per_point, None)
    }
}

/// MEASURING BRANCH, never merged: the font atlas' line: whether egui's
/// font texture fits the largest texture side the renderer reports.
pub(super) fn atlas_line(max_texture_side: usize, [width, height]: [usize; 2]) -> String {
    let fits = width <= max_texture_side && height <= max_texture_side;
    format!("max_texture_side={max_texture_side} font_atlas={width}x{height} fits={fits}")
}

/// The point of `image` at `pixel` (in pixels) against `colour`.
fn look(image: &ColorImage, pixel: Pos2, colour: Color32) -> Point {
    let [width, height] = image.size;
    let inside = |value: f32, limit: usize| {
        (value >= 0.0 && value < limit as f32).then_some(value.floor() as usize)
    };
    let at = inside(pixel.x, width).zip(inside(pixel.y, height));
    let Some((x, y)) = at else {
        return Point {
            at: None,
            as_painted: false,
            alpha: None,
        };
    };
    let found = image.pixels[y * width + x];
    let near = |a: u8, b: u8| a.abs_diff(b) <= 2;
    Point {
        at: Some([x, y]),
        as_painted: near(found.r(), colour.r())
            && near(found.g(), colour.g())
            && near(found.b(), colour.b()),
        alpha: Some(found.a()),
    }
}

impl std::fmt::Display for Reading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [width, height] = self.size;
        write!(
            f,
            "size={width}x{height} pixels_per_point={}",
            self.pixels_per_point
        )?;
        match (self.points, self.panel) {
            (Some([bar, base]), _) => {
                write_point(f, "bar", bar)?;
                write_point(f, "base", base)?;
            }
            (None, Some(panel)) => write_point(f, "panel", panel)?,
            (None, None) => write!(f, " points=none")?,
        }
        write!(
            f,
            " clear={} black={} other={}",
            self.clear, self.black, self.other
        )
    }
}

fn write_point(f: &mut std::fmt::Formatter<'_>, name: &str, point: Point) -> std::fmt::Result {
    match point.at {
        Some([x, y]) => write!(f, " {name}_at={x},{y}")?,
        None => write!(f, " {name}_at=-")?,
    }
    write!(f, " {name}_as_painted={}", point.as_painted)?;
    match point.alpha {
        Some(alpha) => write!(f, " {name}_alpha={alpha}"),
        None => write!(f, " {name}_alpha=-"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAINTED: Color32 = Color32::from_rgb(40, 80, 120);

    fn filled(colour: Color32) -> ColorImage {
        ColorImage::new([4, 4], vec![colour; 16])
    }

    fn at(x: f32, y: f32) -> Points {
        Points {
            bar: (Pos2::new(x, y), PAINTED),
            base: (Pos2::new(0.0, 0.0), PAINTED),
        }
    }

    #[test]
    fn a_pixel_of_the_painted_colour_is_as_painted() {
        let line = reading(&filled(PAINTED), 1.0, Some(at(1.0, 1.0))).to_string();
        assert!(
            line.contains("bar_at=1,1 bar_as_painted=true bar_alpha=255"),
            "{line}"
        );
        let other = Color32::from_rgb(0, 80, 120);
        let line = reading(&filled(other), 1.0, Some(at(1.0, 1.0))).to_string();
        assert!(
            line.contains("bar_as_painted=false bar_alpha=255"),
            "{line}"
        );
    }

    #[test]
    fn two_per_channel_is_as_painted_and_three_is_not() {
        let two = Color32::from_rgb(42, 78, 122);
        let line = reading(&filled(two), 1.0, Some(at(0.0, 0.0))).to_string();
        assert!(line.contains("bar_as_painted=true"), "{line}");
        let three = Color32::from_rgb(40, 80, 123);
        let line = reading(&filled(three), 1.0, Some(at(0.0, 0.0))).to_string();
        assert!(line.contains("bar_as_painted=false"), "{line}");
    }

    #[test]
    fn the_point_is_placed_by_pixels_per_point() {
        let mut image = filled(Color32::WHITE);
        image.pixels[2 * 4 + 2] = PAINTED;
        let line = reading(&image, 2.0, Some(at(1.25, 1.25))).to_string();
        assert!(line.contains("bar_at=2,2 bar_as_painted=true"), "{line}");
    }

    #[test]
    fn the_three_counts_cover_the_image() {
        let mut image = filled(PAINTED);
        for index in [0, 5, 15] {
            image.pixels[index] = Color32::TRANSPARENT;
        }
        for index in [1, 2] {
            image.pixels[index] = Color32::BLACK;
        }
        let line = reading(&image, 1.0, None).to_string();
        assert_eq!(
            line,
            "size=4x4 pixels_per_point=1 points=none clear=3 black=2 other=11"
        );
    }

    #[test]
    fn a_point_outside_the_image_is_not_as_painted() {
        for (x, y) in [(4.0, 0.0), (0.0, 4.0), (-1.0, 0.0), (f32::NAN, 0.0)] {
            let line = reading(&filled(PAINTED), 1.0, Some(at(x, y))).to_string();
            assert!(
                line.contains("bar_at=- bar_as_painted=false bar_alpha=-"),
                "{x} {y}: {line}"
            );
        }
    }

    /// The minimal modes' one point, named `panel`, with the three counts.
    #[test]
    fn the_panels_point_is_read_alone() {
        let mut image = filled(PAINTED);
        image.pixels[0] = Color32::TRANSPARENT;
        let panel = Panel((Pos2::new(2.0, 2.0), PAINTED));
        let line = reading_panel(&image, 1.0, panel).to_string();
        assert_eq!(
            line,
            "size=4x4 pixels_per_point=1 panel_at=2,2 panel_as_painted=true panel_alpha=255 \
             clear=1 black=0 other=15"
        );
        let elsewhere = Panel((Pos2::new(9.0, 2.0), PAINTED));
        let line = reading_panel(&image, 1.0, elsewhere).to_string();
        assert!(
            line.contains("panel_at=- panel_as_painted=false panel_alpha=-"),
            "{line}"
        );
        let other = Panel((Pos2::new(2.0, 2.0), Color32::from_rgb(40, 110, 200)));
        let line = reading_panel(&image, 1.0, other).to_string();
        assert!(line.contains("panel_as_painted=false"), "{line}");
    }

    /// The font atlas fits when neither side exceeds the largest texture.
    #[test]
    fn the_atlas_line_says_whether_the_atlas_fits() {
        assert_eq!(
            atlas_line(8192, [2048, 64]),
            "max_texture_side=8192 font_atlas=2048x64 fits=true"
        );
        assert!(atlas_line(2048, [2048, 2048]).ends_with("fits=true"));
        assert!(atlas_line(2048, [2049, 64]).ends_with("fits=false"));
        assert!(atlas_line(2048, [64, 4096]).ends_with("fits=false"));
    }

    /// No colour value of a pixel reaches the line: only the names, the
    /// geometry, the booleans, the alpha and the counts.
    #[test]
    fn the_line_carries_no_colour_value() {
        let odd = Color32::from_rgb(201, 173, 157);
        let line = reading(&filled(odd), 1.0, Some(at(1.0, 1.0))).to_string();
        for value in ["201", "173", "157"] {
            assert!(!line.contains(value), "{line}");
        }
    }
}
