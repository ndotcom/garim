// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the mask's geometry on small synthetic meshes: a hand-written
//! triangle, a flat quad of two triangles, a 5 x 5 grid bent about the
//! vertical axis, a two-layer fold, and meshes built directly on the
//! 1/256-pixel grid so that vertices and edges pass through sub-samples.

use super::*;
use proptest::prelude::*;

const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
/// Half a turn about the vertical axis, written exactly.
const TURNED: [[f32; 3]; 3] = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]];
/// The sub-sample offsets `SUBSAMPLES` must hold, written out again so that
/// a test that builds vertices on samples does not follow a wrong constant.
const OFFSETS: [[i64; 2]; 4] = [[-32, -96], [96, -32], [-96, 32], [32, 96]];

const TRIANGLE: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
const ONE_TRIANGLE: [[u16; 3]; 1] = [[0, 1, 2]];
const QUAD: [[f32; 3]; 4] = [
    [-1.0, -1.0, 0.0],
    [1.0, -1.0, 0.0],
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
];
/// Counter-clockwise from the front, as a mask's mesh is.
const QUAD_CCW: [[u16; 3]; 2] = [[0, 1, 2], [0, 2, 3]];
/// The same quad wound the other way: seen from the front it is the back.
const QUAD_CW: [[u16; 3]; 2] = [[0, 2, 1], [0, 3, 2]];
/// A sheet folded back on itself: the front layer at z = 0 wound
/// counter-clockwise, the folded-back layer 1 cm behind it wound the other
/// way.
const FOLD: [[f32; 3]; 8] = [
    [-1.0, -1.0, 0.0],
    [1.0, -1.0, 0.0],
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [-1.0, -1.0, -1.0],
    [1.0, -1.0, -1.0],
    [1.0, 1.0, -1.0],
    [-1.0, 1.0, -1.0],
];
const FOLD_TRIANGLES: [[u16; 3]; 4] = [[0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6]];

fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

fn hd() -> FrameSize {
    size(1280, 720)
}

fn at(translation: [f32; 3]) -> FacePose {
    FacePose::new(IDENTITY, translation, 1.0).unwrap()
}

/// A proxy a kilometre to the side: every ray of these tests misses it.
fn far_proxy() -> HeadProxy {
    head([1e5, 0.0, 0.0], [1.0, 1.0, 1.0])
}

/// A proxy the test knows to be valid.
fn head(centre: [f32; 3], radii: [f32; 3]) -> HeadProxy {
    HeadProxy::new(centre, radii).unwrap()
}

/// A 5 x 5 grid of 2 cm cells, bent about the vertical axis
/// (z = -x^2 / 8), counter-clockwise from the front.
fn bent_grid() -> (Vec<[f32; 3]>, Vec<[u16; 3]>) {
    let mut positions = Vec::new();
    for j in 0..5 {
        for i in 0..5 {
            let x = -4.0 + 2.0 * i as f32;
            positions.push([x, -4.0 + 2.0 * j as f32, -x * x / 8.0]);
        }
    }
    let mut triangles = Vec::new();
    for j in 0..4_u16 {
        for i in 0..4_u16 {
            let (a, b) = (j * 5 + i, j * 5 + i + 1);
            let (c, d) = (b + 5, a + 5);
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        }
    }
    (positions, triangles)
}

struct Buffers {
    vertices: Vec<Snapped>,
    facing: Vec<Facing>,
}

impl Buffers {
    fn new(vertices: usize, triangles: usize) -> Self {
        Buffers {
            vertices: vec![Snapped::default(); vertices],
            facing: vec![Facing::default(); triangles],
        }
    }

    /// Buffers whose vertices are given on the grid: (x, y) in 1/256
    /// pixel, depth in cm.
    fn on_grid(vertices: &[(i32, i32, f32)], triangles: usize) -> Self {
        let mut buffers = Buffers::new(vertices.len(), triangles);
        for (out, &(x, y, depth)) in buffers.vertices.iter_mut().zip(vertices) {
            *out = Snapped { x, y, depth };
        }
        buffers
    }

    fn get(&mut self) -> PosedBuffers<'_> {
        PosedBuffers::new(&mut self.vertices, &mut self.facing)
    }
}

fn posed<'m, 'b>(
    positions: &'m [[f32; 3]],
    triangles: &'m [[u16; 3]],
    pose: &FacePose,
    proxy: &HeadProxy,
    size: FrameSize,
    buffers: &'b mut Buffers,
) -> Option<PosedMask<'m, 'b>> {
    let mesh = MaskMesh::new(positions, triangles).unwrap();
    pose_mask(mesh, proxy, pose, size, buffers.get())
}

fn grid_mask<'m, 'b>(
    triangles: &'m [[u16; 3]],
    buffers: &'b mut Buffers,
    proxy: &HeadProxy,
) -> PosedMask<'m, 'b> {
    PosedMask::on_grid(triangles, buffers.get(), hd(), proxy).unwrap()
}

fn samples_of(x: i32, y: i32) -> [[i64; 2]; 4] {
    OFFSETS.map(|[dx, dy]| [i64::from(x) * 256 + dx, i64::from(y) * 256 + dy])
}

fn holders(mask: &PosedMask<'_, '_>, s: [i64; 2]) -> usize {
    (0..mask.facing.len())
        .filter(|&t| mask.triangle(t).is_some_and(|tri| tri.contains(s)))
        .count()
}

fn pixel(x: i32, y: i32) -> PixelPoint {
    PixelPoint { x, y }
}

/// An axis-aligned quad on the grid: (left, top) to (right, bottom) in
/// 1/256 pixel, at depth 50, as two triangles of positive doubled area
/// (`front_wound` lists them the other way).
fn grid_quad(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    front_wound: bool,
) -> (Buffers, Vec<[u16; 3]>) {
    let vertices = [
        (left, top, 50.0),
        (right, top, 50.0),
        (right, bottom, 50.0),
        (left, bottom, 50.0),
    ];
    let triangles = if front_wound {
        vec![[0, 2, 1], [0, 3, 2]]
    } else {
        vec![[0, 1, 2], [0, 2, 3]]
    };
    (Buffers::on_grid(&vertices, 2), triangles)
}

// --- snap ---

#[test]
fn snap_rounds_to_the_nearest_256th_with_halves_away_from_zero() {
    let cases = [
        (0.0, Some(0)),
        (1.0, Some(256)),
        (-1.0, Some(-256)),
        (0.5 / 256.0, Some(1)),
        (-0.5 / 256.0, Some(-1)),
        (1.5 / 256.0, Some(2)),
        (-1.5 / 256.0, Some(-2)),
        (2.5 / 256.0, Some(3)),
        // floor(v * 256 + 0.5) gives 1 here: 0.49999997 + 0.5 rounds to 1.
        (0.499_999_97 / 256.0, Some(0)),
        (-0.499_999_97 / 256.0, Some(0)),
        // 2^23 + 1 on the grid: floor(x + 0.5) rounds x + 0.5 to 2^23 + 2.
        (8_388_609.0 / 256.0, Some(8_388_609)),
        (4_194_303.0, Some(1_073_741_568)),
        (4_194_304.0, None),
        (-4_194_304.0, None),
        (f32::NAN, None),
        (f32::INFINITY, None),
        (f32::NEG_INFINITY, None),
    ];
    for (v, expected) in cases {
        assert_eq!(snap(v), expected, "{v}");
    }
}

#[test]
fn pose_mask_is_none_when_a_snapped_coordinate_leaves_the_range() {
    // At 1.1 cm in front of the camera, 8,000 cm to the side projects about
    // 4.27 million pixels right of the centre: beyond the 2^22 guard.
    let mut buffers = Buffers::new(4, 2);
    let far = at([8000.0, 0.0, -1.1]);
    assert!(posed(&QUAD, &QUAD_CCW, &far, &far_proxy(), hd(), &mut buffers).is_none());
    let within = at([5000.0, 0.0, -1.1]);
    assert!(posed(&QUAD, &QUAD_CCW, &within, &far_proxy(), hd(), &mut buffers).is_some());
}

// --- mesh ---

#[test]
fn a_mesh_with_an_index_out_of_range_is_refused() {
    assert!(MaskMesh::new(&TRIANGLE, &[[0, 1, 3]]).is_none());
    assert!(MaskMesh::new(&TRIANGLE, &[[0, 1, 2], [3, 0, 1]]).is_none());
    assert!(MaskMesh::new(&TRIANGLE, &[[0, 1, 2]]).is_some());
    assert!(MaskMesh::new(&[], &[]).is_some());
}

// --- facing ---

#[test]
fn the_reference_triangle_is_front() {
    let mut buffers = Buffers::new(3, 1);
    let mask = posed(
        &TRIANGLE,
        &ONE_TRIANGLE,
        &at([0.0, 0.0, -50.0]),
        &far_proxy(),
        hd(),
        &mut buffers,
    );
    assert_eq!(mask.map(|m| m.facing[0]), Some(Facing::Front));
}

#[test]
fn the_same_triangle_turned_about_the_vertical_axis_is_back() {
    let mut buffers = Buffers::new(3, 1);
    let turned = FacePose::new(TURNED, [0.0, 0.0, -50.0], 1.0).unwrap();
    let mask = posed(
        &TRIANGLE,
        &ONE_TRIANGLE,
        &turned,
        &far_proxy(),
        hd(),
        &mut buffers,
    );
    assert_eq!(mask.map(|m| m.facing[0]), Some(Facing::Back));
}

