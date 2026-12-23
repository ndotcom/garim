// SPDX-License-Identifier: GPL-3.0-or-later
//! The product's strong blur (`crates/garim-render/src/blur.rs`) as three
//! stages in f64, for one channel at a time: DOWN (tile means), the PASSES
//! (four rounds of a horizontal then a vertical five-tap pass, indices
//! clamped at the plane's edges) and UP (the product's bilinear scaling).
//! TODAY is the product's form without its roundings; the candidate forms
//! use a full-resolution weight plane (1 where the backdrop is seen, 0 under
//! the person). [`today_bytes`] is the same pipeline with the product's
//! three integer roundings, which must equal the product's blur byte for
//! byte: that is what ties these f64 forms to the product. The product
//! forms' backdrop and tile weights come through the render crate's
//! measuring exports ([`product_backdrop`], [`product_tiles`]).

use garim_core::{CaptureGeneration, CaptureTime, Frame, FrameMut, FrameSize, Matte, PixelFormat};

/// The small plane's long side, about (`blur.rs`'s `SMALL_LONG_SIDE`).
const SMALL_LONG_SIDE: usize = 80;
/// The passes' radius in texels (`blur.rs`'s `RADIUS`).
const RADIUS: usize = 2;
/// The taps of one pass.
const TAPS: usize = 2 * RADIUS + 1;
/// Rounds of (horizontal, vertical) passes (`blur.rs`'s `PASSES`).
const PASSES: usize = 4;
/// The product's one division after the passes: `TAPS^(2 PASSES)`.
const SCALE: u64 = 390_625;

/// A frame size and its small plane: tile `t` covers the pixels
/// `[f i, f i + f) x [f j, f j + f)` for `t = j small_width + i`, clipped at
/// the frame's edge as the product clips them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Grid {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) factor: usize,
    pub(super) small_width: usize,
    pub(super) small_height: usize,
}

impl Grid {
    /// A grid with its own factor: the tests use small planes.
    pub(super) fn new(width: usize, height: usize, factor: usize) -> Grid {
        Grid {
            width,
            height,
            factor,
            small_width: width.div_ceil(factor),
            small_height: height.div_ceil(factor),
        }
    }

    /// The product's grid for a frame of this size (`StrongBlur::new`).
    pub(super) fn product(width: usize, height: usize) -> Grid {
        let factor = width.max(height).div_ceil(SMALL_LONG_SIDE).max(1);
        Grid::new(width, height, factor)
    }

    pub(super) fn pixels(&self) -> usize {
        self.width * self.height
    }

    pub(super) fn texels(&self) -> usize {
        self.small_width * self.small_height
    }

    /// The texel whose tile holds pixel `(x, y)`.
    pub(super) fn texel_of(&self, x: usize, y: usize) -> usize {
        (y / self.factor) * self.small_width + x / self.factor
    }
}

/// How the passes treat the weights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Form {
    /// The product's: no weights.
    Today,
    /// Each tap weighted by its own texel's weight; the weight the taps lost
    /// goes to the pass's centre texel; no division.
    CentreFill,
    /// Colour times weight and the weight itself through TODAY's passes,
    /// the one divided by the other after the last pass.
    Normalised,
}

/// Where the weights enter the DOWN stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Placement {
    /// A tile's colour is its plain mean, its weight the mean weight.
    Tile,
    /// A tile's colour is the weighted mean of its pixels (the plain mean
    /// when no pixel has weight), its weight the mean weight.
    Pixel,
}

/// What DOWN and the passes made of one plane: the small plane, and for
/// the normalised form its blurred weight `D` (zero where TODAY's own
/// value stands in).
pub(super) struct Small {
    pub(super) values: Vec<f64>,
    pub(super) support: Option<Vec<f64>>,
}

/// DOWN and the PASSES of `form` over `plane` (one channel, frame-size),
/// with `weights` (frame-size; not read by TODAY).
pub(super) fn run(
    grid: &Grid,
    plane: &[f64],
    weights: &[f64],
    form: Form,
    placement: Placement,
) -> Small {
    match form {
        Form::Today => Small {
            values: today_small(grid, plane),
            support: None,
        },
        Form::CentreFill => {
            let (colour, weight) = down(grid, plane, weights, placement);
            let values = rounds(grid, colour, |from, taps, centre| {
                let (sum, kept) = taps.iter().fold((0.0, 0.0), |(s, k), &t| {
                    (s + weight[t] * from[t], k + weight[t])
                });
                (sum + (TAPS as f64 - kept) * from[centre]) / TAPS as f64
            });
            Small {
                values,
                support: None,
            }
        }
        Form::Normalised => normalised(grid, plane, weights, placement),
    }
}

