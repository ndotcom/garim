// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the mask's draw on synthetic masks (hand-built quads and
//! triangles placed exactly on pixels, and the synthetic strip of
//! `hooks.rs`) and, for coverage and the work cap, on the dental mask
//! (`MaskShape::dental()`).

use std::time::Duration;

use garim_core::test_support::fixed_generation;
use garim_core::{CaptureTime, Frame, FrameBuffer, PixelPoint, project};
use proptest::prelude::*;

use super::*;
use crate::MaskTestPoints;
use crate::frame_cover::Span;
use crate::hooks::{synthetic, synthetic_proxy};
use crate::mask_geometry::raster::Sample;
use crate::region_blur::RegionBlur;

const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
/// The depth (cm) at which the hand-built masks are drawn.
const DEPTH: f64 = 20.0;
const BACKGROUND: [u8; 4] = [40, 60, 80, 0xFF];
/// The dental bench rows' distances (cm), as `benches/cover.rs` names them.
const BENCH_NEAR_CM: f32 = 36.5;
const BENCH_CLOSE_CM: f32 = 16.0;
const BENCH_APART_CM: f32 = 11.0;

fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

fn uniform(size: FrameSize, bgra: [u8; 4]) -> FrameBuffer {
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    for px in buffer.frame_mut().plane_mut().0.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&bgra);
    }
    buffer
}

/// A gradient xor a hash per channel, alpha 0x80.
fn pattern(size: FrameSize) -> FrameBuffer {
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    for (i, byte) in buffer.frame_mut().plane_mut().0.iter_mut().enumerate() {
        let h = (i as u32).wrapping_mul(0x9E37_79B1);
        *byte = if i % 4 == 3 {
            0x80
        } else {
            (i as u8) ^ (h >> 24) as u8
        };
    }
    buffer
}

fn bytes(buffer: &mut FrameBuffer) -> Vec<u8> {
    buffer.frame_mut().plane_mut().0.to_vec()
}

fn pixel(buffer: &mut FrameBuffer, x: usize, y: usize) -> [u8; 4] {
    let width = buffer.size().width() as usize;
    let all = bytes(buffer);
    let at = 4 * (y * width + x);
    [all[at], all[at + 1], all[at + 2], all[at + 3]]
}

fn camera(buffer: &FrameBuffer) -> Frame<'_> {
    buffer.frame(
        fixed_generation(1),
        1,
        CaptureTime::from_duration(Duration::ZERO),
    )
}

fn pose(rotation: [[f32; 3]; 3], translation: [f32; 3], scale: f32) -> FacePose {
    FacePose::new(rotation, translation, scale).unwrap()
}

/// The identity pose at `DEPTH`.
fn ahead() -> FacePose {
    pose(IDENTITY, [0.0, 0.0, -DEPTH as f32], 1.0)
}

/// A proxy a kilometre to the side: no ray meets it.
fn far_proxy() -> HeadProxy {
    HeadProxy::new([1e5, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap()
}

/// The canonical point at canonical depth `z` that [`ahead`] projects to
/// (`x`, `y`) in a frame of `size` (within 1/1000 pixel, so it snaps
/// exactly onto the 1/256 grid).
fn on_pixel(size: FrameSize, x: f64, y: f64, z: f64) -> [f32; 3] {
    let focal = f64::from(size.height()) / (2.0 * f64::from(CAMERA_TAN_HALF_FOV));
    let depth = DEPTH - z;
    let (cx, cy) = (
        f64::from(size.width()) / 2.0,
        f64::from(size.height()) / 2.0,
    );
    [
        ((x - cx) * depth / focal) as f32,
        (-(y - cy) * depth / focal) as f32,
        z as f32,
    ]
}

/// A mask built in the test: flat maps of 2 x 2 texels, normals +z,
/// tangents +x, occlusion 1.
struct Hand {
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u16; 3]>,
    normals: Vec<[f32; 3]>,
    tangents: Vec<[f32; 3]>,
    map_coords: Vec<[f32; 2]>,
    occlusion: Vec<f32>,
    cords: Vec<[[f32; 3]; CORD_POINTS]>,
    detail: [[u8; 4]; 4],
    horizon: [[u8; 4]; 4],
    albedo: [u8; 4],
    albedo_level: f32,
}

impl Hand {
    fn new(positions: Vec<[f32; 3]>, triangles: Vec<[u16; 3]>) -> Hand {
        let n = positions.len();
        Hand {
            positions,
            triangles,
            normals: vec![[0.0, 0.0, 1.0]; n],
            tangents: vec![[1.0, 0.0, 0.0]; n],
            map_coords: vec![[0.5, 0.5]; n],
            occlusion: vec![1.0; n],
            cords: Vec::new(),
            detail: [[128, 128, 255, 0]; 4],
            horizon: [[0; 4]; 4],
            albedo: [0; 4],
            albedo_level: 1.0,
        }
    }

    fn asset(&self) -> MaskAsset<'_> {
        let level = self.albedo_level;
        let maps = MaskMaps::new(
            (2, 2),
            &self.detail,
            &self.horizon,
            &self.albedo,
            [level, level],
        )
        .unwrap();
        let vertices = VertexData {
            normals: &self.normals,
            tangents: &self.tangents,
            map_coords: &self.map_coords,
            occlusion: &self.occlusion,
        };
        MaskAsset::new(
            &self.positions,
            &self.triangles,
            vertices,
            &self.cords,
            maps,
        )
        .unwrap()
    }
}

/// A quad with corners at pixels (x0, y0) and (x1, y1) of `size`, at
/// canonical depth `z`, counter-clockwise from the front (or the other way
/// when `front` is false).
fn quad(size: FrameSize, (x0, y0): (f64, f64), (x1, y1): (f64, f64), z: f64, front: bool) -> Hand {
    let positions = vec![
        on_pixel(size, x0, y1, z),
        on_pixel(size, x1, y1, z),
        on_pixel(size, x1, y0, z),
        on_pixel(size, x0, y0, z),
    ];
    let triangles = if front {
        vec![[0, 1, 2], [0, 2, 3]]
    } else {
        vec![[0, 2, 1], [0, 3, 2]]
    };
    Hand::new(positions, triangles)
}

/// The base colour of the White swatch, the one every test draws in
/// unless it names another.
fn white() -> [f32; 3] {
    mask_colour(MASK_WHITE)
}

/// Prepares and draws one mask into `out`, in White, under the retired
/// light's value (on the axis, the light the references below are written
/// for).
fn draw_one(
    asset: &MaskAsset<'_>,
    proxy: &HeadProxy,
    pose: &FacePose,
    out: &mut FrameBuffer,
) -> Result<u32, MaskRefused> {
    draw_one_coloured(asset, proxy, pose, (white(), RETIRED_X), out)
}

/// Prepares and draws one mask into `out` in `colour`, lit by the scene
/// light's value `light_x`.
fn draw_one_coloured(
    asset: &MaskAsset<'_>,
    proxy: &HeadProxy,
    pose: &FacePose,
    (colour, light_x): ([f32; 3], f32),
    out: &mut FrameBuffer,
) -> Result<u32, MaskRefused> {
    let size = out.size();
    let mut slot = MaskSlot::new(asset);
    let mut strip = MaskStrip::new(size).unwrap();
    let prepared = prepare(asset, proxy, pose, size, light_x, &mut slot)?;
    Ok(draw_prepared(&prepared, colour, &mut strip, &mut out.frame_mut()).unwrap())
}

/// The raster's coverage of every pixel, walked as `draw_prepared` walks
/// it: the prepared area from its first row in strips of `rows` rows
/// (`STRIP_ROWS` in the draw) through `samples`, with `rasterise_strip`
/// and `resolve_pixel`; 0 outside the area.
fn coverage_in_strips(prepared: &Prepared<'_, '_>, rows: usize, samples: &mut [Sample]) -> Vec<u8> {
    let width = prepared.size.width() as usize;
    let mut coverage = vec![0_u8; width * prepared.size.height() as usize];
    for strip in strips(prepared.area, rows) {
        rasterise_strip(prepared, strip, samples);
        for y in strip.y0..strip.y1 {
            for x in strip.x0..strip.x1 {
                let hit = resolve_pixel(prepared, strip, samples, (x, y)).unwrap();
                coverage[y * width + x] = hit.map_or(0, |hit| hit.coverage);
            }
        }
    }
    coverage
}

/// [`coverage_in_strips`] exactly as the draw runs it: `STRIP_ROWS` rows
/// through a `MaskStrip`.
fn raster_coverage(prepared: &Prepared<'_, '_>) -> Vec<u8> {
    let mut strip = MaskStrip::new(prepared.size).unwrap();
    coverage_in_strips(prepared, STRIP_ROWS, &mut strip.samples)
}

fn query_coverage(prepared: &Prepared<'_, '_>) -> Vec<u8> {
    query_coverage_where(prepared, |_, _| true)
}

/// The point query's coverage at the pixels `asked` names, 0 elsewhere.
fn query_coverage_where(
    prepared: &Prepared<'_, '_>,
    asked: impl Fn(usize, usize) -> bool,
) -> Vec<u8> {
    let (width, height) = (
        prepared.size.width() as usize,
        prepared.size.height() as usize,
    );
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let point = PixelPoint {
                x: x as i32,
                y: y as i32,
            };
            if asked(x, y) {
                prepared.mask.coverage(point)
            } else {
                0
            }
        })
        .collect()
}

// --- the raster ---

#[test]
fn a_whole_pixel_square_has_coverage_four_inside_and_zero_outside() {
    let frame = size(64, 48);
    let hand = quad(frame, (9.5, 9.5), (19.5, 19.5), 0.0, true);
    let asset = hand.asset();
    let mut slot = MaskSlot::new(&asset);
    let prepared = prepare(&asset, &far_proxy(), &ahead(), frame, RETIRED_X, &mut slot).unwrap();
    let coverage = raster_coverage(&prepared);
    for y in 0..48 {
        for x in 0..64 {
            let inside = (10..20).contains(&x) && (10..20).contains(&y);
            assert_eq!(
                coverage[y * 64 + x],
                if inside { 4 } else { 0 },
                "({x}, {y})"
            );
        }
    }
}

#[test]
fn a_vertical_edge_through_pixel_centres_gives_coverage_two() {
    let frame = size(64, 48);
    let hand = quad(frame, (10.0, 9.5), (20.5, 19.5), 0.0, true);
    let asset = hand.asset();
    let mut slot = MaskSlot::new(&asset);
    let prepared = prepare(&asset, &far_proxy(), &ahead(), frame, RETIRED_X, &mut slot).unwrap();
    let coverage = raster_coverage(&prepared);
    for y in 10..20 {
        assert_eq!(coverage[y * 64 + 10], 2, "row {y}");
        assert_eq!(coverage[y * 64 + 11], 4, "row {y}");
        assert_eq!(coverage[y * 64 + 9], 0, "row {y}");
    }
}

#[test]
fn a_sample_on_an_edge_follows_the_top_left_rule_in_the_raster() {
    // Left edge through the sub-samples at +32/256 of column 10 (inside: a
    // left edge), right edge through those of column 20 (outside).
    let frame = size(64, 48);
    let offset = 32.0 / 256.0;
    let hand = quad(
        frame,
        (10.0 + offset, 9.5),
        (20.0 + offset, 19.5),
        0.0,
        true,
    );
    let asset = hand.asset();
    let mut slot = MaskSlot::new(&asset);
    let prepared = prepare(&asset, &far_proxy(), &ahead(), frame, RETIRED_X, &mut slot).unwrap();
    let coverage = raster_coverage(&prepared);
    for y in 10..20 {
        assert_eq!(coverage[y * 64 + 10], 2, "left, row {y}");
        assert_eq!(coverage[y * 64 + 20], 2, "right, row {y}");
    }
    assert_eq!(coverage, query_coverage(&prepared));
}

#[test]
fn a_shared_edge_has_no_seam_and_no_double_blend() {
    // The quad's diagonal runs through samples; every interior pixel is
    // drawn once, at full coverage, in the flat colour.
    let frame = size(64, 48);
    let hand = quad(frame, (9.5, 9.5), (29.5, 29.5), 0.0, true);
    let asset = hand.asset();
    let mut out = uniform(frame, BACKGROUND);
    let opaque = draw_one(&asset, &far_proxy(), &ahead(), &mut out).unwrap();
    assert_eq!(opaque, 400);
    let mut slot = MaskSlot::new(&asset);
    let prepared = prepare(&asset, &far_proxy(), &ahead(), frame, RETIRED_X, &mut slot).unwrap();
    let coverage = raster_coverage(&prepared);
    assert!(coverage.iter().all(|&c| c == 0 || c == 4));
    // Along the diagonal the colour is that of its neighbours off it.
    for k in 11..28 {
        let on = pixel(&mut out, k, k);
        let near = pixel(&mut out, k + 1, k);
        for c in 0..3 {
            assert!(on[c].abs_diff(near[c]) <= 1, "({k}, {k}): {on:?} {near:?}");
        }
    }
}

#[test]
fn a_triangle_across_strip_boundaries_equals_one_pass() {
    // The mask with its cords, so the area is widened by them; strips
    // start at the area's first row, as in the draw.
    let frame = size(80, 72);
    let data = synthetic(1);
    let asset = data.asset().unwrap();
    let proxy = synthetic_proxy().unwrap();
    let turned = pose(yaw(0.5), [0.5, -0.3, -12.0], 1.0);
    let mut slot = MaskSlot::new(&asset);
    let prepared = prepare(&asset, &proxy, &turned, frame, RETIRED_X, &mut slot).unwrap();
    let mut bare_slot = MaskSlot::new(&asset);
    let bare = data.asset_with_cords(&[]).unwrap();
    let without = prepare(&bare, &proxy, &turned, frame, RETIRED_X, &mut bare_slot).unwrap();
    assert!(
        prepared.area.height() > without.area.height()
            || prepared.area.width() > without.area.width()
    );
    assert!(
        prepared.area.y0 > 0 && !prepared.area.y0.is_multiple_of(STRIP_ROWS),
        "{:?}",
        prepared.area
    );
    let mut whole = vec![Sample::NONE; 80 * 72 * SAMPLES_PER_PIXEL];
    let one_pass = coverage_in_strips(&prepared, 72, &mut whole);
    assert!(one_pass.iter().filter(|&&c| c == 4).count() > 300);
    assert_eq!(raster_coverage(&prepared), one_pass);
    assert_eq!(coverage_in_strips(&prepared, 5, &mut whole), one_pass);
    assert_eq!(query_coverage(&prepared), one_pass);
}

#[test]
fn a_mask_partly_outside_the_frame_is_drawn_where_it_is_inside() {
    let frame = size(64, 48);
    let hand = quad(frame, (-20.5, 9.5), (19.5, 59.5), 0.0, true);
    let asset = hand.asset();
    let mut out = uniform(frame, BACKGROUND);
    let opaque = draw_one(&asset, &far_proxy(), &ahead(), &mut out).unwrap();
    assert_eq!(opaque, 20 * 38);
    assert_ne!(pixel(&mut out, 0, 47), BACKGROUND);
    assert_eq!(pixel(&mut out, 20, 47), BACKGROUND);
}

#[test]
fn a_mask_wholly_outside_the_frame_is_refused_by_prepare() {
    let frame = size(64, 48);
    let hand = quad(frame, (70.5, 9.5), (90.5, 19.5), 0.0, true);
    let asset = hand.asset();
    let mut slot = MaskSlot::new(&asset);
    let refused = prepare(&asset, &far_proxy(), &ahead(), frame, RETIRED_X, &mut slot).err();
    assert_eq!(refused, Some(MaskRefused::Outside));
}

#[test]
fn a_mask_larger_than_the_frame_is_clipped() {
    let frame = size(64, 48);
    let hand = quad(frame, (-100.5, -100.5), (200.5, 200.5), 0.0, true);
    let asset = hand.asset();
    let mut out = uniform(frame, BACKGROUND);
    let opaque = draw_one(&asset, &far_proxy(), &ahead(), &mut out).unwrap();
    assert_eq!(opaque, 64 * 48);
}

/// `count` quads, each larger than the frame, stacked 1 mm apart.
fn stacked_quads(frame: FrameSize, count: u16) -> Hand {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for k in 0..count {
        let one = quad(
            frame,
            (-10.5, -10.5),
            (80.5, 60.5),
            -0.1 * f64::from(k),
            true,
        );
        positions.extend(one.positions);
        triangles.extend([[0, 1, 2], [0, 2, 3]].map(|t| t.map(|i: u16| i + 4 * k)));
    }
    Hand::new(positions, triangles)
}

