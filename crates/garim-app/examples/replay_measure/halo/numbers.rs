// SPDX-License-Identifier: GPL-3.0-or-later
//! The numbers of one measured frame and candidate: the leak of the person
//! into what is seen (per indicator and band of distance from T1), its
//! exact split into the table, the rim fill, the lost blur, the thin
//! support, the zero-weight fallback, the blur's strength beside the
//! person (`band`), the matte's holes, and the flicker between two steps.
//! Every sum is over frame pixels unless said, printed with its count so
//! that pooling is sums over sums.

use super::blur::{Grid, Small, Up};
use super::person::{Class, Person};
use super::planes::{Candidate, Weights};

/// The indicators' names: T1, T2, T3.
pub(super) const INDICATORS: [&str; 3] = ["t1", "t2", "t3"];
/// A histogram of seen shares: 64 bins of 0.01, then the overflow.
pub(super) type Histogram = [u64; 65];
/// One candidate's histograms per indicator and band.
pub(super) type Histograms = [[Histogram; 7]; 3];

/// What one measured frame's numbers are made from.
pub(super) struct Measuring<'a> {
    pub(super) grid: &'a Grid,
    pub(super) up: &'a Up,
    pub(super) weights: &'a Weights,
    pub(super) person: &'a Person,
}

/// One candidate's numbers on one measured frame.
#[derive(Debug, Default)]
pub(super) struct Numbers {
    /// Per indicator and band (the last band is every pixel): the sum of
    /// `share x v` over pixels outside T1 and the indicator, and the count.
    pub(super) leak_sum: [[f64; 7]; 3],
    pub(super) leak_count: [[u64; 7]; 3],
    /// T1's seen share split by source (T1 pixels of tiles wholly in T1,
    /// of crossed tiles) and by the class of the texel the up-scaling's
    /// tap reads (in, crossed, outside).
    pub(super) table: [[f64; 3]; 2],
    /// Whether the table's cells sum to T1's whole seen share.
    pub(super) table_agrees: bool,
    /// Over T1 pixels at most 8 px from its edge with `A < 255`: the sum
    /// of T1's share times `v`, and the count.
    pub(super) rim: (f64, u64),
    /// Over texels outside T1 within three texels of one that is not: the
    /// sum of the luma's absolute Laplacian, and the count.
    pub(super) lost: (f64, u64),
    /// The normalised forms only: those texels' counts of `D` in
    /// `[0, 1/16) [1/16, 1/4) [1/4, 1/2) [1/2, 1]`.
    pub(super) thin: Option<[u64; 4]>,
    /// The normalised forms only: seen pixels outside T1 that read a texel
    /// where TODAY's value stands in (`D = 0`), and their summed T1 seen
    /// share.
    pub(super) fallback: Option<(u64, f64)>,
    /// The blur's strength beside the person, from 0 to 16 px and from 16
    /// to 48 px outside T1: the summed absolute second difference at a
    /// 16 px step (see [`band`]) of the backdrop's luma, and the count.
    pub(super) band: [(f64, u64); 2],
    /// TODAY's line only: the frame's matte holes ([`holes`]).
    pub(super) hole: Option<u64>,
}

/// The numbers of `candidate` on `m`; `colour` is the candidate's small
/// planes of B, G and R. Each seen share is also counted into
/// `histograms`. `None` when the candidate cannot run on `m`'s weights (a
/// product form without the product's), before any histogram is touched.
pub(super) fn numbers(
    m: &Measuring<'_>,
    candidate: &Candidate,
    colour: &[Small; 3],
    histograms: &mut Histograms,
) -> Option<Numbers> {
    let run = |bits: &[bool]| {
        let plane: Vec<f64> = bits.iter().map(|&b| f64::from(u8::from(b))).collect();
        candidate.run(m.grid, m.weights, &plane)
    };
    let person = m.person;
    let shares = [run(&person.t1)?, run(&person.t2)?, run(&person.t3)?];
    let (inside, crossed) = split_t1(m);
    let (inside, crossed) = (run(&inside)?, run(&crossed)?);
    let (leak_sum, leak_count) = leak(m, &shares, histograms);
    let table = table(m, (&inside, &crossed));
    let cells: f64 = table.iter().flatten().sum();
    let whole = leak_sum[0][6];
    let near = near_outline(m.grid, &person.classes);
    let support = colour[0].support.as_deref();
    let luma: Vec<f64> = (0..m.grid.pixels())
        .map(|p| {
            let (x, y) = (p % m.grid.width, p / m.grid.width);
            colour.iter().map(|c| m.up.at(&c.values, x, y)).sum::<f64>() / 3.0
        })
        .collect();
    Some(Numbers {
        band: band(m.grid, &luma, (&person.t1, &person.outside)),
        hole: None,
        leak_sum,
        leak_count,
        table,
        table_agrees: (cells - whole).abs() <= (1e-6 * whole.abs()).max(1e-9),
        rim: rim(m, &shares[0]),
        lost: lost_blur(m.grid, &near, colour),
        thin: support.map(|d| thin(&near, d)),
        fallback: support.map(|d| fallback(m, &shares[0], d)),
    })
}

