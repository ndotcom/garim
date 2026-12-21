// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the skin slope. The frames are painted here: each of the 63
//! samples gets its own 3 x 3 patch on a grid, grey, of the linear
//! luminance a known light gives its posed normal (`AMBIENT + DIFFUSE ·
//! n·L`), so the fit's answer is known without a face model or a renderer.
//! Where the patches sit does not matter to the fit, only which normal each
//! landmark id carries.

use std::time::Duration;

use garim_core::test_support::fixed_generation;
use garim_core::{
    CaptureTime, FacePose, Frame, FrameSize, MESH_POINTS, MeshPoint, PixelFormat, SRGB_TO_LINEAR,
};

use super::samples::SAMPLES;
use super::skin_slope;

/// The painted grid: 9 columns by 7 rows of patches, one per sample, 4 px
/// apart, so no two patches touch.
const WIDTH: u32 = 40;
const HEIGHT: u32 = 32;
const AMBIENT: f32 = 0.15;
const DIFFUSE: f32 = 0.45;
/// Where a point lies that the frame does not hold.
const AWAY: MeshPoint = MeshPoint {
    x: -100.0,
    y: -100.0,
    z: 0.0,
};

/// A BGRA picture the tests paint and then view as a frame.
struct Picture {
    width: u32,
    height: u32,
    stride: usize,
    bytes: Vec<u8>,
}

impl Picture {
    fn new(width: u32, height: u32, stride: usize, fill: u8) -> Picture {
        Picture {
            width,
            height,
            stride,
            bytes: vec![fill; stride * height as usize],
        }
    }

    fn set(&mut self, x: u32, y: u32, [b, g, r]: [u8; 3]) {
        let at = y as usize * self.stride + x as usize * 4;
        self.bytes[at..at + 4].copy_from_slice(&[b, g, r, 255]);
    }

    /// The 3 x 3 patch centred at (x, y).
    fn patch(&mut self, (x, y): (u32, u32), bgr: [u8; 3]) {
        for py in y - 1..=y + 1 {
            for px in x - 1..=x + 1 {
                self.set(px, py, bgr);
            }
        }
    }

    fn frame(&self) -> Frame<'_> {
        let size = FrameSize::new(self.width, self.height).unwrap();
        let time = CaptureTime::from_duration(Duration::from_millis(1));
        let plane = (&self.bytes[..], self.stride);
        Frame::new(
            PixelFormat::Bgra8,
            size,
            fixed_generation(1),
            1,
            time,
            plane,
        )
        .unwrap()
    }
}

/// The centre of sample k's patch on the grid.
fn grid(k: usize) -> (u32, u32) {
    (2 + 4 * (k % 9) as u32, 2 + 4 * (k / 9) as u32)
}

/// Every point away from the frame, then sample k at `at(k)` when it gives
/// a place.
fn points_at(at: impl Fn(usize) -> Option<(f32, f32)>) -> [MeshPoint; MESH_POINTS] {
    let mut points = [AWAY; MESH_POINTS];
    for (k, &(id, _)) in SAMPLES.iter().enumerate() {
        if let Some((x, y)) = at(k) {
            points[id] = MeshPoint { x, y, z: 0.0 };
        }
    }
    points
}

/// The first `count` samples on the grid, the rest away.
fn first_on_grid(count: usize) -> [MeshPoint; MESH_POINTS] {
    points_at(|k| {
        (k < count).then(|| {
            let (x, y) = grid(k);
            (x as f32, y as f32)
        })
    })
}

/// The sRGB byte whose decode is nearest to `linear`.
fn encode(linear: f32) -> u8 {
    let distance = |v: &usize| (SRGB_TO_LINEAR[*v] - linear).abs();
    (0..256)
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .unwrap() as u8
}

