// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame-size planes one measured frame needs, made from the product's
//! matte and the step's raw probabilities: the alpha the product blends
//! with and the candidates' weight planes (with the matte dilated by one
//! and two texels), and the candidates themselves.

use super::blur::{self, Form, Grid, Placement, Small};
use super::pairing::Skip;

/// A matte or a probability field: its values, width and height.
pub(super) type Field<'a, T> = (&'a [T], usize, usize);

/// One candidate form of the backdrop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Candidate {
    pub(super) name: &'static str,
    pub(super) form: Form,
    pub(super) placement: Placement,
    /// Texels the matte is dilated by before its weights are made.
    pub(super) dilation: usize,
    /// For a product form: the product's own tile weights
    /// (`garim_render::tile_weights`) with the person grown by this many
    /// small texels, in place of the matte's weight plane.
    pub(super) grow: Option<usize>,
}

const fn candidate(
    name: &'static str,
    form: Form,
    placement: Placement,
    dilation: usize,
) -> Candidate {
    Candidate {
        name,
        form,
        placement,
        dilation,
        grow: None,
    }
}

/// A product form: the centre-fill tile operator over the product's tile
/// weights grown by `grow` (the product's `grow N` is N tiles, 16 px at
/// 720p; the tool's `+N` is N matte texels, 5 px).
const fn product(name: &'static str, grow: usize) -> Candidate {
    Candidate {
        name,
        form: Form::CentreFill,
        placement: Placement::Tile,
        dilation: 0,
        grow: Some(grow),
    }
}

/// The candidates, in the order every output line uses. Later additions
/// come last so the indices of the others stay as they were.
pub(super) const CANDIDATES: [Candidate; 14] = [
    candidate("today", Form::Today, Placement::Tile, 0),
    candidate("cf-tile", Form::CentreFill, Placement::Tile, 0),
    candidate("cf-pixel", Form::CentreFill, Placement::Pixel, 0),
    candidate("cf-pixel+1", Form::CentreFill, Placement::Pixel, 1),
    candidate("nc-tile", Form::Normalised, Placement::Tile, 0),
    candidate("nc-pixel", Form::Normalised, Placement::Pixel, 0),
    candidate("nc-pixel+1", Form::Normalised, Placement::Pixel, 1),
    candidate("nc-pixel+2", Form::Normalised, Placement::Pixel, 2),
    candidate("cf-tile+1", Form::CentreFill, Placement::Tile, 1),
    candidate("cf-tile+2", Form::CentreFill, Placement::Tile, 2),
    candidate("nc-tile+1", Form::Normalised, Placement::Tile, 1),
    product("p-tile", 0),
    product("p-tile-1", 1),
    product("p-tile-2", 2),
];

/// The product's tile weights as (bytes, small width, small height).
pub(super) type TileBytes = (Vec<u8>, usize, usize);

/// The product's alpha at frame size and the candidates' weights.
pub(super) struct Weights {
    /// `A`: the matte scaled by the product's own scaling, bytes.
    pub(super) alpha: Vec<u8>,
    /// `1 - A_d / 255` for the matte dilated `d` = 0, 1, 2 texels; the
    /// first is also the seen factor `v`, for every candidate.
    pub(super) by_dilation: [Vec<f64>; 3],
    /// The product's tile weights for grow 0, 1, 2, spread over the frame
    /// (every pixel of a tile carries its byte / 255, so DOWN's mean gives
    /// the tile's weight back); `None` unless made by
    /// [`Weights::with_product`], so the product forms cannot run on it.
    pub(super) product: Option<[Vec<f64>; 3]>,
}

impl Weights {
    /// `None` when the matte's length does not fit its sizes.
    pub(super) fn new(grid: &Grid, matte: Field<'_, u8>) -> Option<Weights> {
        let (alpha, width, height) = matte;
        let once = dilated(alpha, width, height);
        let twice = dilated(&once, width, height);
        let scaled = |m: &[u8]| scaled_alpha(grid, (m, width, height));
        let weight = |a: &[u8]| a.iter().map(|&v| 1.0 - f64::from(v) / 255.0).collect();
        let a0 = scaled(alpha)?;
        let by_dilation = [
            weight(&a0),
            weight(&scaled(&once)?),
            weight(&scaled(&twice)?),
        ];
        Some(Weights {
            alpha: a0,
            by_dilation,
            product: None,
        })
    }

    /// As [`Weights::new`], with the product's tile weights `tiles(grow)`
    /// for grow 0, 1, 2. `matte-size-mismatch` when the matte does not fit
    /// its sizes, `export-refused` when `tiles` gives none, `grid-mismatch`
    /// when they are not of `grid`'s small plane.
    pub(super) fn with_product(
        grid: &Grid,
        matte: Field<'_, u8>,
        tiles: impl Fn(usize) -> Option<TileBytes>,
    ) -> Result<Weights, Skip> {
        let mut weights = Weights::new(grid, matte).ok_or(Skip::MatteSizeMismatch)?;
        let spread = |grow: usize| {
            let (bytes, width, height) = tiles(grow).ok_or(Skip::ExportRefused)?;
            let ours = (grid.small_width, grid.small_height);
            if (width, height) != ours || bytes.len() != grid.texels() {
                return Err(Skip::GridMismatch);
            }
            Ok((0..grid.pixels())
                .map(|p| f64::from(bytes[grid.texel_of(p % grid.width, p / grid.width)]) / 255.0)
                .collect())
        };
        weights.product = Some([spread(0)?, spread(1)?, spread(2)?]);
        Ok(weights)
    }

