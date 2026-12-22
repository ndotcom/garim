// SPDX-License-Identifier: GPL-3.0-or-later
//! Who is the person, independent of the weights: T1 from the step's own
//! raw probabilities (the model's view, before the chain), T2 one matte
//! texel wider, T3 the blended matte at 128; the exact Euclidean distance
//! from T1 and the bands of it; and each texel's class against T1.

use super::blur::Grid;
use super::planes::Field;

/// The upper edges of the distance bands, in pixels from T1:
/// `[0, 8) [8, 16) [16, 32) [32, 48) [48, 96) [96, 144)`.
pub(super) const BAND_EDGES: [f64; 6] = [8.0, 16.0, 32.0, 48.0, 96.0, 144.0];
/// The bands' names; the last is every pixel outside, at any distance.
pub(super) const BAND_NAMES: [&str; 7] =
    ["0-8", "8-16", "16-32", "32-48", "48-96", "96-144", "all"];

/// A texel's tile against T1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    /// Every pixel of the tile is in T1.
    In,
    /// The tile holds pixels in T1 and pixels outside it.
    Crossed,
    /// No pixel of the tile is in T1.
    Outside,
}

/// The person planes of one measured frame, frame-size.
pub(super) struct Person {
    pub(super) t1: Vec<bool>,
    pub(super) t2: Vec<bool>,
    pub(super) t3: Vec<bool>,
    /// For a pixel outside T1, its distance from T1 (0 inside).
    pub(super) outside: Vec<f64>,
    /// For a pixel in T1, its distance from the pixels outside (0 outside).
    pub(super) inside: Vec<f64>,
    /// Per texel.
    pub(super) classes: Vec<Class>,
}

impl Person {
    /// From the raw probabilities `p` and the product's frame-size alpha.
    pub(super) fn new(grid: &Grid, p: Field<'_, f32>, alpha: &[u8]) -> Person {
        let (values, width, height) = p;
        let cleaned: Vec<f64> = values.iter().map(|&v| cleaned(v)).collect();
        let t1 = at_least_half(&scaled_field(grid, (&cleaned, width, height)));
        let bits: Vec<u8> = cleaned.iter().map(|&v| u8::from(v >= 0.5)).collect();
        let wider = super::planes::dilated(&bits, width, height);
        let wider: Vec<f64> = wider.iter().map(|&b| f64::from(b)).collect();
        let t2 = at_least_half(&scaled_field(grid, (&wider, width, height)));
        let t3 = alpha.iter().map(|&a| a >= 128).collect();
        let outside_t1: Vec<bool> = t1.iter().map(|&t| !t).collect();
        let (w, h) = (grid.width, grid.height);
        let outside = distances(&t1, w, h, &outside_t1);
        let inside = distances(&outside_t1, w, h, &t1);
        let classes = classes(grid, &t1);
        Person {
            t1,
            t2,
            t3,
            outside,
            inside,
            classes,
        }
    }

    /// The band of a pixel outside T1 by its distance, `None` past the last.
    pub(super) fn band(&self, p: usize) -> Option<usize> {
        BAND_EDGES.iter().position(|&edge| self.outside[p] < edge)
    }
}

/// A probability as the product reads it: NaN is 0, the rest clamped to
/// [0, 1].
fn cleaned(p: f32) -> f64 {
    if p.is_nan() {
        0.0
    } else {
        f64::from(p.clamp(0.0, 1.0))
    }
}

fn at_least_half(plane: &[f64]) -> Vec<bool> {
    plane.iter().map(|&v| v >= 0.5).collect()
}

