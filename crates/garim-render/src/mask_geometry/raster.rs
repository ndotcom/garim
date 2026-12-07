// SPDX-License-Identifier: GPL-3.0-or-later
//! The mask's rasteriser: per pixel, the nearest triangle at its centre and
//! at its four [`SUBSAMPLES`], found with the same `Triangle::contains`,
//! `Triangle::depth` and back-face rule that [`PosedMask::coverage`] uses,
//! so the raster's coverage and the point query cannot disagree.
//!
//! Triangles are visited in index order and a sample is taken over only by
//! a strictly nearer fragment, which is `nearest_fragments`' rule (ties to
//! the lower index); each sample's result depends on the triangles alone,
//! so drawing a mask in horizontal strips gives what one pass would.
//!
//! Each triangle is set up once per draw ([`PosedMask::set_up`]: its edge
//! steps, its top-left flags and the pixels its samples can reach); along
//! a row the edge values are stepped in exact `i64`, so each sample's
//! values equal what `Triangle::edges` computes for the point query, and
//! the inside test and the depth are evaluated from them by the same
//! functions (`Triangle::inside`, `Triangle::depth_from`).
//!
//! Invariants: no allocation (the caller passes the strip's samples and
//! the set-up buffer), no panicking index, every loop bounded by a box
//! clamped to the frame.

use garim_core::FacePose;

use super::{Facing, Fragment, GRID_LIMIT, PosedMask, SUBSAMPLES, Triangle, place};

/// Samples kept per pixel: the centre (for shading only) and the four
/// sub-samples (for coverage).
pub(crate) const SAMPLES_PER_PIXEL: usize = 1 + SUBSAMPLES.len();

/// The centre, then [`SUBSAMPLES`], in 1/256 pixel from the pixel's centre.
const OFFSETS: [[i32; 2]; SAMPLES_PER_PIXEL] = [
    [0, 0],
    SUBSAMPLES[0],
    SUBSAMPLES[1],
    SUBSAMPLES[2],
    SUBSAMPLES[3],
];

/// How far a sample reaches from its pixel's centre, in 1/256 pixel.
const REACH: i64 = 96;

/// The nearest fragment found so far at one sample.
#[derive(Clone, Copy)]
pub(crate) struct Sample {
    depth: f32,
    triangle: u32,
}

impl Sample {
    /// No triangle holds the sample.
    pub(crate) const NONE: Sample = Sample {
        depth: 0.0,
        triangle: u32::MAX,
    };

    /// The depth of the fragment, when a triangle holds the sample.
    pub(crate) fn depth(self) -> Option<f32> {
        (self.triangle != u32::MAX).then_some(self.depth)
    }

    /// The triangle holding the sample, for tests.
    #[cfg(test)]
    pub(crate) fn triangle(self) -> Option<u32> {
        (self.triangle != u32::MAX).then_some(self.triangle)
    }

    /// A sample held by `triangle` at `depth`, for tests of the resolve.
    #[cfg(test)]
    pub(crate) fn of(triangle: u32, depth: f32) -> Sample {
        Sample { depth, triangle }
    }

    /// Whether it is [`Sample::NONE`] bit for bit, for the tests that a
    /// cleared strip keeps nothing.
    #[cfg(test)]
    pub(crate) fn is_none(self) -> bool {
        self.depth.to_bits() == 0 && self.triangle == u32::MAX
    }

    /// A sample that only records a depth (or none), for a pixel already
    /// resolved.
    pub(crate) fn holding(depth: Option<f32>) -> Sample {
        depth.map_or(Sample::NONE, |depth| Sample { depth, triangle: 0 })
    }
}

/// Pixels `x0..x1`, rows `y0..y1`, inside the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PixelBox {
    pub(crate) x0: usize,
    pub(crate) x1: usize,
    pub(crate) y0: usize,
    pub(crate) y1: usize,
}

impl PixelBox {
    pub(crate) fn width(self) -> usize {
        self.x1.saturating_sub(self.x0)
    }

    pub(crate) fn height(self) -> usize {
        self.y1.saturating_sub(self.y0)
    }

