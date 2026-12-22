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

impl BackBuffer {
    /// Before a drawn pass's paint: the main screen's paint is to note its
    /// points ([`note`]), and an earlier pass's points are dropped.
    pub(super) fn arm(&self, ctx: &egui::Context) {
        ctx.data_mut(|data| {
            data.insert_temp(armed(), true);
            data.remove::<Points>(points_id());
        });
    }

    /// After a drawn pass: counts it and, on a pass of [`ASK_AT`], asks for
    /// the back buffer with this pass's points.
    pub(super) fn drawn(&mut self, ctx: &egui::Context) {
        self.drawn = self.drawn.saturating_add(1);
        let Some(index) = ASK_AT.iter().position(|pass| *pass == self.drawn) else {
            return;
        };
        let (read, pass) = (index + 1, self.drawn);
        let points = ctx.data(|data| data.get_temp::<Points>(points_id()));
        let pixels_per_point = ctx.pixels_per_point();
        let callback = egui::ScreenshotCallback::new(move |image| {
            let line = reading(&image, pixels_per_point, points);
            drop(image);
            tracing::info!("back buffer read={read} pass={pass} {line}");
        });
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(callback));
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
        clear,
        black,
        other: image.pixels.len() - clear - black,
    }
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
        match self.points {
            Some([bar, base]) => {
                write_point(f, "bar", bar)?;
                write_point(f, "base", base)?;
            }
            None => write!(f, " points=none")?,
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