/// Per indicator and band, the seen share's sum and count over the pixels
/// outside T1 and the indicator (T3 lies within T1, so its leak pixels are
/// T1's: the pixels of T1 outside T3 are the person, not leak).
fn leak(
    m: &Measuring<'_>,
    shares: &[Small; 3],
    histograms: &mut Histograms,
) -> ([[f64; 7]; 3], [[u64; 7]; 3]) {
    let person = m.person;
    let indicators = [&person.t1, &person.t2, &person.t3];
    let (mut sums, mut counts) = ([[0.0; 7]; 3], [[0; 7]; 3]);
    for p in (0..m.grid.pixels()).filter(|&p| !person.t1[p]) {
        let (x, y) = (p % m.grid.width, p / m.grid.width);
        let bands = person.band(p).into_iter().chain([6]);
        for k in (0..3).filter(|&k| !indicators[k][p]) {
            let seen = m.up.at(&shares[k].values, x, y) * m.weights.seen(p);
            for band in bands.clone() {
                sums[k][band] += seen;
                counts[k][band] += 1;
                histograms[k][band][bin_of(seen)] += 1;
            }
        }
    }
    (sums, counts)
}

/// T1's pixels in tiles wholly in T1, and in tiles the outline crosses.
fn split_t1(m: &Measuring<'_>) -> (Vec<bool>, Vec<bool>) {
    let class = |p: usize| m.person.classes[m.grid.texel_of(p % m.grid.width, p / m.grid.width)];
    let of = |wanted: Class| {
        (0..m.grid.pixels())
            .map(|p| m.person.t1[p] && class(p) == wanted)
            .collect()
    };
    (of(Class::In), of(Class::Crossed))
}

/// The table: at every pixel outside T1, each up-scaling tap's
/// `weight x small[texel] x v` for each source, into the cell of the tap
/// texel's class. Exact, because the up-scaling and every form are linear
/// in the indicator.
fn table(m: &Measuring<'_>, (inside, crossed): (&Small, &Small)) -> [[f64; 3]; 2] {
    let mut cells = [[0.0; 3]; 2];
    for p in (0..m.grid.pixels()).filter(|&p| !m.person.t1[p]) {
        let v = m.weights.seen(p);
        for (t, w) in m.up.taps(p % m.grid.width, p / m.grid.width) {
            let column = match m.person.classes[t] {
                Class::In => 0,
                Class::Crossed => 1,
                Class::Outside => 2,
            };
            cells[0][column] += w * inside.values[t] * v;
            cells[1][column] += w * crossed.values[t] * v;
        }
    }
    cells
}

/// Over T1 pixels at most 8 px from its edge where `A < 255`: T1's share
/// times `v`, summed, and the count.
fn rim(m: &Measuring<'_>, t1: &Small) -> (f64, u64) {
    let person = m.person;
    let rim = (0..m.grid.pixels())
        .filter(|&p| person.t1[p] && person.inside[p] <= 8.0 && m.weights.alpha[p] < 255);
    rim.fold((0.0, 0), |(sum, n), p| {
        let share = m.up.at(&t1.values, p % m.grid.width, p / m.grid.width);
        (sum + share * m.weights.seen(p), n + 1)
    })
}

/// Seen pixels outside T1 (`v > 0`) any of whose taps with weight reads a
/// texel where `support` is 0, and their summed T1 seen share.
fn fallback(m: &Measuring<'_>, t1: &Small, support: &[f64]) -> (u64, f64) {
    let mut found = (0, 0.0);
    for p in (0..m.grid.pixels()).filter(|&p| !m.person.t1[p] && m.weights.seen(p) > 0.0) {
        let (x, y) = (p % m.grid.width, p / m.grid.width);
        let taps = m.up.taps(x, y);
        if taps.iter().any(|&(t, w)| w > 0.0 && support[t] == 0.0) {
            found.0 += 1;
            found.1 += m.up.at(&t1.values, x, y) * m.weights.seen(p);
        }
    }
    found
}

/// The histogram bin of a seen share: `floor(100 seen)`, the overflow from
/// 0.64 on.
pub(super) fn bin_of(seen: f64) -> usize {
    ((seen * 100.0).floor() as usize).min(64)
}

/// The 90th percentile of a histogram: the upper edge of the bin in which
/// the count reaches 90 % of the whole; infinity when that is the
/// overflow; `None` when it is empty.
pub(super) fn p90(histogram: &Histogram) -> Option<f64> {
    let total: u64 = histogram.iter().sum();
    let wanted = (total * 9).div_ceil(10);
    let mut seen = 0;
    for (bin, &count) in histogram.iter().enumerate() {
        seen += count;
        if total > 0 && seen >= wanted {
            return Some(if bin == 64 {
                f64::INFINITY
            } else {
                (bin + 1) as f64 / 100.0
            });
        }
    }
    None
}