#[test]
fn work_above_the_cap_is_refused_by_prepare() {
    // Each triangle's box is the whole frame: 10 frames refused, 6 not.
    let frame = size(64, 48);
    let too_much = stacked_quads(frame, 5);
    let asset = too_much.asset();
    let mut slot = MaskSlot::new(&asset);
    let refused = prepare(&asset, &far_proxy(), &ahead(), frame, RETIRED_X, &mut slot).err();
    assert_eq!(refused, Some(MaskRefused::TooMuchWork));
    let mut out = uniform(frame, BACKGROUND);
    let before = bytes(&mut out);
    assert_eq!(
        draw_one(&asset, &far_proxy(), &ahead(), &mut out),
        Err(MaskRefused::TooMuchWork)
    );
    assert_eq!(bytes(&mut out), before);
    let enough = stacked_quads(frame, 3);
    let asset = enough.asset();
    let mut slot = MaskSlot::new(&asset);
    assert!(prepare(&asset, &far_proxy(), &ahead(), frame, RETIRED_X, &mut slot).is_ok());
}

fn yaw(radians: f64) -> [[f32; 3]; 3] {
    let (s, c) = (radians.sin() as f32, radians.cos() as f32);
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

fn pitch(radians: f64) -> [[f32; 3]; 3] {
    let (s, c) = (radians.sin() as f32, radians.cos() as f32);
    [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
}

fn times(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

#[test]
fn an_ordinary_close_or_turned_face_is_not_refused_by_the_work_cap() {
    // From 60 cm to the nearest pose the geometry accepts, frontal and
    // turned to 65 degrees, at 1280x720 and 640x480.
    let data = synthetic(4);
    let asset = data.asset().unwrap();
    let proxy = synthetic_proxy().unwrap();
    let mut slot = MaskSlot::new(&asset);
    let mut accepted = 0;
    for frame in [size(1280, 720), size(640, 480)] {
        for degrees in [-65.0_f64, -30.0, 0.0, 30.0, 65.0] {
            let mut distance = 60.0_f32;
            while distance > 0.5 {
                let p = pose(yaw(degrees.to_radians()), [0.0, 0.0, -distance], 1.0);
                match prepare(&asset, &proxy, &p, frame, RETIRED_X, &mut slot) {
                    Err(MaskRefused::TooMuchWork) => {
                        panic!("refused at {distance} cm, {degrees} degrees")
                    }
                    Ok(_) => accepted += 1,
                    Err(_) => {}
                }
                distance *= 0.9;
            }
        }
    }
    assert!(accepted > 200, "{accepted}");
}

#[test]
fn degenerate_and_zero_area_triangles_draw_nothing() {
    let frame = size(64, 48);
    let mut hand = quad(frame, (9.5, 9.5), (19.5, 19.5), 0.0, true);
    // A line, and a triangle with a repeated vertex, both over pixel 30.
    hand.positions.extend([
        on_pixel(frame, 25.0, 30.0, 0.0),
        on_pixel(frame, 30.0, 30.0, 0.0),
        on_pixel(frame, 35.0, 30.0, 0.0),
        on_pixel(frame, 30.0, 25.0, 0.0),
    ]);
    hand.triangles.extend([[4, 5, 6], [4, 7, 7]]);
    let n = hand.positions.len();
    hand.normals.resize(n, [0.0, 0.0, 1.0]);
    hand.tangents.resize(n, [1.0, 0.0, 0.0]);
    hand.map_coords.resize(n, [0.5, 0.5]);
    hand.occlusion.resize(n, 1.0);
    let asset = hand.asset();
    let mut out = uniform(frame, BACKGROUND);
    assert_eq!(draw_one(&asset, &far_proxy(), &ahead(), &mut out), Ok(100));
    for y in 20..40 {
        for x in 20..40 {
            assert_eq!(pixel(&mut out, x, y), BACKGROUND, "({x}, {y})");
        }
    }
    // Only degenerate triangles: nothing to pose.
    let line = Hand::new(hand.positions[4..].to_vec(), vec![[0, 1, 2], [0, 3, 3]]);
    let asset = line.asset();
    let mut slot = MaskSlot::new(&asset);
    let refused = prepare(&asset, &far_proxy(), &ahead(), frame, RETIRED_X, &mut slot).err();
    assert_eq!(refused, Some(MaskRefused::NotPosed));
}

/// `hand` at another albedo level, so two masks can be told apart.
fn levelled(mut hand: Hand, level: f32) -> Hand {
    hand.albedo_level = level;
    hand
}

#[test]
fn two_masks_each_have_their_own_depth() {
    // The far mask drawn after the near one is drawn over it: no depth is
    // shared between masks (painter's order is the caller's).
    let frame = size(64, 48);
    let near = levelled(quad(frame, (9.5, 9.5), (29.5, 29.5), 5.0, true), 1.0);
    let far = levelled(quad(frame, (19.5, 19.5), (39.5, 39.5), -5.0, true), 0.5);
    let mut out = uniform(frame, BACKGROUND);
    draw_one(&near.asset(), &far_proxy(), &ahead(), &mut out).unwrap();
    let near_colour = pixel(&mut out, 15, 15);
    draw_one(&far.asset(), &far_proxy(), &ahead(), &mut out).unwrap();
    let mut far_alone = uniform(frame, BACKGROUND);
    draw_one(&far.asset(), &far_proxy(), &ahead(), &mut far_alone).unwrap();
    let far_colour = pixel(&mut far_alone, 25, 25);
    assert_ne!(near_colour, far_colour);
    assert_eq!(pixel(&mut out, 25, 25), far_colour);
    assert_eq!(pixel(&mut out, 15, 15), near_colour);
}

#[test]
fn coincident_triangles_go_to_the_lower_index() {
    // The quad twice at the same place and depth, the second copy with
    // tilted normals: every sample is a tie, and the first copy shades.
    let frame = size(64, 48);
    let first = quad(frame, (9.5, 9.5), (29.5, 29.5), 0.0, true);
    let mut both = quad(frame, (9.5, 9.5), (29.5, 29.5), 0.0, true);
    both.positions.extend(first.positions.clone());
    both.triangles.extend([[4, 5, 6], [4, 6, 7]]);
    both.normals.extend([[1.0, 0.0, 1.0]; 4]);
    both.tangents.extend([[1.0, 0.0, -1.0]; 4]);
    both.map_coords.extend([[0.5, 0.5]; 4]);
    both.occlusion.extend([1.0; 4]);
    let mut out = uniform(frame, BACKGROUND);
    draw_one(&both.asset(), &far_proxy(), &ahead(), &mut out).unwrap();
    let mut alone = uniform(frame, BACKGROUND);
    draw_one(&first.asset(), &far_proxy(), &ahead(), &mut alone).unwrap();
    let mut tilted = Hand::new(first.positions.clone(), vec![[0, 1, 2], [0, 2, 3]]);
    tilted.normals = vec![[1.0, 0.0, 1.0]; 4];
    tilted.tangents = vec![[1.0, 0.0, -1.0]; 4];
    let mut second = uniform(frame, BACKGROUND);
    draw_one(&tilted.asset(), &far_proxy(), &ahead(), &mut second).unwrap();
    assert_ne!(pixel(&mut second, 20, 20), pixel(&mut alone, 20, 20));
    assert_eq!(bytes(&mut out), bytes(&mut alone));
}

// --- shading and blending ---

#[test]
fn the_shading_sample_is_the_centre_when_drawn_else_the_first_drawn_sub_sample() {
    let frame = size(64, 48);
    let mut hand = quad(frame, (9.5, 9.5), (19.5, 19.5), 0.0, true);
    hand.triangles = vec![[0, 1, 2], [0, 2, 3]];
    let asset = hand.asset();
    let mut slot = MaskSlot::new(&asset);
    let prepared = prepare(&asset, &far_proxy(), &ahead(), frame, RETIRED_X, &mut slot).unwrap();
    let (first, second) = ([0, 2, 1], [0, 3, 2]);
    let centre = [
        Sample::of(1, 20.0),
        Sample::of(0, 20.0),
        Sample::of(0, 20.0),
        Sample::NONE,
        Sample::NONE,
    ];
    let hit = prepared
        .mask
        .resolve_set_up(15, 15, &centre, prepared.set_up)
        .unwrap();
    assert_eq!((hit.vertices, hit.coverage), (second, 2));
    let no_centre = [
        Sample::NONE,
        Sample::NONE,
        Sample::of(0, 20.0),
        Sample::of(1, 20.0),
        Sample::NONE,
    ];
    let hit = prepared
        .mask
        .resolve_set_up(15, 15, &no_centre, prepared.set_up)
        .unwrap();
    assert_eq!((hit.vertices, hit.coverage), (first, 2));
    assert!(
        prepared
            .mask
            .resolve_set_up(15, 15, &[Sample::NONE; 5], prepared.set_up)
            .is_none()
    );
}

/// The design's shading in `f64`, for a fragment with geometric normal
/// `n`, tangent `ex`, camera position `pc`, decoded maps and occlusion,
/// in the base `colour` (linear, B, G, R).
#[expect(clippy::too_many_arguments, reason = "the formula's inputs, named")]
fn reference_shade(
    colour: [f64; 3],
    n: [f64; 3],
    ex: [f64; 3],
    pc: [f64; 3],
    normal_map: [f64; 2],
    fold: f64,
    horizon: [f64; 4],
    albedo: f64,
    occlusion: f64,
    back: bool,
) -> [u8; 3] {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let norm = |v: [f64; 3]| {
        let l = dot(v, v).sqrt() + 1e-9;
        v.map(|c| c / l)
    };
    let light = norm([0.15, 0.7, 0.7]);
    let n = norm(n);
    let view = norm(pc.map(|c| -c));
    let d = dot(ex, n);
    let ex = norm([ex[0] - d * n[0], ex[1] - d * n[1], ex[2] - d * n[2]]);
    let ev = [
        n[1] * ex[2] - n[2] * ex[1],
        n[2] * ex[0] - n[0] * ex[2],
        n[0] * ex[1] - n[1] * ex[0],
    ];
    let [nx, ny] = normal_map;
    let nz = (1.0 - nx * nx - ny * ny).clamp(0.05, 1.0).sqrt();
    let mut np = norm(std::array::from_fn(|i| nx * ex[i] + ny * ev[i] + nz * n[i]));
    let mut alb = 0.64 * albedo;
    if back {
        np = np.map(|v| -v);
        alb *= 0.85;
    }
    let (lx, lv, ln) = (dot(ex, light), dot(ev, light), dot(n, light));
    let q = lx * lx + lv * lv + 1e-9;
    let hz = (lx.max(0.0).powi(2) * horizon[0]
        + (-lx).max(0.0).powi(2) * horizon[1]
        + lv.max(0.0).powi(2) * horizon[2]
        + (-lv).max(0.0).powi(2) * horizon[3])
        / q;
    let vis = ((ln - hz + 0.25) / 0.5).clamp(0.0, 1.0);
    let vis = vis * vis * (3.0 - 2.0 * vis);
    let ao = (1.0 - (1.0 - fold.clamp(0.0, 1.0))) * (1.0 - 0.3 * (1.0 - occlusion));
    let hemi = 1.0 + 0.35 * (1.25 * (0.55 + 0.45 * (0.5 + 0.5 * np[1])) - 1.0);
    let dif = ((dot(np, light) + 0.3) / 1.3).clamp(0.0, 1.0);
    let half = norm(std::array::from_fn(|i| light[i] + view[i]));
    let spec = dot(np, half).clamp(0.0, 1.0).powf(8.0);
    let fuzz = (1.0 - dot(np, view).clamp(0.0, 1.0)).powf(3.0);
    let e = 0.48 * hemi * ao + 0.66 * dif * vis;
    let colour = colour.map(|c| c * alb);
    let luma = 0.0722 * colour[0] + 0.7152 * colour[1] + 0.2126 * colour[2];
    let extra = 0.025 * spec * vis + 0.05 * fuzz * (0.3 + luma);
    colour.map(|c| curve(c * e + extra))
}

/// The tone curve in `f64`: the shoulder, then the sRGB transfer, rounded.
fn curve_value(x: f64) -> f64 {
    let x = x.max(0.0);
    let y = x.min(0.70) + 0.25 * (1.0 - (-(x - 0.70).max(0.0) / 0.25).exp());
    let y = y.clamp(0.0, 1.0);
    let s = if y <= 0.003_130_8 {
        12.92 * y
    } else {
        1.055 * y.powf(1.0 / 2.4) - 0.055
    };
    s * 255.0
}

fn curve(x: f64) -> u8 {
    (curve_value(x) + 0.5).floor() as u8
}

fn close(a: [u8; 4], b: [u8; 3], tolerance: u8) -> bool {
    (0..3).all(|c| a[c].abs_diff(b[c]) <= tolerance)
}

/// A flat patch facing the camera on the frame's centre, as the test
/// masks are built (detail 128, 128, 255; horizon 0; albedo level), in
/// White.
fn flat_reference(level: f64, back: bool) -> [u8; 3] {
    flat_reference_in(white().map(f64::from), level, back)
}

/// [`flat_reference`] in the base `colour` (linear, B, G, R).
fn flat_reference_in(colour: [f64; 3], level: f64, back: bool) -> [u8; 3] {
    let flat = 128.0 / 255.0 * 2.0 - 1.0;
    reference_shade(
        colour,
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, -DEPTH],
        [flat, flat],
        1.0,
        [0.0; 4],
        level,
        1.0,
        back,
    )
}

#[test]
fn a_flat_white_patch_is_drawn_at_the_constant_level() {
    let frame = size(64, 48);
    let hand = quad(frame, (21.5, 13.5), (41.5, 33.5), 0.0, true);
    let asset = hand.asset();
    let mut out = uniform(frame, BACKGROUND);
    draw_one(&asset, &far_proxy(), &ahead(), &mut out).unwrap();
    let drawn = pixel(&mut out, 32, 24);
    let expected = flat_reference(1.0, false);
    assert!(close(drawn, expected, 1), "{drawn:?} {expected:?}");
    assert_eq!(drawn[3], 0xFF);
    // Near white: every channel above 190.
    assert!(drawn[..3].iter().all(|&c| c > 190), "{drawn:?}");
}

#[test]
fn the_level_does_not_depend_on_the_camera_picture() {
    let frame = size(96, 64);
    let data = synthetic(1);
    let asset = data.asset().unwrap();
    let proxy = synthetic_proxy().unwrap();
    let p = pose(IDENTITY, [0.0, 0.0, -14.0], 1.0);
    let mut dark = uniform(frame, [0, 0, 0, 0xFF]);
    let mut bright = pattern(frame);
    draw_one(&asset, &proxy, &p, &mut dark).unwrap();
    draw_one(&asset, &proxy, &p, &mut bright).unwrap();
    let mut slot = MaskSlot::new(&asset);
    let prepared = prepare(&asset, &proxy, &p, frame, RETIRED_X, &mut slot).unwrap();
    let coverage = raster_coverage(&prepared);
    let full = coverage.iter().filter(|&&c| c == 4).count();
    assert!(full > 500, "{full}");
    let (dark, bright) = (bytes(&mut dark), bytes(&mut bright));
    for (i, &c) in coverage.iter().enumerate() {
        if c == 4 {
            assert_eq!(
                dark[4 * i..4 * i + 4],
                bright[4 * i..4 * i + 4],
                "pixel {i}"
            );
        }
    }
}

#[test]
fn back_faces_use_the_flipped_normal_and_darker_albedo() {
    let frame = size(64, 48);
    let back = quad(frame, (21.5, 13.5), (41.5, 33.5), 0.0, false);
    let asset = back.asset();
    let mut out = uniform(frame, BACKGROUND);
    draw_one(&asset, &far_proxy(), &ahead(), &mut out).unwrap();
    let drawn = pixel(&mut out, 32, 24);
    let expected = flat_reference(1.0, true);
    assert!(close(drawn, expected, 1), "{drawn:?} {expected:?}");
    let front = flat_reference(1.0, false);
    assert!(
        (0..3).all(|c| drawn[c] + 10 < front[c]),
        "{drawn:?} {front:?}"
    );
}

// --- the picked colour ---

/// The judged off-white, linear, B, G, R, as `COLOUR` holds it.
const JUDGED: [f64; 3] = [0.854_99, 0.863_16, 0.879_62];
/// 블루 as the app's swatches hold it (R, G, B hex; `garim-app`'s
/// `Swatch::bgr`). Only White is tied to the app, by its test
/// `the_white_swatch_is_the_masks_white`.
const BLUE: u32 = 0x4c7fd6;

fn rgb(hex: u32) -> Bgr {
    Bgr {
        red: (hex >> 16) as u8,
        green: (hex >> 8) as u8,
        blue: hex as u8,
    }
}

/// The sRGB decode, written out here apart from the product's table.
fn decode(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The base colour for `picked` (linear, B, G, R), computed apart from
/// the product: the judged off-white times the ratio of the decodes of
/// the picked value and White's (f9, f8, f7 in B, G, R).
fn base_colour(picked: Bgr) -> [f64; 3] {
    let white = [0xf9, 0xf8, 0xf7];
    let value = [picked.blue, picked.green, picked.red];
    std::array::from_fn(|c| JUDGED[c] * decode(value[c]) / decode(white[c]))
}

#[test]
fn white_maps_to_the_constant_bit_for_bit() {
    assert_eq!(MASK_WHITE, rgb(0xf7f8f9));
    assert_eq!(
        mask_colour(MASK_WHITE).map(f32::to_bits),
        COLOUR.map(f32::to_bits)
    );
}

#[test]
fn the_mapping_is_monotone_and_bounded() {
    let grey = |v: u8| Bgr {
        blue: v,
        green: v,
        red: v,
    };
    for v in 0..u8::MAX {
        let (low, high) = (mask_colour(grey(v)), mask_colour(grey(v + 1)));
        assert!((0..3).all(|c| low[c] <= high[c]), "{v}: {low:?} {high:?}");
    }
    assert_eq!(mask_colour(grey(0)), [0.0; 3]);
    let top = mask_colour(grey(u8::MAX));
    assert!(top.iter().all(|c| c.is_finite()), "{top:?}");
    // The worst case of `tone`'s comment, from the constants: the largest
    // channel at 0xFF (red, about 0.9457), the brightest albedo, the
    // brightest light, sheen and fuzz at their largest.
    let largest = top.iter().copied().fold(0.0_f32, f32::max);
    assert!((largest - 0.9457).abs() < 1e-4, "{largest}");
    let albedo = largest * ALBEDO_MAX * ALBEDO_GAIN;
    let irradiance = AMBIENT * (1.0 + HEMI * 0.25) + DIFFUSE;
    let extra = 0.025 + 0.05 * (0.3 + albedo);
    let shading = albedo * irradiance + extra;
    assert!(shading < X_MAX, "{shading}");
    assert!(largest * CORD_LEVEL < X_MAX);
}

#[test]
fn a_flat_blue_patch_matches_the_reference_shade() {
    let frame = size(64, 48);
    let hand = quad(frame, (21.5, 13.5), (41.5, 33.5), 0.0, true);
    let asset = hand.asset();
    let blue = rgb(BLUE);
    let mut out = uniform(frame, BACKGROUND);
    let look = (mask_colour(blue), RETIRED_X);
    draw_one_coloured(&asset, &far_proxy(), &ahead(), look, &mut out).unwrap();
    let drawn = pixel(&mut out, 32, 24);
    let expected = flat_reference_in(base_colour(blue), 1.0, false);
    assert!(close(drawn, expected, 1), "{drawn:?} {expected:?}");
    // Blue over red by far: an undecoded `v / 255` would put red near 0.3
    // linear instead of about 0.07.
    assert!(drawn[0] > drawn[2] + 100, "{drawn:?}");
}

#[test]
fn a_cord_pixel_at_full_alpha_is_tone_of_colour_times_cord_level() {
    let frame = size(96, 64);
    let mut hand = quad(frame, (80.5, 50.5), (85.5, 55.5), 0.0, true);
    // 15 cm in front of the quad, 5 cm from the camera: a radius of about
    // one pixel, so alpha 1 on the cord's centre line.
    hand.cords = vec![cord_along(frame, 30.0, (10.0, 70.0), 15.0)];
    let blue = rgb(BLUE);
    let mut out = uniform(frame, BACKGROUND);
    draw_one_coloured(
        &hand.asset(),
        &far_proxy(),
        &ahead(),
        (mask_colour(blue), RETIRED_X),
        &mut out,
    )
    .unwrap();
    let level = 0.9 * (0.48 * 1.1 + 0.66 * 0.6);
    let expected = base_colour(blue).map(|c| curve(c * level));
    let drawn = pixel(&mut out, 40, 30);
    assert!(close(drawn, expected, 1), "{drawn:?} {expected:?}");
}

#[test]
fn the_tone_table_equals_the_curve() {
    let mut near_boundary = Vec::new();
    for (i, &entry) in TONE.iter().enumerate() {
        let value = curve_value(i as f64 * f64::from(X_MAX) / (TONE.len() - 1) as f64);
        let exact = (value + 0.5).floor();
        let boundary =
            (value + 0.5 - exact).abs() < 1e-9 || (value + 0.5 - exact - 1.0).abs() < 1e-9;
        if boundary {
            near_boundary.push(i);
            assert!((f64::from(entry) - exact).abs() <= 1.0, "entry {i}");
        } else {
            assert_eq!(f64::from(entry), exact, "entry {i}");
        }
    }
    assert!(near_boundary.is_empty(), "{near_boundary:?}");
    assert_eq!(X_MAX, 1.25);
}

#[test]
fn the_detail_map_decodes_as_the_judged_renderer() {
    // `v / 255 * 2 - 1`, as the prototype renderer decodes: the asset's
    // written zero, 128, reads as +0.0039, not 0 (`MaskMaps`).
    let (detail, horizon, albedo) = ([[128, 128, 0, 0]; 4], [[0; 4]; 4], [0; 4]);
    let maps = MaskMaps::new((2, 2), &detail, &horizon, &albedo, [1.0, 1.0]).unwrap();
    let decoded = texel(&maps, [0.5, 0.5]).normal;
    let judged = 128.0_f32 / 255.0 * 2.0 - 1.0;
    assert_eq!(decoded.map(f32::to_bits), [judged.to_bits(); 2]);
}

#[test]
fn the_tone_table_is_monotone() {
    assert!(TONE.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!((TONE[0], tone(-1.0), tone(f32::NAN)), (0, 0, 0));
    assert_eq!(tone(100.0), TONE[TONE.len() - 1]);
}

// --- the light (the scene light's direction, ADR-0025's amendment) ---

/// The light the drawing used before the scene light: (0.15, 0.7, 0.7)
/// normalised, which the base light reproduces at this value.
const RETIRED_X: f32 = 0.149_812_85;
const RETIRED_LIGHT: [f32; 3] = [0.149_812_85, 0.699_126_64, 0.699_126_64];
/// The test frame of the light's geometry, as the product's camera sees it.
const LIGHT_FRAME: (f32, f32) = (1280.0, 720.0);

/// The base light for `x`, written out: `[x, y, y]` with
/// `y = sqrt((1 - x²) / 2)`.
fn base_light(x: f32) -> [f32; 3] {
    let y = ((1.0 - x * x) / 2.0).sqrt();
    [x, y, y]
}

/// The translation of a head `depth` cm away whose ray passes through the
/// pixel (`px`, `py`) of a 1280 x 720 frame, under the pinhole the pose is
/// solved in (`CAMERA_TAN_HALF_FOV`).
fn head_at(px: f32, py: f32, depth: f32) -> [f32; 3] {
    let (width, height) = LIGHT_FRAME;
    let focal = height / (2.0 * CAMERA_TAN_HALF_FOV);
    [
        (px - width / 2.0) / focal * depth,
        (height / 2.0 - py) / focal * depth,
        -depth,
    ]
}

/// The frame's corners and the middles of its edges, and its centre.
fn edge_points() -> Vec<(f32, f32)> {
    let (w, h) = LIGHT_FRAME;
    let xs = [0.0, w / 2.0, w];
    let ys = [0.0, h / 2.0, h];
    xs.iter()
        .flat_map(|&x| ys.iter().map(move |&y| (x, y)))
        .collect()
}

fn close_to(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
    a.iter().zip(b).all(|(p, q)| (p - q).abs() <= tolerance)
}

#[test]
fn x_0_1498_reproduces_the_old_light_on_the_axis() {
    let old = [0.15, 0.7, 0.7].map(|v: f64| v / 1.0025_f64.sqrt());
    let light = light_for(RETIRED_X, [0.0, 0.0, -50.0]);
    for (new, old) in light.iter().zip(old) {
        assert!((f64::from(*new) - old).abs() < 1e-6, "{light:?}");
    }
    assert!(close_to(light, RETIRED_LIGHT, 1e-6), "{light:?}");
}

#[test]
fn the_light_has_unit_length_over_the_range() {
    for x in [-1.0, -0.25, -0.2, -0.1, 0.0, 0.05, 0.15, 0.25, 1.0] {
        for (px, py) in edge_points() {
            for depth in [15.0, 50.0, 200.0] {
                let light = light_for(x, head_at(px, py, depth));
                let length = dot(light, light).sqrt();
                assert!((length - 1.0).abs() < 1e-5, "{x} ({px}, {py}): {light:?}");
            }
        }
    }
}

#[test]
fn on_the_axis_the_light_is_the_base_light() {
    for x in [-0.25, -0.1, 0.0, 0.1, 0.25] {
        for depth in [10.0, 50.0, 500.0] {
            let light = light_for(x, [0.0, 0.0, -depth]);
            assert!(close_to(light, base_light(x), 1e-7), "{x}: {light:?}");
        }
    }
}

/// At the bottom edge the ray tilts the base light under the floor, so the
/// floor is met there, not only kept.
#[test]
fn the_up_part_never_falls_below_the_floor_at_the_frames_edges() {
    let mut on_the_floor = 0;
    for x in [-0.25, 0.0, 0.25] {
        for (px, py) in edge_points() {
            let light = light_for(x, head_at(px, py, 50.0));
            assert!(light[1] >= KEY_UP - 1e-6, "{x} ({px}, {py}): {light:?}");
            on_the_floor += usize::from(light[1] < KEY_UP + 1e-6);
        }
    }
    assert!(on_the_floor > 0);
}

#[test]
fn a_degenerate_translation_draws_with_the_base_light() {
    for t in [
        [0.0, 0.0, 0.0],
        [f32::NAN, 0.0, -50.0],
        [0.0, f32::INFINITY, -50.0],
        [0.0, 0.0, f32::NEG_INFINITY],
        [f32::MAX, f32::MAX, -f32::MAX],
    ] {
        assert_eq!(light_for(0.2, t), base_light(0.2), "{t:?}");
    }
}

#[test]
fn a_head_at_or_behind_the_camera_plane_gives_the_base_light() {
    for t in [[5.0, 1.0, 0.0], [5.0, -1.0, 10.0], [0.0, 0.0, 30.0]] {
        assert_eq!(light_for(-0.1, t), base_light(-0.1), "{t:?}");
    }
}

/// The rotation's sense, as the measuring build's `light_hook.rs` fixes
/// it: the light turns with the ray, so a head left of the camera's axis
/// is lit more from the picture's right (+x), and one right of it from the
/// left.
#[test]
fn a_head_left_of_the_axis_turns_the_light_toward_plus_x() {
    let left = light_for(0.0, [-10.0, 0.0, -50.0]);
    let right = light_for(0.0, [10.0, 0.0, -50.0]);
    assert!(left[0] > 0.1, "{left:?}");
    assert!(right[0] < -0.1, "{right:?}");
}

/// A value that is not finite, infinities too, is taken as 0 (the design,
/// W1); a finite one beyond the bound as the bound.
#[test]
fn a_non_finite_or_oversized_value_draws_as_its_clamp() {
    let t = [3.0, -2.0, -40.0];
    let max = garim_core::MASK_LIGHT_X_MAX;
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(light_for(value, t), light_for(0.0, t), "{value}");
    }
    assert_eq!(light_for(0.9, t), light_for(max, t));
    assert_eq!(light_for(-3.0, t), light_for(-max, t));
    assert_ne!(light_for(max, t), light_for(0.0, t));
}

/// A head that looks straight at the camera from the thirds of the frame
/// is lit, in its own frame, as one at the centre: the light's sideways
/// part against the face is the base light's, so a value of 0 shades it
/// level. This proves the geometry under the assumed field of view
/// (`CAMERA_TAN_HALF_FOV`) only, not that a real camera has it. The face's
/// rotation is built here apart from the product, from an axis and an
/// angle in `f64` with trigonometry.
#[test]
fn a_head_facing_the_camera_at_the_horizontal_and_vertical_thirds_is_shaded_level() {
    let (w, h) = LIGHT_FRAME;
    let thirds = [w / 3.0, w / 2.0, 2.0 * w / 3.0]
        .iter()
        .flat_map(|&x| [h / 3.0, h / 2.0, 2.0 * h / 3.0].map(|y| (x, y)))
        .collect::<Vec<_>>();
    for x in [0.0, 0.2] {
        for &(px, py) in &thirds {
            let t = head_at(px, py, 50.0);
            let face = facing_the_camera(t);
            let lit = light_for(x, t).map(f64::from);
            let against_face: [f64; 3] =
                std::array::from_fn(|j| (0..3).map(|i| face[i][j] * lit[i]).sum());
            let base = base_light(x).map(f64::from);
            for (a, b) in against_face.iter().zip(base) {
                assert!((a - b).abs() < 1e-5, "({px}, {py}): {against_face:?}");
            }
        }
    }
}

/// The rotation that turns the model's +z (out of the face) toward the
/// camera from a head at `t`: about the axis z × (−t), by the angle
/// between them.
fn facing_the_camera(t: [f32; 3]) -> [[f64; 3]; 3] {
    let t = t.map(f64::from);
    let length = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
    let f = t.map(|v| -v / length);
    let axis = [-f[1], f[0], 0.0];
    let sine = (axis[0] * axis[0] + axis[1] * axis[1]).sqrt();
    if sine == 0.0 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let k = axis.map(|v| v / sine);
    let angle = f[2].acos();
    let (s, c) = angle.sin_cos();
    let cross = [[0.0, -k[2], k[1]], [k[2], 0.0, -k[0]], [-k[1], k[0], 0.0]];
    std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let identity = if i == j { 1.0 } else { 0.0 };
            c * identity + s * cross[i][j] + (1.0 - c) * k[i] * k[j]
        })
    })
}