/// A field scaled to the frame in f64 with the product's mapping
/// (`composite.rs`'s `taps`): frame x reads texel `x mw / W` and the next,
/// with the fraction `(x mw mod W) / W`, the last texel repeating; rows the
/// same. Unrounded, unlike the product's alpha.
fn scaled_field(grid: &Grid, field: Field<'_, f64>) -> Vec<f64> {
    let (values, width, height) = field;
    let taps = |frame: usize, matte: usize| -> Vec<(usize, usize, f64)> {
        (0..frame)
            .map(|p| {
                let at = p * matte;
                let low = at / frame;
                (
                    low,
                    (low + 1).min(matte - 1),
                    (at % frame) as f64 / frame as f64,
                )
            })
            .collect()
    };
    let (columns, rows) = (taps(grid.width, width), taps(grid.height, height));
    let mut out = Vec::with_capacity(grid.pixels());
    for &(top, bottom, down) in &rows {
        let row = |r: usize, x: usize| values[r * width + x];
        for &(left, right, across) in &columns {
            let upper = row(top, left) * (1.0 - across) + row(top, right) * across;
            let lower = row(bottom, left) * (1.0 - across) + row(bottom, right) * across;
            out.push(upper * (1.0 - down) + lower * down);
        }
    }
    out
}

/// For each pixel where `measured` holds, its exact Euclidean distance to
/// the nearest pixel of `features` (0 elsewhere).
fn distances(features: &[bool], width: usize, height: usize, measured: &[bool]) -> Vec<f64> {
    squared_distances(features, width, height)
        .iter()
        .zip(measured)
        .map(|(&d, &m)| if m { d.sqrt() } else { 0.0 })
        .collect()
}

/// A distance's square standing for "no feature" (far beyond any frame;
/// small enough that adding a squared index keeps its precision).
const FAR: f64 = 1e12;

/// The two-pass squared Euclidean distance transform (Felzenszwalb and
/// Huttenlocher's lower envelope of parabolas), columns then rows.
fn squared_distances(features: &[bool], width: usize, height: usize) -> Vec<f64> {
    let mut plane: Vec<f64> = features
        .iter()
        .map(|&f| if f { 0.0 } else { FAR })
        .collect();
    for x in 0..width {
        let column: Vec<f64> = (0..height).map(|y| plane[y * width + x]).collect();
        for (y, d) in envelope(&column).into_iter().enumerate() {
            plane[y * width + x] = d;
        }
    }
    for row in plane.chunks_exact_mut(width) {
        let done = envelope(row);
        row.copy_from_slice(&done);
    }
    plane
}

/// One dimension of the transform: `d(q) = min_p (q - p)^2 + f(p)`.
fn envelope(f: &[f64]) -> Vec<f64> {
    let n = f.len();
    let (mut v, mut z) = (vec![0usize; n], vec![0.0f64; n + 1]);
    let (mut k, square) = (0usize, |i: usize| (i * i) as f64);
    (z[0], z[1]) = (f64::NEG_INFINITY, f64::INFINITY);
    for q in 1..n {
        loop {
            let p = v[k];
            let s = ((f[q] + square(q)) - (f[p] + square(p))) / (2.0 * (q - p) as f64);
            if s <= z[k] {
                k -= 1;
                continue;
            }
            k += 1;
            (v[k], z[k], z[k + 1]) = (q, s, f64::INFINITY);
            break;
        }
    }
    k = 0;
    (0..n)
        .map(|q| {
            while z[k + 1] < q as f64 {
                k += 1;
            }
            let p = v[k];
            (q.abs_diff(p) * q.abs_diff(p)) as f64 + f[p]
        })
        .collect()
}

