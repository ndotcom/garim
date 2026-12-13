// SPDX-License-Identifier: GPL-3.0-or-later
//! The low-resolution half of the background matte's edge filter (ADR-0028,
//! the guided filter).
//!
//! He and Sun's fast guided filter (Fast Guided Filter, 2015, Algorithm 2)
//! split over two threads: here, on the matte thread at the matte's own
//! size, the box means of the guide `I`, the weights `p`, `I * I` and
//! `I * p`; per cell `a = cov(I, p) / (var(I) + eps)` and
//! `b = mean(p) - a * mean(I)`; then the box means of `a` and `b`, which
//! are the matte's `slope` and `offset`. The output thread forms
//! `a * Y + b` with the grey `Y` of each full-resolution pixel
//! (`composite.rs`). The guide is the grey of the model's own input, so the
//! planes are solved against the picture the weights came from. A third
//! plane, `plain`, is box(box(p)): the weight with no picture in it, for a
//! person drawn blurred.
//!
//! Each box mean is over the cells of the (2r + 1)^2 window inside the
//! matte, divided by their count. The sums are summed-area tables in f64,
//! so a window's variance (a small difference of large sums) keeps its
//! precision; the results are narrowed to f32 when stored. Inputs are
//! clamped to 0..=1 on reading (NaN read as 0), which bounds `|a|` by
//! `0.5 / (2 sqrt(eps))` = 25.
//!
//! Every buffer is made by [`GuideScratch::new`]; [`coefficients`]
//! allocates nothing. The scratch holds the grey of a camera picture and
//! sums over it during a call: its holder clears it after every step, and
//! nothing of it is logged or kept.

/// The output's edge curve starts here: `smoothstep(EDGE_LOW, EDGE_HIGH)`
/// of the filtered weight, centred on 0.5 so a flat picture keeps the
/// matte's edge (ADR-0028, the guided filter).
pub(crate) const EDGE_LOW: f32 = 0.25;
/// The output's edge curve ends here (see [`EDGE_LOW`]).
pub(crate) const EDGE_HIGH: f32 = 0.75;

/// The box radius at the matte's resolution (256 x 144): the smallest of
/// 2, 3 and 4 whose flicker and mirror disagreement on the measured clips
/// are within 10 % of the best (ADR-0028, the guided filter).
pub(crate) const GUIDE_RADIUS: usize = 3;
/// The regulariser: how strong a picture edge must be to move the matte's
/// edge (the three guided precedents of ADR-0028 use 1e-4).
pub(crate) const GUIDE_EPS: f64 = 1e-4;

/// Scratch for [`coefficients`] at one matte size: the input's grey, four
/// summed-area tables and the two unfiltered coefficient planes (about
/// 1.6 MB at 256 x 144). Made once, cleared after every use; no `Debug`
/// (it would print a picture's grey).
pub struct GuideScratch {
    width: usize,
    height: usize,
    grey: Box<[f32]>,
    sums: [Box<[f64]>; 4],
    a: Box<[f32]>,
    b: Box<[f32]>,
}

impl GuideScratch {
    /// The scratch for mattes of `width` x `height`, all zero. `None` when
    /// a size is zero or a buffer's length in bytes overflows `isize`. A
    /// size the system cannot allocate aborts, as every allocation does.
    pub fn new(width: usize, height: usize) -> Option<GuideScratch> {
        let len = width.checked_mul(height)?;
        if len == 0 || len.checked_mul(size_of::<f64>())? > isize::MAX as usize {
            return None;
        }
        let f32s = || vec![0.0_f32; len].into_boxed_slice();
        let f64s = || vec![0.0_f64; len].into_boxed_slice();
        Some(GuideScratch {
            width,
            height,
            grey: f32s(),
            sums: [f64s(), f64s(), f64s(), f64s()],
            a: f32s(),
            b: f32s(),
        })
    }

    /// Fills every buffer with zero: after a call the scratch holds nothing
    /// of a picture.
    pub fn clear(&mut self) {
        self.grey.fill(0.0);
        for sum in &mut self.sums {
            sum.fill(0.0);
        }
        self.a.fill(0.0);
        self.b.fill(0.0);
    }

    /// True when every buffer of the scratch is all zero (as after
    /// [`GuideScratch::new`] and [`GuideScratch::clear`]), false otherwise.
    /// Reads every buffer, about 1.6 MB at 256 x 144: for tests and checks
    /// that the scratch keeps nothing of a picture, not for the hot path.
    pub fn is_clear(&self) -> bool {
        self.grey
            .iter()
            .chain(&self.a[..])
            .chain(&self.b[..])
            .all(|&v| v == 0.0)
            && self.sums.iter().flatten().all(|&v| v == 0.0)
    }
}