    /// The seen factor `v = 1 - A / 255` at pixel `p`.
    pub(super) fn seen(&self, p: usize) -> f64 {
        self.by_dilation[0][p]
    }
}

/// `alpha` under a 3 x 3 maximum at matte resolution, edges clamped.
pub(super) fn dilated(alpha: &[u8], width: usize, height: usize) -> Vec<u8> {
    let near = |i: usize, len: usize| i.saturating_sub(1)..=(i + 1).min(len - 1);
    (0..width * height)
        .map(|n| {
            let (x, y) = (n % width, n / width);
            near(y, height)
                .flat_map(|j| near(x, width).map(move |i| alpha[j * width + i]))
                .max()
                .unwrap_or(0)
        })
        .collect()
}

/// A matte scaled to the frame by the product's own scaling
/// (`garim_render::scale_matte_to_plane`, the compositor's taps and
/// rounding).
pub(super) fn scaled_alpha(grid: &Grid, matte: Field<'_, u8>) -> Option<Vec<u8>> {
    let mut plane = vec![0; grid.pixels()];
    garim_render::scale_matte_to_plane(matte, (grid.width, grid.height), &mut plane)?;
    Some(plane)
}

impl Candidate {
    /// This candidate's DOWN and PASSES over `plane`; `None` for a product
    /// form on weights made without the product's.
    pub(super) fn run(&self, grid: &Grid, weights: &Weights, plane: &[f64]) -> Option<Small> {
        let w = match self.grow {
            None => weights.by_dilation.get(self.dilation)?,
            Some(grow) => weights.product.as_ref()?.get(grow)?,
        };
        Some(blur::run(grid, plane, w, self.form, self.placement))
    }
}

/// The candidate called `name`.
#[cfg(test)]
pub(super) fn named(name: &str) -> Candidate {
    CANDIDATES
        .into_iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no candidate {name}"))
}

/// A 256 x 144 matte, 255 on the texels `xs` x `ys`; with `soft`, the
/// ring one texel round it is 170 and the next 85 (Chebyshev rings).
#[cfg(test)]
pub(super) fn block_matte(
    xs: std::ops::RangeInclusive<usize>,
    ys: std::ops::RangeInclusive<usize>,
    soft: bool,
) -> Vec<u8> {
    let ring = |i: usize, r: &std::ops::RangeInclusive<usize>| {
        (*r.start())
            .saturating_sub(i)
            .max(i.saturating_sub(*r.end()))
    };
    (0..256 * 144)
        .map(|n| match ring(n % 256, &xs).max(ring(n / 256, &ys)) {
            0 => 255,
            1 if soft => 170,
            2 if soft => 85,
            _ => 0,
        })
        .collect()
}

/// The product's tile weights, grown by `grow`, of a 256 x 144 matte at
/// 1280 x 720.
#[cfg(test)]
pub(super) fn product_tiles(alpha: &[u8], grow: usize) -> Option<TileBytes> {
    blur::product_tiles((alpha, 256, 144), 1280, 720, grow)
}

/// The tool's weights of a 256 x 144 matte at 1280 x 720, with the
/// product's tile weights for every grow.
#[cfg(test)]
pub(super) fn with_product(alpha: &[u8]) -> Weights {
    let grid = Grid::product(1280, 720);
    Weights::with_product(&grid, (alpha, 256, 144), |g| product_tiles(alpha, g)).unwrap()
}

#[cfg(test)]
mod tests {
    use super::super::blur::Up;
    use super::*;

    fn plane_of(grid: &Grid, f: impl Fn(usize, usize) -> f64) -> Vec<f64> {
        (0..grid.pixels())
            .map(|p| f(p % grid.width, p / grid.width))
            .collect()
    }

    /// A one-row-of-tiles frame (160 x 16 at factor 16: ten tiles) over a
    /// 32 x 4 matte: frame x reads matte texel x / 5, the landscape
    /// model's pitch; every row is the same.
    fn step_grid() -> Grid {
        Grid::new(160, 16, 16)
    }

    /// The 32 x 4 matte that is 0 up to texel `last_zero` and 255 after.
    fn matte_step(last_zero: usize) -> Vec<u8> {
        (0..32 * 4)
            .map(|i| if i % 32 <= last_zero { 0 } else { 255 })
            .collect()
    }

    /// `name`'s share of the person (indicator `person`) at `(x, y)`.
    fn share(grid: &Grid, weights: &Weights, name: &str, person: &[f64], x: usize) -> f64 {
        let small = named(name).run(grid, weights, person).unwrap();
        Up::new(grid).at(&small.values, x, grid.height / 2)
    }

    /// The f64 candidates: the product forms need the product's weights,
    /// which a matte of these small sizes does not have.
    fn matte_candidates() -> impl Iterator<Item = Candidate> {
        CANDIDATES.into_iter().filter(|c| c.grow.is_none())
    }

    #[test]
    fn with_no_person_every_candidate_is_today() {
        let grid = Grid::new(40, 24, 4);
        let weights = Weights::new(&grid, (&[0; 48], 8, 6)).unwrap();
        let plane = plane_of(&grid, |x, y| ((x * 37 + y * 11) % 23) as f64);
        let today = named("today").run(&grid, &weights, &plane).unwrap().values;
        for candidate in matte_candidates() {
            let values = candidate.run(&grid, &weights, &plane).unwrap().values;
            let worst = values
                .iter()
                .zip(&today)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            assert!(worst <= 1e-9, "{}: {worst}", candidate.name);
        }
    }