fn rotate(r: [[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    r.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / n)
}

/// A turn about the camera's vertical axis.
fn yaw(degrees: f32) -> [[f32; 3]; 3] {
    let (s, c) = degrees.to_radians().sin_cos();
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

fn pose(rotation: [[f32; 3]; 3]) -> FacePose {
    FacePose::new(rotation, [0.0, 0.0, -50.0], 1.0).unwrap()
}

/// The linear luminance the light gives sample k at the rotation.
fn lit(rotation: [[f32; 3]; 3], light: [f32; 3], k: usize) -> f32 {
    let n = rotate(rotation, SAMPLES[k].1);
    let shade = n[0] * light[0] + n[1] * light[1] + n[2] * light[2];
    (AMBIENT + DIFFUSE * shade).clamp(0.0, 1.0)
}

/// Every sample on the grid, painted grey from the light at the rotation,
/// on a picture of `stride` bytes per row whose other bytes are `fill`.
fn lit_picture(rotation: [[f32; 3]; 3], light: [f32; 3], stride: usize, fill: u8) -> Picture {
    let mut picture = Picture::new(WIDTH, HEIGHT, stride, fill);
    for k in 0..SAMPLES.len() {
        let v = encode(lit(rotation, light, k));
        picture.patch(grid(k), [v, v, v]);
    }
    picture
}

fn slope_under(rotation: [[f32; 3]; 3], light: [f32; 3]) -> Option<f32> {
    let picture = lit_picture(rotation, light, WIDTH as usize * 4, 0);
    skin_slope(&pose(rotation), &first_on_grid(63), &picture.frame())
}

/// 12 samples on a uniform grey 40 x 32 frame: the fit's least.
fn uniform_with_twelve() -> (Picture, [MeshPoint; MESH_POINTS]) {
    (
        Picture::new(WIDTH, HEIGHT, WIDTH as usize * 4, 128),
        first_on_grid(12),
    )
}

#[test]
fn a_plane_lit_from_the_pictures_right_gives_a_positive_slope_and_mirrored_a_negative_one() {
    let right = slope_under(yaw(0.0), unit([0.5, 0.5, 0.7])).unwrap();
    let left = slope_under(yaw(0.0), unit([-0.5, 0.5, 0.7])).unwrap();
    assert!(right > 0.05, "{right}");
    assert!(left < -0.05, "{left}");
    // The table is mirror-symmetric, so the two differ only by rounding.
    assert!((right + left).abs() < 1e-4, "{right} {left}");
}

/// Under the painted model the fit's direction term is `DIFFUSE · L_x`
/// exactly, so the slope is that over the samples' mean luminance. What
/// keeps it from equality: the 8-bit rounding of every patch and the ridge,
/// which pulls the direction terms toward 0 by about 0.01 / (0.01 + the
/// mean square of the normals' x part, about 0.3), some 3 %. 6 % allows
/// both.
#[test]
fn the_slope_recovers_a_known_direction_within_tolerance() {
    for light in [[0.3, 0.6, 0.74], [-0.6, 0.3, 0.74], [0.1, 0.9, 0.42]].map(unit) {
        let mean = (0..63).map(|k| lit(yaw(0.0), light, k)).sum::<f32>() / 63.0;
        let want = DIFFUSE * light[0] / mean;
        let got = slope_under(yaw(0.0), light).unwrap();
        assert!((got - want).abs() <= 0.06 * want.abs(), "{got} {want}");
    }
}

/// The bound is the pre-check's (`mask-light-direction-plan.md`, B2): over
/// ±20 degrees of yaw under a fixed light, the slope moves by less than a
/// quarter of the strongest side-lit face's slope, which is the slope that
/// reaches the clamp: 0.35 / 0.382 05 (the gain), about 0.916, so 0.229.
#[test]
fn the_slope_is_steady_under_yaw_for_a_fixed_light() {
    for light in [[0.0, 1.0, 1.0], [0.15, 0.7, 0.7], [0.5, 0.5, 0.7]].map(unit) {
        let straight = slope_under(yaw(0.0), light).unwrap();
        for degrees in [-20.0, -15.0, -10.0, -5.0, 5.0, 10.0, 15.0, 20.0] {
            let turned = slope_under(yaw(degrees), light).unwrap();
            let moved = (turned - straight).abs();
            assert!(moved < 0.229, "{degrees}: {turned} against {straight}");
        }
    }
}

#[test]
fn fewer_than_twelve_samples_give_none() {
    let picture = Picture::new(WIDTH, HEIGHT, WIDTH as usize * 4, 128);
    let frame = picture.frame();
    let p = pose(yaw(0.0));
    assert_eq!(skin_slope(&p, &first_on_grid(11), &frame), None);
    assert!(skin_slope(&p, &first_on_grid(12), &frame).is_some());
}

#[test]
fn a_black_frame_gives_none() {
    let picture = Picture::new(WIDTH, HEIGHT, WIDTH as usize * 4, 0);
    let frame = picture.frame();
    assert_eq!(
        skin_slope(&pose(yaw(0.0)), &first_on_grid(63), &frame),
        None
    );
}

/// The bound of the measuring build: the centre pixel's byte luma
/// `0.0722·B + 0.7152·G + 0.2126·R`, in that order in `f32`, under 10 drops
/// the sample. Grey 10 sums to exactly 10.0; (9, 10, 10) to 9.9278.
#[test]
fn the_near_black_bound_is_the_measured_one() {
    let (mut picture, points) = uniform_with_twelve();
    let centre = grid(11);
    picture.set(centre.0, centre.1, [10, 10, 10]);
    assert!(skin_slope(&pose(yaw(0.0)), &points, &picture.frame()).is_some());
    picture.set(centre.0, centre.1, [9, 10, 10]);
    assert_eq!(skin_slope(&pose(yaw(0.0)), &points, &picture.frame()), None);
}

/// The samples whose normal points to the picture's right get (B, G, R) =
/// (40, 120, 220), those to the left the same bytes reversed: read as B, G,
/// R the right is brighter (red weighs 0.2126, blue 0.0722), read in any
/// order that swaps the first and third byte it is darker.
#[test]
fn the_luminance_reads_b_g_r_in_that_order() {
    let mut picture = Picture::new(WIDTH, HEIGHT, WIDTH as usize * 4, 0);
    for (k, &(_, normal)) in SAMPLES.iter().enumerate() {
        let bgr = match normal[0] {
            x if x > 0.0 => [40, 120, 220],
            x if x < 0.0 => [220, 120, 40],
            _ => [120, 120, 120],
        };
        picture.patch(grid(k), bgr);
    }
    let slope = skin_slope(&pose(yaw(0.0)), &first_on_grid(63), &picture.frame()).unwrap();
    assert!(slope > 0.05, "{slope}");
}

#[test]
fn a_padded_stride_gives_the_same_slope() {
    let light = unit([0.4, 0.5, 0.75]);
    let rotation = yaw(10.0);
    let points = first_on_grid(63);
    let tight = lit_picture(rotation, light, WIDTH as usize * 4, 0);
    let padded = lit_picture(rotation, light, WIDTH as usize * 4 + 12, 255);
    let want = skin_slope(&pose(rotation), &points, &tight.frame()).unwrap();
    let got = skin_slope(&pose(rotation), &points, &padded.frame()).unwrap();
    assert_eq!(got.to_bits(), want.to_bits());
}

/// Eleven samples inside and a twelfth, the probe, at the frame's edges: a
/// probe whose 3 x 3 patch the frame does not wholly hold is skipped (the
/// answer is `None`), one whose patch it holds counts (`Some`). Points far
/// outside skip without reading anything (no panic on a tight plane).
#[test]
fn points_outside_the_frame_are_skipped_and_never_read() {
    let (picture, _) = uniform_with_twelve();
    let frame = picture.frame();
    let p = pose(yaw(0.0));
    let (w, h) = (WIDTH as f32, HEIGHT as f32);
    let (mid_x, mid_y) = (w / 2.0, h / 2.0);
    let probes = [
        ((0.0, mid_y), false),
        ((1.0, mid_y), true),
        ((w - 2.0, mid_y), true),
        ((w - 1.0, mid_y), false),
        ((mid_x, 0.0), false),
        ((mid_x, 1.0), true),
        ((mid_x, h - 2.0), true),
        ((mid_x, h - 1.0), false),
        ((0.6, mid_y), true),
        ((0.4, mid_y), false),
        ((-1.0e9, mid_y), false),
        ((mid_x, 1.0e9), false),
        ((f32::MAX, f32::MIN), false),
    ];
    for ((x, y), counted) in probes {
        let points = points_at(|k| match k {
            0..11 => {
                let (gx, gy) = grid(k);
                Some((gx as f32, gy as f32))
            }
            11 => Some((x, y)),
            _ => None,
        });
        let slope = skin_slope(&p, &points, &frame);
        assert_eq!(slope.is_some(), counted, "probe at ({x}, {y})");
    }
}

#[test]
fn non_finite_points_give_none_and_do_not_panic() {
    let (picture, twelve) = uniform_with_twelve();
    let frame = picture.frame();
    let p = pose(yaw(0.0));
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let all = [MeshPoint {
            x: bad,
            y: bad,
            z: bad,
        }; MESH_POINTS];
        assert_eq!(skin_slope(&p, &all, &frame), None);
        let mut one = twelve;
        one[SAMPLES[0].0].x = bad;
        assert_eq!(skin_slope(&p, &one, &frame), None, "one of twelve is {bad}");
    }
}

/// The table is what `tools/light_samples.py` derives from the committed
/// canonical face model: recomputed here from the same `.pbtxt` (the
/// area-weighted vertex normals of its triangles, of unit length, pointing
/// out of the face), every entry within the six decimals the generator
/// writes (as stored in `f32`).
#[test]
fn the_table_is_what_the_generator_writes() {
    let pbtxt = include_str!(
        "../../../../assets/covers/health-mask/geometry_pipeline_metadata_landmarks.pbtxt"
    );
    let field = |name: &str| -> Vec<f64> {
        pbtxt
            .lines()
            .filter_map(|line| line.trim().strip_prefix(name))
            .map(|v| v.trim().parse().unwrap())
            .collect()
    };
    let vertices = field("vertex_buffer:");
    let indices = field("index_buffer:");
    assert_eq!((vertices.len(), indices.len()), (468 * 5, 898 * 3));
    let position = |i: f64| {
        let at = i as usize * 5;
        [vertices[at], vertices[at + 1], vertices[at + 2]]
    };
    let mut normals = [[0.0_f64; 3]; 468];
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(position);
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        for &k in t {
            (0..3).for_each(|j| normals[k as usize][j] += n[j]);
        }
    }
    // Out of the face: the forehead's middle (landmark 10) faces the viewer.
    let outward = if normals[10][2] < 0.0 { -1.0 } else { 1.0 };
    let mut ids: Vec<usize> = SAMPLES.iter().map(|&(id, _)| id).collect();
    for &(id, normal) in &SAMPLES {
        let n = normals[id];
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        for j in 0..3 {
            let want = outward * n[j] / length;
            let off = (f64::from(normal[j]) - want).abs();
            // Half the sixth decimal, plus half an `f32` step near 1.
            assert!(
                off <= 5.0e-7 + f64::from(f32::EPSILON) / 2.0,
                "landmark {id}: {normal:?} against {want}"
            );
        }
    }
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 63, "the ids are distinct");
}
