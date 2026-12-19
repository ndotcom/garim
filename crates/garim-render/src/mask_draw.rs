// SPDX-License-Identifier: GPL-3.0-or-later
//! The 3D mask drawn into the output: the raster of `mask_geometry`'s
//! posed mesh, shaded at a constant level in the colour the user picked
//! ([`mask_colour`]) under a key light that follows the scene's light
//! ([`light_for`] of the plan's `CoverInput::mask_light`), with
//! the folds its maps carry, blended into BGRA8 by its sub-sample
//! coverage, and its ear cords.
//!
//! A draw has two steps. [`prepare_mask`] poses the mesh into a
//! [`MaskSlot`] and decides, writing nothing, whether the mask can be
//! drawn ([`MaskRefused`]: the caller draws the region's blur instead).
//! [`draw_prepared`] then draws it, in horizontal strips of
//! [`STRIP_ROWS`] rows that share one [`MaskStrip`]. Both slots of a frame
//! are prepared before either is drawn, so whether a face is blurred is
//! decided before any mask is drawn; the caller draws all region blurs
//! first (they read the camera frame), then the masks from far to near.
//! Nothing here orders masks: the caller does, from its plan, never from
//! the pose.
//!
//! The look is that of Garim's own prototype renderer, whose frames were
//! judged: the constants below are the project's own tuning, the colour a
//! chosen off-white, neither taken from any model. Two stated differences
//! from that renderer: the blend rounds where it truncated, and the
//! shading runs in `f32`. `tools/mask_emulation.py` is an independent
//! emulation of these formulas, against which a test compares the draw.
//!
//! Invariants:
//! - Allocation-free per frame: every buffer is made by [`MaskSlot::new`]
//!   and [`MaskStrip::new`].
//! - `f32` with basic operations and `sqrt` only: no `powf`, `exp`, `powi`
//!   or `mul_add` at run time (the tone curve is the table of
//!   `tone_table.rs`, the sRGB decode `garim_core::SRGB_TO_LINEAR`; x^8 is
//!   three squarings), so the output is the same
//!   on every platform.
//! - No panicking index and no `unwrap`; a frame that does not match is
//!   `Err(RETRY)` before any write, and nothing here passes the camera
//!   frame on: the caller's `out` already holds the cover's own output.
//! - Only pixels drawn with coverage 4 (all four sub-samples: the trust
//!   test's rule, `PosedMask::opaque_at`) cover what is beneath; edge
//!   pixels with 1 to 3 sub-samples and the cords mix with what `out`
//!   already holds, so the picture beneath shows through there.
//! - Nothing is logged. A call leaves its results in the caller's buffers,
//!   which every draw overwrites before reading: after a call, a refused
//!   one too, the [`MaskSlot`] holds the posed and snapped vertices, the
//!   camera-space positions (from which the pose could be recovered), the
//!   turned normals and tangents, the cords and the set-up triangles, and
//!   the [`MaskStrip`] holds each sub-sample's camera-space depth and
//!   triangle of the last band drawn, until they are next written or
//!   cleared ([`MaskSlot::clear`], [`MaskStrip::clear`], which the frame
//!   cover calls on a new capture generation and when it is told to forget
//!   poses; ADR-0025).

mod tone_table;

#[cfg(test)]
#[cfg(feature = "test-hooks")]
mod tests;

use garim_core::{
    CAMERA_TAN_HALF_FOV, FacePose, FrameMut, FrameSize, MASK_LIGHT_X_MAX, PixelFormat,
    SRGB_TO_LINEAR as LIN, StageError, project,
};

use crate::frame_cover::RETRY;
use crate::mask_geometry::raster::{
    Hit, PixelBox, SAMPLES_PER_PIXEL, Sample, SetUp, on_the_grid, placed,
};
use crate::mask_geometry::{
    Facing, HeadProxy, MaskMesh, MaskShape, PosedBuffers, PosedMask, Snapped, pose_mask,
};
use crate::settings::{Bgr, MASK_WHITE};
use tone_table::{TONE, X_MAX};

/// The dental mask's base colour for the picked colour `picked`: linear,
/// in B, G, R order, `COLOUR` scaled per channel by the ratio of the
/// picked value's sRGB decode to that of [`MASK_WHITE`]'s, so White draws
/// the judged off-white exactly (`x / x` is 1 and `c * 1` is `c` in IEEE
/// 754) and every other colour shifts by White's own tint. That is a
/// glTF-style base-colour factor whose identity is the palette's White,
/// applied as the RGB white-balance gains of darktable's `temperature`
/// module and LibRaw's `scale_colors` (ADR-0025's note of 2026-12-09).
/// Total over every `Bgr`: never NaN, each channel at most `COLOUR[c] *
/// LIN[255] / LIN[white_c]` (the test `the_mapping_is_monotone_and_bounded`).
/// Three table reads, three divisions, three multiplies; no allocation.
pub(crate) fn mask_colour(picked: Bgr) -> [f32; 3] {
    let ratio = |v: u8, white: u8| LIN[usize::from(v)] / LIN[usize::from(white)];
    [
        COLOUR[0] * ratio(picked.blue, MASK_WHITE.blue),
        COLOUR[1] * ratio(picked.green, MASK_WHITE.green),
        COLOUR[2] * ratio(picked.red, MASK_WHITE.red),
    ]
}