/// The normalised form: `N = TODAY-passes(Wt C)`, `D = TODAY-passes(Wt)`,
/// `N / D` wherever `D > 0` (sums of non-negative terms: no epsilon), else
/// TODAY's own value at that texel. The dividers read give zero colour
/// where the weight is zero; a product cannot send black where the matte
/// is wrong, so TODAY's value stands in, and the run counts where a seen
/// pixel reads such a texel.
fn normalised(grid: &Grid, plane: &[f64], weights: &[f64], placement: Placement) -> Small {
    let (colour, weight) = down(grid, plane, weights, placement);
    let weighted = colour.iter().zip(&weight).map(|(c, w)| c * w).collect();
    let n = rounds(grid, weighted, mean_of_taps);
    let d = rounds(grid, weight, mean_of_taps);
    let today = today_small(grid, plane);
    let values = (0..grid.texels())
        .map(|t| if d[t] > 0.0 { n[t] / d[t] } else { today[t] })
        .collect();
    Small {
        values,
        support: Some(d),
    }
}

/// DOWN with weights: each tile's colour and weight (the mean weight). The
/// colour is the plain mean under [`Placement::Tile`], the weighted mean
/// under [`Placement::Pixel`] (the plain mean when no pixel has weight).
pub(super) fn down(
    grid: &Grid,
    plane: &[f64],
    weights: &[f64],
    placement: Placement,
) -> (Vec<f64>, Vec<f64>) {
    let sums = TileSums::of(grid, plane, Some(weights));
    let colour = (0..grid.texels())
        .map(|t| match placement {
            Placement::Pixel if sums.weight[t] > 0.0 => sums.product[t] / sums.weight[t],
            Placement::Tile | Placement::Pixel => sums.mean(t),
        })
        .collect();
    let weight = (0..grid.texels())
        .map(|t| sums.weight[t] / sums.count[t])
        .collect();
    (colour, weight)
}

/// TODAY's small plane of `plane`: plain tile means, then TODAY's passes.
fn today_small(grid: &Grid, plane: &[f64]) -> Vec<f64> {
    let sums = TileSums::of(grid, plane, None);
    let means = (0..grid.texels()).map(|t| sums.mean(t)).collect();
    rounds(grid, means, mean_of_taps)
}

/// Per tile: its pixel count, the sum of the plane, of the weights, and of
/// weight times plane.
struct TileSums {
    count: Vec<f64>,
    plane: Vec<f64>,
    weight: Vec<f64>,
    product: Vec<f64>,
}

impl TileSums {
    fn of(grid: &Grid, plane: &[f64], weights: Option<&[f64]>) -> TileSums {
        let n = grid.texels();
        let mut sums = TileSums {
            count: vec![0.0; n],
            plane: vec![0.0; n],
            weight: vec![0.0; n],
            product: vec![0.0; n],
        };
        for y in 0..grid.height {
            for x in 0..grid.width {
                let (t, p) = (grid.texel_of(x, y), y * grid.width + x);
                sums.count[t] += 1.0;
                sums.plane[t] += plane[p];
                if let Some(weights) = weights {
                    sums.weight[t] += weights[p];
                    sums.product[t] += weights[p] * plane[p];
                }
            }
        }
        sums
    }

    fn mean(&self, t: usize) -> f64 {
        self.plane[t] / self.count[t]
    }
}

/// The five tap indices of a pass along an axis of `len` texels at
/// `index`, clamped (`blur.rs`'s `clamped`).
fn axis(index: usize, len: usize) -> [usize; TAPS] {
    std::array::from_fn(|k| (index + k).saturating_sub(RADIUS).min(len - 1))
}

/// One pass over the small plane: each texel's value made by `combine`
/// from the plane before, its five taps' flat indices and its own.
fn one_pass(
    grid: &Grid,
    from: &[f64],
    horizontal: bool,
    combine: &mut impl FnMut(&[f64], [usize; TAPS], usize) -> f64,
) -> Vec<f64> {
    let (sw, sh) = (grid.small_width, grid.small_height);
    (0..grid.texels())
        .map(|t| {
            let (i, j) = (t % sw, t / sw);
            let taps = if horizontal {
                axis(i, sw).map(|k| j * sw + k)
            } else {
                axis(j, sh).map(|k| k * sw + i)
            };
            combine(from, taps, t)
        })
        .collect()
}

/// The product's four rounds of (horizontal, vertical) passes, each texel
/// made by `combine`.
fn rounds(
    grid: &Grid,
    mut values: Vec<f64>,
    mut combine: impl FnMut(&[f64], [usize; TAPS], usize) -> f64,
) -> Vec<f64> {
    for _ in 0..PASSES {
        for horizontal in [true, false] {
            values = one_pass(grid, &values, horizontal, &mut combine);
        }
    }
    values
}

/// TODAY's pass: the plain mean of the five taps.
fn mean_of_taps(from: &[f64], taps: [usize; TAPS], _: usize) -> f64 {
    taps.iter().map(|&k| from[k]).sum::<f64>() / TAPS as f64
}