#[test]
fn a_triangle_of_zero_area_on_the_grid_is_degenerate_and_never_drawn() {
    // Edge-on: the triangle lies in the plane x = 0, which holds the
    // optical axis, so every vertex projects to x = 640 exactly.
    let edge_on = [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut buffers = Buffers::new(3, 1);
    assert!(
        posed(
            &edge_on,
            &ONE_TRIANGLE,
            &at([0.0, 0.0, -50.0]),
            &far_proxy(),
            hd(),
            &mut buffers
        )
        .is_none()
    );

    // On the grid: three vertices on the line through sub-sample 0 of
    // column 5, and a second triangle elsewhere so that the mask is posed.
    let x = 5 * 256 - 32;
    let vertices = [
        (x, 0, 50.0),
        (x, 5 * 256, 50.0),
        (x, 10 * 256, 50.0),
        (100 * 256, 100 * 256, 50.0),
        (110 * 256, 100 * 256, 50.0),
        (100 * 256, 110 * 256, 50.0),
    ];
    let triangles = [[0, 1, 2], [3, 4, 5]];
    let mut buffers = Buffers::on_grid(&vertices, 2);
    let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
    assert_eq!(mask.facing[0], Facing::Degenerate);
    for y in 0..=10 {
        for x in 3..=7 {
            assert_eq!(mask.coverage(pixel(x, y)), 0, "({x}, {y})");
        }
    }
}

// --- placement ---

/// The frame formula in f64, in 1/256 pixel: x = W/2 + f X / -Z.
fn expected_grid(point: [f64; 3]) -> [f64; 2] {
    let f = 720.0 / (2.0 * 0.612_800_8);
    [
        (640.0 + f * point[0] / -point[2]) * 256.0,
        (360.0 - f * point[1] / -point[2]) * 256.0,
    ]
}

#[test]
fn a_frontal_quad_projects_where_the_formula_says() {
    let mut buffers = Buffers::new(4, 2);
    let mask = posed(
        &QUAD,
        &QUAD_CCW,
        &at([3.0, -2.0, -50.0]),
        &far_proxy(),
        hd(),
        &mut buffers,
    )
    .unwrap();
    for (vertex, p) in mask.vertices.iter().zip(QUAD) {
        let [x, y] = expected_grid([f64::from(p[0]) + 3.0, f64::from(p[1]) - 2.0, -50.0]);
        assert!(
            (f64::from(vertex.x) - x).abs() <= 1.0,
            "x {} vs {x}",
            vertex.x
        );
        assert!(
            (f64::from(vertex.y) - y).abs() <= 1.0,
            "y {} vs {y}",
            vertex.y
        );
        assert_eq!(vertex.depth, 50.0);
    }
}

fn projected_width(pose: &FacePose) -> i32 {
    let mut buffers = Buffers::new(4, 2);
    let mask = posed(&QUAD, &QUAD_CCW, pose, &far_proxy(), hd(), &mut buffers).unwrap();
    mask.vertices[1].x - mask.vertices[0].x
}

#[test]
fn a_nearer_mesh_projects_larger() {
    let far = projected_width(&at([0.0, 0.0, -50.0]));
    let near = projected_width(&at([0.0, 0.0, -25.0]));
    assert!(far > 0);
    assert!((near - 2 * far).abs() <= 2, "{near} vs {far}");
}

#[test]
fn scale_two_doubles_the_projected_size() {
    let one = projected_width(&at([0.0, 0.0, -50.0]));
    let two = projected_width(&FacePose::new(IDENTITY, [0.0, 0.0, -50.0], 2.0).unwrap());
    assert!((two - 2 * one).abs() <= 2, "{two} vs {one}");
}

#[test]
fn a_mesh_partly_outside_the_frame_is_posed_and_drawn_where_it_is_in_the_frame() {
    // Centred on column 0: 640 + f X / 50 = 0. Half-size 10 cm: about 117 px.
    let f = 720.0 / (2.0 * CAMERA_TAN_HALF_FOV);
    let big: Vec<[f32; 3]> = QUAD.iter().map(|p| p.map(|v| v * 10.0)).collect();
    let mut buffers = Buffers::new(4, 2);
    let pose = at([-640.0 * 50.0 / f, 0.0, -50.0]);
    let mask = posed(&big, &QUAD_CCW, &pose, &far_proxy(), hd(), &mut buffers).unwrap();
    assert_eq!(mask.coverage(pixel(0, 360)), 4);
    assert_eq!(mask.coverage(pixel(100, 360)), 4);
    assert_eq!(mask.coverage(pixel(-1, 360)), 0);
    assert_eq!(mask.coverage(pixel(200, 360)), 0);
}

#[test]
fn a_mesh_wholly_outside_the_frame_has_no_coverage_in_the_frame() {
    // Stated: such a mask is posed (only the range guard gives None), and
    // has no coverage anywhere in the frame.
    let mut buffers = Buffers::new(4, 2);
    let mask = posed(
        &QUAD,
        &QUAD_CCW,
        &at([-150.0, 0.0, -50.0]),
        &far_proxy(),
        hd(),
        &mut buffers,
    )
    .unwrap();
    assert!(mask.vertices.iter().all(|v| v.x < 0));
    for y in 0..720 {
        for x in 0..1280 {
            if x < 2 || y % 16 == 0 || x % 16 == 0 {
                assert_eq!(mask.coverage(pixel(x, y)), 0, "({x}, {y})");
            }
        }
    }
}

#[test]
fn pose_mask_is_none_when_a_vertex_is_behind_the_camera() {
    let mut buffers = Buffers::new(4, 2);
    for z in [-1.0, -0.5, 0.0, 10.0] {
        let pose = at([0.0, 0.0, z]);
        assert!(
            posed(&QUAD, &QUAD_CCW, &pose, &far_proxy(), hd(), &mut buffers).is_none(),
            "{z}"
        );
    }
    // One vertex behind, the others in front.
    let leaning = [
        [-1.0, -1.0, 0.0],
        [1.0, -1.0, 0.0],
        [1.0, 1.0, 0.0],
        [-1.0, 1.0, 60.0],
    ];
    assert!(
        posed(
            &leaning,
            &QUAD_CCW,
            &at([0.0, 0.0, -50.0]),
            &far_proxy(),
            hd(),
            &mut buffers
        )
        .is_none()
    );
}

#[test]
fn pose_mask_is_none_when_buffers_do_not_match() {
    let pose = at([0.0, 0.0, -50.0]);
    for (v, t) in [(3, 2), (5, 2), (4, 1), (4, 3)] {
        let mut buffers = Buffers::new(v, t);
        assert!(
            posed(&QUAD, &QUAD_CCW, &pose, &far_proxy(), hd(), &mut buffers).is_none(),
            "{v} {t}"
        );
    }
    let mut buffers = Buffers::new(4, 2);
    assert!(posed(&QUAD, &QUAD_CCW, &pose, &far_proxy(), hd(), &mut buffers).is_some());
}

// --- fill rule ---

/// A 5 x 5 grid of vertices built on the snapped grid from pixel `origin`
/// (even coordinates): every vertex is sub-sample 0 of a pixel with even
/// coordinates, so every vertex is a sample and every edge's midpoint is a
/// sample too. Cells of 10 px, interior vertices moved by up to 2 px on
/// each axis (so no triangle flips), diagonals alternating.
fn tie_grid(origin: [i32; 2], front_wound: bool) -> (Buffers, Vec<[u16; 3]>) {
    let mut vertices = Vec::new();
    for j in 0..5_i32 {
        for i in 0..5_i32 {
            let interior = (1..4).contains(&i) && (1..4).contains(&j);
            let (jx, jy) = if interior {
                (
                    ((i * 7 + j * 3) % 3) * 2 - 2,
                    ((i * 5 + j * 11) % 3) * 2 - 2,
                )
            } else {
                (0, 0)
            };
            let (px, py) = (origin[0] + 10 * i + jx, origin[1] + 10 * j + jy);
            vertices.push((px * 256 - 32, py * 256 - 96, 50.0));
        }
    }
    let mut triangles = Vec::new();
    for j in 0..4_u16 {
        for i in 0..4_u16 {
            let (a, b) = (j * 5 + i, j * 5 + i + 1);
            let (c, d) = (b + 5, a + 5);
            let pair = if (i + j) % 2 == 0 {
                [[a, b, c], [a, c, d]]
            } else {
                [[a, b, d], [b, c, d]]
            };
            for [x, y, z] in pair {
                triangles.push(if front_wound { [x, z, y] } else { [x, y, z] });
            }
        }
    }
    (Buffers::on_grid(&vertices, triangles.len()), triangles)
}

/// Closed containment, in i128, by the test's own arithmetic: how many
/// triangles hold `s` on their boundary or inside.
fn closed_holders(vertices: &[Snapped], triangles: &[[u16; 3]], s: [i64; 2]) -> usize {
    triangles
        .iter()
        .filter(|t| {
            let v = t.map(|i| {
                [
                    i128::from(vertices[usize::from(i)].x),
                    i128::from(vertices[usize::from(i)].y),
                ]
            });
            let s = [i128::from(s[0]), i128::from(s[1])];
            let e = |a: [i128; 2], b: [i128; 2]| {
                (b[0] - a[0]) * (s[1] - a[1]) - (b[1] - a[1]) * (s[0] - a[0])
            };
            let edges = [e(v[0], v[1]), e(v[1], v[2]), e(v[2], v[0])];
            edges.iter().all(|&x| x >= 0) || edges.iter().all(|&x| x <= 0)
        })
        .count()
}

/// Over every sample strictly inside the grid's outline: exactly one
/// triangle holds it. Returns (samples on a vertex, samples on an edge
/// and not on a vertex), so that a test can show the ties were reached.
fn exactly_one_on_tie_grid(origin: [i32; 2], frame: FrameSize) -> (usize, usize) {
    let (mut on_vertex, mut on_edge) = (0, 0);
    for front_wound in [false, true] {
        let (mut buffers, triangles) = tie_grid(origin, front_wound);
        let vertices = buffers.vertices.clone();
        let mask = PosedMask::on_grid(&triangles, buffers.get(), frame, &far_proxy()).unwrap();
        assert!(
            mask.facing.iter().all(|&f| f == mask.facing[0]),
            "the grid must not fold"
        );
        let (low_x, low_y) = (
            i64::from(origin[0]) * 256 - 32,
            i64::from(origin[1]) * 256 - 96,
        );
        let (high_x, high_y) = (low_x + 40 * 256, low_y + 40 * 256);
        for y in origin[1]..=origin[1] + 40 {
            for x in origin[0]..=origin[0] + 40 {
                for s in samples_of(x, y) {
                    if !(low_x < s[0] && s[0] < high_x && low_y < s[1] && s[1] < high_y) {
                        continue;
                    }
                    assert_eq!(
                        holders(&mask, s),
                        1,
                        "sample {s:?}, front-wound {front_wound}"
                    );
                    let is_vertex = vertices
                        .iter()
                        .any(|v| [i64::from(v.x), i64::from(v.y)] == s);
                    if is_vertex {
                        on_vertex += 1;
                    } else if closed_holders(&vertices, &triangles, s) > 1 {
                        on_edge += 1;
                    }
                }
            }
        }
    }
    (on_vertex, on_edge)
}

const TIE_PLACES: [([i32; 2], (u32, u32)); 3] = [
    ([0, 0], (1280, 720)),
    ([1238, 678], (1280, 720)),
    ([(1 << 22) - 46, (1 << 22) - 46], (1 << 22, 1 << 22)),
];

#[test]
fn a_sample_on_a_shared_edge_belongs_to_exactly_one_triangle() {
    for (origin, (w, h)) in TIE_PLACES {
        let (_, on_edge) = exactly_one_on_tie_grid(origin, size(w, h));
        assert!(on_edge > 0, "no edge tie reached at {origin:?}");
    }
}

#[test]
fn a_sample_at_a_shared_vertex_belongs_to_exactly_one_triangle() {
    for (origin, (w, h)) in TIE_PLACES {
        let (on_vertex, _) = exactly_one_on_tie_grid(origin, size(w, h));
        assert!(on_vertex > 0, "no vertex tie reached at {origin:?}");
    }
}

/// The quad's left and right edges pass through sub-sample 3's column
/// (offset +32), its top and bottom edges through sub-sample 2's row
/// (offset +32): per sample, inside on the left and top edges, outside on
/// the right and bottom ones, and never in both triangles.
fn top_and_left_on_quad(front_wound: bool) {
    let (left, top) = (10 * 256 + 32, 10 * 256 + 32);
    let (right, bottom) = (20 * 256 + 32, 20 * 256 + 32);
    let (mut buffers, triangles) = grid_quad(left, top, right, bottom, front_wound);
    let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
    let mut ties = 0;
    for y in 8..=22 {
        for x in 8..=22 {
            for s in samples_of(x, y) {
                let (sx, sy) = (s[0] as i32, s[1] as i32);
                ties += usize::from(sx == left || sx == right || sy == top || sy == bottom);
                let inside = left <= sx && sx < right && top <= sy && sy < bottom;
                assert_eq!(holders(&mask, s), usize::from(inside), "{s:?}");
            }
        }
    }
    assert!(ties > 0);
}

/// Worked example: T1 = (0,0), (256,0), (0,256) and
/// T2 = (256,0), (256,256), (0,256) share the diagonal; the sample
/// (128,128) on it is in T2 only. (128,0) lies on T1's top edge and
/// (0,128) on its left edge: both in T1.
fn worked_example(front_wound: bool) {
    let vertices = [
        (0, 0, 50.0),
        (256, 0, 50.0),
        (0, 256, 50.0),
        (256, 256, 50.0),
    ];
    let triangles = if front_wound {
        [[0, 2, 1], [1, 2, 3]]
    } else {
        [[0, 1, 2], [1, 3, 2]]
    };
    let mut buffers = Buffers::on_grid(&vertices, 2);
    let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
    let (t1, t2) = (mask.triangle(0).unwrap(), mask.triangle(1).unwrap());
    assert!(!t1.contains([128, 128]));
    assert!(t2.contains([128, 128]));
    assert!(t1.contains([128, 0]));
    assert!(t1.contains([0, 128]));
}

#[test]
fn top_and_left_edges_are_inside_bottom_and_right_are_not() {
    top_and_left_on_quad(false);
    worked_example(false);
}

#[test]
fn top_and_left_edges_are_inside_bottom_and_right_are_not_for_a_front_wound_quad() {
    top_and_left_on_quad(true);
    worked_example(true);
}

#[test]
fn coverage_of_a_quad_on_whole_pixels_is_as_computed_by_hand() {
    // Edges half a pixel from the centres of columns and rows 10 and 19:
    // no sub-sample lies on them; pixels 10..=19 are covered at all four.
    let (lo, hi) = (10 * 256 - 128, 20 * 256 - 128);
    let (mut buffers, triangles) = grid_quad(lo, lo, hi, hi, false);
    let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
    for y in 7..=22 {
        for x in 7..=22 {
            let inside = (10..=19).contains(&x) && (10..=19).contains(&y);
            assert_eq!(
                mask.coverage(pixel(x, y)),
                if inside { 4 } else { 0 },
                "({x}, {y})"
            );
        }
    }
}

/// A small deterministic generator for the random-pose tests.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.next()
    }
}