#[test]
fn mask_edge_over_another_faces_region_blends_with_the_cover_not_the_camera() {
    // `out` holds another face's cover (a marker); an edge pixel of the
    // mask is the blend of the marker and the mask, whatever the camera.
    let frame = size(64, 48);
    let marker = [7, 200, 33, 0xFF];
    let hand = quad(frame, (10.0, 9.5), (20.5, 19.5), 0.0, true);
    let asset = hand.asset();
    let mut out = uniform(frame, marker);
    draw_one(&asset, &far_proxy(), &ahead(), &mut out).unwrap();
    let inside = pixel(&mut out, 15, 15);
    let edge = pixel(&mut out, 10, 15);
    for c in 0..3 {
        let expected = (u16::from(marker[c]) * 2 + u16::from(inside[c]) * 2 + 2) / 4;
        assert!(
            u16::from(edge[c]).abs_diff(expected) <= 1,
            "{edge:?} {inside:?}"
        );
    }
}

/// A cord at canonical depth `z` along row `y` from column `x0` to `x1`.
fn cord_along(frame: FrameSize, y: f64, (x0, x1): (f64, f64), z: f64) -> [[f32; 3]; CORD_POINTS] {
    std::array::from_fn(|n| {
        let x = x0 + (x1 - x0) * n as f64 / (CORD_POINTS - 1) as f64;
        on_pixel(frame, x, y, z)
    })
}

#[test]
fn cords_are_hidden_where_the_mask_or_head_is_in_front() {
    let frame = size(96, 64);
    // Behind the mask: a quad over columns 30..50, a cord 2 cm behind it.
    let mut hand = quad(frame, (29.5, 20.5), (49.5, 40.5), 0.0, true);
    hand.cords = vec![cord_along(frame, 30.0, (10.0, 70.0), -2.0)];
    let with_cord = hand.asset();
    let mut out = uniform(frame, BACKGROUND);
    draw_one(&with_cord, &far_proxy(), &ahead(), &mut out).unwrap();
    let mut alone = uniform(frame, BACKGROUND);
    let bare = quad(frame, (29.5, 20.5), (49.5, 40.5), 0.0, true);
    draw_one(&bare.asset(), &far_proxy(), &ahead(), &mut alone).unwrap();
    assert_ne!(
        pixel(&mut out, 20, 30),
        BACKGROUND,
        "the cord beside the mask"
    );
    assert_ne!(
        pixel(&mut out, 60, 30),
        BACKGROUND,
        "the cord beside the mask"
    );
    for x in 31..49 {
        assert_eq!(
            pixel(&mut out, x, 30),
            pixel(&mut alone, x, 30),
            "column {x}"
        );
    }
    // Behind the head: the proxy covers the cord's left part.
    let mut far_quad = quad(frame, (80.5, 50.5), (85.5, 55.5), 0.0, true);
    far_quad.cords = vec![cord_along(frame, 30.0, (10.0, 70.0), -2.0)];
    let centre = on_pixel(frame, 20.0, 30.0, 0.0);
    let proxy = HeadProxy::new(centre, [0.4, 0.4, 0.4]).unwrap();
    let mut out = uniform(frame, BACKGROUND);
    draw_one(&far_quad.asset(), &proxy, &ahead(), &mut out).unwrap();
    assert_eq!(pixel(&mut out, 20, 30), BACKGROUND, "hidden by the head");
    assert_ne!(pixel(&mut out, 60, 30), BACKGROUND, "not hidden");
}

