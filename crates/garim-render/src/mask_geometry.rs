// SPDX-License-Identifier: GPL-3.0-or-later
//! The mask's geometry: a rigid triangle mesh placed by a [`FacePose`],
//! projected through `garim-core`'s camera into caller-owned buffers, and
//! asked, per pixel, at how many of its sub-samples the mask is drawn
//! ([`PosedMask::coverage`]) and, per point, whether the pixel holding it
//! is drawn at all of them ([`PosedMask::opaque_at`]). The rasteriser's
//! alpha and the mask-ready gate's inside test read these same functions,
//! so the two cannot disagree about where the mask is opaque.
//!
//! Invariants:
//! - The inside test is integer: every projected vertex is snapped once to
//!   a grid of 1/256 pixel ([`snap`]) and shared by all its triangles, edge
//!   functions are exact in `i64`, and ties follow the top-left rule, so a
//!   sample on a shared edge or vertex belongs to exactly one triangle.
//! - `f32` with basic operations and one square root only in the
//!   projection, the depth and the head proxy, so results are the same on
//!   every platform.
//! - No allocation, no state across calls, nothing logged: the mesh comes
//!   in as slices, the posed vertices go into the caller's buffers, and a
//!   query's per-sample state lives on the stack.
//! - Pixels follow the landmarks' convention: pixel k's centre is at k, so
//!   a rasteriser samples at k (plus [`SUBSAMPLES`]), not at k + 0.5.

use garim_core::{CAMERA_TAN_HALF_FOV, FacePose, FrameSize, PixelPoint, project};

pub(crate) mod raster;
mod shape;
#[cfg(test)]
mod tests;

pub use shape::{MaskShape, MaskTestPoints};

/// The sub-samples of a pixel, in 1/256 pixel from the pixel's CENTRE: the
/// 4x rotated grid (Vulkan's standard locations (6,2), (14,6), (2,10),
/// (10,14) in sixteenths from the corner).
pub(crate) const SUBSAMPLES: [[i32; 2]; 4] = [[-32, -96], [96, -32], [-96, 32], [32, 96]];
/// How many points one pass answers; longer slices are answered in chunks
/// of this many.
const CHUNK: usize = 8;
const SAMPLES_PER_CHUNK: usize = CHUNK * SUBSAMPLES.len();
/// The largest frame side posed: every sample of a pixel in the frame then
/// lies below 2^30 on the grid.
const MAX_SIDE: u32 = 1 << 22;
/// A snapped coordinate's magnitude stays below this (2^22 pixels), so
/// every difference fits 31 bits and every edge-function product 62.
const GRID_LIMIT: f32 = (1u32 << 30) as f32;

// Every edge value fits `i64`, the raster's stepped ones too: an edge value
// is the cross product (b - a) x (s - a), twice the area of the triangle
// (a, b, s). The vertices lie below GRID_LIMIT (2^30) in magnitude on the
// grid; every sample the raster or the query evaluates, centres stepped to
// a row's end included, lies from -96 (a sub-sample's reach) to
// MAX_SIDE x 256 + 96. All three corners then lie in a square of side
// 2^30 + MAX_SIDE x 256 + 96 = 2^31 + 96, and a triangle in a square of
// side L has at most L^2 / 2 of area: |edge| <= L^2 < 2^63.
const _: () = {
    let side = (1_i64 << 30) + MAX_SIDE as i64 * 256 + 96;
    assert!(GRID_LIMIT == (1_u64 << 30) as f32);
    assert!(side.checked_mul(side).is_some());
};

/// A rigid triangle mesh in the canonical face frame, in centimetres;
/// triangles counter-clockwise seen from the front.
#[derive(Clone, Copy)]
pub(crate) struct MaskMesh<'a> {
    positions: &'a [[f32; 3]],
    triangles: &'a [[u16; 3]],
}

impl<'a> MaskMesh<'a> {
    /// `None` when a triangle names a vertex that `positions` lacks.
    pub(crate) fn new(positions: &'a [[f32; 3]], triangles: &'a [[u16; 3]]) -> Option<Self> {
        let in_range = triangles
            .iter()
            .flatten()
            .all(|&i| usize::from(i) < positions.len());
        in_range.then_some(MaskMesh {
            positions,
            triangles,
        })
    }
}