/// Pixels outside T1 under 48 px from it whose matte texel (the low tap
/// of the matte mapping) has `|p_S - p_S+1| < 0.05` on raw p: a NaN
/// difference is not at rest.
pub(super) fn resting(
    m: &Measuring<'_>,
    (p, next): (&[f32], &[f32]),
    (width, height): (usize, usize),
) -> Vec<bool> {
    let grid = m.grid;
    (0..grid.pixels())
        .map(|n| {
            let (x, y) = (n % grid.width, n / grid.width);
            let texel = (y * height / grid.height) * width + x * width / grid.width;
            !m.person.t1[n] && m.person.outside[n] < 48.0 && (p[texel] - next[texel]).abs() < 0.05
        })
        .collect()
}

/// Over `resting` pixels, the mean over B, G and R of the backdrop's
/// absolute change from `before` to `after` (unrounded levels): its sum
/// and the count.
pub(super) fn flicker(
    grid: &Grid,
    up: &Up,
    resting: &[bool],
    (before, after): (&[Small; 3], &[Small; 3]),
) -> (f64, u64) {
    let mut found = (0.0, 0);
    for p in (0..grid.pixels()).filter(|&p| resting[p]) {
        let (x, y) = (p % grid.width, p / grid.width);
        let change: f64 = (0..3)
            .map(|c| (up.at(&after[c].values, x, y) - up.at(&before[c].values, x, y)).abs())
            .sum();
        found = (found.0 + change / 3.0, found.1 + 1);
    }
    found
}

/// Texels outside T1 within three texels (Chebyshev) of one that is not.
fn near_outline(grid: &Grid, classes: &[Class]) -> Vec<bool> {
    let (sw, sh) = (grid.small_width, grid.small_height);
    let within = |i: usize, len: usize| i.saturating_sub(3)..=(i + 3).min(len - 1);
    (0..grid.texels())
        .map(|t| {
            let (i, j) = (t % sw, t / sw);
            classes[t] == Class::Outside
                && within(j, sh)
                    .any(|b| within(i, sw).any(|a| classes[b * sw + a] != Class::Outside))
        })
        .collect()
}

/// Over the `near` texels, the sum of the luma's absolute Laplacian
/// (neighbours clamped at the plane's edges) and the count; the luma is
/// the mean of the three colours' small planes.
fn lost_blur(grid: &Grid, near: &[bool], colour: &[Small; 3]) -> (f64, u64) {
    let (sw, sh) = (grid.small_width, grid.small_height);
    let luma: Vec<f64> = (0..grid.texels())
        .map(|t| colour.iter().map(|c| c.values[t]).sum::<f64>() / 3.0)
        .collect();
    let at = |i: usize, j: usize| luma[j * sw + i];
    let mut found = (0.0, 0);
    for t in (0..grid.texels()).filter(|&t| near[t]) {
        let (i, j) = (t % sw, t / sw);
        let around = at(i.saturating_sub(1), j)
            + at((i + 1).min(sw - 1), j)
            + at(i, j.saturating_sub(1))
            + at(i, (j + 1).min(sh - 1));
        found = (found.0 + (4.0 * luma[t] - around).abs(), found.1 + 1);
    }
    found
}

/// The second difference's step in pixels: one tile at 720p, so a blur
/// that kept tile-sized structure beside the person reads high.
const BAND_STEP: usize = 16;

/// Per range of distance outside T1 (`[0, 16)` and `[16, 48)` px): the sum
/// of `|L(x-16) - 2 L(x) + L(x+16)| + |L(y-16) - 2 L(y) + L(y+16)|` over
/// its pixels, and the count. A pixel counts only when all four samples are
/// inside the frame and outside T1 (`t1`; `outside` is the distance from
/// it). The first range's samples can reach across the outline into what
/// the product forms keep of the person tiles, so only the second reads
/// as "weaker blur".
pub(super) fn band(grid: &Grid, luma: &[f64], (t1, outside): (&[bool], &[f64])) -> [(f64, u64); 2] {
    let (w, h, s) = (grid.width, grid.height, BAND_STEP);
    let mut found = [(0.0, 0); 2];
    for y in s..h.saturating_sub(s) {
        for x in s..w.saturating_sub(s) {
            let p = y * w + x;
            let range = match outside[p] {
                _ if t1[p] => continue,
                d if d < 16.0 => 0,
                d if d < 48.0 => 1,
                _ => continue,
            };
            let (left, right, up, down) = (p - s, p + s, p - s * w, p + s * w);
            if [left, right, up, down].iter().any(|&q| t1[q]) {
                continue;
            }
            let second = |a: usize, b: usize| (luma[a] - 2.0 * luma[p] + luma[b]).abs();
            found[range].0 += second(left, right) + second(up, down);
            found[range].1 += 1;
        }
    }
    found
}