#[test]
fn a_cord_point_behind_the_near_plane_draws_no_cord_and_does_not_panic() {
    let frame = size(96, 64);
    let mut hand = quad(frame, (29.5, 20.5), (49.5, 40.5), 0.0, true);
    let mut cord = cord_along(frame, 30.0, (10.0, 70.0), -2.0);
    cord[20][2] = 25.0; // 5 cm behind the camera
    hand.cords = vec![cord];
    let mut out = uniform(frame, BACKGROUND);
    draw_one(&hand.asset(), &far_proxy(), &ahead(), &mut out).unwrap();
    assert_eq!(pixel(&mut out, 20, 30), BACKGROUND);
    assert_eq!(pixel(&mut out, 60, 30), BACKGROUND);
}

#[test]
fn no_cord_is_drawn_when_the_mask_is_refused() {
    let frame = size(96, 64);
    let mut hand = quad(frame, (129.5, 20.5), (149.5, 40.5), 0.0, true);
    hand.cords = vec![cord_along(frame, 30.0, (10.0, 70.0), -2.0)];
    let mut out = uniform(frame, BACKGROUND);
    let refused = draw_one(&hand.asset(), &far_proxy(), &ahead(), &mut out);
    assert_eq!(refused, Err(MaskRefused::Outside));
    assert!(bytes(&mut out).chunks(4).all(|px| px == BACKGROUND));
}

#[test]
fn a_failed_draw_leaves_nothing_the_next_frame_reads() {
    let frame = size(96, 64);
    let data = synthetic(1);
    let asset = data.asset().unwrap();
    let proxy = synthetic_proxy().unwrap();
    let first = pose(yaw(0.6), [1.0, 0.0, -13.0], 1.0);
    let second = pose(pitch(-0.3), [-1.0, 0.5, -15.0], 0.9);
    let mut slot = MaskSlot::new(&asset);
    let mut strip = MaskStrip::new(frame).unwrap();
    let mut wrong = uniform(size(95, 64), BACKGROUND);
    let mut used = uniform(frame, BACKGROUND);
    {
        let prepared = prepare(&asset, &proxy, &first, frame, RETIRED_X, &mut slot).unwrap();
        draw_prepared(&prepared, white(), &mut strip, &mut used.frame_mut()).unwrap();
        assert!(draw_prepared(&prepared, white(), &mut strip, &mut wrong.frame_mut()).is_err());
    }
    let mut again = pattern(frame);
    let prepared = prepare(&asset, &proxy, &second, frame, RETIRED_X, &mut slot).unwrap();
    draw_prepared(&prepared, white(), &mut strip, &mut again.frame_mut()).unwrap();
    let mut fresh = pattern(frame);
    draw_one(&asset, &proxy, &second, &mut fresh).unwrap();
    assert_eq!(bytes(&mut again), bytes(&mut fresh));
}

#[test]
fn a_non_finite_or_near_plane_pose_is_refused_by_prepare() {
    let frame = size(96, 64);
    let data = synthetic(1);
    let asset = data.asset().unwrap();
    let proxy = synthetic_proxy().unwrap();
    let mut slot = MaskSlot::new(&asset);
    for refused in [
        pose(IDENTITY, [0.0, 0.0, -0.5], 1.0),
        pose(IDENTITY, [0.0, 0.0, 5.0], 1.0),
        pose(IDENTITY, [1e30, 0.0, -20.0], 1.0),
        pose(IDENTITY, [0.0, 0.0, -20.0], 1e38),
    ] {
        let result = prepare(&asset, &proxy, &refused, frame, RETIRED_X, &mut slot).err();
        assert_eq!(result, Some(MaskRefused::NotPosed));
    }
}

#[test]
fn a_frame_that_does_not_match_the_scratch_is_refused() {
    let frame = size(96, 64);
    let data = synthetic(1);
    let asset = data.asset().unwrap();
    let proxy = synthetic_proxy().unwrap();
    let p = pose(IDENTITY, [0.0, 0.0, -14.0], 1.0);
    let mut slot = MaskSlot::new(&asset);
    let mut strip = MaskStrip::new(frame).unwrap();
    let prepared = prepare(&asset, &proxy, &p, frame, RETIRED_X, &mut slot).unwrap();
    for other in [size(96, 65), size(97, 64)] {
        let mut out = uniform(other, BACKGROUND);
        let before = bytes(&mut out);
        let result = draw_prepared(&prepared, white(), &mut strip, &mut out.frame_mut());
        assert_eq!(result, Err(RETRY));
        assert_eq!(bytes(&mut out), before);
    }
}

#[test]
fn a_strip_of_another_size_is_refused_before_any_write() {
    // The strip was built for another size than the pose was prepared for.
    let frame = size(96, 64);
    let data = synthetic(1);
    let asset = data.asset().unwrap();
    let proxy = synthetic_proxy().unwrap();
    let p = pose(IDENTITY, [0.0, 0.0, -14.0], 1.0);
    let mut slot = MaskSlot::new(&asset);
    let mut strip = MaskStrip::new(size(64, 64)).unwrap();
    let prepared = prepare(&asset, &proxy, &p, frame, RETIRED_X, &mut slot).unwrap();
    let mut out = uniform(frame, BACKGROUND);
    let before = bytes(&mut out);
    let result = draw_prepared(&prepared, white(), &mut strip, &mut out.frame_mut());
    assert_eq!(result, Err(RETRY));
    assert_eq!(bytes(&mut out), before);
}

// --- the either-or of a frame's faces (D5's loop, as a test loop) ---

/// One face: its region, its pose if any, its mask.
struct Face<'a> {
    span: Span,
    pose: Option<FacePose>,
    asset: MaskAsset<'a>,
}

/// The order D5 will follow: every face's mask is prepared first; the
/// faces refused or without a pose get the region's blur, all of them
/// before any mask; then the masks are drawn from far to near, measured as
/// D5 measures it, by the face's region (the smaller area first, the
/// earlier face first on equal areas), never by the pose.
fn cover_faces(
    camera: &Frame<'_>,
    out: &mut FrameMut<'_>,
    proxy: &HeadProxy,
    faces: &[Face<'_>],
) -> Result<(), StageError> {
    let frame = camera.size();
    let mut blur = RegionBlur::new(frame.width() as usize, frame.height() as usize).unwrap();
    let mut strip = MaskStrip::new(frame).unwrap();
    let mut slots: Vec<MaskSlot> = faces.iter().map(|f| MaskSlot::new(&f.asset)).collect();
    let mut prepared = Vec::new();
    for (face, slot) in faces.iter().zip(slots.iter_mut()) {
        let accepted = face
            .pose
            .as_ref()
            .and_then(|p| prepare(&face.asset, proxy, p, frame, RETIRED_X, slot).ok());
        match accepted {
            Some(mask) => prepared.push((mask, face.span.width() * face.span.height())),
            None => {
                let longer = face.span.width().max(face.span.height());
                blur.draw(camera, out, face.span, longer)?;
            }
        }
    }
    // Stable: equal areas keep the faces' order.
    prepared.sort_by_key(|(_, area)| *area);
    for (mask, _) in &prepared {
        draw_prepared(mask, white(), &mut strip, out)?;
    }
    Ok(())
}

fn span(x0: usize, y0: usize, x1: usize, y1: usize) -> Span {
    Span { x0, x1, y0, y1 }
}

/// The region blur of `span` alone over `camera`, written into `out`.
fn blur_alone(camera: &FrameBuffer, out: &mut FrameBuffer, area: Span) {
    let frame = camera.size();
    let mut blur = RegionBlur::new(frame.width() as usize, frame.height() as usize).unwrap();
    let longer = area.width().max(area.height());
    blur.draw(&self::camera(camera), &mut out.frame_mut(), area, longer)
        .unwrap();
}

#[test]
fn mask_draw_follows_cover_policy_when_model_returns_nothing() {
    // No pose for the face, or a pose the geometry refuses: the region is
    // exactly the region's blur, and nothing else is drawn.
    let frame = size(96, 64);
    let input = pattern(frame);
    let data = synthetic(1);
    let proxy = synthetic_proxy().unwrap();
    let area = span(20, 10, 70, 50);
    let mut expected = pattern(frame);
    blur_alone(&input, &mut expected, area);
    for given in [None, Some(pose(IDENTITY, [0.0, 0.0, -0.5], 1.0))] {
        let mut out = pattern(frame);
        let faces = [Face {
            span: area,
            pose: given,
            asset: data.asset().unwrap(),
        }];
        cover_faces(&camera(&input), &mut out.frame_mut(), &proxy, &faces).unwrap();
        assert_eq!(bytes(&mut out), bytes(&mut expected));
    }
}

#[test]
fn a_blur_decided_by_prepare_is_drawn_before_any_mask() {
    // Face 0 is accepted, face 1 refused; face 1's region overlaps face 0's
    // mask, which is drawn over the blur although it comes first.
    let frame = size(96, 64);
    let input = pattern(frame);
    let data = synthetic(1);
    let proxy = synthetic_proxy().unwrap();
    let p = pose(IDENTITY, [0.0, 0.0, -14.0], 1.0);
    let area = span(40, 20, 90, 60);
    let faces = [
        Face {
            span: span(0, 0, 96, 64),
            pose: Some(p),
            asset: data.asset().unwrap(),
        },
        Face {
            span: area,
            pose: None,
            asset: data.asset().unwrap(),
        },
    ];
    let mut out = pattern(frame);
    cover_faces(&camera(&input), &mut out.frame_mut(), &proxy, &faces).unwrap();
    let mut expected = pattern(frame);
    blur_alone(&input, &mut expected, area);
    draw_one(&data.asset().unwrap(), &proxy, &p, &mut expected).unwrap();
    assert_eq!(bytes(&mut out), bytes(&mut expected));
}

#[test]
fn two_overlapping_masks_draw_far_then_near() {
    let frame = size(64, 48);
    let input = pattern(frame);
    let near = levelled(quad(frame, (9.5, 9.5), (29.5, 29.5), 0.0, true), 1.0);
    let far = levelled(quad(frame, (19.5, 19.5), (39.5, 39.5), 0.0, true), 0.5);
    // At 15 and 25 cm the quads cover about columns and rows 2..29 and
    // 22..38, the regions given. The near face is listed first; its larger
    // region still puts it on top.
    let faces = [
        Face {
            span: span(2, 2, 30, 30),
            pose: Some(pose(IDENTITY, [0.0, 0.0, -15.0], 1.0)),
            asset: near.asset(),
        },
        Face {
            span: span(22, 22, 39, 39),
            pose: Some(pose(IDENTITY, [0.0, 0.0, -25.0], 1.0)),
            asset: far.asset(),
        },
    ];
    let mut out = pattern(frame);
    cover_faces(&camera(&input), &mut out.frame_mut(), &far_proxy(), &faces).unwrap();
    let mut near_alone = pattern(frame);
    draw_one(
        &near.asset(),
        &far_proxy(),
        &faces[0].pose.unwrap(),
        &mut near_alone,
    )
    .unwrap();
    let mut far_alone = pattern(frame);
    draw_one(
        &far.asset(),
        &far_proxy(),
        &faces[1].pose.unwrap(),
        &mut far_alone,
    )
    .unwrap();
    let overlap = pixel(&mut out, 25, 25);
    assert_eq!(overlap, pixel(&mut near_alone, 25, 25));
    assert_ne!(overlap, pixel(&mut far_alone, 25, 25));
    assert_eq!(pixel(&mut out, 35, 35), pixel(&mut far_alone, 35, 35));
    // A refused near face is blurred first; the far mask is drawn over its
    // blur where they overlap (nothing is bared).
    let near_blurred = span(5, 5, 32, 32);
    let faces = [
        Face {
            span: near_blurred,
            pose: None,
            asset: near.asset(),
        },
        Face {
            span: span(0, 0, 64, 48),
            pose: faces[1].pose,
            asset: far.asset(),
        },
    ];
    let mut out = pattern(frame);
    cover_faces(&camera(&input), &mut out.frame_mut(), &far_proxy(), &faces).unwrap();
    let mut expected = pattern(frame);
    blur_alone(&input, &mut expected, near_blurred);
    draw_one(
        &far.asset(),
        &far_proxy(),
        &faces[1].pose.unwrap(),
        &mut expected,
    )
    .unwrap();
    assert_eq!(bytes(&mut out), bytes(&mut expected));
}

#[test]
fn the_draw_path_equals_the_query_on_a_fixed_pose_sweep() {
    // 48x32; yaw -65..65 by 15 at two distances and, nearer, pitched;
    // two masks half outside (left, bottom); the nearest pose the
    // geometry accepts. Per pixel, zero tolerance. Without cords, so the
    // area is the mask's own (the cords' widening is tested at the strips).
    let frame = size(48, 32);
    let data = synthetic(1);
    let asset = data.asset_with_cords(&[]).unwrap();
    let proxy = synthetic_proxy().unwrap();
    let mut poses = Vec::new();
    for k in -4_i32..=4 {
        let degrees = 15.0 * f64::from(k)
            + if k.abs() == 4 {
                5.0 * f64::from(k.signum())
            } else {
                0.0
            };
        poses.push(random_pose(degrees, 0.0, 0.0, 0.0, -12.0, 1.0));
        poses.push(random_pose(degrees, 0.0, 0.5, 0.0, -24.0, 1.0));
        poses.push(random_pose(degrees, 20.0, -0.5, 0.5, -16.0, 1.0));
    }
    poses.push(random_pose(10.0, 0.0, -7.0, 0.0, -12.0, 1.0));
    poses.push(random_pose(-10.0, 0.0, 0.0, -5.0, -12.0, 1.0));
    let mut slot = MaskSlot::new(&asset);
    let mut distance = 12.0_f32;
    let mut nearest = None;
    while distance > 0.5 {
        let p = pose(IDENTITY, [0.0, 0.0, -distance], 1.0);
        if prepare(&asset, &proxy, &p, frame, RETIRED_X, &mut slot).is_err() {
            break;
        }
        nearest = Some(p);
        distance *= 0.97;
    }
    poses.push(nearest.unwrap());
    assert_eq!(poses.len(), 30);
    let mut outside = [false; 2];
    for (k, p) in poses.iter().enumerate() {
        let prepared = prepare(&asset, &proxy, p, frame, RETIRED_X, &mut slot).unwrap();
        let area = prepared.area;
        outside[0] |= area.x0 == 0 && area.x1 < 48;
        outside[1] |= area.y1 == 32 && area.y0 > 0;
        // The query walks every triangle per pixel: it is asked inside the
        // drawn area and at every fifth pixel outside it (both zero there).
        let asked = |x: usize, y: usize| {
            ((area.x0..area.x1).contains(&x) && (area.y0..area.y1).contains(&y))
                || (x + y).is_multiple_of(5)
        };
        let query = query_coverage_where(&prepared, asked);
        for (i, (r, q)) in raster_coverage(&prepared).iter().zip(&query).enumerate() {
            if asked(i % 48, i / 48) {
                assert_eq!(r, q, "pose {k}, pixel {i}");
            }
        }
    }
    assert_eq!(outside, [true, true]);
}

/// The dental mask's poses for the real-mesh test: frontal, turned to
/// 65 degrees either way, turned and pitched, half outside to the left and
/// below, and the nearest frontal pose the geometry accepts in `frame`.
fn dental_sweep(shape: &MaskShape, frame: FrameSize) -> Vec<FacePose> {
    let mut poses = vec![
        random_pose(0.0, 0.0, 0.0, 0.0, -30.0, 1.0),
        random_pose(-65.0, 0.0, 0.0, 0.0, -30.0, 1.0),
        random_pose(65.0, 0.0, 0.0, 0.0, -30.0, 1.0),
        random_pose(30.0, 25.0, 1.0, -1.0, -25.0, 1.0),
        random_pose(10.0, 0.0, -16.0, -12.0, -30.0, 1.0),
    ];
    let mut slot = MaskSlot::new(shape.draw());
    let mut distance = 40.0_f32;
    let mut nearest = None;
    while distance > 0.5 {
        let p = pose(IDENTITY, [0.0, 0.0, -distance], 1.0);
        if prepare_mask(shape, &p, frame, RETIRED_X, &mut slot).is_err() {
            break;
        }
        nearest = Some(p);
        distance *= 0.97;
    }
    poses.push(nearest.unwrap());
    poses
}

#[test]
fn the_dental_mask_is_drawn_opaque_exactly_where_the_trust_test_says() {
    // The real mesh through the product's entry (`prepare_mask` on
    // `MaskShape::dental()`, the value `MaskShape::covers` reads), 48x32,
    // zero tolerance. At every pixel full coverage equals `opaque_at`, the
    // trust test's rule (all four sub-samples); the raster's coverage
    // equals the point query's at every seventh pixel (the query walks all
    // 864 triangles per sample, too slow for every pixel in a debug build);
    // and at every 29th pixel `covers` itself, asked with that
    // pixel as all three points, agrees.
    let (opaque_seen, outside) =
        drawn_opaque_exactly_where_the_trust_test_says(&MaskShape::dental().unwrap());
    assert_eq!(outside, [true, true]);
    assert!(opaque_seen > 500, "{opaque_seen}");
}

#[test]
fn the_three_panel_mask_is_drawn_opaque_exactly_where_the_trust_test_says() {
    // The dental test's sweep and checks on `MaskShape::three_panel()`.
    // This mask, narrower than the dental one, is cut by the bottom edge at
    // the sweep's low-left pose but not by the left edge (its area, cords
    // included, does not reach column 0; the dental mask's does). A mask
    // cut by the left edge is checked for it by the 720p raster test's
    // "left" case.
    let (opaque_seen, outside) =
        drawn_opaque_exactly_where_the_trust_test_says(&MaskShape::three_panel().unwrap());
    assert_eq!(outside, [false, true]);
    assert!(opaque_seen > 500, "{opaque_seen}");
}

/// The checks of the tests above on `shape` over `dental_sweep`; panics on
/// the first disagreement and returns the opaque pixels seen and whether a
/// mask was cut by the left and by the bottom edge.
fn drawn_opaque_exactly_where_the_trust_test_says(shape: &MaskShape) -> (usize, [bool; 2]) {
    let frame = size(48, 32);
    let mut slot = MaskSlot::new(shape.draw());
    let centres: Vec<[f32; 2]> = (0..48 * 32)
        .map(|i| [(i % 48) as f32, (i / 48) as f32])
        .collect();
    let mut outside = [false; 2];
    let mut opaque_seen = 0;
    for (k, p) in dental_sweep(shape, frame).iter().enumerate() {
        let prepared = prepare_mask(shape, p, frame, RETIRED_X, &mut slot).unwrap();
        let area = prepared.area;
        outside[0] |= area.x0 == 0 && area.x1 < 48;
        outside[1] |= area.y1 == 32 && area.y0 > 0;
        let asked = |x: usize, y: usize| (x + 48 * y).is_multiple_of(7);
        let raster = raster_coverage(&prepared);
        let query = query_coverage_where(&prepared, asked);
        for (i, (r, q)) in raster.iter().zip(&query).enumerate() {
            if asked(i % 48, i / 48) {
                assert_eq!(r, q, "pose {k}, pixel {i}");
            }
        }
        let mut opaque = vec![false; centres.len()];
        prepared.mask.opaque_at(&centres, &mut opaque);
        for (i, (c, o)) in raster.iter().zip(&opaque).enumerate() {
            assert_eq!(*c == 4, *o, "pose {k}, pixel {i}");
            if i % 29 == 0 {
                let points = MaskTestPoints {
                    nose_tip: centres[i],
                    mouth_right: centres[i],
                    mouth_left: centres[i],
                };
                assert_eq!(shape.covers(p, frame, &points), *o, "pose {k}, pixel {i}");
            }
        }
        opaque_seen += opaque.iter().filter(|&&o| o).count();
    }
    (opaque_seen, outside)
}

/// The 64x64 pixels around `centre`, shifted (not cut) to lie in `frame`.
fn window(frame: FrameSize, centre: [f32; 2]) -> PixelBox {
    let at = |c: f32, side: u32| (c.max(0.0) as usize).clamp(32, side as usize - 32) - 32;
    let (x0, y0) = (at(centre[0], frame.width()), at(centre[1], frame.height()));
    PixelBox {
        x0,
        x1: x0 + 64,
        y0,
        y1: y0 + 64,
    }
}

/// Compares, at every pixel of `window`, each of the raster's five samples
/// (the centre, then the four sub-samples) with `nearest_fragments`' answer
/// at that grid point (triangle, depth bits and facing; none where none),
/// so a wrong fold layer or a tie that reaches the picture is caught, and the
/// raster's coverage with the query's. Returns the pixels drawn fully.
fn compare_raster_with_the_query(prepared: &Prepared<'_, '_>, window: PixelBox) -> usize {
    let mut strip = MaskStrip::new(prepared.size).unwrap();
    let mut opaque = 0;
    for rows in strips(prepared.area, STRIP_ROWS) {
        let Some(seen) = rows.intersect(window) else {
            continue;
        };
        rasterise_strip(prepared, rows, &mut strip.samples);
        let grid: Vec<[i64; 2]> = (seen.y0..seen.y1)
            .flat_map(|y| (seen.x0..seen.x1).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                [[0, 0]]
                    .into_iter()
                    .chain(crate::mask_geometry::SUBSAMPLES)
                    .map(move |[dx, dy]| {
                        [
                            x as i64 * 256 + i64::from(dx),
                            y as i64 * 256 + i64::from(dy),
                        ]
                    })
            })
            .collect();
        let reference = prepared.mask.reference_at(&grid);
        let mut answers = reference.chunks(SAMPLES_PER_PIXEL);
        for y in seen.y0..seen.y1 {
            for x in seen.x0..seen.x1 {
                let expected = answers.next().unwrap();
                let at = ((y - rows.y0) * rows.width() + x - rows.x0) * SAMPLES_PER_PIXEL;
                let raster = &strip.samples[at..at + SAMPLES_PER_PIXEL];
                for (k, (sample, want)) in raster.iter().zip(expected).enumerate() {
                    let got = sample.triangle().map(|t| {
                        let facing = prepared.mask.facing_at(t as usize).unwrap();
                        (t as usize, sample.depth().unwrap().to_bits(), facing)
                    });
                    let want = want.map(|(t, depth, facing, _)| (t, depth.to_bits(), facing));
                    assert_eq!(got, want, "pixel ({x}, {y}), sample {k}");
                }
                let query = expected[1..]
                    .iter()
                    .filter(|f| f.is_some_and(|f| f.3))
                    .count();
                let hit = resolve_pixel(prepared, rows, &mut strip.samples, (x, y)).unwrap();
                let coverage = hit.map_or(0, |hit| usize::from(hit.coverage));
                assert_eq!(coverage, query, "pixel ({x}, {y})");
                opaque += usize::from(coverage == 4);
            }
        }
    }
    opaque
}