/// The head behind the mask, as an ellipsoid in the canonical face frame
/// (centimetres): where it is in front of a back face, the back face is
/// hidden.
pub(crate) struct HeadProxy {
    centre: [f32; 3],
    radii: [f32; 3],
}

impl HeadProxy {
    /// `None` unless every number is finite and every radius is positive:
    /// a zero or non-finite radius would turn the hiding of back faces off
    /// without a sign.
    pub(crate) fn new(centre: [f32; 3], radii: [f32; 3]) -> Option<Self> {
        let valid =
            centre.iter().all(|v| v.is_finite()) && radii.iter().all(|&r| r.is_finite() && r > 0.0);
        valid.then_some(HeadProxy { centre, radii })
    }
}

/// A projected vertex snapped to the sub-pixel grid: x and y in 1/256
/// pixel, depth in cm.
#[derive(Clone, Copy, Default)]
pub(crate) struct Snapped {
    x: i32,
    y: i32,
    depth: f32,
}

impl Snapped {
    /// Whether every field holds `Default`'s value (bit for bit), for the
    /// tests that a cleared mask slot keeps nothing.
    #[cfg(test)]
    pub(crate) fn is_default(&self) -> bool {
        self.x == 0 && self.y == 0 && self.depth.to_bits() == 0
    }
}

/// Which side of a posed triangle faces the camera; `Degenerate` when its
/// area on the grid is exactly zero (never drawn).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Facing {
    Front,
    Back,
    #[default]
    Degenerate,
}

/// The caller's buffers for one posed mask: one entry per vertex and one
/// per triangle of the mesh.
pub(crate) struct PosedBuffers<'b> {
    vertices: &'b mut [Snapped],
    facing: &'b mut [Facing],
}

impl<'b> PosedBuffers<'b> {
    pub(crate) fn new(vertices: &'b mut [Snapped], facing: &'b mut [Facing]) -> Self {
        PosedBuffers { vertices, facing }
    }
}

/// The head proxy placed by the pose, held in the ellipsoid's unit space
/// (`x -> R^T x` divided per axis by `scale * radius`).
struct PosedProxy {
    /// Camera space to unit space, rows.
    to_unit: [[f32; 3]; 3],
    /// The camera's origin in unit space.
    origin: [f32; 3],
    /// `origin . origin - 1`: negative when the camera is inside.
    c: f32,
    centre_px: [f32; 2],
    focal: f32,
}

impl PosedProxy {
    /// `None` when a placed number is not finite (a radius so small at
    /// this scale that its inverse overflows, a centre so far that its
    /// square does): the caller then draws no mask, rather than a mask
    /// whose back faces are never hidden.
    fn new(proxy: &HeadProxy, pose: &FacePose, size: FrameSize) -> Option<Self> {
        let (r, scale) = (pose.rotation(), pose.scale());
        let to_unit: [[f32; 3]; 3] =
            std::array::from_fn(|i| [0, 1, 2].map(|j| r[j][i] / (scale * proxy.radii[i])));
        let centre = place(pose, proxy.centre);
        let origin = to_unit.map(|row| -dot(row, centre));
        let c = dot(origin, origin) - 1.0;
        let finite = to_unit
            .iter()
            .flatten()
            .chain(&origin)
            .all(|v| v.is_finite())
            && c.is_finite();
        let height = size.height() as f32;
        finite.then_some(PosedProxy {
            to_unit,
            origin,
            c,
            centre_px: [size.width() as f32 / 2.0, height / 2.0],
            focal: height / (2.0 * CAMERA_TAN_HALF_FOV),
        })
    }

    /// The depth (cm along -z) at which the ray through grid sample `s`
    /// enters the proxy; `None` on a miss or when the entry is not in
    /// front of the camera (the camera inside), which errs towards drawn.
    fn depth(&self, s: [i64; 2]) -> Option<f32> {
        let d = [
            (s[0] as f32 / 256.0 - self.centre_px[0]) / self.focal,
            -(s[1] as f32 / 256.0 - self.centre_px[1]) / self.focal,
            -1.0,
        ];
        let du = self.to_unit.map(|row| dot(row, d));
        let a = dot(du, du);
        let b = dot(du, self.origin);
        let disc = b * b - a * self.c;
        // A NaN here gives a NaN t, which fails `t > 0`: no proxy.
        if disc < 0.0 {
            return None;
        }
        let t = (-b - disc.sqrt()) / a;
        (t > 0.0).then_some(t)
    }
}