    #[test]
    fn a_frame_of_one_colour_stays_that_colour() {
        let grid = Grid::new(40, 24, 4);
        let matte: Vec<u8> = (0..48u32).map(|i| (i * 53 % 256) as u8).collect();
        let weights = Weights::new(&grid, (&matte, 8, 6)).unwrap();
        let plane = vec![7.0; grid.pixels()];
        let up = Up::new(&grid);
        for candidate in matte_candidates() {
            let small = candidate.run(&grid, &weights, &plane).unwrap();
            let worst = (0..grid.pixels())
                .map(|p| (up.at(&small.values, p % 40, p / 40) - 7.0).abs())
                .fold(0.0, f64::max);
            assert!(worst <= 1e-9, "{}: {worst}", candidate.name);
        }
    }

    /// A 7 x 7 matte: one 255 texel (a strand) at (3, 3) grows to the 3 x 3
    /// block around it; a diagonal edge (255 where x >= y) moves to
    /// x >= y - 2 (a texel is 255 when some neighbour within one step on
    /// each axis has x' >= y', the most generous being x + 1 >= y - 1),
    /// with the edges clamped.
    #[test]
    fn the_dilation_is_three_by_three() {
        let mut strand = vec![0u8; 49];
        strand[3 * 7 + 3] = 255;
        let grown = dilated(&strand, 7, 7);
        for y in 0..7 {
            for x in 0..7 {
                let inside = (2..=4).contains(&x) && (2..=4).contains(&y);
                assert_eq!(grown[y * 7 + x], if inside { 255 } else { 0 }, "{x} {y}");
            }
        }
        let diagonal: Vec<u8> = (0..49)
            .map(|i| if i % 7 >= i / 7 { 255 } else { 0 })
            .collect();
        let grown = dilated(&diagonal, 7, 7);
        for y in 0..7 {
            for x in 0..7 {
                let expected = if x + 2 >= y { 255 } else { 0 };
                assert_eq!(grown[y * 7 + x], expected, "{x} {y}");
            }
        }
    }