/// Rows drawn per strip: the strip's samples are bounded by the frame's
/// width; the value changes speed, not output.
pub(crate) const STRIP_ROWS: usize = 16;
/// A mask whose triangles' pixel boxes sum past this many frames is
/// refused: the largest figure measured on valid poses was 4.8 frames
/// (64x48), 3.6 at 1280x720 (design D4, R2).
const WORK_CAP_FRAMES: u64 = 8;
/// Points per ear cord.
pub(crate) const CORD_POINTS: usize = 48;
/// The cord's radius in canonical centimetres.
const CORD_RADIUS_CM: f32 = 0.10;
/// A cord whose projected radius exceeds this is not drawn: its boxes
/// would be unbounded near the camera.
const CORD_MAX_RADIUS_PX: f32 = 64.0;
/// A cord point is hidden where the head proxy is nearer than it by more
/// than this many centimetres times the pose's scale.
const CORD_EPS_HEAD: f32 = 0.25;
/// ... or the mask's shading fragment is nearer by more than this.
const CORD_EPS_MASK: f32 = 0.12;
/// The largest component a normal or tangent may have: far below the
/// square root of `f32::MAX`, so their sums and dot products stay finite.
const VECTOR_MAX: f32 = 1.0e6;
/// The largest albedo the maps may decode to: with it the shading stays
/// below `X_MAX` (the derivation is at `tone`).
const ALBEDO_MAX: f32 = 1.5;

// The look: the prototype renderer's tuning, at its constant level (gain 1).
const AMBIENT: f32 = 0.48;
const DIFFUSE: f32 = 0.66;
const WRAP: f32 = 0.3;
const HEMI: f32 = 0.35;
const SIGMA: f32 = 0.25;
const FOLD_AO: f32 = 1.0;
const BAKED_AO: f32 = 0.3;
const NORMAL_MAP: f32 = 1.0;
const ALBEDO_GAIN: f32 = 0.64;
const BACK_ALBEDO: f32 = 0.85;
/// The mask's colour at [`MASK_WHITE`], linear, in B, G, R order: the
/// judged off-white, which [`mask_colour`] scales for every other colour.
const COLOUR: [f32; 3] = [0.854_99, 0.863_16, 0.879_62];
/// Luma weights in B, G, R order.
const LUMA: [f32; 3] = [0.0722, 0.7152, 0.2126];
/// The least up part of the key light (camera space: x right, y up, z to
/// the viewer), [`light_for`]'s floor.
const KEY_UP: f32 = 0.35;
/// The mask's light, camera space, for the scene light's value `x` and a
/// head at `translation_cm` (ADR-0025's amendment). A value that is not
/// finite is taken as 0 and the rest clamped to ±`MASK_LIGHT_X_MAX`. The
/// base light `[x, y, y]`, `y = sqrt((1 - x²) / 2)`, is lit as for a head
/// on the camera's axis; it is turned by the shortest rotation that takes
/// the axis (0, 0, -1) onto the ray to the head, so that a head facing the
/// camera from anywhere in the frame is lit as one at the centre (no
/// rotation when the translation is not finite, zero, or not in front of
/// the camera). Then the floor: an up part under `KEY_UP` is raised to it
/// and the other two scaled to keep the unit length. Always of unit length
/// within rounding; basic operations and `sqrt` only.
pub(crate) fn light_for(x: f32, translation_cm: [f32; 3]) -> [f32; 3] {
    let x = if x.is_finite() { x } else { 0.0 };
    let x = x.clamp(-MASK_LIGHT_X_MAX, MASK_LIGHT_X_MAX);
    let y = ((1.0 - x * x) / 2.0).sqrt();
    let base = [x, y, y];
    let light = toward_the_ray(base, translation_cm).unwrap_or(base);
    above_the_floor(light)
}

/// `light` turned by the shortest rotation taking the axis (0, 0, -1) onto
/// the unit ray `b` to the head, in Rodrigues' form: with `v = axis × b`
/// and `c = axis · b`, `R l = c l + v × l + v (v · l) / (1 + c)`. `None`
/// when the translation is not finite, its length is zero or not finite,
/// or the head is not in front of the camera (`t_z >= 0`, where `c <= 0`).
fn toward_the_ray(light: [f32; 3], t: [f32; 3]) -> Option<[f32; 3]> {
    let length = dot(t, t).sqrt();
    let in_front = t[2] < 0.0;
    if !(in_front && length > 0.0 && length.is_finite()) {
        return None;
    }
    let b = t.map(|v| v / length);
    let v = [b[1], -b[0], 0.0];
    let c = -b[2];
    let along = dot(v, light) / (1.0 + c);
    Some(add(
        add(scaled(light, c), cross(v, light)),
        scaled(v, along),
    ))
}

/// `light` with its up part at least `KEY_UP`, of unit length.
fn above_the_floor(light: [f32; 3]) -> [f32; 3] {
    let [a, up, b] = light;
    if up >= KEY_UP {
        return light;
    }
    let side = a * a + b * b;
    let rest = 1.0 - KEY_UP * KEY_UP;
    if side == 0.0 {
        return [0.0, KEY_UP, rest.sqrt()];
    }
    let k = (rest / side).sqrt();
    [a * k, KEY_UP, b * k]
}
/// The cord's flat colour factor: 0.9 x (AMBIENT x 1.1 + DIFFUSE x 0.6).
const CORD_LEVEL: f32 = 0.9 * (AMBIENT * 1.1 + DIFFUSE * 0.6);