/// A rotation from two vectors by Gram-Schmidt (rows are the basis).
fn gram_schmidt(u: [f32; 3], v: [f32; 3]) -> Option<[[f32; 3]; 3]> {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let norm = |a: [f32; 3]| {
        let n = dot(a, a).sqrt();
        (n > 1e-3).then(|| a.map(|x| x / n))
    };
    let e1 = norm(u)?;
    let d = dot(v, e1);
    let e2 = norm([v[0] - d * e1[0], v[1] - d * e1[1], v[2] - d * e1[2]])?;
    let e3 = [
        e1[1] * e2[2] - e1[2] * e2[1],
        e1[2] * e2[0] - e1[0] * e2[2],
        e1[0] * e2[1] - e1[1] * e2[0],
    ];
    Some([e1, e2, e3])
}

/// The module's three conditions (snap, orient, top-left), in i128 on the
/// vertices as snapped: a triangle of zero doubled area holds nothing, one
/// of negative area is turned to positive by swapping b and c, and a sample
/// is inside when on every edge e > 0, or e == 0 on a top edge (dy == 0
/// and dx > 0) or a left edge (dy < 0).
fn reference_inside(v: [[i128; 2]; 3], s: [i128; 2]) -> bool {
    let e = |a: [i128; 2], b: [i128; 2], p: [i128; 2]| {
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    };
    let area = e(v[0], v[1], v[2]);
    if area == 0 {
        return false;
    }
    let [a, b, c] = if area < 0 { [v[0], v[2], v[1]] } else { v };
    [(a, b), (b, c), (c, a)].iter().all(|&(p, q)| {
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let value = e(p, q, s);
        value > 0 || (value == 0 && ((dy == 0 && dx > 0) || dy < 0))
    })
}

/// A pose in front of the camera, from the generator; `None` when the two
/// random vectors are too close to parallel.
fn random_pose(random: &mut Lcg) -> Option<FacePose> {
    let u = [0; 3].map(|_| random.range(-1.0, 1.0));
    let v = [0; 3].map(|_| random.range(-1.0, 1.0));
    let rotation = gram_schmidt(u, v)?;
    let t = [
        random.range(-8.0, 8.0),
        random.range(-5.0, 5.0),
        random.range(-80.0, -40.0),
    ];
    FacePose::new(rotation, t, random.range(0.5, 1.0))
}

/// How many of pixel (x, y)'s samples some triangle holds, by
/// [`reference_inside`] on the snapped vertices `grid`.
fn reference_coverage(grid: &[[i128; 2]], triangles: &[[u16; 3]], x: i32, y: i32) -> usize {
    samples_of(x, y)
        .iter()
        .filter(|s| {
            let s = [i128::from(s[0]), i128::from(s[1])];
            triangles
                .iter()
                .any(|t| reference_inside(t.map(|i| grid[usize::from(i)]), s))
        })
        .count()
}