    /// The pixels in both; `None` when they do not meet.
    pub(crate) fn intersect(self, other: PixelBox) -> Option<PixelBox> {
        let meet = PixelBox {
            x0: self.x0.max(other.x0),
            x1: self.x1.min(other.x1),
            y0: self.y0.max(other.y0),
            y1: self.y1.min(other.y1),
        };
        (meet.width() > 0 && meet.height() > 0).then_some(meet)
    }

    /// The smallest box holding both.
    pub(crate) fn union(self, other: PixelBox) -> PixelBox {
        PixelBox {
            x0: self.x0.min(other.x0),
            x1: self.x1.max(other.x1),
            y0: self.y0.min(other.y0),
            y1: self.y1.max(other.y1),
        }
    }

    fn pixels(self) -> u64 {
        self.width() as u64 * self.height() as u64
    }
}

/// One triangle set up for a draw: `None` when it is degenerate or its
/// samples cannot reach the frame.
#[derive(Clone, Copy, Default)]
pub(crate) struct SetUp {
    triangle: Option<(Triangle, PixelBox)>,
}

impl SetUp {
    /// Whether it holds `Default`'s value (no triangle), for the tests that
    /// a cleared mask slot keeps nothing.
    #[cfg(test)]
    pub(crate) fn is_default(&self) -> bool {
        self.triangle.is_none()
    }
}

/// What the raster found at one pixel with coverage: how many sub-samples
/// are drawn, and the fragment it is shaded from.
pub(crate) struct Hit {
    /// Drawn sub-samples, 0..=4.
    pub(crate) coverage: u8,
    /// The shading fragment's triangle.
    pub(crate) triangle: u32,
    /// The shading fragment's vertices, as indices into the mesh.
    pub(crate) vertices: [usize; 3],
    /// Their affine weights at the shading sample (sum 1).
    pub(crate) weights: [f32; 3],
    /// Whether the fragment is a back face.
    pub(crate) back: bool,
    /// The fragment's depth (cm along -z).
    pub(crate) depth: f32,
}

/// `scale * R * p + t`: where the pose places a point of the canonical
/// frame, as the geometry places the mesh.
pub(crate) fn placed(pose: &FacePose, p: [f32; 3]) -> [f32; 3] {
    place(pose, p)
}

/// Whether a projected coordinate lies where the geometry would snap it
/// (finite and within 2^22 pixels).
pub(crate) fn on_the_grid(v: f32) -> bool {
    (v * 256.0).abs() < GRID_LIMIT
}

/// The samples of `area`, reset; `None` when `samples` is too short.
fn reset(area: PixelBox, samples: &mut [Sample]) -> Option<&mut [Sample]> {
    let used = area.pixels() as usize * SAMPLES_PER_PIXEL;
    let samples = samples.get_mut(..used)?;
    samples.fill(Sample::NONE);
    Some(samples)
}

/// Visits `span` (inside `area`) for `triangle`: per pixel the centre's
/// edge values, stepped along the row; each sample's values are the
/// centre's plus its offset's (all exact), and a pixel whose samples all
/// lie outside one edge is skipped. Where every sample is strictly inside
/// all three edges the top-left comparison is not needed (its answer is
/// true).
fn rasterise_triangle(
    triangle: &Triangle,
    index: u32,
    span: PixelBox,
    area: PixelBox,
    samples: &mut [Sample],
) {
    let offsets = OFFSETS.map(|[dx, dy]| {
        [0, 1, 2].map(|i| triangle.step_x[i] * i64::from(dx) + triangle.step_y[i] * i64::from(dy))
    });
    let highest = [0, 1, 2].map(|i| offsets.iter().fold(i64::MIN, |m, o| m.max(o[i])));
    let lowest = [0, 1, 2].map(|i| offsets.iter().fold(i64::MAX, |m, o| m.min(o[i])));
    let step = triangle.step_x.map(|v| v * 256);
    for y in span.y0..span.y1 {
        let row = (y - area.y0) * area.width();
        let mut centre = triangle.edges([span.x0 as i64 * 256, y as i64 * 256]);
        for x in span.x0..span.x1 {
            let e = centre;
            centre = [e[0] + step[0], e[1] + step[1], e[2] + step[2]];
            if (0..3).any(|i| e[i] + highest[i] < 0) {
                continue;
            }
            let all_inside = (0..3).all(|i| e[i] + lowest[i] > 0);
            let first = (row + x - area.x0) * SAMPLES_PER_PIXEL;
            let Some(pixel) = samples.get_mut(first..first + SAMPLES_PER_PIXEL) else {
                continue;
            };
            for (sample, offset) in pixel.iter_mut().zip(&offsets) {
                let values = [e[0] + offset[0], e[1] + offset[1], e[2] + offset[2]];
                if !(all_inside || triangle.inside(values)) {
                    continue;
                }
                let depth = triangle.depth_from(values);
                if sample.triangle == u32::MAX || depth < sample.depth {
                    *sample = Sample {
                        depth,
                        triangle: index,
                    };
                }
            }
        }
    }
}