/// A mask placed by one pose in one frame. Not `Debug`: it holds the posed
/// vertices.
pub(crate) struct PosedMask<'m, 'b> {
    triangles: &'m [[u16; 3]],
    vertices: &'b [Snapped],
    facing: &'b [Facing],
    proxy: PosedProxy,
    size: FrameSize,
}

/// The nearest triangle at a sample.
#[derive(Clone, Copy)]
struct Fragment {
    depth: f32,
    facing: Facing,
}

/// A non-degenerate triangle ordered so that its doubled area on the grid
/// is positive (b and c swapped, with their depths, when it was negative),
/// set up once for evaluation at many samples: the inside test and the
/// depth take the three edge values, which the point query computes per
/// sample ([`Triangle::edges`]) and the rasteriser steps along a row; both
/// are the same exact integers, so both paths give the same bits.
#[derive(Clone, Copy)]
struct Triangle {
    v: [Snapped; 3],
    area: i64,
    /// Per edge (b -> c, c -> a, a -> b), the change of its value per grid
    /// unit in x and in y.
    step_x: [i64; 3],
    step_y: [i64; 3],
    /// Per edge, whether a zero value admits the sample (a top or left
    /// edge).
    zero_admits: [bool; 3],
}

impl Triangle {
    /// The set-up of `v`, already oriented to positive area.
    fn new(v: [Snapped; 3]) -> Triangle {
        let [a, b, c] = v;
        let edges = [(b, c), (c, a), (a, b)];
        Triangle {
            v,
            area: edge(a, b, grid(c)),
            step_x: edges.map(|(from, to)| -(i64::from(to.y) - i64::from(from.y))),
            step_y: edges.map(|(from, to)| i64::from(to.x) - i64::from(from.x)),
            zero_admits: edges.map(|(from, to)| admits_zero(from, to)),
        }
    }

    /// The edge values of `s` against b -> c, c -> a and a -> b: the
    /// weights of a, b and c.
    fn edges(&self, s: [i64; 2]) -> [i64; 3] {
        let [a, b, c] = self.v;
        [edge(b, c, s), edge(c, a, s), edge(a, b, s)]
    }

    /// The top-left rule as a comparison on the edge values `e` of a
    /// sample: inside when every edge value is positive, or zero on a top
    /// or left edge.
    fn inside(&self, e: [i64; 3]) -> bool {
        e.iter()
            .zip(self.zero_admits)
            .all(|(&e, zero)| e > 0 || (e == 0 && zero))
    }

    /// [`Triangle::inside`] at grid point `s`.
    fn contains(&self, s: [i64; 2]) -> bool {
        self.inside(self.edges(s))
    }

    /// The screen-space affine depth at grid point `s`, clamped to the
    /// vertices' depths.
    fn depth(&self, s: [i64; 2]) -> f32 {
        self.depth_from(self.edges(s))
    }

    /// The depth from the edge values `e` of a sample.
    fn depth_from(&self, e: [i64; 3]) -> f32 {
        let [a, b, c] = self.v;
        let [wa, wb, wc] = e;
        let depth =
            (wa as f32 * a.depth + wb as f32 * b.depth + wc as f32 * c.depth) / self.area as f32;
        let low = a.depth.min(b.depth).min(c.depth);
        let high = a.depth.max(b.depth).max(c.depth);
        depth.max(low).min(high)
    }

    fn meets(&self, low: [i64; 2], high: [i64; 2]) -> bool {
        let xs = self.v.map(|v| i64::from(v.x));
        let ys = self.v.map(|v| i64::from(v.y));
        let (min_x, max_x) = (xs[0].min(xs[1]).min(xs[2]), xs[0].max(xs[1]).max(xs[2]));
        let (min_y, max_y) = (ys[0].min(ys[1]).min(ys[2]), ys[0].max(ys[1]).max(ys[2]));
        min_x <= high[0] && max_x >= low[0] && min_y <= high[1] && max_y >= low[1]
    }
}

/// A vertex as a grid point.
fn grid(v: Snapped) -> [i64; 2] {
    [i64::from(v.x), i64::from(v.y)]
}