    /// A raw step at texel i0 = 10 (p = 1 from texel 10): the person (T1)
    /// is x >= 5 i0 - 2 = 48, where the scaled p first reaches 0.6. The
    /// chain's matte is 0 up to i0 and 255 from i0 + 1 (pinned against the
    /// product's chain by `pipeline::matte`'s hook test). Through the
    /// product's scaling (x reads texel x / 5 with weight (x mod 5) x 51.2
    /// rounded down, blended `(a (256 - w) + b w + 128) >> 8`) the ramp is
    /// 51, 102, 152, 203 at x = 51 to 54, so the person's weights at
    /// x = 48 .. 54 are 1, 1, 1, 204/255, 153/255, 103/255, 52/255, then 0.
    /// Dilated once (255 from texel 10): x = 48, 49 have 103/255, 52/255,
    /// then 0. Dilated twice (255 from texel 9): 0 from x = 45 on.
    ///
    /// The person is tiles 3 to 9; tiles 0 to 2 are background (weight 1,
    /// colour 0). Per tile the weight is the mean over 16 columns; tile 3's
    /// undilated weight is a = (3 + 512/255) / 16 = 1277/4080, once
    /// dilated (155/255) / 16 = 155/4080, and tile 2's once dilated weight
    /// (14 + 357/255) / 16 = 3927/4080. Every person tile's colour is 1.
    ///
    /// TODAY's passes (one row: vertical passes are the identity), worked
    /// by hand in units of 1/625 after four rounds on ten texels:
    /// the impulse at texel 3 gives r = [73, 79, 84, 86, 80, ...]
    /// (rounds [0,1,1,1,1,1,0..], [2,3,4,5,4,3,2,1,0,0],
    /// [13,16,18,19,18,15,10,6,3,1]); at texel 2, h2 = [121, 115, 105, 90,
    /// ...] (rounds [1,1,1,1,1,0..], [5,5,5,4,3,2,1,0..],
    /// [25,24,22,19,15,10,6,3,1,0]); the step [1,1,1,0,..] gives
    /// q = [460, 413, 348, 268, ...] (rounds [5,4,3,2,1,0..],
    /// [22,19,15,10,6,3,1,0..], [100,88,72,53,35,20,10,4,1,0]).
    ///
    /// Pixel x = 47 (one pixel outside T1) reads texels 2 and 3 at 17/32
    /// and 15/32 (offset 2 x 47 + 1 - 16 = 79 = 2 x 32 + 15).
    ///
    /// nc-pixel: N = a r, D = q + a r: s_i = 1277 r_i / (4080 q_i + 1277 r_i).
    /// nc-pixel+1: N = (155/4080) r, D = q - (153/4080) h2 + (155/4080) r:
    /// s_i = 155 r_i / (4080 q_i - 153 h2_i + 155 r_i).
    /// nc-pixel+2: no person pixel has weight: N = 0, D > 0: 0.
    /// cf-pixel with weights [1, 1, 1, a, 0, ..] and colours [0, 0, 0, 1, ..]:
    /// out1 = (2 c0 + (2 - a) c1 + c2 + a c3) / 5, out2 = (c0 + c1 +
    /// (3 - a) c2 + a c3) / 5, out3 = (c1 + c2 + 3 c3) / 5, out0 =
    /// (3 c0 + c1 + c2) / 5, out4 = (c2 + a c3 + (4 - a) c4) / 5; in units
    /// of 1/5^k:
    /// round 1 [0, a, a, 3, 4, 5, ..]; round 2 [2a, 6a - a^2, 7a - a^2,
    /// 9 + 2a, 16, ..]; round 3 [19a - 2a^2, 32a - 7a^2 + a^3,
    /// 38a - 9a^2 + a^3, 27 + 19a - 2a^2, ..]; round 4 at texel 2:
    /// 192a - 55a^2 + 11a^3 - a^4, at texel 3: 81 + 127a - 22a^2 + 2a^3
    /// (over 625). With a = 1277/4080 these are .0880541 and .1898494, and
    /// the share at x = 47 is (17 x .0880541 + 15 x .1898494) / 32 =
    /// .1357707.
    #[test]
    fn a_raw_steps_matte_as_the_chain_makes_it() {
        let grid = step_grid();
        let weights = Weights::new(&grid, (&matte_step(10), 32, 4)).unwrap();
        let row = 8 * 160;
        let w = |d: usize, x: usize| weights.by_dilation[d][row + x];
        let undilated = [1.0, 1.0, 1.0, 204.0, 153.0, 103.0, 52.0, 0.0];
        for (k, want) in undilated.into_iter().enumerate() {
            let want = if k < 3 { want } else { want / 255.0 };
            assert!((w(0, 48 + k) - want).abs() < 1e-12, "x {}", 48 + k);
        }
        assert!((w(1, 48) - 103.0 / 255.0).abs() < 1e-12);
        assert!((w(1, 49) - 52.0 / 255.0).abs() < 1e-12);
        assert!((50..160).all(|x| w(1, x) == 0.0) && (45..160).all(|x| w(2, x) == 0.0));

        let person = plane_of(&grid, |x, _| if x >= 48 { 1.0 } else { 0.0 });
        let at47 = |s2: f64, s3: f64| (17.0 * s2 + 15.0 * s3) / 32.0;
        let (r, h2, q) = ([84.0, 86.0], [105.0, 90.0], [348.0, 268.0]);
        let nc0 = |i: usize| 1277.0 * r[i] / (4080.0 * q[i] + 1277.0 * r[i]);
        let nc1 = |i: usize| 155.0 * r[i] / (4080.0 * q[i] - 153.0 * h2[i] + 155.0 * r[i]);
        let a: f64 = 1277.0 / 4080.0;
        let c2 = (192.0 * a - 55.0 * a.powi(2) + 11.0 * a.powi(3) - a.powi(4)) / 625.0;
        let c3 = (81.0 + 127.0 * a - 22.0 * a.powi(2) + 2.0 * a.powi(3)) / 625.0;
        let expected = [
            ("nc-pixel", at47(nc0(0), nc0(1))),
            ("nc-pixel+1", at47(nc1(0), nc1(1))),
            ("cf-pixel", at47(c2, c3)),
        ];
        assert!((expected[2].1 - 0.1357707).abs() < 1e-6, "the hand value");
        for (name, want) in expected {
            let got = share(&grid, &weights, name, &person, 47);
            assert!(
                want > 0.0 && (got - want).abs() < 1e-12,
                "{name}: {got} {want}"
            );
        }
        for x in 0..48 {
            assert_eq!(share(&grid, &weights, "nc-pixel+2", &person, x), 0.0, "{x}");
        }
    }

    /// A 48 x 16 frame at factor 16 (three tiles) over a 48 x 1 matte
    /// (each frame column reads its own matte column, exactly): the person
    /// is x >= 32 (tile 2), its matte soft: 128 on x = 32 .. 39, 255 on
    /// 40 .. 47. Tile 2's weight is a = 8 (127/255) / 16 = 127/510, colour 1;
    /// tiles 0, 1 weight 1, colour 0.
    ///
    /// TODAY's passes on three texels (taps of texel 0: 0,0,0,1,2; of 1:
    /// 0,0,1,2,2; of 2: 0,1,2,2,2): the impulse at texel 2 gives, in units
    /// of 1/5^k, [1, 2, 3], [8, 10, 12], [46, 50, 54], h = [242, 250, 258]
    /// over 625; the constant stays 1.
    /// nc-pixel: N = a h, D = 1 - (1 - a) h: s_i = 127 h_i /
    /// (318750 - 383 h_i) (times 510 above and below): s1 = 31750 / 223000,
    /// s2 = 32766 / 219936.
    /// cf-pixel, weights [1, 1, a], colours [0, 0, 1]: out0 = ((4 - a) c0 +
    /// c1 + a c2) / 5, out1 = (2 c0 + (3 - 2a) c1 + 2a c2) / 5, out2 = (c0 +
    /// c1 + 3 c2) / 5; four rounds give, over 625, texel 1:
    /// 406a - 228a^2 + 88a^3 - 16a^4 and texel 2: 81 + 233a - 65a^2 + 9a^3
    /// (at a = 1 these are TODAY's 250 and 258).
    /// x = 31 reads texels 1 and 2 at 17/32 and 15/32; its seen factor is 1.
    #[test]
    fn a_soft_ramp_matte_lets_the_person_in() {
        let grid = Grid::new(48, 16, 16);
        let matte: Vec<u8> = (0..48)
            .map(|x| match x {
                0..32 => 0,
                32..40 => 128,
                _ => 255,
            })
            .collect();
        let weights = Weights::new(&grid, (&matte, 48, 1)).unwrap();
        let person = plane_of(&grid, |x, _| if x >= 32 { 1.0 } else { 0.0 });
        let at31 = |s1: f64, s2: f64| (17.0 * s1 + 15.0 * s2) / 32.0;
        let a: f64 = 127.0 / 510.0;
        let c1 = (406.0 * a - 228.0 * a.powi(2) + 88.0 * a.powi(3) - 16.0 * a.powi(4)) / 625.0;
        let c2 = (81.0 + 233.0 * a - 65.0 * a.powi(2) + 9.0 * a.powi(3)) / 625.0;
        let expected = [
            ("nc-pixel", at31(31750.0 / 223000.0, 32766.0 / 219936.0)),
            ("cf-pixel", at31(c1, c2)),
        ];
        for (name, want) in expected {
            let got = share(&grid, &weights, name, &person, 31);
            assert!(
                want > 0.0 && (got - want).abs() < 1e-12,
                "{name}: {got} {want}"
            );
        }
    }