/// The mask's maps, row-major, `width` x `height` texels: detail (normal
/// x, normal y, fold occlusion, a fourth channel the draw does not read),
/// the self-shadow horizon in four directions (+x, -x, +y, -y of the
/// tangent frame) and the albedo, which decodes linearly into
/// `albedo_range`.
///
/// The normal map's x and y decode as `v / 255 * 2 - 1`, so the dental
/// asset's written zero, 128 (`dental_mask::maps`), reads as +0.0039, half
/// a step: the prototype renderer whose frames were judged decodes the
/// same way, so that half step is part of the judged look; decoding
/// `(v - 128) / 127` instead would be a change of look, measured first.
#[derive(Clone, Copy)]
pub(crate) struct MaskMaps<'a> {
    width: usize,
    height: usize,
    detail: &'a [[u8; 4]],
    horizon: &'a [[u8; 4]],
    albedo: &'a [u8],
    albedo_range: [f32; 2],
}

impl<'a> MaskMaps<'a> {
    /// `None` unless every map has `width` x `height` texels, both sides
    /// are at least 2 (the bilinear filter's footprint) and
    /// `0 <= low <= high <= ALBEDO_MAX`.
    pub(crate) fn new(
        (width, height): (usize, usize),
        detail: &'a [[u8; 4]],
        horizon: &'a [[u8; 4]],
        albedo: &'a [u8],
        albedo_range: [f32; 2],
    ) -> Option<Self> {
        let texels = width.checked_mul(height)?;
        let [low, high] = albedo_range;
        let valid = width >= 2
            && height >= 2
            && detail.len() == texels
            && horizon.len() == texels
            && albedo.len() == texels
            && (0.0..=ALBEDO_MAX).contains(&low)
            && (low..=ALBEDO_MAX).contains(&high);
        valid.then_some(MaskMaps {
            width,
            height,
            detail,
            horizon,
            albedo,
            albedo_range,
        })
    }
}

/// The mask: its mesh, per-vertex normals and tangents (canonical frame,
/// any length), map coordinates in texels (texel k's centre at k), baked
/// occlusion (0..=1), the ear cords and the maps.
#[derive(Clone, Copy)]
pub(crate) struct MaskAsset<'a> {
    mesh: MaskMesh<'a>,
    positions: &'a [[f32; 3]],
    triangles: usize,
    normals: &'a [[f32; 3]],
    tangents: &'a [[f32; 3]],
    map_coords: &'a [[f32; 2]],
    occlusion: &'a [f32],
    cords: &'a [[[f32; 3]; CORD_POINTS]],
    maps: MaskMaps<'a>,
}

/// The per-vertex data of a [`MaskAsset`].
pub(crate) struct VertexData<'a> {
    pub(crate) normals: &'a [[f32; 3]],
    pub(crate) tangents: &'a [[f32; 3]],
    pub(crate) map_coords: &'a [[f32; 2]],
    pub(crate) occlusion: &'a [f32],
}

impl<'a> MaskAsset<'a> {
    /// The mesh: what the trust test (`MaskShape::covers`) poses.
    pub(crate) fn mesh(&self) -> MaskMesh<'a> {
        self.mesh
    }

    /// `None` when a triangle names a missing vertex, a per-vertex slice
    /// is not one entry per position, a number is not finite, a normal's
    /// or tangent's component exceeds `VECTOR_MAX` in magnitude (any
    /// length below that is accepted: the shading normalises them), or
    /// the occlusion leaves 0..=1.
    pub(crate) fn new(
        positions: &'a [[f32; 3]],
        triangles: &'a [[u16; 3]],
        vertices: VertexData<'a>,
        cords: &'a [[[f32; 3]; CORD_POINTS]],
        maps: MaskMaps<'a>,
    ) -> Option<Self> {
        let mesh = MaskMesh::new(positions, triangles)?;
        let n = positions.len();
        let VertexData {
            normals,
            tangents,
            map_coords,
            occlusion,
        } = vertices;
        let lengths = normals.len() == n
            && tangents.len() == n
            && map_coords.len() == n
            && occlusion.len() == n;
        let finite = positions
            .iter()
            .chain(normals)
            .chain(tangents)
            .chain(cords.iter().flatten())
            .flatten()
            .chain(map_coords.iter().flatten())
            .all(|v| v.is_finite());
        let bounded = normals
            .iter()
            .chain(tangents)
            .flatten()
            .all(|v| v.abs() <= VECTOR_MAX);
        let occlusion_valid = occlusion.iter().all(|v| (0.0..=1.0).contains(v));
        (lengths && finite && bounded && occlusion_valid).then_some(MaskAsset {
            mesh,
            positions,
            triangles: triangles.len(),
            normals,
            tangents,
            map_coords,
            occlusion,
            cords,
            maps,
        })
    }
}

/// One projected cord point: x, y (frame pixels), depth (cm), radius (px).
type CordPoint = [f32; 4];

/// The buffers one posed mask needs; two slots let both masks of a frame
/// be prepared before either is drawn.
pub(crate) struct MaskSlot {
    vertices: Box<[Snapped]>,
    facing: Box<[Facing]>,
    normals: Box<[[f32; 3]]>,
    tangents: Box<[[f32; 3]]>,
    camera: Box<[[f32; 3]]>,
    cords: Box<[CordPoint]>,
    cord_boxes: Box<[Option<CordBox>]>,
    /// Each triangle set up once per draw.
    set_up: Box<[SetUp]>,
}

/// Where a cord can be drawn, and how far from its centre line.
#[derive(Clone, Copy)]
struct CordBox {
    pixels: PixelBox,
    margin: f32,
}

impl MaskSlot {
    /// Buffers sized for `asset`.
    pub(crate) fn new(asset: &MaskAsset<'_>) -> Self {
        let n = asset.positions.len();
        MaskSlot {
            vertices: vec![Snapped::default(); n].into_boxed_slice(),
            facing: vec![Facing::default(); asset.triangles].into_boxed_slice(),
            normals: vec![[0.0; 3]; n].into_boxed_slice(),
            tangents: vec![[0.0; 3]; n].into_boxed_slice(),
            camera: vec![[0.0; 3]; n].into_boxed_slice(),
            cords: vec![[0.0; 4]; asset.cords.len() * CORD_POINTS].into_boxed_slice(),
            cord_boxes: vec![None; asset.cords.len()].into_boxed_slice(),
            set_up: vec![SetUp::default(); asset.triangles].into_boxed_slice(),
        }
    }