/// Compares `coverage` with the reference on every pixel of every second
/// row of the box around the posed vertices (1280 x 720).
fn assert_coverage_matches_reference(mask: &PosedMask<'_, '_>, triangles: &[[u16; 3]]) {
    let grid: Vec<[i128; 2]> = mask
        .vertices
        .iter()
        .map(|v| [i128::from(v.x), i128::from(v.y)])
        .collect();
    let px = |g: i32| g.div_euclid(256);
    let x0 = mask.vertices.iter().map(|v| px(v.x)).min().unwrap() - 1;
    let x1 = mask.vertices.iter().map(|v| px(v.x)).max().unwrap() + 1;
    let y0 = mask.vertices.iter().map(|v| px(v.y)).min().unwrap() - 1;
    let y1 = mask.vertices.iter().map(|v| px(v.y)).max().unwrap() + 1;
    for y in (y0.max(0)..=y1.min(719)).step_by(2) {
        for x in x0.max(0)..=x1.min(1279) {
            let reference = reference_coverage(&grid, triangles, x, y);
            assert_eq!(
                usize::from(mask.coverage(pixel(x, y))),
                reference,
                "({x}, {y})"
            );
        }
    }
}

#[test]
fn coverage_equals_a_reference_on_random_poses() {
    // With a proxy no ray meets, every nearest fragment is drawn, so a
    // sample is drawn exactly when some triangle holds it.
    let (positions, triangles) = bent_grid();
    let mut random = Lcg(7);
    let mut posed_count = 0;
    for _ in 0..4 {
        let Some(pose) = random_pose(&mut random) else {
            continue;
        };
        let mut buffers = Buffers::new(positions.len(), triangles.len());
        let proxy = far_proxy();
        let Some(mask) = posed(&positions, &triangles, &pose, &proxy, hd(), &mut buffers) else {
            continue;
        };
        posed_count += 1;
        assert_coverage_matches_reference(&mask, &triangles);
    }
    assert!(posed_count >= 3, "{posed_count}");
}

// --- nearest fragment and back faces ---

fn centre_fragment(mask: &PosedMask<'_, '_>) -> Option<Fragment> {
    let mut nearest = [None];
    mask.nearest_fragments(&[[640 * 256, 360 * 256]], &mut nearest);
    nearest[0]
}

#[test]
fn the_nearer_of_two_layers_is_the_fragment() {
    let mut buffers = Buffers::new(8, 4);
    let mask = posed(
        &FOLD,
        &FOLD_TRIANGLES,
        &at([0.0, 0.0, -50.0]),
        &far_proxy(),
        hd(),
        &mut buffers,
    )
    .unwrap();
    let fragment = centre_fragment(&mask).unwrap();
    assert_eq!((fragment.depth, fragment.facing), (50.0, Facing::Front));

    // Turned half a way round, the folded-back layer is nearer (49 cm) and
    // faces the camera.
    let turned = FacePose::new(TURNED, [0.0, 0.0, -50.0], 1.0).unwrap();
    let mut buffers = Buffers::new(8, 4);
    let mask = posed(
        &FOLD,
        &FOLD_TRIANGLES,
        &turned,
        &far_proxy(),
        hd(),
        &mut buffers,
    )
    .unwrap();
    let fragment = centre_fragment(&mask).unwrap();
    assert_eq!((fragment.depth, fragment.facing), (49.0, Facing::Front));
}

#[test]
fn ties_go_to_the_lower_triangle_index() {
    // The same triangle twice at the same depths, once Back and once Front,
    // with the proxy in front of both: the Back one hides the pixel only
    // when it comes first.
    let c = 640 * 256;
    let vertices = [
        (c - 2560, 360 * 256 - 2560, 50.0),
        (c + 2560, 360 * 256 - 2560, 50.0),
        (c, 360 * 256 + 2560, 50.0),
    ];
    let proxy = head([0.0, 0.0, -10.0], [5.0, 5.0, 5.0]);
    let back_then_front = [[0, 1, 2], [0, 2, 1]];
    let mut buffers = Buffers::on_grid(&vertices, 2);
    let mask = grid_mask(&back_then_front, &mut buffers, &proxy);
    assert_eq!(
        (mask.facing[0], mask.facing[1]),
        (Facing::Back, Facing::Front)
    );
    assert_eq!(mask.coverage(pixel(640, 360)), 0);

    let front_then_back = [[0, 2, 1], [0, 1, 2]];
    let mut buffers = Buffers::on_grid(&vertices, 2);
    let mask = grid_mask(&front_then_back, &mut buffers, &proxy);
    assert_eq!(mask.coverage(pixel(640, 360)), 4);
}

/// A proxy of radius `radius` centred at `centre` in CAMERA space, for the
/// pose `at([0.0, 0.0, -50.0])` (the proxy is given in the canonical frame,
/// which that pose moves 50 cm away).
fn proxy_in_camera(centre: [f32; 3], radii: [f32; 3]) -> HeadProxy {
    head([centre[0], centre[1], centre[2] + 50.0], radii)
}

/// The quad wound backwards (Back at the identity pose) at 50 cm, with
/// `proxy`: the coverage of the frame's centre pixel.
fn back_quad_centre_coverage(proxy: &HeadProxy) -> u8 {
    let mut buffers = Buffers::new(4, 2);
    let mask = posed(
        &QUAD,
        &QUAD_CW,
        &at([0.0, 0.0, -50.0]),
        proxy,
        hd(),
        &mut buffers,
    )
    .unwrap();
    assert!(mask.facing.iter().all(|&f| f == Facing::Back));
    mask.coverage(pixel(640, 360))
}

#[test]
fn a_back_face_in_front_of_the_proxy_is_drawn() {
    // The proxy on the axis 65 cm away: behind the face.
    assert_eq!(
        back_quad_centre_coverage(&proxy_in_camera([0.0, 0.0, -70.0], [5.0; 3])),
        4
    );
}

#[test]
fn a_back_face_behind_the_proxy_is_not() {
    // The proxy's surface 25 cm away: in front of the face.
    assert_eq!(
        back_quad_centre_coverage(&proxy_in_camera([0.0, 0.0, -30.0], [5.0; 3])),
        0
    );
}

#[test]
fn a_nearest_back_face_hidden_by_the_proxy_is_not_drawn_even_with_a_front_face_behind_it() {
    // The back-wound quad at 50 cm, a front-wound one at 60 cm behind it.
    let mut positions = QUAD.to_vec();
    positions.extend(QUAD.map(|p| [p[0], p[1], -10.0]));
    let triangles = [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
    let proxy = proxy_in_camera([0.0, 0.0, -30.0], [5.0; 3]);
    let mut buffers = Buffers::new(8, 4);
    let mask = posed(
        &positions,
        &triangles,
        &at([0.0, 0.0, -50.0]),
        &proxy,
        hd(),
        &mut buffers,
    )
    .unwrap();
    assert_eq!(
        mask.facing,
        &[Facing::Back, Facing::Back, Facing::Front, Facing::Front]
    );
    assert_eq!(mask.coverage(pixel(640, 360)), 0);
}

#[test]
fn a_ray_that_misses_the_proxy_leaves_back_faces_drawn() {
    // A small proxy 20 cm to the side, nearer than the face.
    assert_eq!(
        back_quad_centre_coverage(&proxy_in_camera([20.0, 0.0, -30.0], [1.0; 3])),
        4
    );
}

#[test]
fn the_camera_inside_the_proxy_counts_as_a_miss() {
    // The camera is inside: the ray leaves the proxy at 15 cm, before the
    // face, but its entry is behind the camera, so there is no proxy.
    assert_eq!(
        back_quad_centre_coverage(&proxy_in_camera([0.0, 0.0, -5.0], [10.0; 3])),
        4
    );
}

fn proxy_depth(proxy: &HeadProxy, pose: &FacePose, s: [i64; 2]) -> Option<f32> {
    // The bent grid only carries the proxy (a flat quad turned a quarter is
    // edge-on, so it would not pose): both are placed by `pose`.
    let (positions, triangles) = bent_grid();
    let mut buffers = Buffers::new(positions.len(), triangles.len());
    let mask = posed(&positions, &triangles, pose, proxy, hd(), &mut buffers)?;
    mask.proxy.depth(s)
}

#[test]
fn the_proxys_depth_on_its_centre_ray_is_the_centres_depth_minus_the_radius() {
    // The pose puts the canonical origin 50 cm away, so a proxy centred at
    // canonical z = 10 is 40 cm away, on the optical axis: 40 - 5 along z.
    let pose = at([0.0, 0.0, -50.0]);
    let depth = proxy_depth(
        &head([0.0, 0.0, 10.0], [3.0, 4.0, 5.0]),
        &pose,
        [640 * 256, 360 * 256],
    )
    .unwrap();
    assert!((depth - 35.0).abs() < 1e-4, "{depth}");

    // Off the axis, a sphere of radius 5 at C = (10, 0, -40), the sample at
    // C's projection: the entry is (|C| - r) times -C.z / |C| deep.
    let sphere = head([10.0, 0.0, 10.0], [5.0; 3]);
    let f = 720.0 / (2.0 * CAMERA_TAN_HALF_FOV);
    let sx = ((640.0 + f * 10.0 / 40.0) * 256.0_f32).round() as i64;
    let depth = proxy_depth(&sphere, &pose, [sx, 360 * 256]).unwrap();
    let length = 1700.0_f32.sqrt();
    let expected = (length - 5.0) * 40.0 / length;
    assert!((depth - expected).abs() < 1e-3, "{depth} vs {expected}");
}

#[test]
fn the_proxy_scales_and_turns_with_the_pose() {
    // Radii (1, 1, 3) about the canonical origin, the pose 50 cm away at
    // scale 2: 50 - 2 * 3 on the axis; turned a quarter about the vertical
    // axis the long radius lies across the view: 50 - 2 * 1.
    let proxy = head([0.0; 3], [1.0, 1.0, 3.0]);
    let centre = [640 * 256, 360 * 256];
    let straight = FacePose::new(IDENTITY, [0.0, 0.0, -50.0], 2.0).unwrap();
    let depth = proxy_depth(&proxy, &straight, centre).unwrap();
    assert!((depth - 44.0).abs() < 1e-4, "{depth}");
    let quarter = [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]];
    let turned = FacePose::new(quarter, [0.0, 0.0, -50.0], 2.0).unwrap();
    let depth = proxy_depth(&proxy, &turned, centre).unwrap();
    assert!((depth - 48.0).abs() < 1e-4, "{depth}");

    // A turn about one axis leaves an axis-aligned ellipsoid mirror-
    // symmetric, so R and R^T would agree above. A general pose, an
    // off-centre ellipsoid and a sample off the axis, against the ray's
    // entry solved in f64 in the ellipsoid's own frame (R^T applied).
    let rotation = gram_schmidt([0.3, -0.5, 0.8], [0.9, 0.4, -0.1]).unwrap();
    let pose = FacePose::new(rotation, [2.0, -1.0, -45.0], 1.5).unwrap();
    let proxy = head([0.5, -0.75, -2.5], [7.15, 11.5, 6.9]);
    let s = [700 * 256 + 32, 330 * 256 - 96];
    let expected = reference_entry(&pose, &proxy, s);
    let depth = proxy_depth(&proxy, &pose, s).unwrap();
    assert!(
        (f64::from(depth) - expected).abs() < 1e-3,
        "{depth} vs {expected}"
    );
}