/// e(a, b, s) on the grid: exact, since every coordinate is below 2^30.
fn edge(a: Snapped, b: Snapped, s: [i64; 2]) -> i64 {
    let (ax, ay) = (i64::from(a.x), i64::from(a.y));
    (i64::from(b.x) - ax) * (s[1] - ay) - (i64::from(b.y) - ay) * (s[0] - ax)
}

/// Whether a zero edge value of the oriented edge `from -> to` admits the
/// sample. With y down and positive area: a top edge is horizontal going
/// right, a left edge goes up.
fn admits_zero(from: Snapped, to: Snapped) -> bool {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    (dy == 0 && dx > 0) || dy < 0
}

/// `v` on the 1/256 grid, ties away from zero (`f32::round`; the
/// multiplication by a power of two is exact, so this is the one rounding).
/// `None` when not finite or not below 2^30 in magnitude.
fn snap(v: f32) -> Option<i32> {
    let grid = (v * 256.0).round();
    // A NaN fails the comparison.
    (grid.abs() < GRID_LIMIT).then_some(grid as i32)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `scale * R * p + t`.
fn place(pose: &FacePose, p: [f32; 3]) -> [f32; 3] {
    let (r, t, scale) = (pose.rotation(), pose.translation_cm(), pose.scale());
    [0, 1, 2].map(|i| scale * dot(r[i], p) + t[i])
}

fn facing_of(v: [Snapped; 3]) -> Facing {
    let [a, b, c] = v;
    match edge(a, b, grid(c)).signum() {
        -1 => Facing::Front,
        1 => Facing::Back,
        _ => Facing::Degenerate,
    }
}

/// Places `mesh` by `pose` in a frame of `size`, writing the snapped
/// vertices and each triangle's facing into `buffers`.
///
/// `None` (the caller draws the region's blur instead) when a side of the
/// frame exceeds 2^22 pixels, the buffers' lengths do not match the mesh, a
/// posed vertex is not finite or at or behind the near plane, a snapped
/// coordinate would leave +-2^22 pixels, the placed proxy's numbers are not
/// finite, or no triangle is `Front` or `Back`. Never panics.
pub(crate) fn pose_mask<'m, 'b>(
    mesh: MaskMesh<'m>,
    proxy: &HeadProxy,
    pose: &FacePose,
    size: FrameSize,
    buffers: PosedBuffers<'b>,
) -> Option<PosedMask<'m, 'b>> {
    if size.width() > MAX_SIDE || size.height() > MAX_SIDE {
        return None;
    }
    if buffers.vertices.len() != mesh.positions.len() {
        return None;
    }
    for (out, &p) in buffers.vertices.iter_mut().zip(mesh.positions) {
        let projected = project(place(pose, p), size)?;
        *out = Snapped {
            x: snap(projected.x())?,
            y: snap(projected.y())?,
            depth: projected.depth(),
        };
    }
    let proxy = PosedProxy::new(proxy, pose, size)?;
    PosedMask::finish(mesh.triangles, buffers, proxy, size)
}

impl<'m, 'b> PosedMask<'m, 'b> {
    /// Fills the facings from the snapped vertices already in `buffers`.
    fn finish(
        triangles: &'m [[u16; 3]],
        buffers: PosedBuffers<'b>,
        proxy: PosedProxy,
        size: FrameSize,
    ) -> Option<Self> {
        let PosedBuffers { vertices, facing } = buffers;
        if facing.len() != triangles.len() {
            return None;
        }
        let vertices: &'b [Snapped] = vertices;
        for (out, t) in facing.iter_mut().zip(triangles) {
            *out = vertices_of(vertices, t).map_or(Facing::Degenerate, facing_of);
        }
        let facing: &'b [Facing] = facing;
        let drawable = facing.iter().any(|&f| f != Facing::Degenerate);
        drawable.then_some(PosedMask {
            triangles,
            vertices,
            facing,
            proxy,
            size,
        })
    }

    /// How many of `pixel`'s sub-samples the mask is drawn at
    /// (0..=SUBSAMPLES.len()); 0 for a pixel outside the frame. The
    /// rasteriser's alpha is this over SUBSAMPLES.len().
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "first caller: the mask's rasteriser (D5)")
    )]
    pub(crate) fn coverage(&self, pixel: PixelPoint) -> u8 {
        if !self.in_frame(pixel) {
            return 0;
        }
        let samples = samples_of(pixel);
        let mut nearest = [None; SUBSAMPLES.len()];
        self.nearest_fragments(&samples, &mut nearest);
        let drawn = samples
            .iter()
            .zip(&nearest)
            .filter(|&(&s, &f)| self.drawn(s, f))
            .count();
        drawn as u8
    }

    /// For each of `points` (frame pixels, the landmarks' convention):
    /// whether the pixel that holds it is drawn at ALL sub-samples. First
    /// every entry of `opaque` is set false; then the first min(len) points
    /// are answered, in chunks of `CHUNK` (one pass over the triangles per
    /// chunk; per-sample state for a chunk lives on the stack). A stale
    /// `true` can therefore never survive a length mismatch. A point that
    /// is not finite, or whose pixel lies outside the frame, is not opaque.
    pub(crate) fn opaque_at(&self, points: &[[f32; 2]], opaque: &mut [bool]) {
        opaque.fill(false);
        for (points, opaque) in points.chunks(CHUNK).zip(opaque.chunks_mut(CHUNK)) {
            self.opaque_chunk(points, opaque);
        }
    }

    fn opaque_chunk(&self, points: &[[f32; 2]], opaque: &mut [bool]) {
        let mut samples = [[0_i64; 2]; SAMPLES_PER_CHUNK];
        let mut owners = [0_usize; CHUNK];
        let mut held = 0;
        for (k, point) in points.iter().take(opaque.len()).enumerate() {
            let (Some(pixel), Some(owner)) = (self.pixel_holding(*point), owners.get_mut(held))
            else {
                continue;
            };
            *owner = k;
            for (slot, s) in samples
                .iter_mut()
                .skip(held * SUBSAMPLES.len())
                .zip(samples_of(pixel))
            {
                *slot = s;
            }
            held += 1;
        }
        let used = held * SUBSAMPLES.len();
        let mut nearest = [None; SAMPLES_PER_CHUNK];
        self.nearest_fragments(&samples[..used], &mut nearest[..used]);
        for (k, (pixel_samples, pixel_nearest)) in samples[..used]
            .chunks(SUBSAMPLES.len())
            .zip(nearest.chunks(SUBSAMPLES.len()))
            .enumerate()
        {
            let all = pixel_samples
                .iter()
                .zip(pixel_nearest)
                .all(|(&s, &f)| self.drawn(s, f));
            if let Some(out) = owners.get(k).and_then(|&owner| opaque.get_mut(owner)) {
                *out = all;
            }
        }
    }

    /// The pixel that holds `point` (`f32::round`: ties away from zero),
    /// when the point is finite and that pixel is in the frame.
    fn pixel_holding(&self, point: [f32; 2]) -> Option<PixelPoint> {
        let (x, y) = (point[0].round(), point[1].round());
        // A NaN fails every comparison.
        let inside =
            x >= 0.0 && y >= 0.0 && x < self.size.width() as f32 && y < self.size.height() as f32;
        inside.then_some(PixelPoint {
            x: x as i32,
            y: y as i32,
        })
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "first caller: the mask's rasteriser (D5)")
    )]
    fn in_frame(&self, pixel: PixelPoint) -> bool {
        let (x, y) = (i64::from(pixel.x), i64::from(pixel.y));
        (0..i64::from(self.size.width())).contains(&x)
            && (0..i64::from(self.size.height())).contains(&y)
    }

    /// The triangle `t` oriented to positive area; `None` when degenerate.
    fn triangle(&self, t: usize) -> Option<Triangle> {
        let facing = *self.facing.get(t)?;
        let [a, b, c] = vertices_of(self.vertices, self.triangles.get(t)?)?;
        let v = match facing {
            Facing::Front => [a, c, b],
            Facing::Back => [a, b, c],
            Facing::Degenerate => return None,
        };
        Some(Triangle::new(v))
    }

    /// For each sample, the nearest fragment over the triangles holding it,
    /// ties to the lower triangle index: one pass over the triangles, each
    /// first rejected against the box around all the samples.
    fn nearest_fragments(&self, samples: &[[i64; 2]], nearest: &mut [Option<Fragment>]) {
        let Some(&first) = samples.first() else {
            return;
        };
        let (low, high) = samples.iter().fold((first, first), |(low, high), s| {
            (
                [low[0].min(s[0]), low[1].min(s[1])],
                [high[0].max(s[0]), high[1].max(s[1])],
            )
        });
        for (t, &facing) in self.facing.iter().enumerate() {
            let Some(triangle) = self.triangle(t).filter(|tri| tri.meets(low, high)) else {
                continue;
            };
            for (&s, best) in samples.iter().zip(nearest.iter_mut()) {
                if !triangle.contains(s) {
                    continue;
                }
                let depth = triangle.depth(s);
                if best.is_none_or(|b| depth < b.depth) {
                    *best = Some(Fragment { depth, facing });
                }
            }
        }
    }

    /// For each grid sample, `nearest_fragments`' answer (triangle, depth,
    /// facing) and whether the back-face rule draws it, for tests that
    /// compare the raster with the point query sample by sample. The
    /// triangle's index, which `Fragment` does not carry, comes from the
    /// same walk (index order, strictly nearer replaces); its depth and
    /// facing are checked against `nearest_fragments`' own.
    #[cfg(test)]
    pub(crate) fn reference_at(
        &self,
        samples: &[[i64; 2]],
    ) -> Vec<Option<(usize, f32, Facing, bool)>> {
        let mut nearest = vec![None; samples.len()];
        self.nearest_fragments(samples, &mut nearest);
        let mut indexed: Vec<Option<(usize, f32)>> = vec![None; samples.len()];
        let low = [0, 1].map(|i| samples.iter().map(|s| s[i]).min().unwrap_or(0));
        let high = [0, 1].map(|i| samples.iter().map(|s| s[i]).max().unwrap_or(0));
        for t in 0..self.facing.len() {
            let Some(triangle) = self.triangle(t).filter(|tri| tri.meets(low, high)) else {
                continue;
            };
            for (&s, best) in samples.iter().zip(indexed.iter_mut()) {
                if triangle.contains(s) {
                    let depth = triangle.depth(s);
                    if best.is_none_or(|(_, b)| depth < b) {
                        *best = Some((t, depth));
                    }
                }
            }
        }
        samples
            .iter()
            .zip(nearest)
            .zip(indexed)
            .map(|((&s, f), i)| {
                assert_eq!(f.map(|f| f.depth.to_bits()), i.map(|i| i.1.to_bits()));
                let (f, (t, _)) = f.zip(i)?;
                Some((t, f.depth, f.facing, self.drawn(s, Some(f))))
            })
            .collect()
    }

    /// The back-face rule: a Front fragment is drawn; a Back one only when
    /// the proxy is not at or in front of it. No fall-through to the next
    /// fragment: a hidden back face in front of a front face is a hole.
    fn drawn(&self, s: [i64; 2], fragment: Option<Fragment>) -> bool {
        match fragment.map(|f| (f.facing, f.depth)) {
            Some((Facing::Front, _)) => true,
            Some((Facing::Back, depth)) => !self.proxy.depth(s).is_some_and(|p| p <= depth),
            _ => false,
        }
    }

    /// A mask whose snapped vertices are already in `buffers`, for tests
    /// that place vertices exactly on samples; the proxy is placed at the
    /// identity pose.
    #[cfg(test)]
    fn on_grid(
        triangles: &'m [[u16; 3]],
        buffers: PosedBuffers<'b>,
        size: FrameSize,
        proxy: &HeadProxy,
    ) -> Option<Self> {
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let pose = FacePose::new(identity, [0.0; 3], 1.0)?;
        PosedMask::finish(
            triangles,
            buffers,
            PosedProxy::new(proxy, &pose, size)?,
            size,
        )
    }
}

fn vertices_of(vertices: &[Snapped], t: &[u16; 3]) -> Option<[Snapped; 3]> {
    let [a, b, c] = t.map(|i| vertices.get(usize::from(i)).copied());
    Some([a?, b?, c?])
}

/// The grid positions of `pixel`'s sub-samples.
fn samples_of(pixel: PixelPoint) -> [[i64; 2]; SUBSAMPLES.len()] {
    SUBSAMPLES.map(|[dx, dy]| {
        [
            i64::from(pixel.x) * 256 + i64::from(dx),
            i64::from(pixel.y) * 256 + i64::from(dy),
        ]
    })
}