    /// The raw step's person (x >= 48) under a matte two texels inside it:
    /// 0 up to texel 12, 255 from 13 (the ramp at x = 61 .. 64). Tile 3's
    /// weight is (13 + 460/255) / 16 = 3775/4080, tile 4's (52/255) / 16 =
    /// 52/4080, both colour 1. TODAY's passes (units of 1/625, worked as in
    /// the raw step's test): the impulse at texel 4 gives [50, 60, 71, 81,
    /// ...] (rounds [0,0,1,1,1,1,1,0..], [1,2,3,4,5,4,3,2,1,0],
    /// [8,11,15,18,19,18,15,10,6,3]).
    /// nc-pixel: s_i = (3775 r_i + 52 h4_i) / (4080 q_i + 3775 r_i +
    /// 52 h4_i) with r = [84, 86], h4 = [71, 81], q = [348, 268] at texels
    /// 2, 3.
    /// cf-pixel+1: the matte dilated once is 255 from texel 12 (ramp at
    /// x = 56 .. 59), tile 3's weight (8 + 512/255) / 16 = 2552/4080, tile
    /// 4's 0: the raw step's structure, so its polynomials at a =
    /// 2552/4080.
    /// Every candidate lets some of the person in at x = 47.
    #[test]
    fn a_matte_two_texels_inside_the_person() {
        let grid = step_grid();
        let weights = Weights::new(&grid, (&matte_step(12), 32, 4)).unwrap();
        let person = plane_of(&grid, |x, _| if x >= 48 { 1.0 } else { 0.0 });
        let at47 = |s2: f64, s3: f64| (17.0 * s2 + 15.0 * s3) / 32.0;
        let (r, h4, q) = ([84.0, 86.0], [71.0, 81.0], [348.0, 268.0]);
        let nc = |i: usize| {
            let n = 3775.0 * r[i] + 52.0 * h4[i];
            n / (4080.0 * q[i] + n)
        };
        let a: f64 = 2552.0 / 4080.0;
        let c2 = (192.0 * a - 55.0 * a.powi(2) + 11.0 * a.powi(3) - a.powi(4)) / 625.0;
        let c3 = (81.0 + 127.0 * a - 22.0 * a.powi(2) + 2.0 * a.powi(3)) / 625.0;
        let expected = [
            ("nc-pixel", at47(nc(0), nc(1))),
            ("cf-pixel+1", at47(c2, c3)),
        ];
        for (name, want) in expected {
            let got = share(&grid, &weights, name, &person, 47);
            assert!((got - want).abs() < 1e-12, "{name}: {got} {want}");
        }
        for candidate in matte_candidates() {
            let got = share(&grid, &weights, candidate.name, &person, 47);
            assert!(got > 0.0, "{}", candidate.name);
        }
    }

    /// The dilated tile candidates sit at the table's end, so the indices
    /// of the first eight do not move.
    #[test]
    fn the_table_holds_the_dilated_tile_candidates() {
        let tail = [
            candidate("cf-tile+1", Form::CentreFill, Placement::Tile, 1),
            candidate("cf-tile+2", Form::CentreFill, Placement::Tile, 2),
            candidate("nc-tile+1", Form::Normalised, Placement::Tile, 1),
        ];
        assert_eq!(CANDIDATES[8..11], tail);
    }