/// The product's bilinear lookup (`blur.rs`'s `Lerp::at`): the two texels
/// around a frame position and the weight of the second out of
/// `2 factor`. A position whose `2 pos + 1` is below `factor` takes texel 0
/// alone; one at or past the last texel's centre the last alone.
pub(super) fn lerp_at(position: usize, factor: usize, small: usize) -> (usize, usize, usize) {
    let twice = 2 * position + 1;
    let last = small.saturating_sub(1);
    let Some(offset) = twice.checked_sub(factor) else {
        return (0, 0, 0);
    };
    let low = offset / (2 * factor);
    if low >= last {
        return (last, last, 0);
    }
    (low, low + 1, offset % (2 * factor))
}

/// The up-scaling's taps for every frame column and row, made once.
pub(super) struct Up {
    span: f64,
    columns: Vec<(usize, usize, f64)>,
    rows: Vec<(usize, usize, f64)>,
    small_width: usize,
}

impl Up {
    pub(super) fn new(grid: &Grid) -> Up {
        let axis = |len: usize, small: usize| -> Vec<(usize, usize, f64)> {
            (0..len)
                .map(|p| {
                    let (low, high, weight) = lerp_at(p, grid.factor, small);
                    (low, high, weight as f64)
                })
                .collect()
        };
        Up {
            span: (2 * grid.factor) as f64,
            columns: axis(grid.width, grid.small_width),
            rows: axis(grid.height, grid.small_height),
            small_width: grid.small_width,
        }
    }

    /// The (up to) four texels pixel `(x, y)` reads and their weights,
    /// which sum to one; a tap of weight zero may repeat a texel.
    pub(super) fn taps(&self, x: usize, y: usize) -> [(usize, f64); 4] {
        let (left, right, across) = self.columns[x];
        let (top, bottom, down) = self.rows[y];
        let (b, a) = (across / self.span, down / self.span);
        let at = |row: usize, column: usize| row * self.small_width + column;
        [
            (at(top, left), (1.0 - a) * (1.0 - b)),
            (at(top, right), (1.0 - a) * b),
            (at(bottom, left), a * (1.0 - b)),
            (at(bottom, right), a * b),
        ]
    }

    /// The up-scaled value of `small` at pixel `(x, y)`.
    pub(super) fn at(&self, small: &[f64], x: usize, y: usize) -> f64 {
        self.taps(x, y).iter().map(|&(t, w)| w * small[t]).sum()
    }
}

/// TODAY with the product's three roundings, in integers, over a BGRA frame
/// of `grid`'s size: BGRA out, alpha 0xFF. Must equal the product's blur.
pub(super) fn today_bytes(grid: &Grid, bgra: &[u8]) -> Vec<u8> {
    let mut small = tile_means_rounded(grid, bgra);
    let sw = grid.small_width;
    for _ in 0..PASSES {
        for horizontal in [true, false] {
            small = (0..grid.texels() * 3)
                .map(|n| {
                    let (t, c) = (n / 3, n % 3);
                    let (i, j) = (t % sw, t / sw);
                    let taps = if horizontal {
                        axis(i, sw).map(|k| j * sw + k)
                    } else {
                        axis(j, grid.small_height).map(|k| k * sw + i)
                    };
                    taps.iter().map(|&k| small[3 * k + c]).sum()
                })
                .collect();
        }
    }
    for value in &mut small {
        *value = (*value + SCALE / 2) / SCALE;
    }
    up_rounded(grid, &small)
}

/// DOWN with the product's rounding: each tile's mean per channel,
/// `(sum + count / 2) / count` (`blur.rs:195`).
fn tile_means_rounded(grid: &Grid, bgra: &[u8]) -> Vec<u64> {
    let mut sums = vec![0u64; grid.texels() * 3];
    let mut counts = vec![0u64; grid.texels()];
    for (p, px) in bgra.as_chunks::<4>().0.iter().enumerate() {
        let t = grid.texel_of(p % grid.width, p / grid.width);
        counts[t] += 1;
        for c in 0..3 {
            sums[3 * t + c] += u64::from(px[c]);
        }
    }
    for (n, sum) in sums.iter_mut().enumerate() {
        let count = counts[n / 3].max(1);
        *sum = (*sum + count / 2) / count;
    }
    sums
}

/// UP with the product's rounding: two rows blended unrounded, then the
/// columns, one division `(value + whole / 2) / whole` (`blur.rs:206-226`).
fn up_rounded(grid: &Grid, small: &[u64]) -> Vec<u8> {
    let span = 2 * grid.factor as u64;
    let whole = span * span;
    let row_len = 3 * grid.small_width;
    let mut out = Vec::with_capacity(grid.pixels() * 4);
    for y in 0..grid.height {
        let (low, high, w) = lerp_at(y, grid.factor, grid.small_height);
        let blend: Vec<u64> = (0..row_len)
            .map(|n| {
                small[low * row_len + n] * (span - w as u64) + small[high * row_len + n] * w as u64
            })
            .collect();
        for x in 0..grid.width {
            let (left, right, w) = lerp_at(x, grid.factor, grid.small_width);
            for c in 0..3 {
                let value =
                    blend[3 * left + c] * (span - w as u64) + blend[3 * right + c] * w as u64;
                out.push(((value + whole / 2) / whole).min(255) as u8);
            }
            out.push(0xFF);
        }
    }
    out
}