    /// Writes every buffer back to the value `new` made it with, so nothing
    /// derived from a pose stays. Allocates nothing.
    pub(crate) fn clear(&mut self) {
        self.vertices.fill(Snapped::default());
        self.facing.fill(Facing::default());
        self.normals.fill([0.0; 3]);
        self.tangents.fill([0.0; 3]);
        self.camera.fill([0.0; 3]);
        self.cords.fill([0.0; 4]);
        self.cord_boxes.fill(None);
        self.set_up.fill(SetUp::default());
    }

    /// Whether every buffer holds the value `new` made it with.
    #[cfg(test)]
    pub(crate) fn is_clear(&self) -> bool {
        let zero = |v: &[[f32; 3]]| v.iter().flatten().all(|c| c.to_bits() == 0);
        self.vertices.iter().all(Snapped::is_default)
            && self.set_up.iter().all(SetUp::is_default)
            && self.facing.iter().all(|f| *f == Facing::default())
            && zero(&self.normals)
            && zero(&self.tangents)
            && zero(&self.camera)
            && self.cords.iter().flatten().all(|c| c.to_bits() == 0)
            && self.cord_boxes.iter().all(Option::is_none)
    }
}

/// The samples of one strip, shared by every mask of a frame size.
pub(crate) struct MaskStrip {
    samples: Box<[Sample]>,
    size: FrameSize,
}

impl MaskStrip {
    /// Writes every sample back to [`Sample::NONE`], the value `new` made
    /// it with, so no depth or triangle of a drawn mask stays. `size` is the
    /// frame size the strip was built for, not drawn from a pose, and
    /// stays. Allocates nothing.
    pub(crate) fn clear(&mut self) {
        self.samples.fill(Sample::NONE);
    }

    /// Whether every sample is [`Sample::NONE`], the value `new` made.
    #[cfg(test)]
    pub(crate) fn is_clear(&self) -> bool {
        self.samples.iter().all(|s| s.is_none())
    }

    /// `None` when the strip's size overflows.
    pub(crate) fn new(size: FrameSize) -> Option<Self> {
        let width = usize::try_from(size.width()).ok()?;
        let len = width
            .checked_mul(STRIP_ROWS)?
            .checked_mul(SAMPLES_PER_PIXEL)?;
        Some(MaskStrip {
            samples: vec![Sample::NONE; len].into_boxed_slice(),
            size,
        })
    }
}

/// Why a mask is not drawn; the caller draws the region's blur instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskRefused {
    /// The pose cannot place the mesh (`pose_mask`'s refusals: not finite,
    /// at or behind the near plane, out of range, or the slot does not fit).
    NotPosed,
    /// The mask's work figure exceeds `WORK_CAP_FRAMES` frames.
    TooMuchWork,
    /// No triangle's box meets the frame.
    Outside,
}

/// A mask posed into a slot and accepted for drawing.
pub(crate) struct Prepared<'m, 'b> {
    asset: MaskAsset<'m>,
    mask: PosedMask<'m, 'b>,
    normals: &'b [[f32; 3]],
    tangents: &'b [[f32; 3]],
    camera: &'b [[f32; 3]],
    cords: &'b [CordPoint],
    cord_boxes: &'b [Option<CordBox>],
    set_up: &'b [SetUp],
    size: FrameSize,
    area: PixelBox,
    scale: f32,
    /// The key light, camera space, of unit length ([`light_for`]).
    light: [f32; 3],
}

/// Poses `shape`'s mask by `pose` for a frame of `size` into `slot` (built
/// for `shape.draw()`) and decides whether it can be drawn. Writes no
/// pixel. The mesh and head proxy are those `MaskShape::covers` reads, so
/// the drawn mask's coverage is the trust test's. The mask is lit by
/// [`light_for`] of the scene light's value `light_x` and the pose's
/// translation, computed here once.
pub(crate) fn prepare_mask<'b>(
    shape: &MaskShape,
    pose: &FacePose,
    size: FrameSize,
    light_x: f32,
    slot: &'b mut MaskSlot,
) -> Result<Prepared<'static, 'b>, MaskRefused> {
    prepare(shape.draw(), shape.proxy(), pose, size, light_x, slot)
}

/// [`prepare_mask`] on an asset and proxy given apart: for the tests' hand
/// built masks; the product goes through a `MaskShape`.
fn prepare<'m, 'b>(
    asset: &MaskAsset<'m>,
    proxy: &HeadProxy,
    pose: &FacePose,
    size: FrameSize,
    light_x: f32,
    slot: &'b mut MaskSlot,
) -> Result<Prepared<'m, 'b>, MaskRefused> {
    let MaskSlot {
        vertices,
        facing,
        normals,
        tangents,
        camera,
        cords,
        cord_boxes,
        set_up,
    } = slot;
    let buffers = PosedBuffers::new(vertices, facing);
    let mask = pose_mask(asset.mesh, proxy, pose, size, buffers).ok_or(MaskRefused::NotPosed)?;
    place_vertices(asset, pose, normals, tangents, camera);
    let (work, mask_box) = mask.set_up(set_up);
    let mask_box = mask_box.ok_or(MaskRefused::Outside)?;
    let frame = u64::from(size.width()) * u64::from(size.height());
    if work > WORK_CAP_FRAMES.saturating_mul(frame) {
        return Err(MaskRefused::TooMuchWork);
    }
    place_cords(asset, pose, size, cords, cord_boxes);
    let area = cord_boxes
        .iter()
        .flatten()
        .fold(mask_box, |area, cord| area.union(cord.pixels));
    Ok(Prepared {
        asset: *asset,
        mask,
        normals,
        tangents,
        camera,
        cords,
        cord_boxes,
        set_up,
        size,
        area,
        scale: pose.scale(),
        light: light_for(light_x, pose.translation_cm()),
    })
}