/// The depth at which the ray through grid sample `s` (1280 x 720) enters
/// the ellipsoid `proxy` placed by `pose`, in f64: the smaller root of
/// |diag(1 / (scale r)) R^T (t d - C)|^2 = 1.
fn reference_entry(pose: &FacePose, proxy: &HeadProxy, s: [i64; 2]) -> f64 {
    let r = pose.rotation().map(|row| row.map(f64::from));
    let (scale, t) = (
        f64::from(pose.scale()),
        pose.translation_cm().map(f64::from),
    );
    let c = proxy.centre.map(f64::from);
    let centre: [f64; 3] =
        std::array::from_fn(|i| scale * (r[i][0] * c[0] + r[i][1] * c[1] + r[i][2] * c[2]) + t[i]);
    let f = 720.0 / (2.0 * f64::from(CAMERA_TAN_HALF_FOV));
    let d = [
        (s[0] as f64 / 256.0 - 640.0) / f,
        -(s[1] as f64 / 256.0 - 360.0) / f,
        -1.0,
    ];
    // Into the ellipsoid's frame: R^T v, divided per axis by scale * r.
    let local = |v: [f64; 3]| -> [f64; 3] {
        std::array::from_fn(|i| {
            (r[0][i] * v[0] + r[1][i] * v[1] + r[2][i] * v[2]) / (scale * f64::from(proxy.radii[i]))
        })
    };
    let (dl, cl) = (local(d), local(centre));
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (a, b, k) = (dot(dl, dl), -dot(dl, cl), dot(cl, cl) - 1.0);
    (-b - (b * b - a * k).sqrt()) / a
}

/// A tilted triangle on the grid: A (40 cm), B (50 cm), C (66 cm); Back
/// as listed, Front with B and C swapped.
const TILTED: [(i32, i32, f32); 3] = [
    (2560, 2560, 40.0),
    (2560 + 7680, 2560, 50.0),
    (2560, 2560 + 7680, 66.0),
];

fn tilted(front: bool) -> (Buffers, [[u16; 3]; 1]) {
    let triangles = if front { [[0, 2, 1]] } else { [[0, 1, 2]] };
    (Buffers::on_grid(&TILTED, 1), triangles)
}

#[test]
fn the_depth_at_a_vertex_is_that_vertexs_depth() {
    for front in [false, true] {
        let (mut buffers, triangles) = tilted(front);
        let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
        assert_eq!(
            mask.facing[0],
            if front { Facing::Front } else { Facing::Back }
        );
        let triangle = mask.triangle(0).unwrap();
        for (x, y, depth) in TILTED {
            let at = triangle.depth([i64::from(x), i64::from(y)]);
            assert!((at - depth).abs() < 1e-4, "front {front}: {at} vs {depth}");
        }
    }
}

#[test]
fn the_depth_at_the_centroid_is_the_mean_of_the_three() {
    for front in [false, true] {
        let (mut buffers, triangles) = tilted(front);
        let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
        let at = mask.triangle(0).unwrap().depth([5120, 5120]);
        assert!((at - 52.0).abs() < 1e-4, "front {front}: {at}");
    }
}

#[test]
fn the_interpolated_depth_stays_within_the_triangles_vertex_depths() {
    // A sliver 400 px long and under a hundredth of a pixel high.
    let vertices = [(0, 0, 40.0), (256 * 200, 2, 60.0), (256 * 400, 0, 50.0)];
    let mut buffers = Buffers::on_grid(&vertices, 1);
    let triangles = [[0, 1, 2]];
    let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
    let triangle = mask.triangle(0).unwrap();
    for y in -3..=3 {
        for x in (0..=400).step_by(7) {
            for s in samples_of(x, y) {
                let depth = triangle.depth(s);
                assert!((40.0..=60.0).contains(&depth), "{s:?}: {depth}");
            }
        }
    }
}

// --- coverage and opaque ---

#[test]
fn coverage_counts_the_drawn_sub_samples() {
    // A triangle whose left edge is the vertical line x = X through the
    // column of pixel 10 (samples at 2464, 2528, 2592, 2656), the rest far to
    // the right: the samples at or right of X are drawn.
    for (x, expected) in [
        (2660, 0),
        // On the left edge, at the pixel's right-most sample: the edge's
        // box touches the samples' box only at that column.
        (2656, 1),
        (2624, 1),
        (2592, 2),
        (2560, 2),
        (2496, 3),
        (2400, 4),
    ] {
        let vertices = [
            (x, 0, 50.0),
            (x + 256 * 100, 256 * 20, 50.0),
            (x, 256 * 40, 50.0),
        ];
        let mut buffers = Buffers::on_grid(&vertices, 1);
        let triangles = [[0, 1, 2]];
        let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
        assert_eq!(mask.coverage(pixel(10, 10)), expected, "X = {x}");
    }
}

fn opaque_one(mask: &PosedMask<'_, '_>, point: [f32; 2]) -> bool {
    let mut opaque = [true];
    mask.opaque_at(&[point], &mut opaque);
    opaque[0]
}

#[test]
fn opaque_is_coverage_four_of_the_pixel_that_holds_the_point() {
    let (lo, hi) = (10 * 256 - 128, 20 * 256 - 128);
    let (mut buffers, triangles) = grid_quad(lo, lo, hi, hi, false);
    let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
    for (point, expected) in [
        ([9.5, 15.0], true),
        ([9.49, 15.0], false),
        ([19.49, 15.0], true),
        ([19.5, 15.0], false),
        ([15.0, 9.5], true),
        ([15.0, 19.5], false),
    ] {
        assert_eq!(opaque_one(&mask, point), expected, "{point:?}");
    }

    // Pixel 0 covered, pixel 1 not.
    let (mut buffers, triangles) = grid_quad(-128, -128, 128, 10 * 256 - 128, false);
    let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
    assert!(opaque_one(&mask, [0.499_999_97, 5.0]));
    assert!(!opaque_one(&mask, [0.5, 5.0]));
    assert!(opaque_one(&mask, [-0.49, 5.0]));
    assert!(
        !opaque_one(&mask, [-0.5, 5.0]),
        "pixel -1 is outside the frame"
    );
}

fn bent_mask_points() -> Vec<[f32; 2]> {
    let mut points = Vec::new();
    for k in 0..23 {
        points.push([480.0 + 12.0 * k as f32, 250.0 + 9.0 * k as f32]);
    }
    points
}

fn single_answers(mask: &PosedMask<'_, '_>, points: &[[f32; 2]]) -> Vec<bool> {
    points.iter().map(|&p| opaque_one(mask, p)).collect()
}

fn with_bent_mask(check: impl FnOnce(&PosedMask<'_, '_>)) {
    let (positions, triangles) = bent_grid();
    let mut buffers = Buffers::new(positions.len(), triangles.len());
    let pose = FacePose::new(IDENTITY, [0.0, 0.0, -20.0], 1.0).unwrap();
    let mask = posed(
        &positions,
        &triangles,
        &pose,
        &far_proxy(),
        hd(),
        &mut buffers,
    )
    .unwrap();
    check(&mask);
}

#[test]
fn opaque_at_answers_all_points_as_single_queries_do() {
    with_bent_mask(|mask| {
        let points = &bent_mask_points()[..7];
        let mut opaque = [false; 7];
        mask.opaque_at(points, &mut opaque);
        assert_eq!(opaque.to_vec(), single_answers(mask, points));
        assert!(
            opaque.iter().any(|&o| o) && opaque.iter().any(|&o| !o),
            "{opaque:?}"
        );
    });
}