/// The product's strong blur of a BGRA frame of `grid`'s size, through the
/// render crate's measuring export (`bounds::strong_blurred` on the branch
/// `measure/matte-bounds`, made size-generic).
pub(super) fn product_blur(grid: &Grid, bgra: &[u8]) -> Option<Vec<u8>> {
    through_product(grid, bgra, |input, view| {
        garim_render::strong_blur(input, view)
    })
}

/// How far, in levels, the tool's f64 product form may be from the
/// product's `weighted_backdrop` bytes for the same weights. The product
/// rounds four times where the f64 form does not: the downscale's tile mean
/// (half a level); each of the eight weighted passes (`(n + 127) / 255`,
/// at most 128/255 of a unit at that pass's scale of 5^k, which the later
/// passes carry with non-negative coefficients summing to 5 and the one
/// division by 5^8 shrinks to (128/255) / 5^k: summed over k = 1 .. 8,
/// (128/255) (1 - 5^-8) / 4 = 0.1255); the finish's division (half a
/// level); and the upscale (half a level). Every stage is a convex
/// combination, so earlier errors do not grow: 0.5 + 0.1255 + 0.5 + 0.5 =
/// 1.6255, rounded up.
pub(super) const PRODUCT_BOUND: f64 = 1.63;

/// The largest difference, over every colour channel of every pixel,
/// between the up-scaled small planes `ours` and the BGRA bytes `product`.
pub(super) fn worst_against(grid: &Grid, up: &Up, ours: &[Small; 3], product: &[u8]) -> f64 {
    let mut worst = 0.0f64;
    for p in 0..grid.pixels() {
        let (x, y) = (p % grid.width, p / grid.width);
        for (c, small) in ours.iter().enumerate() {
            let byte = product
                .get(4 * p + c)
                .copied()
                .map_or(f64::INFINITY, f64::from);
            worst = worst.max((up.at(&small.values, x, y) - byte).abs());
        }
    }
    worst
}

/// The product's blur backdrop of a BGRA frame of `grid`'s size under the
/// matte `matte` with the person grown by `grow` tiles, through the render
/// crate's measuring export `weighted_backdrop`; `None` when it refuses.
pub(super) fn product_backdrop(
    grid: &Grid,
    bgra: &[u8],
    matte: (&[u8], usize, usize),
    grow: usize,
) -> Option<Vec<u8>> {
    let matte = matte_of(matte)?;
    through_product(grid, bgra, |input, view| {
        garim_render::weighted_backdrop(input, &matte, grow, view).ok()
    })
}

/// The product's tile weights of `matte` for a frame of `width` x `height`,
/// with the person grown by `grow` tiles (`garim_render::tile_weights`).
pub(super) fn product_tiles(
    matte: (&[u8], usize, usize),
    width: usize,
    height: usize,
    grow: usize,
) -> Option<(Vec<u8>, usize, usize)> {
    garim_render::tile_weights(&matte_of(matte)?, width, height, grow)
}

/// A product `Matte` holding these weights, unstamped: the exports read
/// only its size and weights. `None` when the length does not fit.
fn matte_of((alpha, width, height): (&[u8], usize, usize)) -> Option<Matte> {
    let mut matte = Matte::new(width, height)?;
    let into = matte.alpha_mut();
    if into.len() != alpha.len() {
        return None;
    }
    into.copy_from_slice(alpha);
    Some(matte)
}

/// `draw` run on `bgra` as a product `Frame` of `grid`'s size into a new
/// BGRA buffer of the same size.
fn through_product(
    grid: &Grid,
    bgra: &[u8],
    draw: impl FnOnce(&Frame<'_>, &mut FrameMut<'_>) -> Option<()>,
) -> Option<Vec<u8>> {
    let width = u32::try_from(grid.width).ok()?;
    let height = u32::try_from(grid.height).ok()?;
    let size = FrameSize::new(width, height).ok()?;
    let input = Frame::new(
        PixelFormat::Bgra8,
        size,
        CaptureGeneration::next(),
        0,
        CaptureTime::from_duration(std::time::Duration::ZERO),
        (bgra, grid.width * 4),
    )
    .ok()?;
    let mut out = vec![0; bgra.len()];
    let mut view = FrameMut::new(PixelFormat::Bgra8, size, (&mut out, grid.width * 4)).ok()?;
    draw(&input, &mut view)?;
    Some(out)
}