/// Rotates the normals and tangents (scale removed) and places the
/// positions in the camera frame.
fn place_vertices(
    asset: &MaskAsset<'_>,
    pose: &FacePose,
    normals: &mut [[f32; 3]],
    tangents: &mut [[f32; 3]],
    camera: &mut [[f32; 3]],
) {
    let r = pose.rotation();
    let rotate = |v: [f32; 3]| r.map(|row| dot(row, v));
    for (out, &n) in normals.iter_mut().zip(asset.normals) {
        *out = rotate(n);
    }
    for (out, &t) in tangents.iter_mut().zip(asset.tangents) {
        *out = rotate(t);
    }
    for (out, &p) in camera.iter_mut().zip(asset.positions) {
        *out = placed(pose, p);
    }
}

/// Projects every cord point; a cord with a point that `pose_mask` would
/// refuse, or a radius above `CORD_MAX_RADIUS_PX`, gets no box (not drawn).
fn place_cords(
    asset: &MaskAsset<'_>,
    pose: &FacePose,
    size: FrameSize,
    cords: &mut [CordPoint],
    boxes: &mut [Option<CordBox>],
) {
    let focal = size.height() as f32 / (2.0 * CAMERA_TAN_HALF_FOV);
    let radius_at = CORD_RADIUS_CM * pose.scale() * focal;
    for ((cord, points), out) in asset
        .cords
        .iter()
        .zip(cords.chunks_mut(CORD_POINTS))
        .zip(boxes.iter_mut())
    {
        *out = None;
        let mut ok = true;
        for (point, &p) in points.iter_mut().zip(cord) {
            match project(placed(pose, p), size) {
                Some(q) if on_the_grid(q.x()) && on_the_grid(q.y()) => {
                    *point = [q.x(), q.y(), q.depth(), radius_at / q.depth()];
                }
                _ => ok = false,
            }
        }
        if ok {
            *out = cord_box(points, size);
        }
    }
}

/// The frame's pixels within the cord's largest radius plus one pixel of
/// its points; `None` when the radius is too large or the box misses the
/// frame.
fn cord_box(points: &[CordPoint], size: FrameSize) -> Option<CordBox> {
    let first = points.first()?;
    let (mut low, mut high, mut radius) = ([first[0], first[1]], [first[0], first[1]], 0.0_f32);
    for p in points {
        low = [low[0].min(p[0]), low[1].min(p[1])];
        high = [high[0].max(p[0]), high[1].max(p[1])];
        radius = radius.max(p[3]);
    }
    if radius.is_nan() || radius > CORD_MAX_RADIUS_PX {
        return None;
    }
    let margin = radius + 0.5;
    // The grid check bounds every coordinate by 2^22, so the casts hold.
    let clamp = |v: f32, side: u32| (v.max(0.0) as usize).min(side as usize);
    let pixels = PixelBox {
        x0: clamp(low[0] - margin - 1.0, size.width()),
        x1: clamp(high[0] + margin + 2.0, size.width()),
        y0: clamp(low[1] - margin - 1.0, size.height()),
        y1: clamp(high[1] + margin + 2.0, size.height()),
    };
    (pixels.width() > 0 && pixels.height() > 0).then_some(CordBox { pixels, margin })
}

/// Draws a prepared mask (with the asset it was prepared with) in
/// `colour` (linear, B, G, R: [`mask_colour`]'s) into `out` (which already
/// holds the cover's output beneath it) and returns how many pixels it
/// covers fully.
///
/// `Err(RETRY)`, before any write, when `out` is not BGRA8 or its size is
/// not the one `prepared` was posed for and `strip` was built for;
/// `Err(RETRY)` when a row cannot be written. A count above zero does not
/// say the face is covered (the pose may put the mask beside the nose and
/// mouth): that is the mask-ready gate's question, asked of the same pose
/// with the same code path (`PosedMask::opaque_at`).
///
/// Only pixels drawn with coverage 4 (all four sub-samples: the trust
/// test's rule, `PosedMask::opaque_at`) cover what is beneath; edge pixels
/// with 1 to 3 sub-samples and the cords mix with what `out` already
/// holds, so the picture beneath shows through there.
///
/// After an `Err` returned once drawing has begun, `out` may hold part of
/// a mask: the caller treats it as an error on the hot path (the neutral
/// frame) and does not send `out`.
pub(crate) fn draw_prepared(
    prepared: &Prepared<'_, '_>,
    colour: [f32; 3],
    strip: &mut MaskStrip,
    out: &mut FrameMut<'_>,
) -> Result<u32, StageError> {
    let fits = out.format() == PixelFormat::Bgra8
        && out.size() == prepared.size
        && strip.size == prepared.size;
    if !fits {
        return Err(RETRY);
    }
    let mut opaque = 0_u32;
    for rows in strips(prepared.area, STRIP_ROWS) {
        let drawn = draw_strip(prepared, colour, rows, &mut strip.samples, out)?;
        opaque = opaque.saturating_add(drawn);
        draw_cords(prepared, colour, rows, &strip.samples, out)?;
    }
    Ok(opaque)
}