#[test]
fn the_dental_raster_equals_the_query_at_720p_near_the_mouth_and_clipped_edges() {
    // At 1280x720, in a 64x64 window: around the projected nose and mouth
    // of a frontal face at 36.5 cm and of one turned 45 degrees at 30 cm;
    // at the right, the top and the left edge of masks that the frame cuts.
    for (k, opaque) in raster_against_the_query_at_720p(&MaskShape::dental().unwrap())
        .iter()
        .enumerate()
    {
        assert!(*opaque > 500, "case {k}: {opaque}");
    }
}

#[test]
fn the_three_panel_raster_equals_the_query_at_720p_near_the_mouth_and_clipped_edges() {
    // The dental test's four cases and checks on `MaskShape::three_panel()`.
    for (k, opaque) in raster_against_the_query_at_720p(&MaskShape::three_panel().unwrap())
        .iter()
        .enumerate()
    {
        assert!(*opaque > 500, "case {k}: {opaque}");
    }
}

/// The checks of the tests above on `shape`; panics on the first
/// disagreement and returns, per case, the pixels drawn fully in the
/// window.
fn raster_against_the_query_at_720p(shape: &MaskShape) -> [usize; 5] {
    let frame = size(1280, 720);
    let mut slot = MaskSlot::new(shape.draw());
    let nose_and_mouth = |p: &FacePose| {
        let at = |q: [f32; 3]| {
            let point = project(crate::mask_geometry::raster::placed(p, q), frame).unwrap();
            [point.x(), point.y()]
        };
        let (nose, mouth) = (
            at([0.0, -1.126_865, 7.475_604]),
            at([0.0, -4.342_621, 4.283_884]),
        );
        [(nose[0] + mouth[0]) / 2.0, (nose[1] + mouth[1]) / 2.0]
    };
    let cases = [
        (random_pose(0.0, 0.0, 0.0, 0.0, -BENCH_NEAR_CM, 1.0), None),
        (random_pose(45.0, 0.0, 0.0, 0.0, -30.0, 1.0), None),
        (random_pose(0.0, 0.0, 27.0, 0.0, -30.0, 1.0), Some("right")),
        (random_pose(0.0, 0.0, 0.0, 17.0, -30.0, 1.0), Some("top")),
        (random_pose(0.0, 0.0, -27.0, 0.0, -30.0, 1.0), Some("left")),
    ];
    let mut opaque = [0; 5];
    for (k, (p, edge)) in cases.iter().enumerate() {
        let prepared = prepare_mask(shape, p, frame, RETIRED_X, &mut slot).unwrap();
        let seen = window(frame, nose_and_mouth(p));
        match edge {
            Some("right") => assert!(
                seen.x1 == 1280 && prepared.area.x1 == 1280,
                "case {k} {seen:?} {:?}",
                prepared.area
            ),
            Some("left") => assert!(
                seen.x0 == 0 && prepared.area.x0 == 0,
                "case {k} {seen:?} {:?}",
                prepared.area
            ),
            Some(_) => assert!(
                seen.y0 == 0 && prepared.area.y0 == 0,
                "case {k} {seen:?} {:?}",
                prepared.area
            ),
            None => {}
        }
        opaque[k] = compare_raster_with_the_query(&prepared, seen);
    }
    opaque
}

#[test]
fn the_dental_mask_at_ordinary_and_bench_poses_is_not_refused_by_the_work_cap() {
    // From 60 cm to the nearest pose the geometry accepts, frontal, turned
    // to 65 degrees and pitched 30 degrees either way, at scales 0.8, 1 and
    // 1.2, at 1280x720 and 640x480; and the poses of the
    // `mask_draw/720p_*_dental` bench rows (benches/cover.rs).
    let accepted = not_refused_by_the_work_cap(&MaskShape::dental().unwrap());
    assert!(accepted > 600, "{accepted}");
}

#[test]
fn the_three_panel_mask_at_ordinary_and_bench_poses_is_not_refused_by_the_work_cap() {
    // The dental test's poses and the bench poses on `MaskShape::three_panel()`.
    let accepted = not_refused_by_the_work_cap(&MaskShape::three_panel().unwrap());
    assert!(accepted > 600, "{accepted}");
}

/// The checks of the tests above on `shape`; panics on the first pose
/// refused for its work and returns how many poses were accepted.
fn not_refused_by_the_work_cap(shape: &MaskShape) -> usize {
    let mut slot = MaskSlot::new(shape.draw());
    let mut accepted = 0;
    let turns = [-65.0_f64, -30.0, 0.0, 30.0, 65.0].map(|yaw| (yaw, 0.0));
    let turns = turns
        .into_iter()
        .chain([(0.0, -30.0), (0.0, 30.0), (30.0, 30.0)]);
    for frame in [size(1280, 720), size(640, 480)] {
        for (yaw_degrees, pitch_degrees) in turns.clone() {
            for scale in [0.8, 1.0, 1.2] {
                let mut distance = 60.0_f32;
                while distance > 0.5 {
                    let p = random_pose(yaw_degrees, pitch_degrees, 0.0, 0.0, -distance, scale);
                    match prepare_mask(shape, &p, frame, RETIRED_X, &mut slot) {
                        Err(MaskRefused::TooMuchWork) => panic!(
                            "refused at {distance} cm, yaw {yaw_degrees}, pitch {pitch_degrees}, scale {scale}"
                        ),
                        Ok(_) => accepted += 1,
                        Err(_) => {}
                    }
                    distance *= 0.9;
                }
            }
        }
    }
    let turned_60 = [
        [0.5, 0.0, 0.866_025_4],
        [0.0, 1.0, 0.0],
        [-0.866_025_4, 0.0, 0.5],
    ];
    let bench = [
        (IDENTITY, [0.0, 0.0, -BENCH_NEAR_CM]),
        (IDENTITY, [-BENCH_APART_CM, 0.0, -BENCH_NEAR_CM]),
        (IDENTITY, [BENCH_APART_CM, 0.0, -BENCH_NEAR_CM]),
        (IDENTITY, [0.0, 0.0, -BENCH_CLOSE_CM]),
        (turned_60, [0.0, 0.0, -BENCH_NEAR_CM]),
    ];
    for (rotation, translation) in bench {
        let p = pose(rotation, translation, 1.0);
        assert!(
            prepare_mask(shape, &p, size(1280, 720), RETIRED_X, &mut slot).is_ok(),
            "{translation:?}"
        );
    }
    accepted
}

#[test]
fn a_draw_writes_nothing_in_row_padding() {
    // Rows 16 bytes wider than the frame, padding set to a marker; masks
    // with cords that reach the right edge.
    let frame = size(64, 48);
    let data = synthetic(1);
    let asset = data.asset().unwrap();
    let proxy = synthetic_proxy().unwrap();
    let stride = 4 * 64 + 16;
    let mut out = FrameBuffer::with_strides(PixelFormat::Bgra8, frame, stride).unwrap();
    out.frame_mut().plane_mut().0.fill(0xEE);
    let mut slot = MaskSlot::new(&asset);
    let mut strip = MaskStrip::new(frame).unwrap();
    let mut drawn = 0;
    for p in [
        pose(IDENTITY, [0.0, 0.0, -14.0], 1.0),
        pose(yaw(0.4), [6.0, 1.0, -12.0], 1.0),
        pose(yaw(-0.6), [-6.0, -1.0, -10.0], 1.0),
    ] {
        let prepared = prepare(&asset, &proxy, &p, frame, RETIRED_X, &mut slot).unwrap();
        drawn += draw_prepared(&prepared, white(), &mut strip, &mut out.frame_mut()).unwrap();
    }
    assert!(drawn > 500, "{drawn}");
    let bytes = bytes(&mut out);
    for (y, row) in bytes.chunks(stride).enumerate() {
        assert!(row[4 * 64..].iter().all(|&b| b == 0xEE), "row {y}");
    }
}

#[test]
fn the_tone_index_is_the_table_entry() {
    for i in [0_usize, 1, 2, 17, 100, 1024, 2047, 3000, 4000, 4094, 4095] {
        let x = i as f32 * X_MAX / 4095.0;
        assert_eq!(tone(x), TONE[i], "entry {i}");
    }
}

// --- the masks' pinholes ---

/// sin and cos of 20 and 40 degrees, as `f32` (the nearest values to the
/// `f64` results), written out so that no trigonometry runs: which pixels
/// lose a sub-sample turns on a pose's last bits, and `f32::sin` and `cos`
/// are documented as of unspecified precision, varying by platform.
const SIN_20: f32 = 0.342_020_15;
const COS_20: f32 = 0.939_692_6;
const SIN_40: f32 = 0.642_787_64;
const COS_40: f32 = 0.766_044_44;
const SIN_10: f32 = 0.173_648_18;
const COS_10: f32 = 0.984_807_7;