impl<'m, 'b> PosedMask<'m, 'b> {
    /// The frame's pixels that `triangle`'s samples can fall in: its box on
    /// the grid widened by the samples' reach, clamped to the frame.
    fn reach_of(&self, triangle: &Triangle) -> Option<PixelBox> {
        let xs = triangle.v.map(|v| i64::from(v.x));
        let ys = triangle.v.map(|v| i64::from(v.y));
        let low = |v: [i64; 3]| v[0].min(v[1]).min(v[2]);
        let high = |v: [i64; 3]| v[0].max(v[1]).max(v[2]);
        // ceil((min - reach) / 256) and floor((max + reach) / 256).
        let first = |min: i64| -((REACH - min).div_euclid(256));
        let last = |max: i64| (max + REACH).div_euclid(256);
        let clamp = |v: i64, side: u32| v.clamp(0, i64::from(side)) as usize;
        let (width, height) = (self.size.width(), self.size.height());
        let reach = PixelBox {
            x0: clamp(first(low(xs)), width),
            x1: clamp(last(high(xs)) + 1, width),
            y0: clamp(first(low(ys)), height),
            y1: clamp(last(high(ys)) + 1, height),
        };
        (reach.width() > 0 && reach.height() > 0).then_some(reach)
    }

    /// Sets every triangle up for this draw into `set_up` (one entry per
    /// triangle; extra entries are cleared, missing ones not set up) and
    /// returns the work figure (the sum over drawable triangles of their
    /// pixel boxes, sub-samples' reach included, clamped to the frame) and
    /// the box around them all; the box is `None` when no triangle's box
    /// meets the frame.
    pub(crate) fn set_up(&self, set_up: &mut [SetUp]) -> (u64, Option<PixelBox>) {
        let mut work = 0_u64;
        let mut all: Option<PixelBox> = None;
        for (t, out) in set_up.iter_mut().enumerate() {
            let triangle = self.triangle(t);
            let reach = triangle.as_ref().and_then(|tri| self.reach_of(tri));
            *out = SetUp {
                triangle: triangle.zip(reach),
            };
            if let Some(reach) = reach {
                work = work.saturating_add(reach.pixels());
                all = Some(all.map_or(reach, |all| all.union(reach)));
            }
        }
        (work, all)
    }

    /// Finds, for every pixel of `area` and each of its samples, the
    /// nearest triangle of `set_up` (this mask's, from
    /// [`PosedMask::set_up`]); `samples` is laid out row by row,
    /// `area.width()` pixels a row, [`SAMPLES_PER_PIXEL`] samples a pixel,
    /// and is reset first. Samples beyond its length are not visited.
    pub(crate) fn rasterise_set_up(
        &self,
        area: PixelBox,
        samples: &mut [Sample],
        set_up: &[SetUp],
    ) {
        let Some(samples) = reset(area, samples) else {
            return;
        };
        for (t, entry) in set_up.iter().enumerate() {
            let Some((triangle, reach)) = &entry.triangle else {
                continue;
            };
            let Some(span) = reach.intersect(area) else {
                continue;
            };
            rasterise_triangle(triangle, t as u32, span, area, samples);
        }
    }