/// `area` cut into strips of `rows` rows from its first row.
fn strips(area: PixelBox, rows: usize) -> impl Iterator<Item = PixelBox> {
    (area.y0..area.y1)
        .step_by(rows.max(1))
        .map(move |y0| PixelBox {
            y0,
            y1: (y0 + rows.max(1)).min(area.y1),
            ..area
        })
}

/// Rasterises the mask over `rows` (a strip of the prepared area) into
/// `samples`.
fn rasterise_strip(prepared: &Prepared<'_, '_>, rows: PixelBox, samples: &mut [Sample]) {
    prepared
        .mask
        .rasterise_set_up(rows, samples, prepared.set_up);
}

/// The hit at pixel (`x`, `y`) of `rows` after [`rasterise_strip`];
/// leaves in the pixel's first sample the depth of its shading fragment
/// (none where nothing is drawn), for the cords.
fn resolve_pixel(
    prepared: &Prepared<'_, '_>,
    rows: PixelBox,
    samples: &mut [Sample],
    (x, y): (usize, usize),
) -> Result<Option<Hit>, StageError> {
    let at = ((y - rows.y0) * rows.width() + x - rows.x0) * SAMPLES_PER_PIXEL;
    let pixel = samples.get_mut(at..at + SAMPLES_PER_PIXEL).ok_or(RETRY)?;
    let hit = prepared.mask.resolve_set_up(x, y, pixel, prepared.set_up);
    if let Some(slot) = pixel.first_mut() {
        *slot = Sample::holding(hit.as_ref().map(|hit| hit.depth));
    }
    Ok(hit)
}

/// Rasterises, shades and blends the mask over `rows`; leaves in each
/// pixel's first sample the depth of its shading fragment (none where no
/// sub-sample is drawn), for the cords.
fn draw_strip(
    prepared: &Prepared<'_, '_>,
    colour: [f32; 3],
    rows: PixelBox,
    samples: &mut [Sample],
    out: &mut FrameMut<'_>,
) -> Result<u32, StageError> {
    rasterise_strip(prepared, rows, samples);
    let asset = &prepared.asset;
    let mut opaque = 0_u32;
    let mut corners = Corners::NONE;
    for y in rows.y0..rows.y1 {
        let line = out
            .row_mut(u32::try_from(y).map_err(|_| RETRY)?)
            .ok_or(RETRY)?;
        for x in rows.x0..rows.x1 {
            let hit = resolve_pixel(prepared, rows, samples, (x, y))?;
            let Some(hit) = hit.filter(|hit| hit.coverage > 0) else {
                continue;
            };
            if corners.triangle != Some(hit.triangle) {
                corners = Corners::of(asset, prepared, &hit);
            }
            let shaded = shade(asset, colour, prepared.light, &corners, &hit);
            let bytes = line.get_mut(4 * x..4 * x + 4).ok_or(RETRY)?;
            blend(bytes, shaded, hit.coverage);
            opaque = opaque.saturating_add(u32::from(hit.coverage == 4));
        }
    }
    Ok(opaque)
}

/// `(o (4 - c) + m c + 2) / 4` per channel on the stored bytes; alpha 0xFF.
fn blend(bytes: &mut [u8], colour: [u8; 3], coverage: u8) {
    let c = u16::from(coverage.min(4));
    for (o, m) in bytes.iter_mut().zip(colour) {
        *o = ((u16::from(*o) * (4 - c) + u16::from(m) * c + 2) / 4) as u8;
    }
    if let Some(alpha) = bytes.get_mut(3) {
        *alpha = 0xFF;
    }
}

/// The linear value's 8-bit sRGB through the tone table. The shading's
/// largest value, for any picked colour: [`mask_colour`] gives at most
/// 0.9457 (red at 0xFF), so albedo <= 0.9457 x ALBEDO_MAX x ALBEDO_GAIN =
/// 0.908; irradiance <= AMBIENT x (1 + HEMI x 0.25) + DIFFUSE = 1.182;
/// sheen and fuzz add <= 0.025 + 0.05 x (0.3 + 0.908) = 0.085; so <= 1.159
/// < X_MAX; a cord <= 0.9457 x CORD_LEVEL = 0.79. The test
/// `the_mapping_is_monotone_and_bounded` computes this from the constants.
/// Larger values (none) would be clamped.
fn tone(x: f32) -> u8 {
    let scaled = x * ((TONE.len() - 1) as f32 / X_MAX) + 0.5;
    // `as` saturates: a negative or NaN value gives index 0.
    let index = (scaled as usize).min(TONE.len() - 1);
    TONE.get(index).copied().unwrap_or(0)
}

/// The attributes of the shading fragment, interpolated affinely.
struct Surface {
    normal: [f32; 3],
    tangent: [f32; 3],
    position: [f32; 3],
    map: [f32; 2],
    occlusion: f32,
}

/// The attributes of one triangle's three vertices, in the oriented
/// order of the hit, fetched once for the run of pixels it shades.
struct Corners {
    triangle: Option<u32>,
    normal: [[f32; 3]; 3],
    tangent: [[f32; 3]; 3],
    position: [[f32; 3]; 3],
    map: [[f32; 2]; 3],
    occlusion: [f32; 3],
}

impl Corners {
    const NONE: Corners = Corners {
        triangle: None,
        normal: [[0.0; 3]; 3],
        tangent: [[0.0; 3]; 3],
        position: [[0.0; 3]; 3],
        map: [[0.0; 2]; 3],
        occlusion: [0.0; 3],
    };