/// Each texel's class by how many of its tile's pixels are in T1.
fn classes(grid: &Grid, t1: &[bool]) -> Vec<Class> {
    let (mut inside, mut all) = (vec![0usize; grid.texels()], vec![0usize; grid.texels()]);
    for (p, &t) in t1.iter().enumerate() {
        let texel = grid.texel_of(p % grid.width, p / grid.width);
        all[texel] += 1;
        inside[texel] += usize::from(t);
    }
    inside
        .iter()
        .zip(&all)
        .map(|(&i, &a)| match i {
            0 => Class::Outside,
            i if i == a => Class::In,
            _ => Class::Crossed,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `p` of a raw step: 0 left of texel `i0`, 1 from it, on a 32 x 4
    /// field, with values the cleaning maps to the same (NaN to 0 at
    /// texel 3, 2.0 to 1 at texel `i0 + 3`).
    fn raw_step(i0: usize) -> Vec<f32> {
        (0..128)
            .map(|n| match n % 32 {
                3 => f32::NAN,
                x if x == i0 + 3 => 2.0,
                x => f32::from(u8::from(x >= i0)),
            })
            .collect()
    }

    fn step_person(i0: usize) -> Person {
        let grid = Grid::new(160, 16, 16);
        let alpha: Vec<u8> = (0..128)
            .map(|n| if n % 32 <= i0 { 0 } else { 255 })
            .collect();
        let plane = super::super::planes::scaled_alpha(&grid, (&alpha, 32, 4)).unwrap();
        Person::new(&grid, (&raw_step(i0), 32, 4), &plane)
    }

    /// x reads texel x / 5 with the fraction (x mod 5) / 5: at x = 5 i0 - 2
    /// the scaled p is 0 x 2/5 + 1 x 3/5 = 0.6, at 5 i0 - 3 it is 0.4. T1
    /// begins at x = 48 for i0 = 10, on every row. T3 (A >= 128) begins
    /// where the ramp 51, 102, 152, 203 passes 128: x = 53.
    #[test]
    fn t1_begins_two_pixels_before_the_step() {
        let person = step_person(10);
        for y in 0..16 {
            let row = |plane: &[bool]| (0..160).find(|&x| plane[y * 160 + x]);
            assert_eq!(row(&person.t1), Some(48), "{y}");
            assert!((48..160).all(|x| person.t1[y * 160 + x]));
            assert_eq!(row(&person.t3), Some(53), "{y}");
        }
    }

    /// T2: p >= 0.5 at matte resolution (1 from texel i0) dilated by one
    /// texel (1 from i0 - 1), scaled the same way: at x = 5 (i0 - 2) + 3 =
    /// 5 i0 - 7 it is 3/5. For i0 = 10, x = 43: five pixels, one texel,
    /// wider than T1.
    #[test]
    fn t2_is_one_matte_texel_wider() {
        let person = step_person(10);
        for y in 0..16 {
            assert_eq!((0..160).find(|&x| person.t2[y * 160 + x]), Some(43), "{y}");
        }
    }

    /// A 200 x 3 frame whose T1 is x >= 100 (a 200 x 3 field read one to
    /// one): a pixel x outside is 100 - x from T1. Per row, [0, 8) holds
    /// d = 1 .. 7 (7 pixels), [8, 16) 8, [16, 32) 16, [32, 48) 16,
    /// [48, 96) 48, [96, 144) d = 96 .. 100 (5): times three rows
    /// 21, 24, 48, 48, 144, 15; all 300.
    #[test]
    fn the_bands_count_a_hand_made_outline() {
        let grid = Grid::new(200, 3, 4);
        let p: Vec<f32> = (0..600)
            .map(|n| f32::from(u8::from(n % 200 >= 100)))
            .collect();
        let person = Person::new(&grid, (&p, 200, 3), &[0; 600]);
        let mut counts = [0u64; 7];
        for n in (0..600).filter(|&n| !person.t1[n]) {
            if let Some(band) = person.band(n) {
                counts[band] += 1;
            }
            counts[6] += 1;
        }
        assert_eq!(counts, [21, 24, 48, 48, 144, 15, 300]);
    }

    /// One T1 pixel at (0, 0) of a 5 x 5 frame: (3, 4) is 5 from it,
    /// (1, 1) is sqrt(2), (4, 0) is 4; the T1 pixel is 1 from the outside.
    #[test]
    fn the_distance_is_euclidean() {
        let grid = Grid::new(5, 5, 4);
        let mut p = vec![0.0f32; 25];
        p[0] = 1.0;
        let person = Person::new(&grid, (&p, 5, 5), &[0; 25]);
        assert_eq!(person.outside[4 * 5 + 3], 5.0);
        assert!((person.outside[5 + 1] - 2f64.sqrt()).abs() < 1e-12);
        assert_eq!(person.outside[4], 4.0);
        assert_eq!((person.inside[0], person.outside[0]), (1.0, 0.0));
        assert_eq!(
            person.classes,
            [
                Class::Crossed,
                Class::Outside,
                Class::Outside,
                Class::Outside
            ]
        );
    }
}