    /// Resolves pixel (`x`, `y`) from its [`SAMPLES_PER_PIXEL`] samples,
    /// with the triangles of this draw's `set_up`: coverage is the count
    /// of drawn sub-samples; the shading sample is the centre when drawn,
    /// else the lowest-index drawn sub-sample (all four are equally far
    /// from the centre). `None` when no sample is drawn; a hit drawn only
    /// at the centre has coverage 0 (its depth still hides a cord behind
    /// it, as in the prototype renderer).
    pub(crate) fn resolve_set_up(
        &self,
        x: usize,
        y: usize,
        samples: &[Sample],
        set_up: &[SetUp],
    ) -> Option<Hit> {
        let centre = [x as i64 * 256, y as i64 * 256];
        let mut coverage = 0_u8;
        let mut shading: Option<([i64; 2], Sample)> = None;
        for (k, (&sample, [dx, dy])) in samples.iter().zip(OFFSETS).enumerate() {
            let s = [centre[0] + i64::from(dx), centre[1] + i64::from(dy)];
            if !self.drawn(s, self.fragment(sample)) {
                continue;
            }
            if k > 0 {
                coverage += 1;
            }
            if shading.is_none() {
                shading = Some((s, sample));
            }
        }
        let (s, sample) = shading?;
        let t = usize::try_from(sample.triangle).ok()?;
        let (triangle, _) = set_up.get(t)?.triangle?;
        self.hit(coverage, s, sample, &triangle)
    }

    fn fragment(&self, sample: Sample) -> Option<Fragment> {
        let facing = *self.facing.get(usize::try_from(sample.triangle).ok()?)?;
        Some(Fragment {
            depth: sample.depth,
            facing,
        })
    }

    /// The shading fragment of `sample` at grid point `s`: its vertices in
    /// the oriented order and their weights from the exact edge values.
    fn hit(&self, coverage: u8, s: [i64; 2], sample: Sample, triangle: &Triangle) -> Option<Hit> {
        let t = usize::try_from(sample.triangle).ok()?;
        let [i0, i1, i2] = self.triangles.get(t)?.map(usize::from);
        let back = *self.facing.get(t)? == Facing::Back;
        // `triangle` swaps b and c of a front face (`PosedMask::triangle`).
        let vertices = if back { [i0, i1, i2] } else { [i0, i2, i1] };
        let area = triangle.area as f32;
        let weights = triangle.edges(s).map(|e| e as f32 / area);
        Some(Hit {
            coverage,
            triangle: sample.triangle,
            vertices,
            weights,
            back,
            depth: sample.depth,
        })
    }

    /// Triangle `t`'s facing, for tests.
    #[cfg(test)]
    pub(crate) fn facing_at(&self, t: usize) -> Option<Facing> {
        self.facing.get(t).copied()
    }