    /// The raw step at i0 = 10 (person x >= 48, `matte_step(10)`) under the
    /// tile placement. A tile's colour is its plain mean: tiles 0 to 2 are
    /// 0, tiles 3 to 9 are 1. Its weight is its mean weight (the planes are
    /// pinned by `a_raw_steps_matte_as_the_chain_makes_it`):
    /// undilated [1, 1, 1, 1277/4080, 0, ..]; dilated once the outline
    /// moves one texel (five pixels) out, crossing tiles 2 and 3: tile 2
    /// (14 + (204 + 153)/255) / 16 = 3927/4080, tile 3 (103 + 52)/255 / 16
    /// = 155/4080; tiles 0, 1 wholly outside keep 1, tiles 4 to 9 wholly
    /// inside 0.
    ///
    /// With weights [1, 1, p, q, 0, ..] a centre-fill pass gives, times 5:
    /// out0 = (4 - p) c0 + c1 + p c2, out1 = 2 c0 + (3 - p - q) c1 + p c2 +
    /// q c3, out2 = c0 + c1 + (3 - q) c2 + q c3, out3 = c1 + p c2 +
    /// (4 - p) c3 (each row sums to 5). No row of texels 0 to 3 reads
    /// texel 4 or beyond (their weights are 0 and the lost weight goes to
    /// the centre), so the four are closed; one row of tiles makes every
    /// vertical pass the identity. Four rounds from c = [0, 0, 0, 1]:
    /// cf-tile (p = 1, q = 1277/4080) is the raw step's cf-pixel
    /// (texel 3 is all person under either placement): c2 = .0880541,
    /// c3 = .1898494. cf-tile+1 (p = 3927/4080, q = 155/4080): round 1
    /// [0, q, q, 4 - p] / 5 = [0, .0075980, .0075980, .6075]; round 2
    /// [.0029822, .0091169, .0106365, .3720385]; round 3 [.0056826,
    /// .0097131, .0115477, .2298843]; round 4 c2 = .0116667, c3 =
    /// .1438202. x = 47 reads texels 2 and 3 at 17/32 and 15/32 and has
    /// seen factor 1 (undilated weight 1): the seen share is .1357707 for
    /// cf-tile and .0736137 for cf-tile+1.
    #[test]
    fn a_raw_step_under_the_dilated_tile_weights() {
        let grid = step_grid();
        let weights = Weights::new(&grid, (&matte_step(10), 32, 4)).unwrap();
        let person = plane_of(&grid, |x, _| if x >= 48 { 1.0 } else { 0.0 });
        let tiles = |d: usize| blur::down(&grid, &person, &weights.by_dilation[d], Placement::Tile);
        let (colour, undilated) = tiles(0);
        let (_, once) = tiles(1);
        let ones = |from: usize| (from..10).map(|_| 1.0);
        assert!(
            colour
                .iter()
                .copied()
                .eq((0..3).map(|_| 0.0).chain(ones(3)))
        );
        let close = |got: &[f64], want: [f64; 4]| {
            got[..4]
                .iter()
                .zip(want)
                .all(|(g, w)| (g - w).abs() < 1e-12)
                && got[4..].iter().all(|&g| g == 0.0)
        };
        assert!(close(&undilated, [1.0, 1.0, 1.0, 1277.0 / 4080.0]));
        assert!(close(&once, [1.0, 1.0, 3927.0 / 4080.0, 155.0 / 4080.0]));

        let four_rounds = |p: f64, q: f64| {
            let rows = [
                [4.0 - p, 1.0, p, 0.0],
                [2.0, 3.0 - p - q, p, q],
                [1.0, 1.0, 3.0 - q, q],
                [0.0, 1.0, p, 4.0 - p],
            ];
            let mut c = [0.0, 0.0, 0.0, 1.0];
            for _ in 0..4 {
                c = rows.map(|row| row.iter().zip(c).map(|(m, v)| m * v).sum::<f64>() / 5.0);
            }
            (17.0 * c[2] + 15.0 * c[3]) / 32.0
        };
        let expected = [
            ("cf-tile", four_rounds(1.0, 1277.0 / 4080.0), 0.1357707),
            (
                "cf-tile+1",
                four_rounds(3927.0 / 4080.0, 155.0 / 4080.0),
                0.0736137,
            ),
        ];
        assert_eq!(weights.seen(8 * 160 + 47), 1.0);
        for (name, want, by_hand) in expected {
            assert!((want - by_hand).abs() < 1e-6, "{name}: the hand value");
            let got = share(&grid, &weights, name, &person, 47) * weights.seen(8 * 160 + 47);
            assert!((got - want).abs() < 1e-12, "{name}: {got} {want}");
        }
    }

    /// The product forms are appended after the eleven f64 ones: the
    /// centre-fill tile operator fed the product's tile weights grown by 0,
    /// 1 and 2 small texels, with no matte dilation of their own.
    #[test]
    fn the_product_candidates_are_in_the_table() {
        assert_eq!(CANDIDATES.len(), 14);
        let tail: Vec<_> = CANDIDATES[11..]
            .iter()
            .map(|c| (c.name, c.form, c.placement, c.dilation, c.grow))
            .collect();
        assert_eq!(
            tail,
            [
                ("p-tile", Form::CentreFill, Placement::Tile, 0, Some(0)),
                ("p-tile-1", Form::CentreFill, Placement::Tile, 0, Some(1)),
                ("p-tile-2", Form::CentreFill, Placement::Tile, 0, Some(2)),
            ]
        );
        assert!(CANDIDATES[..11].iter().all(|c| c.grow.is_none()));
    }

    /// The product's own grid at 1280 x 720: factor 16, 80 x 45 tiles.
    fn product_grid() -> Grid {
        Grid::product(1280, 720)
    }

    /// Each tile's pixels carry its byte / 255, so DOWN's mean weight of a
    /// tile is the byte / 255 again: 256 equal terms summed and divided by
    /// 256 (partial tiles: none at 1280 x 720) lose at most a few ulps.
    #[test]
    fn the_spread_plane_carries_each_tiles_byte() {
        let grid = product_grid();
        let alpha = block_matte(96..=127, 32..=63, true);
        let weights = with_product(&alpha);
        let product = weights.product.as_ref().unwrap();
        for (grow, spread) in product.iter().enumerate() {
            let (bytes, width, height) = product_tiles(&alpha, grow).unwrap();
            assert_eq!((width, height), (80, 45));
            let distinct: std::collections::BTreeSet<u8> = bytes.iter().copied().collect();
            assert!(distinct.len() > 2, "premise: {distinct:?}");
            let zeros = vec![0.0; grid.pixels()];
            let (_, means) = blur::down(&grid, &zeros, spread, Placement::Tile);
            for (t, (&byte, mean)) in bytes.iter().zip(&means).enumerate() {
                let want = f64::from(byte) / 255.0;
                assert!((mean - want).abs() <= 1e-12, "grow {grow} tile {t}");
            }
        }
    }