/// The low-resolution half of the fast guided filter (He and Sun,
/// Algorithm 2, at the matte's own size). `rgb`: the model's input, three
/// f32 per pixel INTERLEAVED R, G, B, row by row, each in 0..=1
/// (`garim_vision::segmenter_input`'s layout). `weights`: one f32 per pixel
/// in 0..=1, 1 for the person. Writes the box-averaged coefficients into
/// `slope` and `offset` (a pixel of grey `y` weighs `slope * y + offset`)
/// and into `plain` the twice box-filtered weights.
///
/// Returns false and writes NOTHING when `width` x `height` is not the
/// scratch's size or a slice's length does not fit it. No allocation; never
/// panics; values outside 0..=1 are clamped on reading and NaN read as 0.
/// The scratch is left holding the input's grey: its holder clears it.
#[expect(
    clippy::too_many_arguments,
    reason = "the three planes are borrowed from one matte at once (`Matte::planes_mut`) and the inputs from other owners; a struct of eight borrowed slices would only rename the same arguments"
)]
pub fn coefficients(
    scratch: &mut GuideScratch,
    width: usize,
    height: usize,
    rgb: &[f32],
    weights: &[f32],
    slope: &mut [f32],
    offset: &mut [f32],
    plain: &mut [f32],
) -> bool {
    let len = scratch.grey.len();
    let fits = (width, height) == (scratch.width, scratch.height)
        && Some(rgb.len()) == len.checked_mul(3)
        && [weights.len(), slope.len(), offset.len(), plain.len()] == [len; 4];
    if !fits {
        return false;
    }
    let size = Size { width, height };
    for (g, px) in scratch.grey.iter_mut().zip(rgb.as_chunks::<3>().0) {
        *g = grey([unit(px[0]), unit(px[1]), unit(px[2])]);
    }
    solve(scratch, size, weights, plain);
    let [sum_a, sum_b, sum_m, _] = &mut scratch.sums;
    integrate(sum_a, size, |i| f64::from(scratch.a[i]));
    integrate(sum_b, size, |i| f64::from(scratch.b[i]));
    integrate(sum_m, size, |i| f64::from(plain[i]));
    for i in 0..len {
        let window = Window::around(i, size);
        slope[i] = window.mean(sum_a) as f32;
        offset[i] = window.mean(sum_b) as f32;
        plain[i] = window.mean(sum_m) as f32;
    }
    true
}

/// The grey of an RGB pixel in 0..=1, BT.601's weights (the output thread
/// uses the same weights in 256ths, `composite::grey_of_pixel`).
pub(crate) fn grey([r, g, b]: [f32; 3]) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// `v` clamped to 0..=1, NaN as 0.
fn unit(v: f32) -> f32 {
    if v > 0.0 { v.min(1.0) } else { 0.0 }
}

#[derive(Clone, Copy)]
struct Size {
    width: usize,
    height: usize,
}

/// The per-cell coefficients `a` and `b` into the scratch, and the box
/// mean of the weights into `mean_p` (the input of `plain`'s second box).
fn solve(scratch: &mut GuideScratch, size: Size, weights: &[f32], mean_p: &mut [f32]) {
    let grey = &scratch.grey;
    let p = |i: usize| f64::from(unit(weights[i]));
    let guide = |i: usize| f64::from(grey[i]);
    let [sum_i, sum_p, sum_ii, sum_ip] = &mut scratch.sums;
    integrate(sum_i, size, guide);
    integrate(sum_p, size, p);
    integrate(sum_ii, size, |i| guide(i) * guide(i));
    integrate(sum_ip, size, |i| guide(i) * p(i));
    for i in 0..grey.len() {
        let window = Window::around(i, size);
        let (m_i, m_p) = (window.mean(sum_i), window.mean(sum_p));
        let var = window.mean(sum_ii) - m_i * m_i;
        let cov = window.mean(sum_ip) - m_i * m_p;
        let a = cov / (var + GUIDE_EPS);
        scratch.a[i] = a as f32;
        scratch.b[i] = (m_p - a * m_i) as f32;
        mean_p[i] = m_p as f32;
    }
}