#[test]
fn opaque_at_with_a_longer_output_sets_the_rest_false() {
    with_bent_mask(|mask| {
        let points = [[640.0, 360.0]; 3];
        let mut opaque = [true; 10];
        mask.opaque_at(&points, &mut opaque);
        assert_eq!(
            opaque,
            [
                true, true, true, false, false, false, false, false, false, false
            ]
        );

        // A shorter output: only its entries are answered.
        let mut opaque = [false; 2];
        mask.opaque_at(&[[640.0, 360.0]; 5], &mut opaque);
        assert_eq!(opaque, [true, true]);
    });
}

#[test]
fn opaque_at_with_more_points_than_a_chunk_equals_single_queries() {
    with_bent_mask(|mask| {
        let points = bent_mask_points();
        assert!(points.len() > 2 * CHUNK);
        let mut opaque = vec![false; points.len()];
        mask.opaque_at(&points, &mut opaque);
        assert_eq!(opaque, single_answers(mask, &points));
        assert!(opaque.iter().filter(|&&o| o).count() > CHUNK);
    });
}

#[test]
fn opaque_at_with_a_nan_point_in_a_chunk_answers_the_others_as_single_queries_do() {
    with_bent_mask(|mask| {
        let mut points = bent_mask_points();
        points[1] = [f32::NAN, 360.0];
        points[3] = [f32::INFINITY, f32::NEG_INFINITY];
        points[4] = [1e30, -1e30];
        points[6] = [-5.0, 360.0];
        points[9] = [640.0, f32::NAN];
        let mut opaque = vec![true; points.len()];
        mask.opaque_at(&points, &mut opaque);
        assert_eq!(opaque, single_answers(mask, &points));
        for k in [1, 3, 4, 6, 9] {
            assert!(!opaque[k], "{k}");
        }
        assert!(opaque.iter().any(|&o| o));
    });
}

#[test]
fn pose_mask_is_none_for_a_frame_larger_than_the_range() {
    let pose = at([0.0, 0.0, -50.0]);
    let mut buffers = Buffers::new(4, 2);
    for (w, h) in [
        ((1 << 22) + 1, 720),
        (1280, (1 << 22) + 1),
        (i32::MAX as u32, i32::MAX as u32),
    ] {
        assert!(
            posed(
                &QUAD,
                &QUAD_CCW,
                &pose,
                &far_proxy(),
                size(w, h),
                &mut buffers
            )
            .is_none(),
            "{w} x {h}"
        );
    }
    assert!(
        posed(
            &QUAD,
            &QUAD_CCW,
            &pose,
            &far_proxy(),
            size(1 << 22, 1 << 22),
            &mut buffers
        )
        .is_some()
    );
}

#[test]
fn coverage_is_zero_for_a_pixel_outside_the_frame() {
    // A quad larger than the frame at 50 cm.
    let big: Vec<[f32; 3]> = QUAD.iter().map(|p| p.map(|v| v * 100.0)).collect();
    let mut buffers = Buffers::new(4, 2);
    let mask = posed(
        &big,
        &QUAD_CCW,
        &at([0.0, 0.0, -50.0]),
        &far_proxy(),
        hd(),
        &mut buffers,
    )
    .unwrap();
    for inside in [pixel(0, 0), pixel(1279, 719), pixel(640, 360)] {
        assert_eq!(mask.coverage(inside), 4);
    }
    for outside in [
        pixel(-1, 5),
        pixel(1280, 5),
        pixel(5, -1),
        pixel(5, 720),
        pixel(i32::MAX, i32::MIN),
        pixel(i32::MIN, i32::MAX),
    ] {
        assert_eq!(mask.coverage(outside), 0, "{outside:?}");
    }
}

#[test]
fn a_point_outside_the_frame_or_not_finite_is_not_opaque() {
    let big: Vec<[f32; 3]> = QUAD.iter().map(|p| p.map(|v| v * 100.0)).collect();
    let mut buffers = Buffers::new(4, 2);
    let mask = posed(
        &big,
        &QUAD_CCW,
        &at([0.0, 0.0, -50.0]),
        &far_proxy(),
        hd(),
        &mut buffers,
    )
    .unwrap();
    assert!(opaque_one(&mask, [640.0, 360.0]));
    for point in [
        [-0.5, 5.0],
        [1279.5, 5.0],
        [5.0, -0.6],
        [5.0, 719.5],
        [f32::NAN, 5.0],
        [5.0, f32::INFINITY],
        [f32::NEG_INFINITY, 5.0],
        [3e9, 5.0],
        [5.0, -3e9],
    ] {
        assert!(!opaque_one(&mask, point), "{point:?}");
    }
}

#[test]
fn the_sub_samples_are_the_4x_rotated_grid() {
    // Vulkan's standard 4x locations, in sixteenths from the pixel's
    // upper-left corner, then from its centre in 1/256.
    let sixteenths = [[6, 2], [14, 6], [2, 10], [10, 14]];
    let from_centre = sixteenths.map(|[x, y]| [(x - 8) * 16, (y - 8) * 16]);
    assert_eq!(SUBSAMPLES, from_centre);
    assert_eq!(
        SUBSAMPLES.map(|[x, y]| [i64::from(x), i64::from(y)]),
        OFFSETS
    );
}

#[test]
fn opaque_needs_all_the_sub_samples() {
    // The triangle of `coverage_counts_the_drawn_sub_samples`, its left
    // edge placed so that pixel (10, 10) has 1, 2, 3 and 4 samples drawn.
    for (x, coverage) in [(2624, 1), (2592, 2), (2496, 3), (2400, 4)] {
        let vertices = [
            (x, 0, 50.0),
            (x + 256 * 100, 256 * 20, 50.0),
            (x, 256 * 40, 50.0),
        ];
        let mut buffers = Buffers::on_grid(&vertices, 1);
        let triangles = [[0, 1, 2]];
        let mask = grid_mask(&triangles, &mut buffers, &far_proxy());
        let counted = mask.coverage(pixel(10, 10));
        assert_eq!(counted, coverage, "X = {x}");
        let opaque = opaque_one(&mask, [10.0, 10.0]);
        assert_eq!(opaque, coverage == 4, "X = {x}");
        assert_eq!(opaque, usize::from(counted) == SUBSAMPLES.len(), "X = {x}");
    }
}

#[test]
fn a_head_proxy_with_a_zero_or_non_finite_radius_is_refused() {
    assert!(HeadProxy::new([0.0, -0.75, -2.5], [7.15, 11.5, 6.9]).is_some());
    for bad in [0.0, -0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for axis in 0..3 {
            let mut radii = [5.0; 3];
            radii[axis] = bad;
            assert!(HeadProxy::new([0.0; 3], radii).is_none(), "radius {bad}");
        }
    }
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for axis in 0..3 {
            let mut centre = [0.0; 3];
            centre[axis] = bad;
            assert!(HeadProxy::new(centre, [5.0; 3]).is_none(), "centre {bad}");
        }
    }
}

#[test]
fn pose_mask_is_none_when_the_posed_proxy_is_not_finite() {
    // A mesh given in units of 1e30 at scale 1e-30 poses normally, but a
    // proxy of radius 1e-10 then has a placed radius of 1e-40, whose
    // inverse is not a finite f32.
    let huge: Vec<[f32; 3]> = QUAD.iter().map(|p| p.map(|v| v * 1e30)).collect();
    let pose = FacePose::new(IDENTITY, [0.0, 0.0, -50.0], 1e-30).unwrap();
    // The control: a proxy given in the same units places to ordinary
    // numbers (radius 1 cm, 1 km to the side) and the mask poses.
    let scaled = head([1e35, 0.0, 0.0], [1e30; 3]);
    let mut buffers = Buffers::new(4, 2);
    assert!(posed(&huge, &QUAD_CCW, &pose, &scaled, hd(), &mut buffers).is_some());
    let tiny = head([0.0; 3], [1e-10; 3]);
    assert!(posed(&huge, &QUAD_CCW, &pose, &tiny, hd(), &mut buffers).is_none());
}

#[test]
fn a_back_face_exactly_at_the_proxys_depth_is_not_drawn() {
    // The proxy's depth at the centre sample, then a flat Back triangle at
    // exactly that depth (the clamp to its vertex depths makes the
    // interpolated depth exact): proxy depth <= fragment depth, dropped.
    let proxy = head([0.0, 0.0, -40.0], [5.0; 3]);
    let s = [640 * 256, 360 * 256];
    let probe = [(0, 0, 50.0), (2560, 0, 50.0), (0, 2560, 50.0)];
    let mut buffers = Buffers::on_grid(&probe, 1);
    let triangles = [[0, 1, 2]];
    let depth = grid_mask(&triangles, &mut buffers, &proxy)
        .proxy
        .depth(s)
        .unwrap();
    let (cx, cy) = (640 * 256, 360 * 256);
    let flat = [
        (cx - 2560, cy - 2560, depth),
        (cx + 2560, cy - 2560, depth),
        (cx, cy + 2560, depth),
    ];
    let mut buffers = Buffers::on_grid(&flat, 1);
    let mask = grid_mask(&triangles, &mut buffers, &proxy);
    assert_eq!(mask.facing[0], Facing::Back);
    let mut nearest = [None];
    mask.nearest_fragments(&[s], &mut nearest);
    assert_eq!(nearest[0].map(|f| f.depth), Some(depth));
    assert!(!mask.drawn(s, nearest[0]));
}