    /// A refused export (no weights) skips the frame as `export-refused`;
    /// weights of another grid (40 x 23 against the tool's 80 x 45) as
    /// `grid-mismatch`, also when only the plane's length is wrong.
    #[test]
    fn the_product_weights_skip_a_refused_export_and_another_grid() {
        use super::super::pairing::Skip;
        let grid = product_grid();
        let alpha = block_matte(96..=127, 32..=63, true);
        let matte = (&alpha[..], 256, 144);
        let refused = Weights::with_product(&grid, matte, |_| None);
        assert_eq!(refused.err(), Some(Skip::ExportRefused));
        let other = Weights::with_product(&grid, matte, |_| Some((vec![0; 40 * 23], 40, 23)));
        assert_eq!(other.err(), Some(Skip::GridMismatch));
        let short = Weights::with_product(&grid, matte, |_| Some((vec![0; 10], 80, 45)));
        assert_eq!(short.err(), Some(Skip::GridMismatch));
        let refused_late = Weights::with_product(&grid, matte, |g| {
            (g < 2).then(|| product_tiles(&alpha, g)).flatten()
        });
        assert_eq!(refused_late.err(), Some(Skip::ExportRefused));
    }

    /// The hard block matte of the product tests: 255 on texels 95 ..= 128
    /// across and 31 ..= 64 down, 0 elsewhere. At 1280 x 720 frame x reads
    /// texel x / 5 and the next with weight (x mod 5) x 256 / 5 rounded down
    /// (0, 51, 102, 153, 204 in 256ths); rows the same.
    ///
    /// Tile columns (16 px): column 30 (x = 480 .. 495) to 39 (624 .. 639)
    /// read only texels 96 ..= 128 (x = 639 reads 127 and 128): all 255.
    /// Column 29 (x = 464 .. 479): x <= 470 reads texels <= 94 at weight 0
    /// (alpha 0), x = 471 .. 474 read 94 and 95 at 51 .. 204 (alpha 255 w /
    /// 256), x = 475 .. 479 read 95 .. 96 (255). On an interior row its
    /// exact mean is 255 (51 + 102 + 153 + 204 + 5 x 256) / (256 x 16) =
    /// 255 x 1790 / 4096 = 111.44, rounded half up 111: weight 255 - 111 =
    /// 144. Column 28 (x = 448 .. 463) reads texels <= 92 .. 93: 0, weight
    /// 255. Column 40 (x = 640 .. 655) reads 128 and 129 at x = 640 .. 644:
    /// partial. Rows alike: tile rows 10 ..= 19 all 255, rows 9 and 20
    /// partial, rows 8 and 21 and beyond 0.
    fn hard_block() -> Vec<u8> {
        block_matte(95..=128, 31..=64, false)
    }

    /// The indicator of the tiles `columns` x `rows` (16 px each).
    fn tiles_indicator(
        grid: &Grid,
        columns: std::ops::RangeInclusive<usize>,
        rows: std::ops::RangeInclusive<usize>,
    ) -> Vec<f64> {
        plane_of(grid, |x, y| {
            f64::from(u8::from(
                columns.contains(&(x / 16)) && rows.contains(&(y / 16)),
            ))
        })
    }

    /// The share of `name` of `person` at pixel `(x, y)` of the product grid.
    fn share_at(weights: &Weights, name: &str, person: &[f64], (x, y): (usize, usize)) -> f64 {
        let grid = product_grid();
        let small = named(name).run(&grid, weights, person).unwrap();
        Up::new(&grid).at(&small.values, x, y)
    }

    /// The person is tiles 30 ..= 39 x 10 ..= 19 (x = 480 .. 639, y = 160 ..
    /// 319), the hard block matte one texel (5 px) past it on every side,
    /// so every person tile has weight 0 under grow 0 (`hard_block`). A
    /// centre-fill pass gives a tile `sum of w_t v_t + (5 - sum w_t) v_c`
    /// over 5: a person tap brings w = 0, a non-person tap v = 0, and a
    /// non-person centre v_c = 0; so every tile outside the person stays
    /// exactly 0 through every pass. Pixel (471, 239) reads texels 28 and 29
    /// across (2 x 471 + 1 - 16 = 927 = 28 x 32 + 31) and 14 and 15 down
    /// (2 x 239 + 1 - 16 = 463 = 14 x 32 + 15): no person texel, share 0.
    /// TODAY carries the person there through its passes: above 0.
    #[test]
    fn a_person_wholly_inside_the_matte_leaks_nothing_through_the_product_weights() {
        let grid = product_grid();
        let weights = with_product(&hard_block());
        let (bytes, _, _) = product_tiles(&hard_block(), 0).unwrap();
        let person_tiles = (10..=19).flat_map(|row| (30..=39).map(move |column| row * 80 + column));
        assert!(person_tiles.into_iter().all(|t| bytes[t] == 0), "premise");
        let person = tiles_indicator(&grid, 30..=39, 10..=19);
        assert_eq!(share_at(&weights, "p-tile", &person, (471, 239)), 0.0);
        assert!(share_at(&weights, "today", &person, (471, 239)) > 0.0);
    }