/// `table` as the summed-area table of `value` over the plane: each cell
/// the sum of every value above and left of it, itself included.
fn integrate(table: &mut [f64], size: Size, value: impl Fn(usize) -> f64) {
    for y in 0..size.height {
        let mut row = 0.0;
        for x in 0..size.width {
            let i = y * size.width + x;
            row += value(i);
            table[i] = row + if y > 0 { table[i - size.width] } else { 0.0 };
        }
    }
}

/// A (2r + 1)^2 window clipped to the plane: its last column and row, the
/// column and row before its first (`None` at the border), and its cells.
struct Window {
    width: usize,
    x1: usize,
    y1: usize,
    x0: Option<usize>,
    y0: Option<usize>,
    cells: f64,
}

impl Window {
    fn around(i: usize, size: Size) -> Window {
        let (x, y) = (i % size.width, i / size.width);
        let x1 = (x + GUIDE_RADIUS).min(size.width - 1);
        let y1 = (y + GUIDE_RADIUS).min(size.height - 1);
        let x0 = x.checked_sub(GUIDE_RADIUS + 1);
        let y0 = y.checked_sub(GUIDE_RADIUS + 1);
        let span = |last: usize, before: Option<usize>| last - before.map_or(0, |b| b + 1) + 1;
        Window {
            width: size.width,
            x1,
            y1,
            x0,
            y0,
            cells: (span(x1, x0) * span(y1, y0)) as f64,
        }
    }