    /// The depth at which the ray through pixel (`x`, `y`)'s centre enters
    /// the head proxy, if it does in front of the camera.
    pub(crate) fn proxy_depth_at(&self, x: usize, y: usize) -> Option<f32> {
        self.proxy.depth([x as i64 * 256, y as i64 * 256])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask_geometry::Snapped;

    /// The inside test and depth as `mask_geometry` evaluated them before
    /// the triangle set-up existed, kept as the reference the set-up must
    /// equal bit for bit.
    mod reference {
        use crate::mask_geometry::Snapped;

        pub(super) fn edge(a: Snapped, b: Snapped, s: [i64; 2]) -> i64 {
            let (ax, ay) = (i64::from(a.x), i64::from(a.y));
            (i64::from(b.x) - ax) * (s[1] - ay) - (i64::from(b.y) - ay) * (s[0] - ax)
        }

        fn holds(e: i64, from: Snapped, to: Snapped) -> bool {
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            e > 0 || (e == 0 && ((dy == 0 && dx > 0) || dy < 0))
        }

        fn edges(v: [Snapped; 3], s: [i64; 2]) -> [i64; 3] {
            let [a, b, c] = v;
            [edge(b, c, s), edge(c, a, s), edge(a, b, s)]
        }

        pub(super) fn contains(v: [Snapped; 3], s: [i64; 2]) -> bool {
            let [a, b, c] = v;
            let [wa, wb, wc] = edges(v, s);
            holds(wa, b, c) && holds(wb, c, a) && holds(wc, a, b)
        }

        pub(super) fn depth(v: [Snapped; 3], area: i64, s: [i64; 2]) -> f32 {
            let [a, b, c] = v;
            let [wa, wb, wc] = edges(v, s);
            let depth =
                (wa as f32 * a.depth + wb as f32 * b.depth + wc as f32 * c.depth) / area as f32;
            let low = a.depth.min(b.depth).min(c.depth);
            let high = a.depth.max(b.depth).max(c.depth);
            depth.max(low).min(high)
        }
    }

    /// `v` turned to positive doubled area, as `PosedMask::triangle` does;
    /// `None` when degenerate.
    fn oriented(v: [Snapped; 3]) -> Option<([Snapped; 3], i64)> {
        let [a, b, c] = v;
        match reference::edge(a, b, [i64::from(c.x), i64::from(c.y)]).signum() {
            1 => Some((v, reference::edge(a, b, [i64::from(c.x), i64::from(c.y)]))),
            -1 => Some((
                [a, c, b],
                -reference::edge(a, b, [i64::from(c.x), i64::from(c.y)]),
            )),
            _ => None,
        }
    }

    /// The code under test: the inside answer and depth at `s`, reached
    /// the way the raster reaches it (the edge values stepped from three
    /// pixels to the left), and checked against the point query's way.
    fn evaluated(v: [Snapped; 3], area: i64, s: [i64; 2]) -> (bool, f32) {
        let triangle = Triangle::new(v);
        assert_eq!(triangle.area, area);
        let mut e = triangle.edges([s[0] - 3 * 256, s[1]]);
        for _ in 0..3 {
            e = [0, 1, 2].map(|i| e[i] + 256 * triangle.step_x[i]);
        }
        assert_eq!(e, triangle.edges(s));
        let (inside, depth) = (triangle.inside(e), triangle.depth_from(e));
        assert_eq!(inside, triangle.contains(s));
        assert_eq!(depth.to_bits(), triangle.depth(s).to_bits());
        (inside, depth)
    }

    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self, range: i64) -> i64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) as i64).rem_euclid(2 * range + 1) - range
        }
    }

    fn vertex(x: i64, y: i64, depth: f32) -> Snapped {
        Snapped {
            x: x as i32,
            y: y as i32,
            depth,
        }
    }

    #[test]
    fn the_triangle_set_up_returns_the_bits_of_the_reference() {
        let mut random = Lcg(11);
        let mut checked = 0;
        let mut on_edges = 0;
        for round in 0..4000 {
            // Small triangles near the origin, and large ones whose
            // vertices and samples reach 1.5 x 715,827,882 = 2^30 - 1 on
            // the grid, the snapped coordinates' limit.
            let reach = if round % 2 == 0 { 2_000 } else { 715_827_882 };
            let (ax, ay) = (random.next(reach), random.next(reach));
            let (d1, d2) = (
                [random.next(reach / 8), random.next(reach / 8)],
                [random.next(reach / 8), random.next(reach / 8)],
            );
            let depths = [0; 3].map(|_| 10.0 + random.next(1_000) as f32 / 37.0);
            let raw = [
                vertex(ax, ay, depths[0]),
                vertex(ax + 4 * d1[0], ay + 4 * d1[1], depths[1]),
                vertex(ax + 4 * d2[0], ay + 4 * d2[1], depths[2]),
            ];
            let Some((v, area)) = oriented(raw) else {
                continue;
            };
            // Samples on the edges and at the vertices, and around.
            let mut samples = Vec::new();
            for j in 0..=4 {
                samples.push([ax + j * d1[0], ay + j * d1[1]]);
                samples.push([ax + j * d2[0], ay + j * d2[1]]);
                samples.push([
                    ax + 4 * d1[0] + j * (d2[0] - d1[0]),
                    ay + 4 * d1[1] + j * (d2[1] - d1[1]),
                ]);
            }
            for _ in 0..8 {
                samples.push([
                    ax + random.next(reach / 2).abs() % (reach / 2 + 1),
                    ay + random.next(reach / 2),
                ]);
            }
            for s in samples {
                let (inside, depth) = evaluated(v, area, s);
                assert_eq!(inside, reference::contains(v, s), "{round} {s:?}");
                let expected = reference::depth(v, area, s);
                assert_eq!(depth.to_bits(), expected.to_bits(), "{round} {s:?}");
                if inside {
                    on_edges += usize::from(
                        reference::edge(v[0], v[1], s) == 0
                            || reference::edge(v[1], v[2], s) == 0
                            || reference::edge(v[2], v[0], s) == 0,
                    );
                }
                checked += 1;
            }
        }
        assert!(checked > 50_000, "{checked}");
        assert!(on_edges > 1_000, "{on_edges}");
    }
}