/// The pixels of a frame-size alpha below 128 that are not 4-connected to
/// the frame's border through pixels below 128 (scipy's
/// `binary_fill_holes` convention, connectivity one): a gap closed only by
/// the border, such as between an arm and the body at the bottom edge,
/// touches the border and is not a hole.
pub(super) fn holes(alpha: &[u8], width: usize, height: usize) -> u64 {
    let open = |p: usize| alpha.get(p).is_some_and(|&a| a < 128);
    let pixels = width * height;
    let border = |p: usize| {
        let (x, y) = (p % width, p / width);
        x == 0 || y == 0 || x + 1 == width || y + 1 == height
    };
    let mut reached = vec![false; pixels];
    let mut stack: Vec<usize> = (0..pixels).filter(|&p| border(p) && open(p)).collect();
    for &p in &stack {
        reached[p] = true;
    }
    while let Some(p) = stack.pop() {
        let (x, y) = (p % width, p / width);
        let near = [
            (x > 0).then(|| p - 1),
            (x + 1 < width).then(|| p + 1),
            (y > 0).then(|| p - width),
            (y + 1 < height).then(|| p + width),
        ];
        for q in near.into_iter().flatten() {
            if open(q) && !reached[q] {
                reached[q] = true;
                stack.push(q);
            }
        }
    }
    (0..pixels).filter(|&p| open(p) && !reached[p]).count() as u64
}

/// Over the `near` texels, the counts of `support` in the four bins.
fn thin(near: &[bool], support: &[f64]) -> [u64; 4] {
    let mut bins = [0; 4];
    for (_, &d) in near.iter().zip(support).filter(|(n, _)| **n) {
        let bin = match d {
            d if d < 1.0 / 16.0 => 0,
            d if d < 0.25 => 1,
            d if d < 0.5 => 2,
            _ => 3,
        };
        bins[bin] += 1;
    }
    bins
}

#[cfg(test)]
mod tests {
    use super::super::planes::{CANDIDATES, named};
    use super::*;

    /// The planes of a raw step at `i0` on the 160 x 16 frame over a 32 x 4
    /// field (ten tiles in a row, frame x reads texel x / 5) under the
    /// matte that is 0 up to texel `last_zero` and 255 after.
    struct Case {
        grid: Grid,
        up: Up,
        weights: Weights,
        person: Person,
    }

    impl Case {
        fn new(i0: usize, last_zero: usize) -> Case {
            let p: Vec<f32> = (0..128)
                .map(|n| f32::from(u8::from(n % 32 >= i0)))
                .collect();
            Case::of(&p, &matte(last_zero))
        }

        fn of(p: &[f32], matte: &[u8]) -> Case {
            let grid = Grid::new(160, 16, 16);
            let weights = Weights::new(&grid, (matte, 32, 4)).unwrap();
            let person = Person::new(&grid, (p, 32, 4), &weights.alpha);
            Case {
                up: Up::new(&grid),
                grid,
                weights,
                person,
            }
        }

        fn m(&self) -> Measuring<'_> {
            Measuring {
                grid: &self.grid,
                up: &self.up,
                weights: &self.weights,
                person: &self.person,
            }
        }