    /// The mean of the values `table` sums, over this window.
    fn mean(&self, table: &[f64]) -> f64 {
        let at = |x: Option<usize>, y: Option<usize>| match (x, y) {
            (Some(x), Some(y)) => table[y * self.width + x],
            _ => 0.0,
        };
        let (x1, y1) = (Some(self.x1), Some(self.y1));
        (at(x1, y1) - at(self.x0, y1) - at(x1, self.y0) + at(self.x0, self.y0)) / self.cells
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const W: usize = 32;
    const H: usize = 18;

    /// The planes `coefficients` writes, made for `W` x `H`.
    struct Out {
        slope: Vec<f32>,
        offset: Vec<f32>,
        plain: Vec<f32>,
    }

    fn run(rgb: &[f32], weights: &[f32]) -> Out {
        let mut scratch = GuideScratch::new(W, H).unwrap();
        let mut out = Out {
            slope: vec![9.0; W * H],
            offset: vec![9.0; W * H],
            plain: vec![9.0; W * H],
        };
        let ok = coefficients(
            &mut scratch,
            W,
            H,
            rgb,
            weights,
            &mut out.slope,
            &mut out.offset,
            &mut out.plain,
        );
        assert!(ok);
        out
    }

    /// An input of grey `grey(x, y)` in all three channels.
    fn grey_input(grey: impl Fn(usize, usize) -> f32) -> Vec<f32> {
        (0..W * H).flat_map(|i| [grey(i % W, i / W); 3]).collect()
    }

    /// The weights step: 1 left of column `edge`, `low` from it on.
    fn step(edge: usize, low: f32) -> Vec<f32> {
        (0..W * H)
            .map(|i| if i % W < edge { 1.0 } else { low })
            .collect()
    }

    /// The mean over the (2r + 1)^2 window clipped to the plane, by direct
    /// summation: the reference the running form is checked against.
    fn box_mean(plane: &[f32]) -> Vec<f32> {
        let r = GUIDE_RADIUS as isize;
        (0..W * H)
            .map(|i| {
                let (x, y) = ((i % W) as isize, (i / W) as isize);
                let (mut sum, mut n) = (0.0_f64, 0.0_f64);
                for v in (y - r).max(0)..=(y + r).min(H as isize - 1) {
                    for u in (x - r).max(0)..=(x + r).min(W as isize - 1) {
                        sum += f64::from(plane[v as usize * W + u as usize]);
                        n += 1.0;
                    }
                }
                (sum / n) as f32
            })
            .collect()
    }

    fn max_difference(a: &[f32], b: &[f32]) -> f32 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f32::max)
    }

    /// The matte thread's grey of an RGB pixel, and the output thread's of
    /// a BGRA one, weigh red, green and blue as stated (BT.601); a swapped
    /// channel would move the numbers.
    #[test]
    fn grey_weighs_red_green_blue_as_stated() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-6;
        assert!(close(grey([1.0, 0.0, 0.0]), 0.299));
        assert!(close(grey([0.0, 1.0, 0.0]), 0.587));
        assert!(close(grey([0.0, 0.0, 1.0]), 0.114));
        // BGRA bytes: blue first.
        let output = crate::composite::grey_of_pixel;
        assert_eq!(output(&[0, 0, 255, 255]), 77);
        // 150 of 256 for green: (150 * 255 + 128) >> 8 = 149.
        assert_eq!(output(&[0, 255, 0, 255]), 149);
        assert_eq!(output(&[255, 0, 0, 255]), 29);
        assert_eq!(output(&[255, 255, 255, 0]), 255);
    }

    /// An input whose three channels differ per pixel gives the planes of
    /// its true grey (R, G, B interleaved per pixel); read as three planes
    /// one after another it would give others.
    #[test]
    fn the_input_is_read_interleaved() {
        let truth = |x: usize, _: usize| if x < 15 { 0.8 } else { 0.2 };
        // Pixel (x, y): red and blue off the grey by a pattern each, green
        // making up the difference, all within 0..=1; their grey is `truth`.
        let rgb: Vec<f32> = (0..W * H)
            .flat_map(|i| {
                let (x, y) = (i % W, i / W);
                let (dr, db) = ([0.1, -0.1][x % 2], [0.15, 0.0, -0.15][(x + y) % 3]);
                let g = truth(x, y) - (0.299 * dr + 0.114 * db) / 0.587;
                [truth(x, y) + dr, g, truth(x, y) + db]
            })
            .collect();
        let weights = step(16, 0.0);
        let mixed = run(&rgb, &weights);
        let reference = run(&grey_input(truth), &weights);
        assert!(max_difference(&mixed.slope, &reference.slope) < 1e-4);
        assert!(max_difference(&mixed.offset, &reference.offset) < 1e-4);
        // The same values laid out as planes: another grey, other planes.
        let planar: Vec<f32> = (0..3)
            .flat_map(|c| (0..W * H).map(move |i| (i, c)))
            .map(|(i, c)| rgb[3 * i + c])
            .collect();
        let misread = run(&planar, &weights);
        assert!(max_difference(&misread.slope, &reference.slope) > 0.1);
    }

    #[test]
    fn a_flat_guide_gives_no_slope_and_the_twice_box_filtered_weights() {
        let weights = step(16, 0.0);
        let out = run(&grey_input(|_, _| 0.5), &weights);
        let twice = box_mean(&box_mean(&weights));
        assert!(out.slope.iter().all(|s| s.abs() < 1e-6));
        assert!(max_difference(&out.offset, &twice) < 1e-5);
        assert!(max_difference(&out.plain, &twice) < 1e-5);
    }

    /// `plain` carries no picture: with a guide edge beside the weights'
    /// step it is still box(box(p)), and differs from `offset` there.
    #[test]
    fn plain_is_the_twice_box_filtered_weights_whatever_the_guide() {
        let weights = step(16, 0.0);
        let out = run(&grey_input(|x, _| if x < 18 { 0.8 } else { 0.2 }), &weights);
        let twice = box_mean(&box_mean(&weights));
        assert!(max_difference(&out.plain, &twice) < 1e-5);
        assert!(max_difference(&out.plain, &out.offset) > 0.1);
    }

    /// All person or all background: no slope, and the weight itself, in
    /// both planes, whatever the picture.
    #[test]
    fn full_and_empty_weights_pass_through() {
        let picture = grey_input(|x, y| ((x * 7 + y * 3) % 11) as f32 / 10.0);
        for value in [0.0, 1.0] {
            let out = run(&picture, &vec![value; W * H]);
            assert!(out.slope.iter().all(|s| s.abs() < 1e-6), "{value}");
            assert!(out.offset.iter().all(|o| (o - value).abs() < 1e-6));
            assert!(out.plain.iter().all(|p| (p - value).abs() < 1e-6));
        }
    }

    #[test]
    fn wrong_lengths_are_refused_and_nothing_is_written() {
        let mut scratch = GuideScratch::new(W, H).unwrap();
        let len = W * H;
        let rgb = vec![0.5; 3 * len];
        let weights = vec![1.0; len];
        let mut planes = [vec![9.0; len], vec![9.0; len], vec![9.0; len]];
        let mut try_with = |w: usize, h: usize, rgb: &[f32], weights: &[f32], short: usize| {
            let [slope, offset, plain] = &mut planes;
            let (s, o, p) = match short {
                0 => (&mut slope[1..], &mut offset[..], &mut plain[..]),
                1 => (&mut slope[..], &mut offset[1..], &mut plain[..]),
                2 => (&mut slope[..], &mut offset[..], &mut plain[1..]),
                _ => (&mut slope[..], &mut offset[..], &mut plain[..]),
            };
            let ran = coefficients(&mut scratch, w, h, rgb, weights, s, o, p);
            assert!(
                scratch.is_clear(),
                "a refused call leaves the scratch clear"
            );
            ran
        };
        assert!(!try_with(W, H, &rgb[1..], &weights, 3));
        assert!(!try_with(W, H, &rgb, &weights[1..], 3));
        for short in 0..3 {
            assert!(!try_with(W, H, &rgb, &weights, short));
        }
        // Another size than the scratch's, with lengths that fit it.
        assert!(!try_with(H, W, &rgb, &weights, 3));
        assert!(!try_with(W + 1, H, &rgb, &weights, 3));
        assert!(planes.iter().flatten().all(|&v| v == 9.0));
    }

    /// No scratch for a zero side or a size whose buffers cannot be
    /// addressed.
    #[test]
    fn a_scratch_with_a_zero_side_is_none() {
        assert!(GuideScratch::new(0, H).is_none());
        assert!(GuideScratch::new(W, 0).is_none());
        assert!(GuideScratch::new(usize::MAX, 2).is_none());
        assert!(GuideScratch::new(W, H).is_some_and(|scratch| scratch.is_clear()));
    }

    /// Values outside 0..=1 are read as clamped, and NaN as 0: an input
    /// pushed past the ends where it sits at them gives the same planes.
    #[test]
    fn values_outside_the_range_are_clamped() {
        let guide = |x: usize, _: usize| if x < 18 { 1.0 } else { 0.0 };
        let clean_rgb = grey_input(guide);
        let clean_weights = step(16, 0.0);
        let push = |i: usize, v: f32| match (i % 3, v > 0.5) {
            (0, true) => 7.0,
            (1, true) => f32::INFINITY,
            (0, false) => -3.0,
            (1, false) => f32::NAN,
            _ => v,
        };
        let wild_rgb: Vec<f32> = clean_rgb
            .iter()
            .enumerate()
            .map(|(i, &v)| push(i / 3 + i, v))
            .collect();
        let wild_weights: Vec<f32> = clean_weights
            .iter()
            .enumerate()
            .map(|(i, &v)| push(i, v))
            .collect();
        let wild = run(&wild_rgb, &wild_weights);
        let clean = run(&clean_rgb, &clean_weights);
        assert_eq!(wild.slope, clean.slope);
        assert_eq!(wild.offset, clean.offset);
        assert_eq!(wild.plain, clean.plain);
    }

    /// After `clear` the scratch holds nothing of a picture.
    #[test]
    fn clear_zeroes_the_scratch() {
        let mut scratch = GuideScratch::new(W, H).unwrap();
        let mut planes = [vec![0.0; W * H], vec![0.0; W * H], vec![0.0; W * H]];
        let [s, o, p] = &mut planes;
        let rgb = grey_input(|x, _| x as f32 / W as f32);
        assert!(coefficients(
            &mut scratch,
            W,
            H,
            &rgb,
            &step(16, 0.0),
            s,
            o,
            p
        ));
        assert!(!scratch.is_clear());
        scratch.clear();
        assert!(scratch.is_clear());
    }

    proptest! {
        /// Inputs in range give finite planes, a slope within the bound
        /// `0.5 / (2 sqrt(eps))` = 25 (plus rounding), and weights the
        /// output's table maps into 0..=255; a constant picture gives the
        /// flat-guide planes.
        #[test]
        fn random_inputs_give_finite_planes_with_a_bounded_slope(
            rgb in proptest::collection::vec(0.0_f32..=1.0, 3 * W * H),
            weights in proptest::collection::vec(0.0_f32..=1.0, W * H),
            level in 0.0_f32..=1.0,
        ) {
            let out = run(&rgb, &weights);
            for plane in [&out.slope, &out.offset, &out.plain] {
                prop_assert!(plane.iter().all(|v| v.is_finite()));
            }
            prop_assert!(out.slope.iter().all(|s| s.abs() <= 25.01));
            let constant = run(&grey_input(|_, _| level), &weights);
            let flat = run(&grey_input(|_, _| 0.5), &weights);
            prop_assert!(constant.slope.iter().all(|s| s.abs() < 1e-6));
            prop_assert!(max_difference(&constant.offset, &flat.offset) < 1e-5);
            prop_assert_eq!(&constant.plain, &flat.plain);
        }
    }
}