/// Channel `c` (0 B, 1 G, 2 R) of a BGRA frame as f64 levels.
pub(super) fn channel(bgra: &[u8], c: usize) -> Vec<f64> {
    bgra.as_chunks::<4>()
        .0
        .iter()
        .map(|px| f64::from(px[c]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TODAY's full-resolution result of `plane`.
    fn today_full(grid: &Grid, plane: &[f64]) -> Vec<f64> {
        let small = run(grid, plane, &[], Form::Today, Placement::Tile);
        let up = Up::new(grid);
        (0..grid.pixels())
            .map(|p| up.at(&small.values, p % grid.width, p / grid.width))
            .collect()
    }

    /// A structured BGRA frame: in B, step edges at x = 16k - 3 and
    /// 16k + 3; in G a gradient; in R content up to the border (255 on the
    /// outer two rows and columns).
    fn structured(width: usize, height: usize) -> Vec<u8> {
        let mut bgra = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                let b = if (x + 3) % 16 < 6 { 230 } else { 20 };
                let g = ((x + 2 * y) % 256) as u8;
                let border = x < 2 || y < 2 || x + 2 >= width || y + 2 >= height;
                let r = if border {
                    255
                } else {
                    ((x * 7 + y * 13) % 200) as u8
                };
                bgra.extend_from_slice(&[b, g, r, 0xFF]);
            }
        }
        bgra
    }

    #[test]
    fn todays_bytes_are_the_products_blur() {
        let grid = Grid::product(1280, 720);
        assert_eq!(
            (grid.factor, grid.small_width, grid.small_height),
            (16, 80, 45)
        );
        let frame = structured(1280, 720);
        let product = product_blur(&grid, &frame).unwrap();
        let ours = today_bytes(&grid, &frame);
        let differing = (0..grid.pixels())
            .flat_map(|p| (0..3).map(move |c| 4 * p + c))
            .filter(|&i| ours[i] != product[i])
            .count();
        assert_eq!(differing, 0);
    }

    /// The f64 TODAY the numbers use is within 1.5 levels of the product's
    /// bytes everywhere: three roundings of half a level each, carried
    /// through convex steps.
    #[test]
    fn todays_f64_is_within_one_and_a_half_levels_of_the_products_blur() {
        let grid = Grid::product(1280, 720);
        let frame = structured(1280, 720);
        let product = product_blur(&grid, &frame).unwrap();
        let mut worst = 0.0f64;
        for c in 0..3 {
            let full = today_full(&grid, &channel(&frame, c));
            for (p, value) in full.iter().enumerate() {
                worst = worst.max((value - f64::from(product[4 * p + c])).abs());
            }
        }
        assert!(worst <= 1.5, "{worst}");
    }

    /// The f64 backdrop of candidate `name` over `frame`'s three channels.
    fn backdrop_of(
        grid: &Grid,
        weights: &super::super::planes::Weights,
        name: &str,
        frame: &[u8],
    ) -> [Small; 3] {
        let candidate = super::super::planes::named(name);
        std::array::from_fn(|c| candidate.run(grid, weights, &channel(frame, c)).unwrap())
    }

    /// The soft-edged block matte of the control: 255 on texels 96 ..= 127
    /// x 32 ..= 63 (x = 480 .. 639, y = 160 .. 319), 170 and 85 on the two
    /// rings round it.
    fn soft_block() -> Vec<u8> {
        super::super::planes::block_matte(96..=127, 32..=63, true)
    }

    /// THE CONTROL: the tool's f64 p-tile-N backdrop of a structured frame
    /// against the product's `weighted_backdrop` bytes for the same grow,
    /// on the product's grid, within 1.63 levels in every channel of every
    /// pixel (the bound's arithmetic is at [`PRODUCT_BOUND`]).
    #[test]
    fn the_product_control_passes_on_a_structured_frame() {
        let grid = Grid::product(1280, 720);
        let frame = structured(1280, 720);
        let alpha = soft_block();
        let weights = super::super::planes::with_product(&alpha);
        let up = Up::new(&grid);
        for (grow, name) in ["p-tile", "p-tile-1", "p-tile-2"].into_iter().enumerate() {
            let ours = backdrop_of(&grid, &weights, name, &frame);
            let product = product_backdrop(&grid, &frame, (&alpha, 256, 144), grow).unwrap();
            let worst = worst_against(&grid, &up, &ours, &product);
            println!("control grow {grow}: worst {worst}");
            assert!(worst <= PRODUCT_BOUND, "grow {grow}: {worst}");
        }
    }

    /// THE CONTROL'S POWER: it fails when the tool's weights are not the
    /// product's. The tool at grow 1 against the product at grow 0: the
    /// ring of tiles the grow sets from partial weight to 0 keeps its own
    /// tile mean instead of a blend with its neighbours, which in the
    /// structured frame's G gradient (16 levels a tile across, 32 down)
    /// moves those tiles by several levels. The tool's weights flipped top
    /// to bottom put the zero block at tile rows 25 ..= 34 instead of
    /// 10 ..= 19: both regions change from blended to kept.
    #[test]
    fn the_product_control_fails_on_other_weights() {
        let grid = Grid::product(1280, 720);
        let frame = structured(1280, 720);
        let alpha = soft_block();
        let up = Up::new(&grid);
        let product = product_backdrop(&grid, &frame, (&alpha, 256, 144), 0).unwrap();
        let weights = super::super::planes::with_product(&alpha);
        let grown = backdrop_of(&grid, &weights, "p-tile-1", &frame);
        let worst = worst_against(&grid, &up, &grown, &product);
        println!("power grow 1 against 0: worst {worst}");
        assert!(worst > PRODUCT_BOUND, "grow 1 against 0: {worst}");

        let flipped = super::super::planes::Weights::with_product(&grid, (&alpha, 256, 144), |g| {
            let (bytes, w, h) = super::super::planes::product_tiles(&alpha, g)?;
            let rows: Vec<u8> = bytes.chunks(w).rev().flatten().copied().collect();
            Some((rows, w, h))
        })
        .unwrap();
        let ours = backdrop_of(&grid, &flipped, "p-tile", &frame);
        let worst = worst_against(&grid, &up, &ours, &product);
        println!("power flipped: worst {worst}");
        assert!(worst > PRODUCT_BOUND, "flipped: {worst}");
    }

    /// An 8 x 2 plane at factor 2: tiles 0 to 2 are 0, tile 3 (x = 6, 7)
    /// holds 20, 0 over 10, 10: mean 10. Small plane [0, 0, 0, 10], one
    /// row, so every vertical pass is the identity. A horizontal pass on
    /// four texels, clamped: out0 = (3a0 + a1 + a2) / 5,
    /// out1 = (2a0 + a1 + a2 + a3) / 5, out2 = (a0 + a1 + a2 + 2a3) / 5,
    /// out3 = (a1 + a2 + 3a3) / 5.
    /// Pass 1: [0, 10/5, 20/5, 30/5] = [0, 2, 4, 6].
    /// Pass 2: [6/5, 12/5, 18/5, 24/5] = [1.2, 2.4, 3.6, 4.8].
    /// Pass 3: [(3.6 + 2.4 + 3.6) / 5, (2.4 + 2.4 + 3.6 + 4.8) / 5,
    /// (1.2 + 2.4 + 3.6 + 9.6) / 5, (2.4 + 3.6 + 14.4) / 5]
    /// = [1.92, 2.64, 3.36, 4.08].
    /// Pass 4: [(5.76 + 2.64 + 3.36) / 5, (3.84 + 2.64 + 3.36 + 4.08) / 5,
    /// (1.92 + 2.64 + 3.36 + 8.16) / 5, (2.64 + 3.36 + 12.24) / 5]
    /// = [2.352, 2.784, 3.216, 3.648].
    /// Up, span 4: x = 0 has 2x + 1 = 1 < 2: texel 0 alone, 2.352;
    /// x = 1: offset 1, texels 0, 1 at 3/4, 1/4: 1.764 + 0.696 = 2.46;
    /// x = 4: offset 7, texels 1, 2 at 1/4, 3/4: 0.696 + 2.412 = 3.108;
    /// x = 7: offset 13, low 3 = the last: 3.648. Rows: y = 0 has
    /// 2y + 1 < 2, y = 1 is past the last (only) row: both read row 0.
    #[test]
    fn today_in_f64_matches_hand_values() {
        let grid = Grid::new(8, 2, 2);
        let mut plane = vec![0.0; 16];
        plane[6] = 20.0;
        plane[14] = 10.0;
        plane[15] = 10.0;
        let small = run(&grid, &plane, &[], Form::Today, Placement::Tile);
        let expected = [2.352, 2.784, 3.216, 3.648];
        for (got, want) in small.values.iter().zip(expected) {
            assert!((got - want).abs() < 1e-12, "{:?}", small.values);
        }
        let up = Up::new(&grid);
        for y in 0..2 {
            for (x, want) in [(0, 2.352), (1, 2.46), (4, 3.108), (7, 3.648)] {
                let got = up.at(&small.values, x, y);
                assert!((got - want).abs() < 1e-12, "x {x} y {y}: {got}");
            }
        }
    }

    // --- The candidate forms ---

    const FORMS: [(Form, Placement); 5] = [
        (Form::Today, Placement::Tile),
        (Form::CentreFill, Placement::Tile),
        (Form::CentreFill, Placement::Pixel),
        (Form::Normalised, Placement::Tile),
        (Form::Normalised, Placement::Pixel),
    ];

    /// A frame-size plane made by `f(x, y)`.
    fn plane_of(grid: &Grid, f: impl Fn(usize, usize) -> f64) -> Vec<f64> {
        (0..grid.pixels())
            .map(|p| f(p % grid.width, p / grid.width))
            .collect()
    }

    /// Deterministic values in [0, 1): a fixed linear congruence.
    fn noise(seed: u64, n: usize) -> Vec<f64> {
        let mut state = seed;
        (0..n)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (state >> 11) as f64 / (1u64 << 53) as f64
            })
            .collect()
    }

    fn close(a: &[f64], b: &[f64], tolerance: f64) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tolerance)
    }

    /// Two texels in one row (a 4 x 2 frame at factor 2): texel 0 is
    /// background (weight 1, colour 5), texel 1 the person (weight 0,
    /// colour 10). A centre-fill pass on two texels, clamped: texel 0's taps
    /// are 0, 0, 0, 1, 1 with weights 1, 1, 1, 0, 0: (3 x 5 + 2 x 5) / 5 = 5,
    /// it keeps 5. Texel 1's taps are 0, 0, 1, 1, 1: two of weight 1 bring
    /// 2 x 5, the three of weight 0 bring nothing, and the lost weight 3
    /// goes to the centre: (10 + 3 c1) / 5 = 2 + 0.6 c1. The vertical pass
    /// of a one-row plane gives each texel its own value. Four rounds:
    /// 10 -> 8 -> 6.8 -> 6.08 -> 5.648. Weighting every tap by the
    /// centre's weight (0) would have kept 10.
    #[test]
    fn centre_fill_weights_each_tap_by_its_own_weight_not_the_centres() {
        let grid = Grid::new(4, 2, 2);
        let plane = plane_of(&grid, |x, _| if x < 2 { 5.0 } else { 10.0 });
        let weights = plane_of(&grid, |x, _| if x < 2 { 1.0 } else { 0.0 });
        let small = run(&grid, &plane, &weights, Form::CentreFill, Placement::Tile);
        assert!(
            close(&small.values, &[5.0, 5.648], 1e-12),
            "{:?}",
            small.values
        );
    }

    /// One 4 x 4 tile whose right half is the person (indicator 1, weight
    /// 0) and left half background (indicator 0, weight 1), the weight
    /// plane handed in directly. Tile placement: colour = the plain mean,
    /// 8 / 16 = 0.5. Pixel placement: colour = sum(w I) / sum(w) = 0 / 8 =
    /// 0. A one-texel plane keeps its colour through either form's passes.
    #[test]
    fn a_binary_tile_split_tile_against_pixel() {
        let grid = Grid::new(4, 4, 4);
        let person = plane_of(&grid, |x, _| if x >= 2 { 1.0 } else { 0.0 });
        let weights: Vec<f64> = person.iter().map(|i| 1.0 - i).collect();
        for form in [Form::CentreFill, Form::Normalised] {
            let tile = run(&grid, &person, &weights, form, Placement::Tile);
            let pixel = run(&grid, &person, &weights, form, Placement::Pixel);
            assert!(close(&tile.values, &[0.5], 1e-12), "{form:?}");
            assert!(close(&pixel.values, &[0.0], 1e-12), "{form:?}");
        }
    }

    /// A 16 x 2 frame at factor 2 (eight texels in one row); the person
    /// is x >= 8 (texels 4 to 7), the weights binary and equal to its
    /// complement, handed in directly. TODAY's passes of
    /// [0, 0, 0, 0, 1, 1, 1, 1] (vertical passes are the identity):
    /// pass 1 [0, 0, .2, .4, .6, .8, 1, 1]; pass 2
    /// [.04, .12, .24, .4, .6, .76, .88, .96]; pass 3
    /// [.096, .168, .28, .424, .576, .72, .832, .904]; pass 4 at texel 3:
    /// (.168 + .28 + .424 + .576 + .72) / 5 = .4336, at 2: (.096 + .168 +
    /// .28 + .424 + .576) / 5 = .3088, at 1: (2 x .096 + .168 + .28 + .424)
    /// / 5 = .2128. Normalised: weight times colour is 0 on every texel
    /// (background colour 0, person weight 0), so 0 wherever D > 0, which
    /// is every texel. Centre-fill (pixel): background texels mix only
    /// background taps and their own 0: 0. Texel 4's taps 2 to 6 hold two
    /// of weight 1 and colour 0, so it keeps 3/5 of its own 1 a pass:
    /// (3/5)^4 = .1296. Up at x = 7: offset 2 x 7 + 1 - 2 = 13, texels 3
    /// and 4 at 3/4 and 1/4: .1296 / 4 = .0324 (the up-scaling's door);
    /// at x = 6: offset 11, texels 2 and 3: 0.
    #[test]
    fn the_aligned_half_plane_arithmetic() {
        let grid = Grid::new(16, 2, 2);
        let person = plane_of(&grid, |x, _| if x >= 8 { 1.0 } else { 0.0 });
        let weights: Vec<f64> = person.iter().map(|i| 1.0 - i).collect();
        let today = run(&grid, &person, &weights, Form::Today, Placement::Tile);
        let at = |t: usize| today.values[t];
        assert!(close(
            &[at(3), at(2), at(1)],
            &[0.4336, 0.3088, 0.2128],
            1e-12
        ));
        for placement in [Placement::Tile, Placement::Pixel] {
            let normalised = run(&grid, &person, &weights, Form::Normalised, placement);
            assert!(
                close(&normalised.values[..4], &[0.0; 4], 0.0),
                "{placement:?}"
            );
        }
        let centre = run(&grid, &person, &weights, Form::CentreFill, Placement::Pixel);
        assert!(close(
            &centre.values[..5],
            &[0.0, 0.0, 0.0, 0.0, 0.1296],
            1e-12
        ));
        let up = Up::new(&grid);
        assert!((up.at(&centre.values, 7, 0) - 0.0324).abs() < 1e-12);
        assert_eq!(up.at(&centre.values, 6, 0), 0.0);
    }

    /// run(a) + run(b) = run(a + b) for fixed weights, every form, with a
    /// tile of no weight (the pixel placement's fallback) and with no
    /// weight anywhere (the normalised form's fallback).
    #[test]
    fn every_form_is_linear_in_the_plane() {
        let grid = Grid::new(12, 8, 4);
        let a = noise(1, grid.pixels());
        let b = noise(2, grid.pixels());
        let sum: Vec<f64> = a.iter().zip(&b).map(|(x, y)| x + y).collect();
        let mut weights = noise(3, grid.pixels());
        for y in 0..4 {
            for x in 4..8 {
                weights[y * 12 + x] = 0.0;
            }
        }
        for weights in [weights, vec![0.0; grid.pixels()]] {
            for (form, placement) in FORMS {
                let one = run(&grid, &a, &weights, form, placement).values;
                let two = run(&grid, &b, &weights, form, placement).values;
                let both = run(&grid, &sum, &weights, form, placement).values;
                let added: Vec<f64> = one.iter().zip(&two).map(|(x, y)| x + y).collect();
                assert!(close(&added, &both, 1e-9), "{form:?} {placement:?}");
            }
        }
    }

    /// With no weight anywhere (a matte of all 255) the normalised form's D
    /// is zero at every texel: TODAY's own value stands, with no division.
    #[test]
    fn normalised_with_no_weight_anywhere_is_today() {
        let grid = Grid::new(12, 8, 4);
        let plane = noise(4, grid.pixels());
        let weights = vec![0.0; grid.pixels()];
        let today = run(&grid, &plane, &weights, Form::Today, Placement::Tile);
        for placement in [Placement::Tile, Placement::Pixel] {
            let small = run(&grid, &plane, &weights, Form::Normalised, placement);
            assert!(small.values.iter().all(|v| v.is_finite()));
            assert!(close(&small.values, &today.values, 0.0), "{placement:?}");
            let support = small.support.unwrap();
            assert!(support.iter().all(|&d| d == 0.0));
        }
    }

    /// An 8 x 4 frame at factor 4: tile 0 background (weight 1, colour 3),
    /// tile 1 wholly the person (weight 0) with pixels 2 and 10 (mean 6),
    /// then the same with the person's pixels doubled. The
    /// pixel placement's tile 1 has weight 0 and its plain mean, 6: the
    /// centre-fill form then keeps it (texel 1's own share of a pass is at
    /// least 3/5), and changing it changes the result. The normalised form
    /// multiplies it by weight 0: it adds nothing to N, and changing it
    /// changes nothing.
    #[test]
    fn a_tile_wholly_in_the_person_falls_back_to_its_plain_mean() {
        let grid = Grid::new(8, 4, 4);
        let weights = plane_of(&grid, |x, _| if x < 4 { 1.0 } else { 0.0 });
        let person_tile = |scale: f64| {
            plane_of(&grid, move |x, y| match (x < 4, (x + y) % 2) {
                (true, _) => 3.0,
                (false, 0) => 2.0 * scale,
                (false, _) => 10.0 * scale,
            })
        };
        let (person, brighter) = (person_tile(1.0), person_tile(2.0));
        let (colour, weight) = down(&grid, &person, &weights, Placement::Pixel);
        assert!(close(&colour, &[3.0, 6.0], 1e-12) && close(&weight, &[1.0, 0.0], 0.0));
        let centre =
            |plane: &[f64]| run(&grid, plane, &weights, Form::CentreFill, Placement::Pixel);
        assert!(centre(&person).values[1] > 0.0);
        assert!(centre(&person).values[1] != centre(&brighter).values[1]);
        let normal =
            |plane: &[f64]| run(&grid, plane, &weights, Form::Normalised, Placement::Pixel);
        assert!(close(
            &normal(&person).values,
            &normal(&brighter).values,
            0.0
        ));
    }
}