#[test]
fn the_proxy_ray_meets_a_projected_surface_point_at_its_depth() {
    // A sphere of radius 5 cm at C = (3, 2, -40) (the pose moves the
    // canonical origin 50 cm away). The surface point in the direction
    // from C halfway between -C and +x faces the camera and is tilted
    // about 40 degrees, so a half-pixel shift of the ray moves the entry by
    // about 0.03 cm. The snap moves the ray by at most 1/512 px, under
    // 1e-4 cm of depth at this tilt: 1e-3 holds that with room.
    let pose = at([0.0, 0.0, -50.0]);
    let proxy = head([3.0, 2.0, 10.0], [5.0; 3]);
    let centre = [3.0_f32, 2.0, -40.0];
    let length = (centre[0] * centre[0] + centre[1] * centre[1] + centre[2] * centre[2]).sqrt();
    let towards = centre.map(|c| -c / length);
    let mixed = [towards[0] + 0.85, towards[1], towards[2]];
    let norm = (mixed[0] * mixed[0] + mixed[1] * mixed[1] + mixed[2] * mixed[2]).sqrt();
    let surface: [f32; 3] = std::array::from_fn(|i| centre[i] + 5.0 * mixed[i] / norm);
    let projected = garim_core::project(surface, hd()).unwrap();
    let s = [
        (projected.x() * 256.0).round() as i64,
        (projected.y() * 256.0).round() as i64,
    ];
    let depth = proxy_depth(&proxy, &pose, s).unwrap();
    assert!(
        (depth - projected.depth()).abs() < 1e-3,
        "{depth} vs {}",
        projected.depth()
    );
}

// --- properties ---

fn coordinate() -> impl Strategy<Value = f32> {
    prop_oneof![
        8 => -100.0_f32..5000.0,
        1 => Just(f32::NAN),
        1 => Just(f32::INFINITY),
        1 => any::<f32>(),
    ]
}

fn side() -> impl Strategy<Value = u32> {
    prop_oneof![10 => 1_u32..=4096, 1 => Just(1_u32 << 22)]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn opaque_at_agrees_with_full_coverage_of_the_pixel_that_holds_the_point(
        u in prop::array::uniform3(-1.0_f32..1.0),
        v in prop::array::uniform3(-1.0_f32..1.0),
        t in (-40.0_f32..40.0, -40.0_f32..40.0, -300.0_f32..-1.5),
        scale in 0.5_f32..2.0,
        (width, height) in (side(), side()),
        points in prop::collection::vec((coordinate(), coordinate()), 0..12),
        pixels in prop::collection::vec((any::<i32>(), any::<i32>()), 0..4),
        near in prop::collection::vec((0_usize..25, -3.0_f32..3.0, -3.0_f32..3.0), 0..16),
    ) {
        let rotation = gram_schmidt(u, v);
        prop_assume!(rotation.is_some());
        let pose = FacePose::new(rotation.unwrap(), [t.0, t.1, t.2], scale);
        prop_assume!(pose.is_some());
        let pose = pose.unwrap();
        let (positions, triangles) = bent_grid();
        let proxy = head([0.0, -0.75, -2.5], [7.15, 11.5, 6.9]);
        let mut buffers = Buffers::new(positions.len(), triangles.len());
        let frame = size(width, height);
        let Some(mask) = posed(&positions, &triangles, &pose, &proxy, frame, &mut buffers) else {
            return Ok(());
        };
        for (x, y) in pixels {
            prop_assert!(mask.coverage(pixel(x, y)) <= 4);
        }
        // Points near the posed vertices reach the outline's partly covered
        // pixels, which points drawn over the whole frame almost never do.
        let mut points: Vec<[f32; 2]> = points.into_iter().map(|(x, y)| [x, y]).collect();
        for (k, dx, dy) in near {
            let v = mask.vertices[k];
            points.push([v.x as f32 / 256.0 + dx, v.y as f32 / 256.0 + dy]);
        }
        let mut opaque = vec![true; points.len() + 1];
        mask.opaque_at(&points, &mut opaque);
        prop_assert!(!opaque[points.len()]);
        for (point, answer) in points.iter().zip(&opaque) {
            let held = point[0].is_finite() && point[1].is_finite() && {
                let (x, y) = (point[0].round(), point[1].round());
                x >= 0.0 && y >= 0.0 && x < width as f32 && y < height as f32
            };
            let expected = held && mask.coverage(pixel(point[0].round() as i32, point[1].round() as i32)) as usize == SUBSAMPLES.len();
            prop_assert_eq!(*answer, expected, "{:?}", point);
        }
    }
}

// --- the trust test (MaskShape::covers) ---

/// A shape over meshes leaked for the test's lifetime (a shape holds
/// `'static` slices, as the compiled asset's are), with flat drawing data
/// the trust test does not read: no cords and 2 x 2 blank maps.
fn leaked_shape(
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u16; 3]>,
    proxy: HeadProxy,
) -> Option<MaskShape> {
    use crate::mask_draw::{MaskAsset, MaskMaps, VertexData};
    let n = positions.len();
    let maps = MaskMaps::new(
        (2, 2),
        Vec::leak(vec![[128, 128, 255, 0]; 4]),
        Vec::leak(vec![[0; 4]; 4]),
        Vec::leak(vec![0; 4]),
        [1.0, 1.0],
    )?;
    let vertices = VertexData {
        normals: Vec::leak(vec![[0.0, 0.0, 1.0]; n]),
        tangents: Vec::leak(vec![[1.0, 0.0, 0.0]; n]),
        map_coords: Vec::leak(vec![[0.5, 0.5]; n]),
        occlusion: Vec::leak(vec![1.0; n]),
    };
    let asset = MaskAsset::new(
        Vec::leak(positions),
        Vec::leak(triangles),
        vertices,
        &[],
        maps,
    )?;
    MaskShape::new(asset, proxy)
}

/// The quad scaled to a 10 cm square, wound as `triangles`.
fn square(triangles: [[u16; 3]; 2], proxy: HeadProxy) -> MaskShape {
    let positions = QUAD.iter().map(|p| p.map(|v| v * 5.0)).collect();
    leaked_shape(positions, triangles.to_vec(), proxy).unwrap()
}

/// The square, front-facing, with a proxy no ray meets.
fn front_square() -> MaskShape {
    square(QUAD_CCW, far_proxy())
}

fn test_points(nose_tip: [f32; 2], mouth_right: [f32; 2], mouth_left: [f32; 2]) -> MaskTestPoints {
    MaskTestPoints {
        nose_tip,
        mouth_right,
        mouth_left,
    }
}

/// The square at 50 cm spans about 59 px either side of the frame's
/// centre; these lie well inside it.
const NOSE: [f32; 2] = [640.0, 350.0];
const MOUTH_RIGHT: [f32; 2] = [620.0, 380.0];
const MOUTH_LEFT: [f32; 2] = [660.0, 380.0];
/// A point far outside the square, inside the frame.
const OUTSIDE: [f32; 2] = [100.0, 100.0];

fn inside_points() -> MaskTestPoints {
    test_points(NOSE, MOUTH_RIGHT, MOUTH_LEFT)
}

fn centred() -> FacePose {
    at([0.0, 0.0, -50.0])
}

/// Fails if `covers` refuses a mask that fully covers all three points.
#[test]
fn covers_when_nose_and_mouth_are_under_the_mask() {
    assert!(front_square().covers(&centred(), hd(), &inside_points()));
}

/// Fails if the nose tip is not checked (each point is moved out alone).
#[test]
fn refuses_when_the_nose_tip_is_outside() {
    let points = test_points(OUTSIDE, MOUTH_RIGHT, MOUTH_LEFT);
    assert!(!front_square().covers(&centred(), hd(), &points));
}

/// Fails if the right mouth corner is not checked, or `any` is used.
#[test]
fn refuses_when_the_right_mouth_corner_is_outside() {
    let points = test_points(NOSE, OUTSIDE, MOUTH_LEFT);
    assert!(!front_square().covers(&centred(), hd(), &points));
}

/// Fails if the left mouth corner is not checked, or `any` is used.
#[test]
fn refuses_when_the_left_mouth_corner_is_outside() {
    let points = test_points(NOSE, MOUTH_RIGHT, OUTSIDE);
    assert!(!front_square().covers(&centred(), hd(), &points));
}

/// The square moved sideways in steps of 1/200 cm (about 1/17 px) until a
/// pixel of row 360 on its left edge has exactly three sub-samples drawn
/// and the pixel to its right all four: that pose and the first pixel.
fn pose_with_a_pixel_one_sub_sample_short() -> (FacePose, i32) {
    let positions: Vec<[f32; 3]> = QUAD.iter().map(|p| p.map(|v| v * 5.0)).collect();
    for step in 0..64 {
        let pose = at([step as f32 * 0.005, 0.0, -50.0]);
        let mut buffers = Buffers::new(4, 2);
        let mask = posed(
            &positions,
            &QUAD_CCW,
            &pose,
            &far_proxy(),
            hd(),
            &mut buffers,
        )
        .unwrap();
        let short = (560..640)
            .find(|&x| mask.coverage(pixel(x, 360)) == 3 && mask.coverage(pixel(x + 1, 360)) == 4);
        if let Some(x) = short {
            return (pose, x);
        }
    }
    panic!("no pose puts a pixel of row 360 at three sub-samples");
}