/// A turn about the vertical axis (sine, cosine), as `yaw` builds it.
const fn yawed_by((s, c): (f32, f32)) -> [[f32; 3]; 3] {
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

/// A turn about the horizontal axis (sine, cosine), as `pitch` builds it.
const fn pitched_by((s, c): (f32, f32)) -> [[f32; 3]; 3] {
    [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
}

/// Per pixel of `prepared.area`, row by row: whether the rasteriser leaves
/// it with fewer than 4 of its 4 sub-samples (`raster_coverage`, the
/// draw's own walk, with no shading).
fn not_fully_covered(prepared: &Prepared<'_, '_>) -> Vec<bool> {
    let coverage = raster_coverage(prepared);
    let (area, width) = (prepared.area, prepared.size.width() as usize);
    (area.y0..area.y1)
        .flat_map(|y| (area.x0..area.x1).map(move |x| (x, y)))
        .map(|(x, y)| coverage[y * width + x] != 4)
        .collect()
}

/// The same read from the drawn picture: the mask drawn once over black
/// and once over white; a pixel with all four sub-samples drawn is the
/// mask's colour on both, any other differs (by at least 63 levels where 1
/// to 3 are drawn, fully where none is).
fn not_fully_drawn(prepared: &Prepared<'_, '_>) -> Vec<bool> {
    let mut strip = MaskStrip::new(prepared.size).unwrap();
    let mut on_black = uniform(prepared.size, [0, 0, 0, 0xFF]);
    let mut on_white = uniform(prepared.size, [0xFF; 4]);
    draw_prepared(prepared, white(), &mut strip, &mut on_black.frame_mut()).unwrap();
    draw_prepared(prepared, white(), &mut strip, &mut on_white.frame_mut()).unwrap();
    let (area, width) = (prepared.area, prepared.size.width() as usize);
    let (b, w) = (bytes(&mut on_black), bytes(&mut on_white));
    (area.y0..area.y1)
        .flat_map(|y| (area.x0..area.x1).map(move |x| 4 * (y * width + x)))
        .map(|at| b[at..at + 4] != w[at..at + 4])
        .collect()
}

/// The pinholes among `open` (per pixel of `area`, row by row, whether it
/// is not drawn fully), as indices into `open`: such pixels with no
/// 4-connected path of such pixels to the area's border.
fn pinhole_pixels(area: PixelBox, open: &[bool]) -> Vec<usize> {
    let (aw, ah) = (area.width(), area.height());
    let mut reached = vec![false; open.len()];
    let mut stack: Vec<usize> = (0..open.len())
        .filter(|&i| {
            let (x, y) = (i % aw, i / aw);
            open[i] && (x == 0 || y == 0 || x == aw - 1 || y == ah - 1)
        })
        .collect();
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut reached[i], true) {
            continue;
        }
        let (x, y) = (i % aw, i / aw);
        let next = [
            (x > 0).then(|| i - 1),
            (x + 1 < aw).then(|| i + 1),
            (y > 0).then(|| i - aw),
            (y + 1 < ah).then(|| i + aw),
        ];
        stack.extend(
            next.into_iter()
                .flatten()
                .filter(|&j| open[j] && !reached[j]),
        );
    }
    open.iter()
        .zip(&reached)
        .enumerate()
        .filter(|(_, (o, r))| **o && !**r)
        .map(|(i, _)| i)
        .collect()
}

/// How many of `open`'s pixels are pinholes ([`pinhole_pixels`]).
fn pinholes(area: PixelBox, open: &[bool]) -> usize {
    pinhole_pixels(area, open).len()
}

/// The fourteen poses of the pinhole test: the `cover/720p_*_mask_1_face`
/// pose (36.5 cm) and the close face's (16 cm), each frontal, at yaw -40,
/// -20, 20, 40 and pitch -20, 20 degrees.
fn fourteen_poses() -> Vec<FacePose> {
    let turns = [
        IDENTITY,
        yawed_by((-SIN_40, COS_40)),
        yawed_by((-SIN_20, COS_20)),
        yawed_by((SIN_20, COS_20)),
        yawed_by((SIN_40, COS_40)),
        pitched_by((-SIN_20, COS_20)),
        pitched_by((SIN_20, COS_20)),
    ];
    [BENCH_NEAR_CM, BENCH_CLOSE_CM]
        .into_iter()
        .flat_map(|distance| turns.map(|r| pose(r, [0.0, 0.0, -distance], 1.0)))
        .collect()
}

/// `dental_sweep`'s fifth pose at 1280x720: yaw 10 degrees, no pitch, the
/// face 16 cm left of and 12 cm below the camera's axis at 30 cm.
fn fold_pose() -> FacePose {
    pose(yawed_by((SIN_10, COS_10)), [-16.0, -12.0, -30.0], 1.0)
}

/// The three-panel mesh with an EMPTY cord table, built as
/// `MaskShape::three_panel()` builds the shipped one (the dental head
/// proxy): the mask's own raster, with nothing of the cords.
fn three_panel_without_cords() -> MaskShape {
    let proxy = HeadProxy::new(
        crate::dental_mask::HEAD_PROXY_CENTRE,
        crate::dental_mask::HEAD_PROXY_RADII,
    )
    .unwrap();
    MaskShape::new(
        crate::three_panel_mask::asset_with_cords(&[]).unwrap(),
        proxy,
    )
    .unwrap()
}

#[test]
fn the_three_panel_mask_has_no_pinhole_at_fourteen_poses() {
    // At 1280x720. A pixel a mask covers partly at its edge is reached from
    // the border; a pinhole is one inside the drawn mask. Coverage is read
    // from the rasteriser, which
    // `the_fold_pose_is_closed_and_the_lowered_fold_pose_has_one_partly_covered_pixel`
    // checks against the drawn picture.
    let frame = size(1280, 720);
    let shape = MaskShape::three_panel().unwrap();
    let mut slot = MaskSlot::new(shape.draw());
    for (k, p) in fourteen_poses().iter().enumerate() {
        let prepared = prepare_mask(&shape, p, frame, RETIRED_X, &mut slot).unwrap();
        let open = not_fully_covered(&prepared);
        let opaque = open.iter().filter(|o| !**o).count();
        assert!(opaque > 10_000, "pose {k}: {opaque}");
        assert_eq!(pinholes(prepared.area, &open), 0, "pose {k}");
    }
}

#[test]
fn the_dental_mask_has_no_pinhole_at_fourteen_poses() {
    // The three-panel test above on `MaskShape::dental()`: its mesh is one
    // regular grid with no seam, resampled to kept grid lines.
    let frame = size(1280, 720);
    let shape = MaskShape::dental().unwrap();
    let mut slot = MaskSlot::new(shape.draw());
    for (k, p) in fourteen_poses().iter().enumerate() {
        let prepared = prepare_mask(&shape, p, frame, RETIRED_X, &mut slot).unwrap();
        let open = not_fully_covered(&prepared);
        let opaque = open.iter().filter(|o| !**o).count();
        assert!(opaque > 10_000, "pose {k}: {opaque}");
        assert_eq!(pinholes(prepared.area, &open), 0, "pose {k}");
    }
}

/// `fold_pose` with the face 0.97 cm lower, the height by which the
/// generator's `FRONT_Y` raises the mask's seat (its dated row in
/// `assets/covers/health-mask/SOURCES.md`): the mask lies cut by the
/// frame's bottom edge, where the fold between the middle and the upper
/// panel can open.
fn lowered_fold_pose() -> FacePose {
    pose(
        yawed_by((SIN_10, COS_10)),
        [-16.0, -12.0 - 0.97, -30.0],
        1.0,
    )
}

/// The canonical face's 468 positions (cm), read from the `.pbtxt` as
/// `three_panel_mask/tests.rs` reads them (five numbers per
/// `vertex_buffer` entry: x, y, z, u, v).
fn canonical_face() -> Vec<[f32; 3]> {
    let text = std::str::from_utf8(include_bytes!(
        "../../../../assets/covers/health-mask/geometry_pipeline_metadata_landmarks.pbtxt"
    ))
    .unwrap();
    let numbers: Vec<f32> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("vertex_buffer:"))
        .map(|v| v.trim().parse().unwrap())
        .collect();
    assert_eq!(numbers.len(), 468 * 5);
    numbers
        .as_chunks::<5>()
        .0
        .iter()
        .map(|v| [v[0], v[1], v[2]])
        .collect()
}

/// The landmarks the second shape's ray check names (352, 123 at the
/// cheeks; 171, 396 at the jaw), the lips' middle points (17, 14, 0) and
/// the chin's (152, 148, 377, 175, 199): none may show inside the drawn
/// mask (`three_panel_mask/tests.rs` checks them on the canonical face).
/// Checked at the poses of the slivers' sweep and at the lowered fold
/// pose, the poses with pixels inside the mask left partly covered; at
/// `fourteen_poses` the pinhole test finds no such pixel at all, so none
/// can be a landmark's.
const TWELVE_LANDMARKS: [usize; 12] = [352, 123, 171, 396, 17, 14, 0, 152, 148, 377, 175, 199];

/// The pixel `face[id]` lands on at `p` in `frame`, rounded; `None` off the
/// frame or behind the near plane.
fn landmark_pixel(face: &[[f32; 3]], id: usize, p: &FacePose, frame: FrameSize) -> Option<usize> {
    let (r, t, s, q) = (p.rotation(), p.translation_cm(), p.scale(), face[id]);
    let placed = [0, 1, 2].map(|i| s * (r[i][0] * q[0] + r[i][1] * q[1] + r[i][2] * q[2]) + t[i]);
    let at = project(placed, frame)?;
    let (x, y) = (at.x().round(), at.y().round());
    let (w, h) = (frame.width() as f32, frame.height() as f32);
    ((0.0..w).contains(&x) && (0.0..h).contains(&y))
        .then(|| y as usize * frame.width() as usize + x as usize)
}

/// What the drawn mask leaves inside its outline at a pose.
#[derive(Debug)]
struct Inside {
    /// The pixels inside the drawn mask (the pinholes of
    /// [`not_fully_covered`]) left partly covered, and of them bare.
    counts: (usize, usize),
    /// The bare ones, as (x, y).
    bare: Vec<(usize, usize)>,
    /// The ones of [`TWELVE_LANDMARKS`] whose pixel is such a pinhole.
    landmarks: Vec<usize>,
}

/// [`Inside`] at `p`, 1280x720, counted on the RASTER of the shipped shape
/// (with its cords), asserted equal over the whole frame to the raster of
/// the same mesh without cords: the cords are no part of the mask's
/// coverage.
fn inside_not_fully_covered(p: &FacePose) -> Inside {
    let frame = size(1280, 720);
    let shape = MaskShape::three_panel().unwrap();
    let bare = three_panel_without_cords();
    let (mut slot, mut bare_slot) = (MaskSlot::new(shape.draw()), MaskSlot::new(bare.draw()));
    let prepared = prepare_mask(&shape, p, frame, RETIRED_X, &mut slot).unwrap();
    let without = prepare_mask(&bare, p, frame, RETIRED_X, &mut bare_slot).unwrap();
    let coverage = raster_coverage(&prepared);
    assert!(
        coverage == raster_coverage(&without),
        "the cords changed the raster"
    );
    let area = prepared.area;
    let holes: Vec<usize> = pinhole_pixels(area, &not_fully_covered(&prepared))
        .into_iter()
        .map(|i| (area.y0 + i / area.width()) * 1280 + area.x0 + i % area.width())
        .collect();
    let bare_pixels: Vec<(usize, usize)> = holes
        .iter()
        .filter(|&&i| coverage[i] == 0)
        .map(|&i| (i % 1280, i / 1280))
        .collect();
    let face = canonical_face();
    let landmarks = TWELVE_LANDMARKS
        .into_iter()
        .filter(|&id| landmark_pixel(&face, id, p, frame).is_some_and(|i| holes.contains(&i)))
        .collect();
    Inside {
        counts: (holes.len(), bare_pixels.len()),
        bare: bare_pixels,
        landmarks,
    }
}

#[test]
fn the_fold_pose_is_closed_and_the_lowered_fold_pose_has_one_partly_covered_pixel() {
    // At `fold_pose` the mask lies in the left half of the frame, cut by
    // its bottom edge, where the fold between the middle and the upper
    // panel can open. With the seat of 2026-12-18 no pixel inside the mask
    // is left partly covered there; at `lowered_fold_pose` one is, none
    // bare. Pinned exactly, so a change of the mesh or the raster that
    // moves them is seen (ADR-0025, its limits, and its amendment of
    // 2026-12-18).
    let frame = size(1280, 720);
    let bare = three_panel_without_cords();
    let mut slot = MaskSlot::new(bare.draw());
    let without = prepare_mask(&bare, &fold_pose(), frame, RETIRED_X, &mut slot).unwrap();
    let area = without.area;
    assert!(area.y1 == 720 && area.y0 > 0 && area.x1 <= 640, "{area:?}");
    // The direct reading against the double draw, on the shape WITHOUT
    // cords and its own `prepared`: a cord pixel drawn at full alpha
    // outside the mask is "fully drawn" but not "covered by the mask".
    assert_eq!(not_fully_covered(&without), not_fully_drawn(&without));
    assert_eq!(inside_not_fully_covered(&fold_pose()).counts, (0, 0));
    let lowered = inside_not_fully_covered(&lowered_fold_pose());
    assert_eq!(lowered.counts, (1, 0));
    assert!(lowered.landmarks.is_empty(), "{lowered:?}");
}

/// One pose of [`SLIVER_SWEEP`]: the face's distance (cm), its yaw as
/// (sine, cosine), and the pinned (partly covered, bare) pixels inside the
/// drawn mask.
type SweepPose = (f32, (f32, f32), (usize, usize));

/// The sweep of the slivers' test: a frontal face from 9 to 16 cm in steps
/// of 0.5 cm (poses 0 to 14), then the face at 10 cm turned by yaw -20,
/// -10, 10 and 20 degrees (15 to 18), at 1280x720 with the test camera; and
/// at each, the pixels inside the drawn mask left (partly covered, bare).
/// Measured on 2026-12-18: at 10 cm (pose 2) 81, of them 35 bare, in two
/// slivers where the side edge meets the upper panel (x 200 to 204 and
/// 1076 to 1080, y 484 to 497); at 10.5 cm (pose 3) 4, none bare, in one
/// row; none elsewhere.
const SLIVER_SWEEP: [SweepPose; 19] = [
    (9.0, (0.0, 1.0), (0, 0)),
    (9.5, (0.0, 1.0), (0, 0)),
    (10.0, (0.0, 1.0), (81, 35)),
    (10.5, (0.0, 1.0), (4, 0)),
    (11.0, (0.0, 1.0), (0, 0)),
    (11.5, (0.0, 1.0), (0, 0)),
    (12.0, (0.0, 1.0), (0, 0)),
    (12.5, (0.0, 1.0), (0, 0)),
    (13.0, (0.0, 1.0), (0, 0)),
    (13.5, (0.0, 1.0), (0, 0)),
    (14.0, (0.0, 1.0), (0, 0)),
    (14.5, (0.0, 1.0), (0, 0)),
    (15.0, (0.0, 1.0), (0, 0)),
    (15.5, (0.0, 1.0), (0, 0)),
    (16.0, (0.0, 1.0), (0, 0)),
    (10.0, (-SIN_20, COS_20), (0, 0)),
    (10.0, (-SIN_10, COS_10), (0, 0)),
    (10.0, (SIN_10, COS_10), (0, 0)),
    (10.0, (SIN_20, COS_20), (0, 0)),
];

/// Asserts [`inside_not_fully_covered`] at the poses `range` of
/// [`SLIVER_SWEEP`] equal to their pinned counts. This is the stated
/// limit of the second shape: the slivers at 10 cm were approved by the
/// maintainer from the picture of them ("10cm 틈은 받아들일게",
/// 2026-12-18) and the four pixels at 10.5 cm when asked about them
/// alone ("응 받아들임", the same day); a regeneration that adds either
/// fails here.
fn slivers_are_as_pinned(range: std::ops::Range<usize>) {
    for k in range {
        let (distance, turn, pinned) = SLIVER_SWEEP[k];
        let p = pose(yawed_by(turn), [0.0, 0.0, -distance], 1.0);
        let inside = inside_not_fully_covered(&p);
        assert_eq!(inside.counts, pinned, "sweep pose {k}");
        assert!(inside.landmarks.is_empty(), "sweep pose {k}: {inside:?}");
        if k == SLIVERS_POSE {
            assert_slivers_where_measured(&inside.bare);
        }
    }
}

/// The sweep pose of the slivers: the frontal face at 10 cm.
const SLIVERS_POSE: usize = 2;

/// The bare pixels at [`SLIVERS_POSE`] lie in the two slivers measured on
/// 2026-12-18: left of the frame's centre within x 200 to 204, right of it
/// within x 1076 to 1080, both within y 484 to 497.
fn assert_slivers_where_measured(bare: &[(usize, usize)]) {
    for &(x, y) in bare {
        let in_x = if x < 640 {
            (200..=204).contains(&x)
        } else {
            (1076..=1080).contains(&x)
        };
        assert!(in_x && (484..=497).contains(&y), "bare pixel ({x}, {y})");
    }
}

// The sweep in parts of about two poses (about 4 s a pose in a debug build).

#[test]
fn the_slivers_at_ten_centimetres_are_the_only_bare_pixels_at_9_and_9_5_cm() {
    slivers_are_as_pinned(0..2);
}