    /// The product's grow moves the zero weights out by whole tiles. On tile
    /// row 14 (interior: see `hard_block`), columns from the block's inner
    /// edge (30) outward: grow 0 gives 0, 144, 255 at columns 30, 29, 28;
    /// each grow is a 3 x 3 minimum, so grow 1 gives 0, 0, 144, 255 at 30,
    /// 29, 28, 27 and grow 2 gives 0, 144, 255 at 28, 27, 26.
    ///
    /// Shares, where a zero-weight tile's own mean is not what is read: a
    /// tile outside the person stays 0 unless some person tile with weight
    /// above 0 is within reach (the rule of the test above).
    /// Person A = tiles 29 ..= 40 x 9 ..= 20 (one tile past grow 0's zero
    /// block). Pixel P1 = (455, 239) reads texels 27 and 28 across
    /// (2 x 455 + 1 - 16 = 895 = 27 x 32 + 31), outside A. Grow 0: tile 29 (weight
    /// 144, person) is a tap of tile 28's first horizontal pass: above 0.
    /// Grow 1 and 2: every tile of A has weight 0: exactly 0.
    /// Person B = tiles 28 ..= 41 x 8 ..= 21. Pixel P2 = (439, 239) reads
    /// texels 26 and 27 (863 = 26 x 32 + 31), outside B. Grow 1: tile 28
    /// (weight 144, person) is a tap of tiles 26 and 27: above 0. Grow 2:
    /// every tile of B has weight 0: exactly 0.
    #[test]
    fn grow_moves_the_zero_weights_out_by_whole_tiles() {
        let grid = product_grid();
        let alpha = hard_block();
        let row = |grow: usize, columns: &[usize]| -> Vec<u8> {
            let (bytes, _, _) = product_tiles(&alpha, grow).unwrap();
            columns.iter().map(|c| bytes[14 * 80 + c]).collect()
        };
        assert_eq!(row(0, &[30, 29, 28]), [0, 144, 255]);
        assert_eq!(row(1, &[30, 29, 28, 27]), [0, 0, 144, 255]);
        assert_eq!(row(2, &[28, 27, 26]), [0, 144, 255]);

        let weights = with_product(&alpha);
        let a = tiles_indicator(&grid, 29..=40, 9..=20);
        let b = tiles_indicator(&grid, 28..=41, 8..=21);
        let (p1, p2) = ((455, 239), (439, 239));
        assert!(share_at(&weights, "p-tile", &a, p1) > 0.0);
        assert_eq!(share_at(&weights, "p-tile-1", &a, p1), 0.0);
        assert_eq!(share_at(&weights, "p-tile-2", &a, p1), 0.0);
        assert!(share_at(&weights, "p-tile-1", &b, p2) > 0.0);
        assert_eq!(share_at(&weights, "p-tile-2", &b, p2), 0.0);
    }

    /// The raw step's person under a matte two texels outside it: 0 up to
    /// texel i0 - 2, 255 from i0 - 1; the seen pixels end at x = 5 i0 - 6.
    /// The normalised candidates have no person pixel with weight: 0.
    /// Centre-fill (pixel) keeps a texel's own colour: the first tile
    /// wholly under the matte starts at b, the first multiple of 16 at or
    /// after 5 i0 - 5; it is all person (colour 1, weight 0).
    /// i0 = 10: b = 48 <= 5 i0 + 2. Tile 2's weight is (9 + 512/255) / 16 =
    /// b2 = 2807/4080 and colour 0; texels 0 to 2 only ever mix background
    /// colour 0 (out2 = (c0 + c1 + 3 c2) / 5), while texel 3 keeps
    /// (4 - b2)/5 of itself a pass (its taps 1 .. 5 hold weights 1, b2, 0,
    /// 0, 0): (4 - b2)^4 / 625. The seen pixels x = 40 .. 44 read texel 3
    /// at 1/32 .. 9/32: at x = 44 (offset 73 = 2 x 32 + 9) the share is
    /// 9 (4 - b2)^4 / (32 x 625), its seen factor 52/255.
    /// i0 = 9: b = 48 > 5 i0 + 2 = 47; the seen pixels (x <= 39) read
    /// texels 1 and 2 only, which never take in texel 3's colour: zero.
    #[test]
    fn a_matte_two_texels_outside_the_person_keeps_the_person_out() {
        let grid = step_grid();
        for i0 in [10usize, 9] {
            let weights = Weights::new(&grid, (&matte_step(i0 - 2), 32, 4)).unwrap();
            let t1 = 5 * i0 - 2;
            let person = plane_of(&grid, |x, _| if x >= t1 { 1.0 } else { 0.0 });
            let seen = |name: &str, x: usize| {
                share(&grid, &weights, name, &person, x) * weights.seen(8 * 160 + x)
            };
            for name in ["nc-pixel", "nc-pixel+1", "nc-pixel+2"] {
                assert!((0..t1).all(|x| seen(name, x) == 0.0), "{name} {i0}");
            }
            if i0 == 10 {
                let b2: f64 = 2807.0 / 4080.0;
                let want = 9.0 * (4.0 - b2).powi(4) / (32.0 * 625.0) * 52.0 / 255.0;
                let got = seen("cf-pixel", 44);
                assert!(want > 0.0 && (got - want).abs() < 1e-12, "{got} {want}");
            } else {
                assert!((0..t1).all(|x| seen("cf-pixel", x) == 0.0));
            }
        }
    }
}