/// Fails if three of four sub-samples (`>= 3`) or any sample counts as
/// covered.
#[test]
fn refuses_when_the_nose_tip_pixel_is_one_sub_sample_short() {
    let (pose, x) = pose_with_a_pixel_one_sub_sample_short();
    let points = test_points([x as f32, 360.0], MOUTH_RIGHT, MOUTH_LEFT);
    assert!(!front_square().covers(&pose, hd(), &points));
    // 0.4 px right of that pixel's centre is still that pixel.
    let points = test_points([x as f32 + 0.4, 360.0], MOUTH_RIGHT, MOUTH_LEFT);
    assert!(!front_square().covers(&pose, hd(), &points));
}

/// Fails if a fully drawn pixel is refused, or the point's pixel is taken
/// by `floor` instead of `round` (0.4 px left of the pixel's centre).
#[test]
fn covers_when_the_nose_tip_pixel_is_drawn_at_all_four() {
    let (pose, x) = pose_with_a_pixel_one_sub_sample_short();
    for nose_x in [x as f32 + 1.0, x as f32 + 0.6] {
        let points = test_points([nose_x, 360.0], MOUTH_RIGHT, MOUTH_LEFT);
        assert!(front_square().covers(&pose, hd(), &points), "{nose_x}");
    }
}

/// Fails if a pose `pose_mask` refuses (the mesh behind the camera) is
/// answered true.
#[test]
fn refuses_a_pose_the_mesh_cannot_be_placed_by() {
    let shape = front_square();
    for z in [0.0, 10.0] {
        assert!(
            !shape.covers(&at([0.0, 0.0, z]), hd(), &inside_points()),
            "{z}"
        );
    }
    // All four vertices 0.5 cm away: nearer than the near plane (1 cm).
    assert!(!shape.covers(&at([0.0, 0.0, -0.5]), hd(), &inside_points()));
}

/// Fails if a frame `pose_mask` refuses for its size is answered true.
#[test]
fn refuses_in_a_frame_wider_than_two_to_the_twenty_two() {
    let shape = front_square();
    let pose = centred();
    // The projection's centre moves with the frame, so the points sit
    // around the frame's centre; the control one pixel smaller passes.
    let around = |x: f32, y: f32| test_points([x, y], [x - 20.0, y + 30.0], [x + 20.0, y + 30.0]);
    for side in [(1 << 22) + 1, 1 << 22] {
        let middle = side as f32 / 2.0;
        let wide = shape.covers(&pose, size(side, 720), &around(middle, 360.0));
        let tall = shape.covers(&pose, size(1280, side), &around(640.0, middle));
        assert_eq!((wide, tall), (side == 1 << 22, side == 1 << 22), "{side}");
    }
}

/// Fails if a non-finite point is answered true, or panics.
#[test]
fn refuses_a_non_finite_point() {
    let shape = front_square();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for which in 0..3 {
            let mut all = [NOSE, MOUTH_RIGHT, MOUTH_LEFT];
            all[which][which % 2] = bad;
            let points = test_points(all[0], all[1], all[2]);
            assert!(!shape.covers(&centred(), hd(), &points), "{bad} at {which}");
        }
    }
}

/// Fails if a point whose pixel lies outside the frame counts as covered:
/// the square here covers every pixel of the frame.
#[test]
fn refuses_a_nose_tip_outside_the_frame() {
    let positions = QUAD.iter().map(|p| p.map(|v| v * 100.0)).collect();
    let shape = leaked_shape(positions, QUAD_CCW.to_vec(), far_proxy()).unwrap();
    let corners = (MOUTH_RIGHT, MOUTH_LEFT);
    assert!(shape.covers(
        &centred(),
        hd(),
        &test_points([0.0, 5.0], corners.0, corners.1)
    ));
    for nose in [
        [-0.6, 5.0],
        [1279.5, 5.0],
        [5.0, -0.5],
        [5.0, 719.5],
        [3e9, 5.0],
    ] {
        let points = test_points(nose, corners.0, corners.1);
        assert!(!shape.covers(&centred(), hd(), &points), "{nose:?}");
    }
}

/// Fails if the head proxy is ignored: the square seen from behind, with
/// the proxy in front of it, hides the nose; with the proxy far away it
/// covers it.
#[test]
fn a_mask_hidden_by_the_proxy_does_not_cover_the_nose() {
    let shown = square(QUAD_CW, far_proxy());
    assert!(shown.covers(&centred(), hd(), &inside_points()));
    let hidden = square(QUAD_CW, proxy_in_camera([0.0, 0.0, -30.0], [5.0; 3]));
    assert!(!hidden.covers(&centred(), hd(), &inside_points()));
}

/// Fails if `MaskShape::new` takes a mesh larger than the trust test's
/// stack buffers, or refuses one that fits; vertices and triangles apart.
#[test]
fn shape_new_refuses_a_mesh_above_the_caps() {
    let shape = |vertices: usize, triangles: usize| {
        let positions = vec![[0.0, 0.0, 0.0]; vertices];
        leaked_shape(positions, vec![[0, 1, 2]; triangles], far_proxy())
    };
    assert!(shape(4096, 1).is_some());
    assert!(shape(4097, 1).is_none());
    assert!(shape(3, 8192).is_some());
    assert!(shape(3, 8193).is_none());
}

/// The two vectors `gram_schmidt` turns into a rotation: any rotation, or
/// (twice as often) one within about 25 degrees of facing the camera, so
/// that the mesh is often seen from the front.
fn rotation_vectors() -> impl Strategy<Value = ([f32; 3], [f32; 3])> {
    let any = prop::array::uniform3(-1.0_f32..1.0);
    let small = prop::array::uniform3(-0.4_f32..0.4);
    prop_oneof![
        1 => (any.clone(), any),
        2 => (small.clone(), small).prop_map(|(a, b)| {
            ([1.0 + a[0], a[1], a[2]], [b[0], 1.0 + b[1], b[2]])
        }),
    ]
}

/// A vertex of `bent_grid` and an offset in pixels: an interior vertex
/// within 1.5 px (twice as often), or any vertex within 3 px (the outline).
fn near_vertex() -> impl Strategy<Value = (usize, f32, f32)> {
    let interior = prop::sample::select(vec![6_usize, 7, 8, 11, 12, 13, 16, 17, 18]);
    prop_oneof![
        2 => (interior, -1.5_f32..1.5, -1.5_f32..1.5),
        1 => (0_usize..25, -3.0_f32..3.0, -3.0_f32..3.0),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Fails if `covers` answers anything but "each point is finite, its
    /// rounded pixel lies in the frame and `coverage` counts all four
    /// sub-samples there" on the same posed mask (the expectation reads
    /// `coverage`, not `opaque_at`, which `covers` calls), as an
    /// implementation that ignores a point, or takes three of four
    /// sub-samples, would. The generator gives both answers: 237 of 640
    /// cases passed (37 %; `PROPTEST_RNG_SEED` 1 to 10, 2026-12-07). Each
    /// point is also pinned separately by
    /// `refuses_when_the_nose_tip_is_outside`,
    /// `refuses_when_the_right_mouth_corner_is_outside` and
    /// `refuses_when_the_left_mouth_corner_is_outside`.
    #[test]
    fn covers_is_full_coverage_of_all_three_pixels_on_random_poses(
        (u, v) in rotation_vectors(),
        t in (-10.0_f32..10.0, -10.0_f32..10.0, -120.0_f32..-1.5),
        scale in 0.5_f32..2.0,
        (width, height) in prop_oneof![1 => (side(), side()), 2 => Just((1280_u32, 720_u32))],
        near in prop::array::uniform3(near_vertex()),
        far in prop::array::uniform3(prop::option::weighted(0.1, (coordinate(), coordinate()))),
    ) {
        let rotation = gram_schmidt(u, v);
        prop_assume!(rotation.is_some());
        let pose = FacePose::new(rotation.unwrap(), [t.0, t.1, t.2], scale);
        prop_assume!(pose.is_some());
        let pose = pose.unwrap();
        let (positions, triangles) = bent_grid();
        let real_proxy = || head([0.0, -0.75, -2.5], [7.15, 11.5, 6.9]);
        let frame = size(width, height);
        let mut buffers = Buffers::new(positions.len(), triangles.len());
        let mask = posed(&positions, &triangles, &pose, &real_proxy(), frame, &mut buffers);
        // Near a posed vertex (reaching the outline), or anywhere.
        let points: [[f32; 2]; 3] = std::array::from_fn(|i| match (far[i], &mask) {
            (Some((x, y)), _) => [x, y],
            (None, Some(mask)) => {
                let (k, dx, dy) = near[i];
                let s = mask.vertices[k];
                [s.x as f32 / 256.0 + dx, s.y as f32 / 256.0 + dy]
            }
            (None, None) => [width as f32 / 2.0, height as f32 / 2.0],
        });
        let fully_covered = |mask: &PosedMask<'_, '_>, point: [f32; 2]| {
            let (x, y) = (point[0].round(), point[1].round());
            let in_frame = x >= 0.0 && y >= 0.0 && x < width as f32 && y < height as f32;
            in_frame && usize::from(mask.coverage(pixel(x as i32, y as i32))) == SUBSAMPLES.len()
        };
        let expected = mask
            .as_ref()
            .is_some_and(|mask| points.iter().all(|&p| fully_covered(mask, p)));
        let shape = leaked_shape(positions.clone(), triangles.clone(), real_proxy()).unwrap();
        let answer = shape.covers(&pose, frame, &test_points(points[0], points[1], points[2]));
        prop_assert_eq!(answer, expected, "{:?}", points);
    }
}