        fn numbers(&self, name: &str) -> Numbers {
            let candidate = named(name);
            let colour = std::array::from_fn(|_| {
                let zeros = vec![0.0; self.grid.pixels()];
                candidate.run(&self.grid, &self.weights, &zeros).unwrap()
            });
            let mut histograms = [[[0; 65]; 7]; 3];
            numbers(&self.m(), &candidate, &colour, &mut histograms).unwrap()
        }
    }

    fn matte(last_zero: usize) -> Vec<u8> {
        (0..128)
            .map(|n| if n % 32 <= last_zero { 0 } else { 255 })
            .collect()
    }

    fn small(values: Vec<f64>, support: Option<Vec<f64>>) -> Small {
        Small { values, support }
    }

    /// A raw step at texel 11 (T1 from x = 53, so tile 3 is crossed) under
    /// the chain's matte: for every candidate the six cells add up to T1's
    /// whole seen share (zero for nc-pixel+2, whose weights keep every T1
    /// pixel out).
    #[test]
    fn the_table_sums_to_the_seen_share() {
        let case = Case::new(11, 11);
        assert_eq!(case.person.classes[3], Class::Crossed, "premise");
        // The product forms need a 256 x 144 matte at the product's grid.
        for candidate in CANDIDATES.into_iter().filter(|c| c.grow.is_none()) {
            let numbers = case.numbers(candidate.name);
            let cells: f64 = numbers.table.iter().flatten().sum();
            let whole = numbers.leak_sum[0][6];
            assert!(numbers.table_agrees, "{}", candidate.name);
            let tolerance = (1e-9 * whole).max(1e-12);
            assert!(
                (cells - whole).abs() <= tolerance,
                "{}: {cells} {whole}",
                candidate.name
            );
        }
        let today = case.numbers("today");
        assert!(today.leak_sum[0][6] > 0.0 && today.table[1].iter().sum::<f64>() > 0.0);
    }

    /// TODAY with T1 = x >= 48 (tiles 3 .. 9 wholly in it, none crossed)
    /// and a matte of all 0 (v = 1). The small plane of T1 is 1 - q / 625
    /// with q = [460, 413, 348, 268, ..] (the step's passes, worked in
    /// `planes`' raw step test): s0 .. s3 = 165, 212, 277, 357 over 625.
    /// Per row, x = 0 .. 7 read texel 0 alone (2x + 1 < 16); x = 8 .. 23
    /// read texels 0, 1 with high weights 1/32, 3/32 .. 31/32, summing to 8
    /// on each; x = 24 .. 39 likewise on texels 1, 2; x = 40 .. 47 read
    /// texels 2, 3 with high weights 1/32 .. 15/32: 6 on texel 2, 2 on 3.
    /// Cell (in, outside): 16 s0 + 16 s1 + 14 s2 = 9910 / 625 a row, times
    /// 16 rows: 253.696; the passes alone carried the person to pixels
    /// whose taps are all outside. Cell (in, in): 2 s3 = 714 / 625 a row:
    /// 18.2784. Crossed sources: 0.
    #[test]
    fn a_wholly_inside_tile_reaches_a_pixel_whose_taps_are_all_outside() {
        let p: Vec<f32> = (0..128)
            .map(|n| f32::from(u8::from(n % 32 >= 10)))
            .collect();
        let case = Case::of(&p, &[0; 128]);
        let table = case.numbers("today").table;
        assert!((table[0][2] - 253.696).abs() < 1e-9, "{table:?}");
        assert!((table[0][0] - 18.2784).abs() < 1e-9, "{table:?}");
        assert_eq!((table[0][1], table[1]), (0.0, [0.0; 3]));
    }

    /// The raw step at 10 (T1 from x = 48) under a matte 0 up to texel 8
    /// and 255 from 9: the ramp 51, 102, 152, 203 at x = 41 .. 44, so the
    /// seen factor at x = 40 .. 47 is 1, 204/255, 153/255, 103/255, 52/255,
    /// 0, 0, 0. Band [0, 8) of T1 holds x = 41 .. 47 (x = 40 is 8 away):
    /// 7 a row, 112 in all. TODAY's small plane of T1 is s2 = 277/625,
    /// s3 = 357/625 at texels 2, 3 (the step's passes, as above); x reads
    /// them with the high weight w = 2x + 1 - 16 - 64: 3, 5, 7, 9 at
    /// x = 41 .. 44, so the shares are (29 x 277 + 3 x 357) / 20000 =
    /// .4552, (27 x 277 + 5 x 357) / 20000 = .4632, .4712, .4792. Seen:
    /// (204 x .4552 + 153 x .4632 + 103 x .4712 + 52 x .4792) / 255 =
    /// 237.1824 / 255 a row, times 16: 3794.9184 / 255 = 14.882033.
    #[test]
    fn the_leak_in_the_first_band_is_share_times_v() {
        let numbers = Case::new(10, 8).numbers("today");
        assert_eq!(numbers.leak_count[0][0], 112);
        let want = 3794.9184 / 255.0;
        let got = numbers.leak_sum[0][0];
        assert!((got - want).abs() < 1e-9, "{got} {want}");
    }

    /// Leak pixels are outside T1 and the indicator: for the raw step at
    /// 10, T1 from x = 48 (48 pixels a row outside), T2 from 43 (43), T3
    /// from 53 inside T1 (48); 16 rows.
    #[test]
    fn the_leak_counts_pixels_outside_t1_and_its_indicator() {
        let numbers = Case::new(10, 10).numbers("today");
        let all = numbers.leak_count.map(|bands| bands[6]);
        assert_eq!(all, [48 * 16, 43 * 16, 48 * 16]);
    }

    /// The raw step at 10 under the chain's matte: T1 from x = 48; a pixel
    /// x in T1 is x - 47 from the outside, so x = 48 .. 55 are within 8;
    /// `A < 255` up to x = 54 (the ramp ends at 203). Seven pixels a row,
    /// 112 in all. TODAY's share there: x = 48 .. 54 read texels 2 and 3
    /// with high weights 17/32 .. 29/32 (offset 2x + 1 - 16 - 64), the
    /// small plane s2 = 277/625, s3 = 357/625; v = 1, 1, 1, 204/255,
    /// 153/255, 103/255, 52/255.
    #[test]
    fn rim_fill_counts_t1_pixels_within_8_px_with_alpha_below_255() {
        let (sum, count) = Case::new(10, 10).numbers("today").rim;
        assert_eq!(count, 112);
        let v = [255.0, 255.0, 255.0, 204.0, 153.0, 103.0, 52.0];
        let (s2, s3) = (277.0 / 625.0, 357.0 / 625.0);
        let want: f64 = (0..7)
            .map(|k| {
                let w = 17.0 + 2.0 * k as f64;
                v[k] / 255.0 * ((32.0 - w) * s2 + w * s3) / 32.0
            })
            .sum::<f64>()
            * 16.0;
        assert!((sum - want).abs() < 1e-9, "{sum} {want}");
    }

    /// A 10 x 5 small plane whose only texel not wholly outside T1 is
    /// (5, 2): the texels within three of it are columns 2 .. 8 of every
    /// row, less itself: 34. The luma is i^2 in every row (all three
    /// colours alike), so 4 L - L(i - 1) - L(i + 1) - 2 L = 2 i^2 -
    /// (i - 1)^2 - (i + 1)^2 = -2 at every one of them (the rows above
    /// and below are equal, clamped or not): 68.
    #[test]
    fn lost_blur_takes_texels_outside_within_three_and_a_hand_laplacian() {
        let grid = Grid::new(160, 80, 16);
        let classes = classes_with_one_crossed(&grid);
        let near = near_outline(&grid, &classes);
        assert_eq!(near.iter().filter(|&&n| n).count(), 34);
        let luma: Vec<f64> = (0..50).map(|t| ((t % 10) * (t % 10)) as f64).collect();
        let colour = std::array::from_fn(|_| small(luma.clone(), None));
        assert_eq!(lost_blur(&grid, &near, &colour), (68.0, 34));
    }

    fn classes_with_one_crossed(grid: &Grid) -> Vec<Class> {
        let mut classes = vec![Class::Outside; grid.texels()];
        classes[2 * 10 + 5] = Class::Crossed;
        classes
    }

    /// The same 34 texels with D by column: 2: 0, 3: 0.05 (both under
    /// 1/16), 4: 1/16, 8: 0.2 (both in [1/16, 1/4)), 5: 1/4 (four texels,
    /// its own excluded), 6: 1/2, 7: 1. Counts 10, 10, 4, 10.
    #[test]
    fn thin_support_bins_a_hand_weight() {
        let grid = Grid::new(160, 80, 16);
        let near = near_outline(&grid, &classes_with_one_crossed(&grid));
        let by_column = [0.9, 0.9, 0.0, 0.05, 0.0625, 0.25, 0.5, 1.0, 0.2, 0.9];
        let support: Vec<f64> = (0..50).map(|t| by_column[t % 10]).collect();
        assert_eq!(thin(&near, &support), [10, 10, 4, 10]);
    }

    /// Bins of 0.01: 0.0349 in bin 3, 0.6399 in 63, 0.64 in the overflow.
    /// Ten shares, five in bin 0, four in bin 3, one in bin 10: 90 % is 9,
    /// reached in bin 3, whose upper edge is 0.04. Nine in the overflow of
    /// ten: infinity. None: no percentile.
    #[test]
    fn the_pooled_histogram_gives_the_90th_percentile() {
        assert_eq!((bin_of(0.0349), bin_of(0.6399), bin_of(0.64)), (3, 63, 64));
        let mut histogram = [0; 65];
        (histogram[0], histogram[3], histogram[10]) = (5, 4, 1);
        assert_eq!(p90(&histogram), Some(0.04));
        let mut over = [0; 65];
        (over[0], over[64]) = (1, 9);
        assert_eq!(p90(&over), Some(f64::INFINITY));
        assert_eq!(p90(&[0; 65]), None);
    }

    /// `band` on a 64 x 40 plane, every pixel 5 px from T1 (band 0-16)
    /// unless said. A pixel counts when x - 16, x + 16, y - 16 and y + 16
    /// are inside the frame: x = 16 ..= 47, y = 16 ..= 23, 32 x 8 = 256.
    /// A ramp L = 3x: L(x - 16) - 2 L(x) + L(x + 16) = 0, vertically 0: sum 0.
    /// A step L = 0 for x < 32, 10 from 32: for x = 16 .. 31, 0 - 0 + 10;
    /// for x = 32 .. 47, 0 - 20 + 10: |10| each, vertically 0: 2560 over
    /// 256. T1 at (40, 20): that pixel is not outside T1, and (24, 20) has
    /// it as its right sample: both leave, 254 pixels, 2540. The same with
    /// every distance 20 (band 16-48) moves it all to the second range; a
    /// distance of 48 is in neither.
    #[test]
    fn the_band_column_is_the_second_difference() {
        let (w, h) = (64, 40);
        let grid = Grid::new(w, h, 16);
        let plane = |f: &dyn Fn(usize) -> f64| (0..w * h).map(|p| f(p % w)).collect::<Vec<_>>();
        let ramp = plane(&|x| 3.0 * x as f64);
        let step = plane(&|x| if x < 32 { 0.0 } else { 10.0 });
        let none = vec![false; w * h];
        let at = |d: f64| vec![d; w * h];
        assert_eq!(
            band(&grid, &ramp, (&none, &at(5.0))),
            [(0.0, 256), (0.0, 0)]
        );
        assert_eq!(
            band(&grid, &step, (&none, &at(5.0))),
            [(2560.0, 256), (0.0, 0)]
        );
        let mut t1 = none.clone();
        t1[20 * w + 40] = true;
        let mut outside = at(5.0);
        outside[20 * w + 40] = 0.0;
        assert_eq!(
            band(&grid, &step, (&t1, &outside)),
            [(2540.0, 254), (0.0, 0)]
        );
        assert_eq!(
            band(&grid, &step, (&none, &at(20.0))),
            [(0.0, 0), (2560.0, 256)]
        );
        assert_eq!(band(&grid, &step, (&none, &at(48.0))), [(0.0, 0), (0.0, 0)]);
    }

    /// A 12 x 10 alpha: a ring of 255 round x = 3 ..= 5, y = 3 ..= 5 (nine
    /// pixels of 0) is a hole of 9; 128 is not below 128, so a ring of 128
    /// closes it as well. The same ring opened at (2, 4) lets the inside
    /// reach the border through pixels below 128: 0. An arch (columns
    /// x = 2 and 6 from y = 4 to the bottom row, the bar y = 4 between)
    /// closed only by the bottom border touches it: 0. A pixel of 0 at
    /// (8, 1) whose four neighbours are 255 and whose diagonal (9, 0) is a
    /// border pixel of 0 is a hole of one (4-connectivity).
    #[test]
    fn a_hole_is_counted_and_an_open_bay_is_not() {
        let (w, h) = (12, 10);
        let ring = |value: u8| {
            let mut alpha = vec![0u8; w * h];
            for y in 2..=6 {
                for x in 2..=6 {
                    if x == 2 || x == 6 || y == 2 || y == 6 {
                        alpha[y * w + x] = value;
                    }
                }
            }
            alpha
        };
        assert_eq!(holes(&ring(255), w, h), 9);
        assert_eq!(holes(&ring(128), w, h), 9);
        let mut open = ring(255);
        open[4 * w + 2] = 0;
        assert_eq!(holes(&open, w, h), 0);
        let mut arch = vec![0u8; w * h];
        for y in 4..h {
            arch[y * w + 2] = 255;
            arch[y * w + 6] = 255;
        }
        for x in 2..=6 {
            arch[4 * w + x] = 255;
        }
        assert_eq!(holes(&arch, w, h), 0);
        let mut corner = vec![0u8; w * h];
        for (x, y) in [(7, 1), (9, 1), (8, 0), (8, 2)] {
            corner[y * w + x] = 255;
        }
        assert_eq!(holes(&corner, w, h), 1);
    }

    /// A product form's leak counts each pixel's share by the UNDILATED
    /// seen factor `1 - A / 255`, the product's own alpha, never by the
    /// weights it was blurred with. The person (raw p = 1 on texels 94 ..=
    /// 129 x 30 ..= 65) is one texel wider than the matte (255 on 95 ..= 128
    /// x 31 ..= 64), so T1 starts in tile column 29 and p-tile-2 (zero
    /// weights from tile 28 on) still shows tile 29's own mean at the seen
    /// pixels of x = 464 .. 470, where the undilated alpha is 0 and the
    /// matte dilated twice (texels 93 ..= 130) is not: the two sums differ.
    /// The whole leak is recomputed here from the share plane and the
    /// alpha, independently of `leak`'s loop.
    #[test]
    fn a_product_forms_leak_uses_the_undilated_seen_factor() {
        use super::super::planes::{block_matte, with_product};
        let grid = Grid::product(1280, 720);
        let alpha = block_matte(95..=128, 31..=64, false);
        let p: Vec<f32> = block_matte(94..=129, 30..=65, false)
            .iter()
            .map(|&b| f32::from(b) / 255.0)
            .collect();
        let weights = with_product(&alpha);
        let person = Person::new(&grid, (&p, 256, 144), &weights.alpha);
        let up = Up::new(&grid);
        let m = Measuring {
            grid: &grid,
            up: &up,
            weights: &weights,
            person: &person,
        };
        let candidate = named("p-tile-2");
        let zeros = vec![0.0; grid.pixels()];
        let colour = std::array::from_fn(|_| candidate.run(&grid, &weights, &zeros).unwrap());
        let mut histograms = [[[0; 65]; 7]; 3];
        let got = numbers(&m, &candidate, &colour, &mut histograms)
            .unwrap()
            .leak_sum[0][6];
        let t1: Vec<f64> = person.t1.iter().map(|&b| f64::from(u8::from(b))).collect();
        let share = candidate.run(&grid, &weights, &t1).unwrap();
        let sum_with = |seen: &dyn Fn(usize) -> f64| -> f64 {
            (0..grid.pixels())
                .filter(|&p| !person.t1[p])
                .map(|p| up.at(&share.values, p % 1280, p / 1280) * seen(p))
                .sum()
        };
        let undilated = sum_with(&|p| 1.0 - f64::from(weights.alpha[p]) / 255.0);
        let dilated = sum_with(&|p| weights.by_dilation[2][p]);
        assert!(
            undilated > 0.0 && (undilated - dilated).abs() > 1e-6,
            "premise"
        );
        assert!(
            (got - undilated).abs() <= 1e-9 * undilated,
            "{got} {undilated}"
        );
    }

    /// The raw step at 10: pixels outside T1 under 48 px from it are
    /// x = 1 .. 47 (x = 0 is 48 away). Texel 4 (x = 20 .. 24) moved by 0.1
    /// and texel 6 (x = 30 .. 34) is NaN in the second step: both are left
    /// out, 37 a row, 592 in all. The backdrop moves by 3 levels in B and
    /// not in G or R: a mean of 1 a pixel, 592.
    #[test]
    fn flicker_counts_only_resting_texels_of_still_pairs() {
        let case = Case::new(10, 10);
        let before: Vec<f32> = (0..128)
            .map(|n| f32::from(u8::from(n % 32 >= 10)))
            .collect();
        let mut after = before.clone();
        for row in 0..4 {
            after[row * 32 + 4] += 0.1;
            after[row * 32 + 6] = f32::NAN;
        }
        let mask = resting(&case.m(), (&before, &after), (32, 4));
        assert_eq!(mask.iter().filter(|&&r| r).count(), 592);
        let level = |v: f64| small(vec![v; case.grid.texels()], None);
        let was = [level(10.0), level(10.0), level(10.0)];
        let now = [level(13.0), level(10.0), level(10.0)];
        let (sum, count) = flicker(&case.grid, &case.up, &mask, (&was, &now));
        assert_eq!(count, 592);
        assert!((sum - 592.0).abs() < 1e-9, "{sum}");
    }

    /// No person (p all 0); the matte is 0 on texels 0 .. 2 and 255 after,
    /// with a one-texel hole of 0 at texel 30 (x = 150 .. 154; A < 255 on
    /// x = 146 .. 154). Undilated, the hole's tile has weight, so D > 0
    /// everywhere: nc-pixel counts none. Dilated once or twice the hole is
    /// closed and only tile 0 keeps weight: D reaches 8 texels in four
    /// rounds, so texel 9's D is 0 and TODAY's value stands there. The seen
    /// pixels x = 146 .. 154 read texel 9 with weight (x >= 137 does):
    /// nine a row, 144 in all; with no person their share is 0.
    #[test]
    fn the_fallback_counts_seen_pixels_reading_a_zero_weight_texel() {
        let matte: Vec<u8> = (0..128)
            .map(|n| if n % 32 <= 2 || n % 32 == 30 { 0 } else { 255 })
            .collect();
        let case = Case::of(&[0.0; 128], &matte);
        assert_eq!(case.numbers("nc-pixel").fallback, Some((0, 0.0)));
        for name in ["nc-pixel+1", "nc-pixel+2"] {
            assert_eq!(case.numbers(name).fallback, Some((144, 0.0)), "{name}");
        }
        assert_eq!(case.numbers("cf-pixel").fallback, None);
    }

    /// The same matte with a person: p = 1 on texels 26, 27, so T1 is
    /// x = 128 .. 137 (x = 128, 129 read 3/5 and 4/5 of texel 26; 135 ..
    /// 137 read 1, 4/5, 3/5 of texel 27), 10 of tile 8's 16 columns: its
    /// mean 0.625, the only non-zero tile. Dilated, no weight reaches texel
    /// 9 (D = 0) and none is on the person's tiles (N = 0): nc-pixel+2's
    /// texel 8 is 0, its texel 9 TODAY's value. TODAY's passes of the
    /// impulse at texel 8 give at texel 9, by the mirror of the impulse at
    /// 1 read at 0: rounds [1,1,1,1,0..], [5,5,4,3,2,1,0..],
    /// [24,22,19,15,10,6,3,1,0,0], then 3 x 24 + 22 + 19 = 113 over 625:
    /// 0.625 x 113 / 625 = 0.113.
    /// The seen pixels x = 146 .. 154 (outside T1): x = 146 .. 151 read
    /// texel 9 at 21/32, 23/32 .. 31/32 (w = 2x + 1 - 16 - 256), with v =
    /// 51, 102, 152, 203, 255, 204 over 255; x = 152 .. 154 read texel 9
    /// alone, v = 153, 103, 52 over 255. A row: 0.113 x ((21 x 51 + 23 x
    /// 102 + 25 x 152 + 27 x 203 + 29 x 255 + 31 x 204) / (32 x 255) +
    /// (153 + 103 + 52) / 255) = 0.113 x (26417 + 9856) / 8160 = 0.113 x
    /// 36273 / 8160; times 16 rows: 8.036959.
    #[test]
    fn the_fallback_sums_the_persons_seen_share_where_today_stands_in() {
        let matte: Vec<u8> = (0..128)
            .map(|n| if n % 32 <= 2 || n % 32 == 30 { 0 } else { 255 })
            .collect();
        let p: Vec<f32> = (0..128)
            .map(|n| f32::from(u8::from((26..=27).contains(&(n % 32)))))
            .collect();
        let case = Case::of(&p, &matte);
        let t1 = |x: usize| case.person.t1[8 * 160 + x];
        assert!(
            (127..=138).all(|x| t1(x) == (128..=137).contains(&x)),
            "premise"
        );
        let (count, sum) = case.numbers("nc-pixel+2").fallback.unwrap();
        let want = 16.0 * 0.113 * 36273.0 / 8160.0;
        assert_eq!(count, 144);
        assert!((sum - want).abs() < 1e-9, "{sum} {want}");
    }
}