    fn of(asset: &MaskAsset<'_>, prepared: &Prepared<'_, '_>, hit: &Hit) -> Corners {
        let at3 = |from: &[[f32; 3]]| {
            hit.vertices
                .map(|v| from.get(v).copied().unwrap_or_default())
        };
        Corners {
            triangle: Some(hit.triangle),
            normal: at3(prepared.normals),
            tangent: at3(prepared.tangents),
            position: at3(prepared.camera),
            map: hit
                .vertices
                .map(|v| asset.map_coords.get(v).copied().unwrap_or_default()),
            occlusion: hit
                .vertices
                .map(|v| asset.occlusion.get(v).copied().unwrap_or_default()),
        }
    }
}

/// The attributes at the hit: each the sum over the three vertices, in
/// order, of weight times value.
fn surface(corners: &Corners, hit: &Hit) -> Surface {
    let mut s = Surface {
        normal: [0.0; 3],
        tangent: [0.0; 3],
        position: [0.0; 3],
        map: [0.0; 2],
        occlusion: 0.0,
    };
    for (k, &w) in hit.weights.iter().enumerate() {
        let add3 = |acc: &mut [f32; 3], from: &[[f32; 3]; 3]| {
            let value = from.get(k).copied().unwrap_or_default();
            for (a, b) in acc.iter_mut().zip(value) {
                *a += w * b;
            }
        };
        add3(&mut s.normal, &corners.normal);
        add3(&mut s.tangent, &corners.tangent);
        add3(&mut s.position, &corners.position);
        let map = corners.map.get(k).copied().unwrap_or_default();
        s.map = [s.map[0] + w * map[0], s.map[1] + w * map[1]];
        s.occlusion += w * corners.occlusion.get(k).copied().unwrap_or_default();
    }
    s
}

/// The map values at the fragment, decoded: normal x and y, fold
/// occlusion, the four horizons and the albedo.
struct Texel {
    normal: [f32; 2],
    fold: f32,
    horizon: [f32; 4],
    albedo: f32,
}

fn texel(maps: &MaskMaps<'_>, at: [f32; 2]) -> Texel {
    // f32::max and min return the number when the other side is NaN.
    let x = at[0].max(0.0).min((maps.width - 1) as f32);
    let y = at[1].max(0.0).min((maps.height - 1) as f32);
    let (x0, y0) = (
        (x as usize).min(maps.width - 2),
        (y as usize).min(maps.height - 2),
    );
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let taps = [
        (y0 * maps.width + x0, (1.0 - fx) * (1.0 - fy)),
        (y0 * maps.width + x0 + 1, fx * (1.0 - fy)),
        ((y0 + 1) * maps.width + x0, (1.0 - fx) * fy),
        ((y0 + 1) * maps.width + x0 + 1, fx * fy),
    ];
    let mut detail = [0.0_f32; 3];
    let mut horizon = [0.0_f32; 4];
    let mut albedo = 0.0_f32;
    for (i, w) in taps {
        let d = maps.detail.get(i).copied().unwrap_or_default();
        let h = maps.horizon.get(i).copied().unwrap_or_default();
        for (acc, v) in detail.iter_mut().zip(d) {
            *acc += w * f32::from(v);
        }
        for (acc, v) in horizon.iter_mut().zip(h) {
            *acc += w * f32::from(v);
        }
        albedo += w * f32::from(maps.albedo.get(i).copied().unwrap_or_default());
    }
    let [low, high] = maps.albedo_range;
    Texel {
        normal: [detail[0] / 255.0 * 2.0 - 1.0, detail[1] / 255.0 * 2.0 - 1.0],
        fold: detail[2] / 255.0,
        horizon: horizon.map(|h| h / 255.0),
        albedo: albedo / 255.0 * (high - low) + low,
    }
}

/// The mask's colour at one fragment, as 8-bit sRGB in B, G, R order, for
/// the base `colour` (linear, B, G, R) under the key `light` (camera
/// space, unit length): the prototype renderer's shading term by term
/// (ambient with hemisphere and occlusion, wrapped diffuse with the horizon
/// self-shadow, sheen, fuzz).
fn shade(
    asset: &MaskAsset<'_>,
    colour: [f32; 3],
    light: [f32; 3],
    corners: &Corners,
    hit: &Hit,
) -> [u8; 3] {
    let s = surface(corners, hit);
    let t = texel(&asset.maps, s.map);
    let view = normalise(s.position.map(|v| -v));
    let n = normalise(s.normal);
    let ex = normalise(sub(s.tangent, scaled(n, dot(s.tangent, n))));
    let ev = cross(n, ex);
    let [nx, ny] = t.normal.map(|v| v * NORMAL_MAP);
    let nz = (1.0 - nx * nx - ny * ny).clamp(0.05, 1.0).sqrt();
    let mut np = normalise(add(add(scaled(ex, nx), scaled(ev, ny)), scaled(n, nz)));
    let mut albedo = t.albedo * ALBEDO_GAIN;
    if hit.back {
        np = np.map(|v| -v);
        albedo *= BACK_ALBEDO;
    }
    let vis = self_shadow(dot(ex, light), dot(ev, light), dot(n, light), t.horizon);
    let ao =
        (1.0 - FOLD_AO * (1.0 - t.fold.clamp(0.0, 1.0))) * (1.0 - BAKED_AO * (1.0 - s.occlusion));
    let hemi = 1.0 + HEMI * (1.25 * (0.55 + 0.45 * (0.5 + 0.5 * np[1])) - 1.0);
    let diffuse = ((dot(np, light) + WRAP) / (1.0 + WRAP)).clamp(0.0, 1.0);
    let half = normalise(add(light, view));
    let sheen = eighth(dot(np, half).clamp(0.0, 1.0));
    let grazing = 1.0 - dot(np, view).clamp(0.0, 1.0);
    let fuzz = grazing * grazing * grazing;
    let irradiance = AMBIENT * hemi * ao + DIFFUSE * diffuse * vis;
    let albedo = colour.map(|c| c * albedo);
    let extra = 0.025 * sheen * vis + 0.05 * fuzz * (0.3 + dot(albedo, LUMA));
    albedo.map(|a| tone(a * irradiance + extra))
}