#[test]
fn the_slivers_at_ten_centimetres_are_the_only_bare_pixels_at_10_and_10_5_cm() {
    slivers_are_as_pinned(2..4);
}

#[test]
fn the_slivers_at_ten_centimetres_are_the_only_bare_pixels_at_11_and_11_5_cm() {
    slivers_are_as_pinned(4..6);
}

#[test]
fn the_slivers_at_ten_centimetres_are_the_only_bare_pixels_at_12_and_12_5_cm() {
    slivers_are_as_pinned(6..8);
}

#[test]
fn the_slivers_at_ten_centimetres_are_the_only_bare_pixels_at_13_and_13_5_cm() {
    slivers_are_as_pinned(8..10);
}

#[test]
fn the_slivers_at_ten_centimetres_are_the_only_bare_pixels_at_14_and_14_5_cm() {
    slivers_are_as_pinned(10..12);
}

#[test]
fn the_slivers_at_ten_centimetres_are_the_only_bare_pixels_at_15_15_5_and_16_cm() {
    slivers_are_as_pinned(12..15);
}

#[test]
fn the_slivers_at_ten_centimetres_are_the_only_bare_pixels_at_yaw_minus_20_and_minus_10() {
    slivers_are_as_pinned(15..17);
}

#[test]
fn the_slivers_at_ten_centimetres_are_the_only_bare_pixels_at_yaw_10_and_20() {
    slivers_are_as_pinned(17..19);
}

/// Draws the shipped three-panel shape and the same mesh without cords
/// (`three_panel_without_cords`) in White on black (far from the cord's
/// light grey, White times `CORD_LEVEL`) at each of `poses`, 1280x720, and
/// asserts that the two shapes' full-frame rasters are equal, that every
/// pixel the mask's raster covers, fully or partly, is the
/// same in both pictures (a cord behind any fragment of the mask is hidden,
/// its outline included), and that outside the raster at least
/// `at_least[k]` pixels differ, so that the test cannot pass with no cord
/// drawn. At the close pitch -20 pose the floor is 0 (the cords lie wholly
/// behind the mask there), so that part tests only that no pixel the mask
/// covers is changed by a cord. Returns, per pose, the pixels outside the
/// raster that differ.
fn cords_take_no_pixel_from_the_mask(poses: &[FacePose], at_least: &[usize]) -> Vec<usize> {
    let frame = size(1280, 720);
    let shape = MaskShape::three_panel().unwrap();
    let bare = three_panel_without_cords();
    let (mut slot, mut bare_slot) = (MaskSlot::new(shape.draw()), MaskSlot::new(bare.draw()));
    let mut strip = MaskStrip::new(frame).unwrap();
    let mut counted = Vec::new();
    for (k, p) in poses.iter().enumerate() {
        let mut with = uniform(frame, [0, 0, 0, 0xFF]);
        let mut without = uniform(frame, [0, 0, 0, 0xFF]);
        let prepared = prepare_mask(&shape, p, frame, RETIRED_X, &mut slot).unwrap();
        draw_prepared(&prepared, white(), &mut strip, &mut with.frame_mut()).unwrap();
        let bare_prepared = prepare_mask(&bare, p, frame, RETIRED_X, &mut bare_slot).unwrap();
        draw_prepared(
            &bare_prepared,
            white(),
            &mut strip,
            &mut without.frame_mut(),
        )
        .unwrap();
        let coverage = raster_coverage(&bare_prepared);
        // The cords add no raster coverage, so every pixel that differs
        // outside it below is a cord's.
        assert!(
            raster_coverage(&prepared) == coverage,
            "pose {k}: the cords changed the raster"
        );
        let (a, b) = (bytes(&mut with), bytes(&mut without));
        let mut cord_pixels = 0;
        for (i, c) in coverage.iter().enumerate() {
            let same = a[4 * i..4 * i + 4] == b[4 * i..4 * i + 4];
            if *c > 0 {
                assert!(same, "pose {k}: pixel {i} (coverage {c}) changed by a cord");
            } else if !same {
                cord_pixels += 1;
            }
        }
        assert!(
            cord_pixels >= at_least[k],
            "pose {k}: {cord_pixels} cord pixels"
        );
        counted.push(cord_pixels);
    }
    counted
}

// The guards of the tests below: per pose, half (rounded down) the pixels
// outside the raster at which a cord is drawn, as measured on 2026-12-18
// on the committed mesh (near: 382, 696, 549, 548, 697, 89, 825; close:
// 1404, 3441, 1003, 1004, 3443, 0, 2664; fold: 1127). Two poses draw
// little of the cords: with the chin raised 20 degrees (pitch -20), at
// 36.5 cm only stubs of the cords show beside the mask (89 pixels), and at
// 16 cm the cords lie wholly behind it (0), so there the test keeps only
// its other check, that no pixel the mask covers is changed by a cord
// (shown to the maintainer with the pose pictures on 2026-12-18).
const NEAR_CORD_PIXELS: [usize; 7] = [191, 348, 274, 274, 348, 44, 412];
const CLOSE_CORD_PIXELS: [usize; 7] = [702, 1720, 501, 502, 1721, 0, 1332];
const FOLD_CORD_PIXELS: [usize; 1] = [563];