/// The soft self-shadow from the horizon map: the light's elevation in
/// the tangent frame against the horizon in its direction, smoothstep.
fn self_shadow(lx: f32, lv: f32, ln: f32, horizon: [f32; 4]) -> f32 {
    let q = lx * lx + lv * lv + 1e-9;
    let (px, mx, pv, mv) = (lx.max(0.0), (-lx).max(0.0), lv.max(0.0), (-lv).max(0.0));
    let hz =
        (px * px * horizon[0] + mx * mx * horizon[1] + pv * pv * horizon[2] + mv * mv * horizon[3])
            / q;
    let v = ((ln - hz + SIGMA) / (2.0 * SIGMA)).clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

/// x^8 by three squarings.
fn eighth(x: f32) -> f32 {
    let x2 = x * x;
    let x4 = x2 * x2;
    x4 * x4
}

/// Draws each cord over `rows`: per pixel the nearest of its segments,
/// alpha `clamp(r + 0.5 - d)`, hidden where the proxy or the mask's
/// shading fragment is in front by more than its margin.
fn draw_cords(
    prepared: &Prepared<'_, '_>,
    colour: [f32; 3],
    rows: PixelBox,
    samples: &[Sample],
    out: &mut FrameMut<'_>,
) -> Result<(), StageError> {
    let level = colour.map(|c| tone(c * CORD_LEVEL));
    for (points, cord) in prepared.cords.chunks(CORD_POINTS).zip(prepared.cord_boxes) {
        let Some(cord) = cord else {
            continue;
        };
        let Some(span) = cord.pixels.intersect(rows) else {
            continue;
        };
        for y in span.y0..span.y1 {
            let line = out
                .row_mut(u32::try_from(y).map_err(|_| RETRY)?)
                .ok_or(RETRY)?;
            for x in span.x0..span.x1 {
                let Some((alpha, depth)) =
                    nearest_segment(points, cord.margin, [x as f32, y as f32])
                else {
                    continue;
                };
                let at = ((y - rows.y0) * rows.width() + x - rows.x0) * SAMPLES_PER_PIXEL;
                let mask = samples.get(at).and_then(|s| s.depth());
                let scale = prepared.scale;
                let hidden = prepared
                    .mask
                    .proxy_depth_at(x, y)
                    .is_some_and(|p| p < depth - CORD_EPS_HEAD * scale)
                    || mask.is_some_and(|m| m < depth - CORD_EPS_MASK * scale);
                if hidden {
                    continue;
                }
                let bytes = line.get_mut(4 * x..4 * x + 4).ok_or(RETRY)?;
                blend_alpha(bytes, level, alpha);
            }
        }
    }
    Ok(())
}

/// The cord's alpha and depth at `p` from its nearest segment (ties to the
/// lower segment); `None` when no segment's box widened by `margin` holds
/// `p` or the alpha is zero.
fn nearest_segment(points: &[CordPoint], margin: f32, p: [f32; 2]) -> Option<(f32, f32)> {
    let mut best: Option<(f32, f32, f32)> = None;
    for pair in points.windows(2) {
        let [a, b] = [pair.first()?, pair.get(1)?];
        let outside = p[0] < a[0].min(b[0]) - margin
            || p[0] > a[0].max(b[0]) + margin
            || p[1] < a[1].min(b[1]) - margin
            || p[1] > a[1].max(b[1]) + margin;
        if outside {
            continue;
        }
        let ab = [b[0] - a[0], b[1] - a[1]];
        let ap = [p[0] - a[0], p[1] - a[1]];
        let t = ((ap[0] * ab[0] + ap[1] * ab[1]) / (ab[0] * ab[0] + ab[1] * ab[1]).max(1e-9))
            .clamp(0.0, 1.0);
        let d = [ap[0] - t * ab[0], ap[1] - t * ab[1]];
        let distance = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if best.is_none_or(|(nearest, _, _)| distance < nearest) {
            let radius = a[3] * (1.0 - t) + b[3] * t;
            let depth = a[2] * (1.0 - t) + b[2] * t;
            best = Some((distance, radius, depth));
        }
    }
    let (distance, radius, depth) = best?;
    let alpha = (radius + 0.5 - distance).clamp(0.0, 1.0);
    (alpha > 0.0).then_some((alpha, depth))
}

/// `o (1 - a) + c a` on the stored bytes, a in 1/255; alpha 0xFF.
fn blend_alpha(bytes: &mut [u8], colour: [u8; 3], alpha: f32) {
    let a = (alpha * 255.0 + 0.5) as u32;
    for (o, c) in bytes.iter_mut().zip(colour) {
        *o = ((u32::from(*o) * (255 - a) + u32::from(c) * a + 127) / 255) as u8;
    }
    if let Some(alpha) = bytes.get_mut(3) {
        *alpha = 0xFF;
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scaled(a: [f32; 3], k: f32) -> [f32; 3] {
    a.map(|v| v * k)
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// `v / (|v| + 1e-9)`, as the prototype renderer normalises.
fn normalise(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt() + 1e-9;
    v.map(|c| c / length)
}