/// `cords_take_no_pixel_from_the_mask` at `fourteen_poses()[k]` alone, with
/// its guard `floor`. The near poses and the close yaw 40 and pitches are
/// one test each, so that a failing pose is named by its test and each stays
/// a few seconds in a debug build.
fn cords_take_no_pixel_from_the_mask_at(k: usize, floor: usize) {
    cords_take_no_pixel_from_the_mask(&fourteen_poses()[k..=k], &[floor]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_near_frontal_pose() {
    // `fourteen_poses` 0 to 6 are the near poses (36.5 cm).
    cords_take_no_pixel_from_the_mask_at(0, NEAR_CORD_PIXELS[0]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_near_yaw_minus_40() {
    cords_take_no_pixel_from_the_mask_at(1, NEAR_CORD_PIXELS[1]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_near_yaw_minus_20() {
    cords_take_no_pixel_from_the_mask_at(2, NEAR_CORD_PIXELS[2]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_near_yaw_20() {
    cords_take_no_pixel_from_the_mask_at(3, NEAR_CORD_PIXELS[3]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_near_yaw_40() {
    cords_take_no_pixel_from_the_mask_at(4, NEAR_CORD_PIXELS[4]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_near_pitch_minus_20() {
    cords_take_no_pixel_from_the_mask_at(5, NEAR_CORD_PIXELS[5]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_near_pitch_20() {
    cords_take_no_pixel_from_the_mask_at(6, NEAR_CORD_PIXELS[6]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_close_frontal_and_three_yaws() {
    // `fourteen_poses` 7 to 10 (16 cm): frontal, yaw -40, -20 and 20, one
    // test of about 13 s in a debug build (two shaded 720p draws per pose);
    // the other three close poses are one test each.
    cords_take_no_pixel_from_the_mask(&fourteen_poses()[7..11], &CLOSE_CORD_PIXELS[..4]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_close_yaw_40() {
    // `fourteen_poses` 11 to 13 are the close yaw 40, pitch -20 and 20.
    cords_take_no_pixel_from_the_mask_at(11, CLOSE_CORD_PIXELS[4]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_close_pitch_minus_20() {
    cords_take_no_pixel_from_the_mask_at(12, CLOSE_CORD_PIXELS[5]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_close_pitch_20() {
    cords_take_no_pixel_from_the_mask_at(13, CLOSE_CORD_PIXELS[6]);
}

#[test]
fn the_cords_take_no_pixel_from_the_mask_at_the_fold_pose() {
    cords_take_no_pixel_from_the_mask(&[fold_pose()], &FOLD_CORD_PIXELS);
}

// --- the dental mask's cords where they meet the mask ---

/// sin 45 = cos 45 as `f32` (the nearest value to the `f64` result).
const SIN_45: f32 = 0.707_106_77;

/// The poses of the dental cords' test: `fourteen_poses`, then the face at
/// 36.5 cm turned 45 and 90 degrees.
fn dental_cord_poses() -> Vec<FacePose> {
    let mut poses = fourteen_poses();
    for turn in [yawed_by((SIN_45, SIN_45)), yawed_by((1.0, 0.0))] {
        poses.push(pose(turn, [0.0, 0.0, -BENCH_NEAR_CM], 1.0));
    }
    poses
}

/// The dental mesh with `cords` as its cord table, built as
/// `MaskShape::dental()` builds the shipped one.
fn dental_with_cords(cords: &'static [[[f32; 3]; CORD_POINTS]]) -> MaskShape {
    let proxy = HeadProxy::new(
        crate::dental_mask::HEAD_PROXY_CENTRE,
        crate::dental_mask::HEAD_PROXY_RADII,
    )
    .unwrap();
    MaskShape::new(crate::dental_mask::asset_with_cords(cords).unwrap(), proxy).unwrap()
}

/// The dental mesh with the cord table `cords` drawn in White on black at
/// `p`, 1280x720, as bytes.
fn dental_drawn_on_black(cords: &'static [[[f32; 3]; CORD_POINTS]], p: &FacePose) -> Vec<u8> {
    let frame = size(1280, 720);
    let shape = dental_with_cords(cords);
    let mut slot = MaskSlot::new(shape.draw());
    let mut strip = MaskStrip::new(frame).unwrap();
    let mut out = uniform(frame, [0, 0, 0, 0xFF]);
    let prepared = prepare_mask(&shape, p, frame, RETIRED_X, &mut slot).unwrap();
    draw_prepared(&prepared, white(), &mut strip, &mut out.frame_mut()).unwrap();
    bytes(&mut out)
}

/// The gap between the pixels `cord` names (indices into a frame `width`
/// wide, none of them covered) and the mask: the smallest Chebyshev
/// distance from one of them to a pixel whose `coverage` is above 0, minus 1.
/// Searched ring by ring outward from all of them at once, so a cord that
/// touches the mask costs one ring; `None` if no pixel is covered or `cord`
/// is empty.
fn gap_to_the_mask(coverage: &[u8], width: usize, cord: &[usize]) -> Option<u32> {
    let height = coverage.len() / width;
    let covered = |x: usize, y: usize| coverage[y * width + x] > 0;
    (1..width.max(height)).find_map(|r| {
        let touches = cord.iter().any(|&i| {
            let (x, y) = (i % width, i / width);
            let (x0, x1) = (x.saturating_sub(r), (x + r).min(width - 1));
            let (y0, y1) = (y.saturating_sub(r), (y + r).min(height - 1));
            (y0..=y1).any(|yy| {
                (x0..=x1).any(|xx| (xx.abs_diff(x) == r || yy.abs_diff(y) == r) && covered(xx, yy))
            })
        });
        touches.then(|| u32::try_from(r - 1).unwrap())
    })
}

/// What the dental cords' test measures at one pose.
#[derive(Debug)]
struct CordFigures {
    /// The pixels (x, y) the mask's raster covers, fully or partly, that the
    /// shape with all its cords draws otherwise than the shape with none: a
    /// cord drawn over the cloth.
    over_the_cloth: Vec<(usize, usize)>,
    /// Per cord, the gap where it meets the outline: of the pixels with
    /// raster coverage 0 that the shape with that cord alone draws otherwise
    /// than the shape with none, the smallest Chebyshev distance to a pixel
    /// with coverage above 0, minus 1 (0 when the cord touches the mask);
    /// `None` when the cord draws no such pixel.
    gaps: [Option<u32>; 4],
}

/// The dental shape drawn at `p` with all its cords, with none and with each
/// cord alone (six draws), compared as [`CordFigures`] says.
fn dental_cord_figures(p: &FacePose) -> CordFigures {
    let cords = &crate::dental_mask::CORDS;
    let tables: [&'static [[[f32; 3]; CORD_POINTS]]; 6] = [
        &[],
        cords,
        &cords[0..1],
        &cords[1..2],
        &cords[2..3],
        &cords[3..4],
    ];
    // The six shaded draws run side by side: at the close poses each takes
    // seconds in a debug build.
    let (coverage, pictures) = std::thread::scope(|scope| {
        let draws = tables.map(|table| scope.spawn(move || dental_drawn_on_black(table, p)));
        let bare = dental_with_cords(&[]);
        let mut slot = MaskSlot::new(bare.draw());
        let prepared = prepare_mask(&bare, p, size(1280, 720), RETIRED_X, &mut slot).unwrap();
        (
            raster_coverage(&prepared),
            draws.map(|draw| draw.join().unwrap()),
        )
    });
    let [none, all, alone @ ..] = &pictures;
    let differs = |picture: &[u8], i: usize| picture[4 * i..4 * i + 4] != none[4 * i..4 * i + 4];
    let over_the_cloth = (0..coverage.len())
        .filter(|&i| coverage[i] > 0 && differs(all, i))
        .map(|i| (i % 1280, i / 1280))
        .collect();
    let gaps = alone.each_ref().map(|picture| {
        let cord: Vec<usize> = (0..coverage.len())
            .filter(|&i| coverage[i] == 0 && differs(picture, i))
            .collect();
        gap_to_the_mask(&coverage, 1280, &cord)
    });
    CordFigures {
        over_the_cloth,
        gaps,
    }
}

/// Measures `dental_cord_poses` from `first` on, one per entry of `today`,
/// and asserts, first, what `TAB_BEHIND` (`tools/maskgen.py`) was chosen
/// for: no cord pixel over the cloth and every cord drawn beside the mask
/// touching it (gap 0), at every pose. Then, as the record of the earlier
/// mesh, that each is no worse than `today`'s (cord pixels over the
/// cloth, then per cord its gap); a cord no longer drawn where it was fails
/// too, unless `DENTAL_CORDS_NOW_HIDDEN` lists it with at most
/// `HIDDEN_CORD_ALLOWANCE` pixels drawn today. A cord now drawn beside the
/// mask at a pose where today it was hidden (the resampled outline is
/// slightly smaller, so a little more of a cord shows beside it) passes when
/// it touches the mask, gap 0; its pixels over the cloth count in the first
/// figure. Every message carries the figures of all the poses measured.
fn assert_dental_cords_no_worse(first: usize, today: &[(usize, [Option<u32>; 4])]) {
    let poses = dental_cord_poses();
    let measured: Vec<CordFigures> = poses[first..first + today.len()]
        .iter()
        .map(dental_cord_figures)
        .collect();
    let all: Vec<_> = measured
        .iter()
        .map(|m| (m.over_the_cloth.len(), m.gaps))
        .collect();
    for (j, (m, (over, gaps))) in measured.iter().zip(today).enumerate() {
        let k = first + j;
        assert!(
            m.over_the_cloth.is_empty(),
            "pose {k}: cord pixels over the cloth at {:?}; measured {all:?}",
            m.over_the_cloth
        );
        for (c, gap) in m.gaps.iter().enumerate() {
            assert!(
                gap.is_none_or(|g| g == 0),
                "pose {k}, cord {c}: gap {gap:?}; measured {all:?}"
            );
        }
        assert!(
            m.over_the_cloth.len() <= *over,
            "pose {k}: over the cloth at {:?} (today {over}); measured {all:?}",
            m.over_the_cloth
        );
        for (c, (now, was)) in m.gaps.iter().zip(gaps).enumerate() {
            match (now, was) {
                (None, None) => {}
                (Some(now), Some(was)) => assert!(
                    now <= was,
                    "pose {k}, cord {c}: gap {now} (today {was}); measured {all:?}"
                ),
                (Some(now), None) => assert!(
                    *now == 0,
                    "pose {k}, cord {c}: gap {now} (today not drawn); measured {all:?}"
                ),
                (None, Some(_)) if hidden_within_allowance(k, c) => {}
                (None, Some(_)) => {
                    panic!("pose {k}, cord {c}: {now:?} (today {was:?}); measured {all:?}")
                }
            }
        }
    }
}

// The cords the shipped asset no longer draws outside the mask at a pose
// where the asset of 2,415 vertices drew them, as (pose, cord, the pixels
// that cord alone drew outside the mask's raster then), measured on
// 2026-12-13. At pose 5 (36.5 cm, pitch -20) cord 1 (+x upper) drew 2
// pixels and is now hidden; cord 3 (-x upper) drew 0 then and is hidden
// now too. The tabs lie 0.25 cm behind the sheet (`TAB_BEHIND` in
// `tools/maskgen.py`), against 0.1 on the earlier mesh, so a cord is
// hidden a moment earlier as the head bows.
const DENTAL_CORDS_NOW_HIDDEN: [(usize, usize, usize); 1] = [(5, 1, 2)];
/// The most pixels a cord may have drawn outside the mask at a pose for its
/// vanishing there to pass: the count measured at pose 5.
const HIDDEN_CORD_ALLOWANCE: usize = 2;

/// Whether cord `cord`, no longer drawn outside the mask at pose `pose`, is
/// listed in `DENTAL_CORDS_NOW_HIDDEN` with at most `HIDDEN_CORD_ALLOWANCE`
/// pixels drawn there before; a cord not listed showed an unmeasured count
/// and fails.
fn hidden_within_allowance(pose: usize, cord: usize) -> bool {
    DENTAL_CORDS_NOW_HIDDEN
        .iter()
        .any(|&(p, c, pixels)| (p, c) == (pose, cord) && pixels <= HIDDEN_CORD_ALLOWANCE)
}

// The figures of the dental mesh of 2,415 vertices and 4,624 triangles (the
// full computed grid, before the resampling), measured on 2026-12-13, per
// pose of `dental_cord_poses`: the cord pixels over the cloth, then the gap
// of each cord in the order of `CORDS` (+x lower, +x upper, -x lower, -x
// upper; `None` where that cord draws no pixel outside the mask's raster).
const DENTAL_CORDS_TODAY: [(usize, [Option<u32>; 4]); 16] = {
    const C: Option<u32> = Some(0);
    const N: Option<u32> = None;
    [
        (4, [C, C, C, C]),
        (4, [C, C, N, N]),
        (1, [C, C, N, N]),
        (3, [N, N, C, C]),
        (4, [N, N, C, C]),
        (2, [C, C, C, N]),
        (3, [C, C, C, C]),
        (0, [N, N, N, C]),
        (7, [C, C, N, N]),
        (2, [C, C, N, N]),
        (1, [N, N, C, C]),
        (7, [N, N, C, C]),
        (0, [N, N, N, N]),
        (0, [N, C, N, C]),
        (6, [N, N, C, C]),
        (11, [N, N, C, C]),
    ]
};

#[test]
fn the_dental_cords_meet_the_mask_no_worse_at_the_near_poses() {
    // `dental_cord_poses` 0 to 6 (36.5 cm).
    assert_dental_cords_no_worse(0, &DENTAL_CORDS_TODAY[..7]);
}

// The close poses are split two by two so that each test stays near 10 s
// alone in a debug build (about 4 s a close pose with its six draws side by
// side).

#[test]
fn the_dental_cords_meet_the_mask_no_worse_at_the_close_frontal_and_yaw_minus_40() {
    // `dental_cord_poses` 7 and 8 (16 cm).
    assert_dental_cords_no_worse(7, &DENTAL_CORDS_TODAY[7..9]);
}

#[test]
fn the_dental_cords_meet_the_mask_no_worse_at_the_close_yaws_minus_20_and_20() {
    // `dental_cord_poses` 9 and 10 (16 cm).
    assert_dental_cords_no_worse(9, &DENTAL_CORDS_TODAY[9..11]);
}

#[test]
fn the_dental_cords_meet_the_mask_no_worse_at_the_close_yaw_40_and_pitch_minus_20() {
    // `dental_cord_poses` 11 and 12 (16 cm).
    assert_dental_cords_no_worse(11, &DENTAL_CORDS_TODAY[11..13]);
}

#[test]
fn the_dental_cords_meet_the_mask_no_worse_at_the_close_pitch_20_and_at_45_and_90_degrees() {
    // `dental_cord_poses` 13 (16 cm, pitch 20), 14 and 15 (36.5 cm, yaw 45
    // and 90).
    assert_dental_cords_no_worse(13, &DENTAL_CORDS_TODAY[13..]);
}

// --- the source and the emulation ---

/// The module's run-time code, comment lines removed, by lines (LF or
/// CRLF).
fn code_lines(source: &str) -> Vec<String> {
    source
        .lines()
        .map(|line| line.trim_end_matches('\r').trim().to_owned())
        .filter(|line| !line.starts_with("//"))
        .collect()
}

#[test]
fn the_shading_uses_no_libm_call() {
    let sources = [
        include_str!("../mask_draw.rs"),
        include_str!("../mask_geometry/raster.rs"),
    ];
    for source in sources {
        let normalised = source.replace("\r\n", "\n");
        for line in code_lines(&normalised) {
            for call in [
                "powf(", "exp(", "powi(", "mul_add(", "sin(", "cos(", "ln(", "hypot(", "atan2(",
                "tan(", "cbrt(", "exp2(", "exp_m1(", "ln_1p(", "log(", "log2(", "log10(", "sinh(",
                "cosh(", "tanh(", "asin(", "acos(", "atan(",
            ] {
                assert!(!line.contains(call), "{call} in {line}");
            }
        }
    }
    // The check itself sees a call, on either line ending.
    for ending in ["\n", "\r\n"] {
        let sample = format!("// powf( in a comment{ending}let a = b.powf(2.0);{ending}");
        assert_eq!(code_lines(&sample), ["let a = b.powf(2.0);"]);
    }
}

/// The poses of the fixtures and the scene light's value each is drawn
/// with: per line, 14 f32 bit patterns in hex.
fn fixture_poses() -> Vec<(FacePose, f32)> {
    let text = include_str!("../../tests/fixtures/mask_emulation/poses.txt").replace("\r\n", "\n");
    text.lines()
        .map(|line| {
            let v: Vec<f32> = line
                .split_whitespace()
                .map(|h| f32::from_bits(u32::from_str_radix(h, 16).unwrap()))
                .collect();
            let r = [[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]];
            (pose(r, [v[9], v[10], v[11]], v[12]), v[13])
        })
        .collect()
}

const FIXTURES: [&[u8]; 5] = [
    include_bytes!("../../tests/fixtures/mask_emulation/pose0.bgra"),
    include_bytes!("../../tests/fixtures/mask_emulation/pose1.bgra"),
    include_bytes!("../../tests/fixtures/mask_emulation/pose2.bgra"),
    include_bytes!("../../tests/fixtures/mask_emulation/pose3.bgra"),
    include_bytes!("../../tests/fixtures/mask_emulation/pose4.bgra"),
];

/// Whether the emulation flagged a cord (`bit`) within one pixel of (x, y).
fn cord_near(flags: &[u8], x: usize, y: usize, bit: u8) -> bool {
    (y.saturating_sub(1)..=(y + 1).min(63))
        .any(|v| (x.saturating_sub(1)..=(x + 1).min(63)).any(|u| flags[v * 64 + u] & bit != 0))
}

#[test]
fn drawn_mask_matches_the_emulation_on_synthetic_poses() {
    // `tools/mask_emulation.py` drew the synthetic mask at these poses:
    // coverage identical; colour within 2 levels on fully covered pixels
    // away from a cord; untouched pixels untouched; cords within a pixel.
    let frame = size(64, 64);
    let data = synthetic(1);
    let asset = data.asset().unwrap();
    let proxy = synthetic_proxy().unwrap();
    let poses = fixture_poses();
    assert_eq!(poses.len(), FIXTURES.len());
    for (k, ((p, light_x), expected)) in poses.iter().zip(FIXTURES).enumerate() {
        let mut out = uniform(frame, BACKGROUND);
        draw_one_coloured(&asset, &proxy, p, (white(), *light_x), &mut out).unwrap();
        let drawn = bytes(&mut out);
        let mut slot = MaskSlot::new(&asset);
        let prepared = prepare(&asset, &proxy, p, frame, *light_x, &mut slot).unwrap();
        let coverage = raster_coverage(&prepared);
        let flags: Vec<u8> = expected.chunks(4).map(|px| px[3]).collect();
        let mut compared = 0;
        for i in 0..64 * 64 {
            let (x, y) = (i % 64, i / 64);
            let (ours, theirs) = (&drawn[4 * i..4 * i + 3], &expected[4 * i..4 * i + 3]);
            assert_eq!(coverage[i], flags[i] & 0x0F, "pose {k} ({x}, {y}) coverage");
            let near_cord = cord_near(&flags, x, y, 0x10);
            if coverage[i] == 4 && !near_cord {
                compared += 1;
                for c in 0..3 {
                    assert!(
                        ours[c].abs_diff(theirs[c]) <= 2,
                        "pose {k} ({x}, {y}): {ours:?} {theirs:?}"
                    );
                }
            }
            if coverage[i] == 0 && !near_cord {
                assert_eq!(ours, &BACKGROUND[..3], "pose {k} ({x}, {y}) untouched");
            }
            if coverage[i] == 0 && flags[i] & 0x20 != 0 {
                let ours_near = (y.saturating_sub(1)..=(y + 1).min(63)).any(|v| {
                    (x.saturating_sub(1)..=(x + 1).min(63))
                        .any(|u| drawn[4 * (v * 64 + u)..4 * (v * 64 + u) + 3] != BACKGROUND[..3])
                });
                assert!(ours_near, "pose {k} ({x}, {y}): no cord within a pixel");
            }
        }
        assert!(compared > 150, "pose {k}: {compared}");
    }
}

// --- properties ---

fn random_pose(
    yaw_degrees: f64,
    pitch_degrees: f64,
    x: f32,
    y: f32,
    z: f32,
    scale: f32,
) -> FacePose {
    let r = times(
        yaw(yaw_degrees.to_radians()),
        pitch(pitch_degrees.to_radians()),
    );
    pose(r, [x, y, z], scale)
}

/// `cases`, unless `PROPTEST_CASES` asks for another count.
fn cases_or_env(cases: u32) -> ProptestConfig {
    match std::env::var_os("PROPTEST_CASES") {
        Some(_) => ProptestConfig::default(),
        None => ProptestConfig::with_cases(cases),
    }
}

proptest! {
    // The point query walks every triangle per pixel: few, small cases
    // (`PROPTEST_CASES` runs more).
    #![proptest_config(cases_or_env(3))]

    #[test]
    fn the_raster_is_opaque_exactly_where_the_query_says(
        yaw_a in -65.0..65.0_f64, pitch_a in -40.0..40.0_f64,
        x_a in -8.0..8.0_f32, y_a in -5.0..5.0_f32, z_a in -30.0..-9.0_f32,
        yaw_b in -65.0..65.0_f64, x_b in -8.0..8.0_f32, z_b in -30.0..-9.0_f32,
    ) {
        // 48x32 keeps the point query (every triangle per pixel) under a
        // second in a debug build; x up to 8 cm still puts a mask partly
        // outside the frame.
        let frame = size(48, 32);
        let data = synthetic(1);
        let asset = data.asset_with_cords(&[]).unwrap(); // the area is then the mask's own
        let proxy = synthetic_proxy().unwrap();
        // Two masks, each with its own slot and its own depth.
        let poses = [
            random_pose(yaw_a, pitch_a, x_a, y_a, z_a, 1.0),
            random_pose(yaw_b, 0.0, x_b, 0.0, z_b, 0.9),
        ];
        let mut slots = [MaskSlot::new(&asset), MaskSlot::new(&asset)];
        for (p, slot) in poses.iter().zip(slots.iter_mut()) {
            let Ok(prepared) = prepare(&asset, &proxy, p, frame, RETIRED_X, slot) else {
                continue;
            };
            let raster = raster_coverage(&prepared);
            // Every pixel of the drawn area, and every fifth pixel outside
            // it (where both must be zero).
            let area = prepared.area;
            let asked = |x: usize, y: usize| {
                ((area.x0..area.x1).contains(&x) && (area.y0..area.y1).contains(&y))
                    || (x + y).is_multiple_of(5)
            };
            let query = query_coverage_where(&prepared, asked);
            for (i, (r, q)) in raster.iter().zip(&query).enumerate() {
                if asked(i % 48, i / 48) {
                    prop_assert_eq!(r, q, "pixel {}", i);
                }
            }
            let centres: Vec<[f32; 2]> =
                (0..48 * 32).map(|i| [(i % 48) as f32, (i / 48) as f32]).collect();
            let mut opaque = vec![false; centres.len()];
            prepared.mask.opaque_at(&centres, &mut opaque);
            for (c, o) in raster.iter().zip(&opaque) {
                prop_assert_eq!(*c == 4, *o);
            }
        }
    }
}

proptest! {
    #![proptest_config(cases_or_env(12))]

    #[test]
    fn pixels_with_zero_coverage_and_no_cord_are_unchanged(
        yaw_a in -65.0..65.0_f64, x_a in -9.0..9.0_f32, z_a in -30.0..-9.0_f32,
    ) {
        let frame = size(96, 64);
        let data = synthetic(1);
        let asset = data.asset_with_cords(&[]).unwrap();
        let proxy = synthetic_proxy().unwrap();
        let p = random_pose(yaw_a, 10.0, x_a, 0.0, z_a, 1.0);
        let mut out = pattern(frame);
        let before = bytes(&mut out);
        if draw_one(&asset, &proxy, &p, &mut out).is_ok() {
            let mut slot = MaskSlot::new(&asset);
            let prepared = prepare(&asset, &proxy, &p, frame, RETIRED_X, &mut slot).unwrap();
            let coverage = raster_coverage(&prepared);
            let after = bytes(&mut out);
            for (i, c) in coverage.iter().enumerate() {
                if *c == 0 {
                    prop_assert_eq!(&after[4 * i..4 * i + 4], &before[4 * i..4 * i + 4]);
                } else {
                    prop_assert_eq!(after[4 * i + 3], 0xFF);
                }
            }
        }
    }

    #[test]
    fn coverage_never_decreases_when_a_front_triangle_is_added(
        yaw_a in -65.0..65.0_f64, z_a in -25.0..-9.0_f32,
        cx in -6.0..6.0_f32, cy in -3.0..3.0_f32, cz in -2.0..2.0_f32, side in 0.5..4.0_f32,
    ) {
        let frame = size(96, 64);
        let data = synthetic(1);
        let proxy = synthetic_proxy().unwrap();
        let p = random_pose(yaw_a, 0.0, 0.0, 0.0, z_a, 1.0);
        let mut positions = data.positions.clone();
        let mut triangles = data.triangles.clone();
        let base = positions.len() as u16;
        positions.extend([[cx, cy, cz], [cx + side, cy, cz], [cx, cy + side, cz]]);
        triangles.push([base, base + 1, base + 2]);
        let n = positions.len();
        let grown = |v: &Vec<[f32; 3]>, fill: [f32; 3]| {
            let mut v = v.clone();
            v.resize(n, fill);
            v
        };
        let (normals, tangents) = (grown(&data.normals, [0.0, 0.0, 1.0]), grown(&data.tangents, [1.0, 0.0, 0.0]));
        let mut map_coords = data.map_coords.clone();
        map_coords.resize(n, [1.0, 1.0]);
        let mut occlusion = data.occlusion.clone();
        occlusion.resize(n, 1.0);
        let maps = MaskMaps::new((33, 17), &data.detail, &data.horizon, &data.albedo, [0.8, 1.4]).unwrap();
        let vertices = VertexData { normals: &normals, tangents: &tangents, map_coords: &map_coords, occlusion: &occlusion };
        let more = MaskAsset::new(&positions, &triangles, vertices, &[], maps).unwrap();
        let asset = data.asset_with_cords(&[]).unwrap();
        let (mut slot, mut more_slot) = (MaskSlot::new(&asset), MaskSlot::new(&more));
        let (Ok(before), Ok(after)) = (
            prepare(&asset, &proxy, &p, frame, RETIRED_X, &mut slot),
            prepare(&more, &proxy, &p, frame, RETIRED_X, &mut more_slot),
        ) else {
            return Ok(());
        };
        prop_assume!(after.mask.facing_at(triangles.len() - 1) == Some(Facing::Front));
        let (before, after) = (raster_coverage(&before), raster_coverage(&after));
        for (b, a) in before.iter().zip(&after) {
            prop_assert!(a >= b);
        }
    }

    #[test]
    fn a_blended_pixel_lies_between_the_output_and_the_mask_colour(
        o in any::<[u8; 3]>(), m in any::<[u8; 3]>(), c in 0_u8..=4, a in 0.0..=1.0_f32,
    ) {
        let mut px = [o[0], o[1], o[2], 0x12];
        blend(&mut px, m, c);
        let mut cord = [o[0], o[1], o[2], 0x12];
        blend_alpha(&mut cord, m, a);
        for k in 0..3 {
            let (low, high) = (o[k].min(m[k]), o[k].max(m[k]));
            prop_assert!((low..=high).contains(&px[k]));
            prop_assert!((low..=high).contains(&cord[k]));
        }
        prop_assert_eq!((px[3], cord[3]), (0xFF, 0xFF));
        if c == 0 { prop_assert_eq!(&px[..3], &o[..]); }
        if c == 4 { prop_assert_eq!(&px[..3], &m[..]); }
    }
}
